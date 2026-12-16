use super::*;
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod actions;
mod library;
mod panes;
mod workspace;
pub(super) use actions::item as menu_item;
pub(super) use library::Scope;

fn fork_button(ui: &mut Ui, start: Pos2, wide: bool, enabled: bool) -> Response {
    let size = vec2(if wide { 72. } else { 28. }, 28.);
    let rect = Rect::from_min_size(start - vec2(0., size.y / 2.), size);
    let response = ui.interact(
        rect,
        ui.id().with("fork-conversation"),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let heat = ui.ctx().animate_bool(
        response.id.with("fork"),
        enabled && (response.hovered() || response.has_focus()),
    );
    let color = if enabled { accent(ui) } else { muted(ui) };
    let text = tr("分支", "Fork");
    if wide || heat > 0. {
        crate::widgets::panel(
            ui.painter(),
            rect.shrink(if response.is_pointer_button_down_on() {
                1.
            } else {
                0.
            }),
            color.gamma_multiply(0.07 + heat * 0.09),
            Stroke::new(1_f32, color.gamma_multiply(0.18 + heat * 0.32)),
        );
    }
    let mut icon_ui = ui.new_child(UiBuilder::new());
    if !enabled {
        icon_ui.multiply_opacity(0.44);
    }
    pixel::paint(
        &icon_ui,
        Art::Fork,
        rect.left_center() + vec2(if wide { 16. } else { 14. }, 0.),
        18.,
        heat,
    );
    if wide {
        ui.painter().text(
            rect.center() + vec2(10., 0.),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(14.),
            color,
        );
    }
    response.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Button,
            enabled,
            tr("分支对话", "Fork conversation"),
        )
    });
    if enabled {
        response
            .on_hover_text(tr(
                "创建只读分支，保留原对话和草稿",
                "Fork into a read-only chat. Keep the original and its draft.",
            ))
            .on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response.on_hover_text(tr(
            "已保存的对话在任务和队列结束后可以分支",
            "Available for saved chats after tasks and queued messages finish.",
        ))
    }
}

pub(super) struct VanishingRow {
    pub cwd_key: String,
    pub title: String,
    pub depth: usize,
    pub index: usize,
    pub rect: Rect,
    pub started: Instant,
    pub delay: Duration,
    pub seed: u64,
    pub painted: bool,
}

#[derive(Clone)]
pub(super) struct RowMeta {
    pub rect: Rect,
    pub cwd_key: String,
    pub title: String,
    pub depth: usize,
    pub index: usize,
    pub seen: Instant,
}

#[derive(Default)]
pub(super) struct Navigation {
    pub manage: Option<actions::Manage>,
    selection: Option<HashMap<String, Thread>>,
    vanishing: Vec<VanishingRow>,
    collapsed_forks: HashSet<String>,
    avatar_login: bool,
    pub search_scope: Scope,
    search_time: Option<Instant>,
    pub searching: bool,
    expanded: HashMap<String, bool>,
    reveal: Option<(String, Instant)>,
    history: Vec<Thread>,
    forward: Vec<Thread>,
    pub git: bool,
}

// Navigation is idempotent. Commit the latest primary press before rendering
// the destination. A coalesced PointerMoved event may already be over another
// row when egui computes its click. Never synthesize actions for other controls.
pub(super) trait NavigationClick {
    fn navigated(&self) -> bool {
        self.navigated_left_of(f32::INFINITY)
    }
    fn navigated_left_of(&self, right: f32) -> bool;
}

impl NavigationClick for Response {
    fn navigated_left_of(&self, right: f32) -> bool {
        if !self.enabled() || self.ctx.current_pass_index() != 0 {
            return false;
        }
        if self.clicked() && !self.clicked_by(PointerButton::Primary) {
            return true; // Keyboard and accessibility activations.
        }
        let (touch, press) = self.ctx.input(|i| {
            let touch =
                i.any_touches() || i.events.iter().any(|e| matches!(e, Event::Touch { .. }));
            let press = i.events.iter().rev().find_map(|e| match e {
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                } => Some(*pos),
                _ => None,
            });
            (touch, press)
        });
        if touch {
            return self.clicked();
        }
        let Some(pos) = press else { return false };
        let local = self
            .ctx
            .layer_transform_from_global(self.layer_id)
            .map_or(pos, |tx| tx * pos);
        if local.x >= right || !self.interact_rect.contains(local) || !self.rect.contains(local) {
            return false;
        }
        self.ctx.layer_id_at(pos) == Some(self.layer_id)
            && self.ctx.memory(|m| m.allows_interaction(self.layer_id))
    }
}

pub(super) fn status_badge(ui: &Ui, state: crate::chat::Outcome) -> (&'static str, Color32) {
    use crate::chat::Outcome::*;
    let (label, dark, light) = match state {
        Running => (tr("运行中", "Running"), [255, 207, 73], [143, 91, 0]),
        Review => (tr("待确认", "Review"), [255, 170, 66], [152, 70, 0]),
        Error => (tr("出错", "Error"), [255, 103, 118], [192, 36, 58]),
        Finished => (tr("已完成", "Finished"), [76, 232, 154], [0, 118, 71]),
        Queued => (tr("排队中", "Queued"), [136, 190, 255], [26, 93, 170]),
    };
    let [r, g, b] = if ui.visuals().dark_mode { dark } else { light };
    (label, Color32::from_rgb(r, g, b))
}

pub(super) fn phase_color(ui: &Ui, phase: crate::chat::Phase) -> Color32 {
    use crate::chat::{Outcome, Phase};
    match phase {
        Phase::Thinking | Phase::Waiting | Phase::Writing | Phase::Answer => accent(ui),
        Phase::Preparing | Phase::Sending | Phase::Tool => status_badge(ui, Outcome::Running).1,
        Phase::Approval | Phase::Retry => status_badge(ui, Outcome::Review).1,
        Phase::Stopping => status_badge(ui, Outcome::Error).1,
    }
}

fn thread_badge(
    ui: &Ui,
    state: crate::chat::Outcome,
    phase: Option<crate::chat::Phase>,
) -> (&'static str, Color32) {
    use crate::chat::{Outcome, Phase};
    if state != Outcome::Running && state != Outcome::Review {
        return status_badge(ui, state);
    }
    let Some(phase) = phase else {
        return status_badge(ui, state);
    };
    let caption = match phase {
        Phase::Answer => tr("等你回复", "Your reply"),
        Phase::Waiting | Phase::Thinking => tr("思考中", "Thinking"),
        Phase::Preparing => tr("准备中", "Preparing"),
        Phase::Sending => tr("发送中", "Sending"),
        Phase::Tool => tr("使用工具", "Using tools"),
        Phase::Writing => tr("回复中", "Writing"),
        Phase::Approval => return status_badge(ui, Outcome::Review),
        Phase::Retry => tr("重试中", "Retrying"),
        Phase::Stopping => tr("停止中", "Stopping"),
    };
    (caption, phase_color(ui, phase))
}

type Stamp = (i64, Option<(&'static str, Color32)>, bool, f32);
fn row(ui: &mut Ui, art: Art, label: &str, selected: bool, stamp: Option<Stamp>) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(
            ui.available_width(),
            if stamp.is_some() { 31.0 } else { 35.0 },
        ),
        Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = ui
        .ctx()
        .animate_bool(response.id.with("hover"), response.hovered());
    let on = ui.ctx().animate_bool(response.id.with("active"), selected);
    let tab = stamp.is_none();
    let background = if tab {
        accent(ui)
    } else {
        ui.visuals().selection.bg_fill
    };
    crate::widgets::panel(
        ui.painter(),
        rect,
        background.gamma_multiply(if tab {
            hover * 0.055 + on * 0.115
        } else {
            hover * 0.32 + on * 0.62
        }),
        if tab {
            Stroke::new(1.25_f32, accent(ui).gamma_multiply(on * 0.78))
        } else {
            Stroke::NONE
        },
    );
    if tab && on > 0.0 {
        let at = rect.right_center() - vec2(16. - on * 4., 0.);
        ui.painter().add(Shape::convex_polygon(
            vec![at - vec2(3., 5.), at + vec2(3., 0.), at + vec2(-3., 5.)],
            accent(ui).gamma_multiply(on),
            Stroke::NONE,
        ));
    } else if on > 0.0 {
        ui.painter().rect_filled(
            Rect::from_center_size(rect.left_center() + vec2(1.0, 0.0), vec2(2.0, on * 17.0)),
            0,
            accent(ui).gamma_multiply(on),
        );
    }
    let left = rect.left() + if stamp.is_some() { 15.0 } else { 19.0 };
    pixel::paint(
        ui,
        art,
        pos2(left, rect.center().y),
        if stamp.is_some() { 22.0 } else { 25.0 },
        hover,
    );
    let extra_right = stamp.map_or(0.0, |(_, _, _, extra)| extra);
    let mut right = rect.right() - if tab { 23.0 } else { 6.0 };
    if let Some((_, Some(status), locked, _)) = stamp {
        let (caption, tint) = status;
        let hover = ui.rect_contains_pointer(rect) && !locked;
        if hover {
            right -= 30.;
        }
        let p = ui.painter();
        if !hover || rect.width() > 236. {
            let text = p.layout_no_wrap(caption.into(), FontId::proportional(12.), tint);
            let size = text.size();
            let origin = pos2(right - size.x - 5., rect.center().y - size.y * 0.5);
            p.rect_filled(
                Rect::from_min_size(origin, size).expand2(vec2(5., 2.)),
                3,
                tint.gamma_multiply(0.10),
            );
            p.galley(origin, text, tint);
            right = origin.x - 12.;
        }
        p.circle_filled(
            pos2(left + 8., rect.center().y + 7.),
            4.5,
            ui.visuals().panel_fill,
        );
        p.circle_filled(pos2(left + 8., rect.center().y + 7.), 3., tint);
    } else if stamp.is_some() && ui.rect_contains_pointer(rect) {
        right -= 30.;
    } else if let Some((time, _, _, _)) = stamp {
        let clock = chrono::DateTime::from_timestamp(time, 0)
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format("%H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let bounds = ui.painter().text(
            rect.right_center() - vec2(7.0, 0.0),
            Align2::RIGHT_CENTER,
            clock,
            FontId::proportional(12.0),
            muted(ui),
        );
        right = bounds.left() - 10.0;
    }
    right -= extra_right;
    let size = TextStyle::Body.resolve(ui.style()).size - if stamp.is_some() { 1.0 } else { 0.0 };
    let start = left + 20.0;
    let galley = WidgetText::from(RichText::new(label).size(size)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (right - start - 2.0).max(1.0),
        TextStyle::Body,
    );
    ui.painter().galley(
        pos2(start + hover * 1.5, rect.center().y - galley.size().y / 2.0),
        galley,
        ink(ui),
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

struct TreeRow<'a> {
    thread: &'a Thread,
    depth: usize,
    total_descendants: usize,
    ancestors_continue: u32,
    is_last_sibling: bool,
    in_active_branch: bool,
    collapsed: bool,
}

fn build_tree_rows<'a>(
    raw: &[&'a Thread],
    active_id: &str,
    collapsed_forks: &HashSet<String>,
    force_expand: bool,
) -> Vec<TreeRow<'a>> {
    let ordered = crate::chat::thread_tree(raw);
    let n = ordered.len();
    if n == 0 {
        return Vec::new();
    }
    let mut descendants = vec![0usize; n];
    let mut active_branch = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..n {
        let d = ordered[i].1;
        while let Some(&top) = stack.last() {
            if ordered[top].1 >= d {
                stack.pop();
            } else {
                break;
            }
        }
        let is_active = !active_id.is_empty() && ordered[i].0.id == active_id;
        if is_active {
            active_branch[i] = true;
        }
        for &anc in &stack {
            descendants[anc] += 1;
            if is_active {
                active_branch[anc] = true;
            }
        }
        stack.push(i);
    }

    let mut visible: Vec<(usize, bool)> = Vec::with_capacity(n);
    let mut skip_depth: Option<usize> = None;
    for i in 0..n {
        let (thread, d) = ordered[i];
        if let Some(sd) = skip_depth {
            if d > sd {
                continue;
            }
            skip_depth = None;
        }
        let is_collapsed =
            !force_expand && descendants[i] > 0 && collapsed_forks.contains(&thread.id);
        visible.push((i, is_collapsed));
        if is_collapsed {
            skip_depth = Some(d);
        }
    }

    let mut rows: Vec<TreeRow<'a>> = visible
        .iter()
        .map(|&(idx, collapsed)| TreeRow {
            thread: ordered[idx].0,
            depth: ordered[idx].1,
            total_descendants: descendants[idx],
            ancestors_continue: 0,
            is_last_sibling: true,
            in_active_branch: active_branch[idx],
            collapsed,
        })
        .collect();

    let mut active_levels: u32 = 0;
    for row in rows.iter_mut().rev() {
        let cap = row.depth.min(31);
        let bit = 1u32 << cap;
        row.is_last_sibling = (active_levels & bit) == 0;
        row.ancestors_continue = active_levels & (bit.saturating_sub(1));
        active_levels &= (bit << 1).saturating_sub(1);
        active_levels |= bit;
    }
    rows
}

fn thread_art(title: &str) -> Art {
    if title.contains('车') {
        Art::Car
    } else if title.contains("测试") || title.to_lowercase().contains("test") {
        Art::Flask
    } else if title.contains("终端") || title.to_lowercase().contains("terminal") {
        Art::Monitor
    } else if title.contains('网') || title.contains("地图") || title.to_lowercase().contains("web")
    {
        Art::Globe
    } else if title.contains("插件") || title.to_lowercase().contains("plugin") {
        Art::Plugin
    } else if title.contains("文件") || title.to_lowercase().contains("file") {
        Art::Files
    } else {
        Art::Chat
    }
}

fn sidebar_toggle(ui: &mut Ui, expanded: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
    let hint = if expanded {
        tr("收起侧栏 · Ctrl+B", "Collapse sidebar · Ctrl+B")
    } else {
        tr("展开侧栏 · Ctrl+B", "Expand sidebar · Ctrl+B")
    };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), hint));
    let hover = ui.ctx().animate_bool(
        response.id.with("highlight"),
        response.hovered() || response.has_focus(),
    );
    let p = ui.painter();
    p.rect_filled(r, 5, ink(ui).gamma_multiply(0.09 * hover));
    let panel = Rect::from_center_size(r.center(), vec2(21., 17.));
    let stroke = Stroke::new(1.45_f32, ink(ui));
    p.rect_stroke(panel, 3, stroke, StrokeKind::Inside);
    let rail = Rect::from_min_size(panel.min + vec2(1.5, 1.5), vec2(5., 14.));
    p.rect_filled(
        rail,
        1,
        accent(ui).gamma_multiply(if expanded {
            0.42 + hover * 0.25
        } else {
            0.12 + hover * 0.15
        }),
    );
    p.vline(panel.left() + 7., panel.y_range().shrink(1.), stroke);
    let side = if expanded { 1. } else { -1. };
    let point = panel.center() + vec2(3.5 - side * hover, 0.);
    p.add(Shape::line(
        vec![
            point + vec2(side * 1.5, -3.2),
            point - vec2(side * 1.7, 0.),
            point + vec2(side * 1.5, 3.2),
        ],
        stroke,
    ));
    response
        .on_hover_text(hint)
        .on_hover_cursor(CursorIcon::PointingHand)
}

// A display key only. Never use this lossy comparison for sandbox grants
// or for the actual working directory passed to the engine.
pub(super) fn folder_key(raw: &str) -> String {
    let win = raw.as_bytes().get(1) == Some(&b':') || raw.starts_with(r"\\");
    if !win {
        return raw.to_owned();
    }
    let path = raw.replace('/', r"\");
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(&path)
        .trim_end_matches('\\');
    let mut key = path.to_ascii_lowercase();
    if let Some(unc) = key.strip_prefix(r"unc\") {
        key = format!(r"\\{unc}");
    }
    key
}

fn workspace_choices<'a>(
    current: &'a str,
    saved: &'a [String],
    history: &'a [Thread],
) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    std::iter::once(current)
        .chain(saved.iter().map(String::as_str))
        .chain(history.iter().map(|thread| thread.cwd.as_str()))
        .filter(|path| !path.is_empty() && seen.insert(folder_key(path)))
        .collect()
}

fn remember_workspace(projects: &mut Vec<String>, cwd: &str) {
    let key = folder_key(cwd);
    projects.retain(|item| folder_key(item) != key);
    projects.insert(0, cwd.to_owned());
}

impl App {
    pub(super) fn navigate_keys(&mut self, ctx: &Context) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowLeft))
            && let Some(target) = self.nav.history.pop()
        {
            self.nav.forward.push(self.chat.active.clone());
            self.jump(target);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowRight))
            && let Some(target) = self.nav.forward.pop()
        {
            self.nav.history.push(self.chat.active.clone());
            self.jump(target);
        }
    }
    pub(super) fn project(&mut self) {
        self.pick(Pick::Workspace);
    }

    pub(super) fn select_workspace(&mut self, cwd: String) {
        if self.chat.busy && self.chat.turn.is_empty() {
            return;
        }
        let folder = Path::new(&cwd);
        if !folder.is_absolute() || !folder.is_dir() {
            self.notice = format!(
                "{} · {cwd}",
                tr("项目目录不存在", "Project directory not found")
            );
            return;
        }
        if self.settings.projects.first() != Some(&cwd) {
            remember_workspace(&mut self.settings.projects, &cwd);
            remember_workspace(&mut self.edit.projects, &cwd);
            self.persist();
        }
        self.nav.expanded.insert(cwd.clone(), true);
        if self.chat.active.cwd == cwd {
            self.page = Page::Chat;
            self.focus_draft = true;
            return;
        }
        if !self.chat.active.cwd.is_empty() {
            self.nav.history.push(self.chat.active.clone());
        }
        self.nav.forward.clear();

        if self.chat.busy {
            self.new_chat(cwd);
            return;
        }
        // Keep unsent input and model choices, but start a fresh thread so
        // permissions, tools and conversation state belong to this workspace.
        let draft = std::mem::take(&mut self.chat.draft);
        let images = std::mem::take(&mut self.chat.images);
        let effort = std::mem::take(&mut self.chat.effort);
        let tier = self.chat.tier.take();
        let model = std::mem::take(&mut self.chat.model);
        let pool = self.chat.pool;
        let plan = self.chat.plan_mode;
        let expanded = self.expanded_draft;
        self.new_chat(cwd);
        self.chat.draft = draft;
        self.chat.images = images;
        self.chat.effort = effort;
        self.chat.tier = tier;
        self.chat.model = model;
        self.chat.pool = pool;
        self.chat.plan_mode = plan;
        self.expanded_draft = expanded;
    }

    fn new_project_chat(&mut self, cwd: String) {
        if self.chat.temporary || !self.chat.active.id.is_empty() || self.chat.has_input() {
            self.nav.history.push(self.chat.active.clone());
        }
        self.nav.forward.clear();
        self.nav.expanded.insert(cwd.clone(), true);
        self.new_chat(cwd);
    }

    pub(super) fn workspace_picker(&mut self, ui: &mut Ui) {
        self.workspace_menu(
            ui,
            (ui.available_width() - if self.chat.busy { 292.0 } else { 238.0 }).clamp(36.0, 172.0),
            false,
        );
    }

    fn workspace_menu(&mut self, ui: &mut Ui, max_width: f32, sidebar: bool) {
        let cwd = &self.chat.active.cwd;
        let name = if cwd.is_empty() {
            crate::i18n::text("选择项目")
        } else {
            file_name(cwd)
        };
        let enabled = !self.chat.busy || !self.chat.turn.is_empty();
        let response = if sidebar {
            let (rect, response) = ui.allocate_exact_size(
                vec2(max_width, 38.),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let hover = ui
                .ctx()
                .animate_bool(response.id, enabled && response.hovered());
            ui.painter()
                .rect_filled(rect, 4, accent(ui).gamma_multiply(0.11 * hover));
            let mut job = text::LayoutJob::simple(
                name.into(),
                FontId::proportional(if cwd.is_empty() { 12.5 } else { 13.5 }),
                if enabled { ink(ui) } else { muted(ui) },
                (max_width - 6.).max(24.),
            );
            job.wrap.max_rows = 2;
            job.wrap.break_anywhere = !name.contains(char::is_whitespace);
            let galley = ui.painter().layout_job(job);
            let pos = rect.left_center() + vec2(3., -0.5 * galley.size().y);
            ui.painter()
                .with_clip_rect(rect)
                .galley(pos, galley, ink(ui));
            response.on_hover_cursor(if enabled {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Default
            })
        } else {
            let icon = char::from(Icon::FolderOpen);
            let label = if max_width < 112.0 {
                icon.to_string()
            } else if max_width < 145.0 {
                format!("{icon}  {name}")
            } else {
                format!("{icon}  {name}  {}", char::from(Icon::ChevronDown))
            };
            ui.scope(|ui| {
                ui.set_max_width(max_width);
                ui.add_enabled(
                    enabled,
                    crate::widgets::Button::new(RichText::new(label).size(14.0))
                        .frame_when_inactive(false),
                )
            })
            .inner
        };
        self.workspace_dropdown(ui, response, false);
    }

    pub(super) fn follow_thread(&mut self, thread: Thread) {
        self.nav.history.push(self.chat.active.clone());
        self.nav.forward.clear();
        self.jump(thread);
    }
    fn jump(&mut self, target: Thread) {
        if target.ephemeral {
            if let Some(i) = self
                .chat
                .background
                .iter()
                .position(|s| s.temporary && s.active.draft_key == target.draft_key)
            {
                self.chat.activate(i);
                self.reset_view();
            }
        } else if target.id.is_empty() {
            self.chat.reopen_draft(target);
            self.chat
                .use_model(self.settings.pool, &self.settings.model);
            self.reset_view();
            self.prompt_refresh.request(&self.ctx);
        } else {
            if self.chat.active.id == target.id {
                self.chat.cancel_navigation();
                self.page = Page::Chat;
                return;
            }
            self.chat.navigate(target);
            if self.chat.loading.is_none() {
                self.reset_view();
            }
            self.page = Page::Chat;
        }
        self.entered = Instant::now();
    }

    fn both_width(&self) -> f32 {
        if self.reader.visible() {
            split::BOTH + 110.
        } else {
            split::BOTH
        }
    }
    pub(super) fn sidebar(&mut self, ctx: &Context) {
        let both = self.details && self.page == Page::Chat;
        let full = ctx.content_rect().width();
        let allow = !both || full >= self.both_width();
        let width = split::panel_width(self.settings.panel_widths[0], full, false, both);
        let shown = ease(ctx.animate_bool_with_time(
            Id::new("nav_motion"),
            self.sidebar && allow || self.page.is_settings(),
            ctx.style().animation_time * 1.25,
        ));
        if shown <= 0.0 {
            return;
        }
        SidePanel::left("left")
            .exact_width(width * shown)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(ctx.style().visuals.faint_bg_color))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                let mut inner = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            pos2(bounds.right() - width + 10.0, bounds.top()),
                            vec2(width - 20.0, bounds.height()),
                        ))
                        .layout(Layout::top_down(Align::Min)),
                );
                inner.set_clip_rect(bounds);
                inner.multiply_opacity(shown.sqrt());
                self.sidebar_inner(&mut inner);
                self.panel_edge(ui, false, width, shown, full, both);
            });
    }

    pub(super) fn open_settings_plugins(&mut self) {
        if self.page == Page::SettingsPlugins {
            return;
        }
        // Keep the catalog, its selected tab, and any unfinished form intact.
        // Only explicit navigation sets the destination, never a catalog reply.
        self.page = Page::SettingsPlugins;
        self.notice.clear();
        self.extensions();
    }

    fn back_button(&mut self, ui: &mut Ui) {
        // Settings tabs are peers. Leaving any of them resumes the same chat
        // without walking the tab sequence or popping conversation history.
        if tool(ui, Icon::ArrowLeft, tr("返回主页", "Back to chat")).clicked() {
            self.page = Page::Chat;
        }
    }

    pub(super) fn page_back_shortcut(&mut self, ctx: &Context) {
        if self.page != Page::Chat
            && !Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| {
                i.consume_key(Modifiers::ALT, Key::ArrowLeft)
                    || i.pointer.button_pressed(PointerButton::Extra1)
            })
        {
            self.page = Page::Chat;
        }
    }

    fn settings_navigation(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            self.back_button(ui);
            ui.heading(crate::i18n::text("设置"));
        });
        ui.add_space(14.0);
        ScrollArea::vertical()
            .id_salt("settings-nav")
            .show(ui, |ui| {
                for (page, art, label) in [
                    (Page::Settings, Art::Monitor, tr("通用", "General")),
                    (Page::Shortcuts, Art::Keyboard, tr("快捷键", "Shortcuts")),
                    (
                        Page::Account,
                        Art::Avatar,
                        tr("账号与引擎", "Account & engine"),
                    ),
                    (
                        Page::Providers,
                        Art::Network,
                        tr("供应商与模型", "Providers & models"),
                    ),
                    (Page::Log, Art::Files, crate::i18n::text("路由日志")),
                    (Page::Projects, Art::Folder, tr("项目", "Projects")),
                    (
                        Page::Updates,
                        Art::Globe,
                        tr("更新与关于", "Updates & about"),
                    ),
                ] {
                    if row(ui, art, label, self.page == page, None).navigated() && self.page != page
                    {
                        self.page = page;
                        self.notice.clear();
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                if row(
                    ui,
                    Art::Plugin,
                    tr("插件、MCP 与技能", "Plugins, MCP & skills"),
                    self.page == Page::SettingsPlugins,
                    None,
                )
                .navigated()
                {
                    self.open_settings_plugins();
                }
            });
    }

    fn sidebar_inner(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
        if self.page.is_settings() {
            self.settings_navigation(ui);
            return;
        }
        let full = ui.max_rect();
        ui.horizontal_centered_height(38.0, |ui| {
            let (rect, drag) = ui.allocate_exact_size(vec2(106.0, 36.0), Sense::click_and_drag());
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let font = FontId::monospace(20.0);
            let word = ui.painter().text(
                rect.left_center() + vec2(6.0, 0.0),
                Align2::LEFT_CENTER,
                "codex",
                font.clone(),
                ink(ui),
            );
            let rust = if ui.visuals().dark_mode {
                Color32::from_rgb(255, 124, 78)
            } else {
                Color32::from_rgb(194, 67, 21)
            };
            ui.painter()
                .text(word.right_center(), Align2::LEFT_CENTER, ".rs", font, rust);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if sidebar_toggle(ui, true).clicked() {
                    self.sidebar = false;
                }
            });
        });
        ui.painter()
            .hline(full.x_range().expand(10.0), full.top() + 38.0, line(ui));
        ui.add_space(3.);
        let mut panes = panes::Sections::new(&self.settings);
        let pins = !self.settings.pinned.is_empty();
        let reserve = if self.nav.searching { 88. } else { 0. };
        let after = if pins { 3 } else { 2 };
        let max = panes.space(ui, 0, after, reserve);
        panes.panel(
            ui,
            0,
            (max, 110.),
            0,
            |_| {},
            |ui| {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 32. - ui.spacing().item_spacing.x).max(1.);
                    if ui
                        .allocate_ui_with_layout(
                            vec2(width, 35.),
                            Layout::top_down(Align::Min),
                            |ui| {
                                row(ui, Art::Write, crate::i18n::text("新建对话"), false, None)
                                    .clicked()
                            },
                        )
                        .inner
                    {
                        self.new_project_chat(self.chat.active.cwd.clone());
                    }
                    if tool(
                        ui,
                        Icon::EyeOff,
                        tr(
                            "临时对话 · 关闭应用后清除",
                            "Temporary chat · cleared on exit",
                        ),
                    )
                    .clicked()
                    {
                        self.new_project_chat(self.chat.active.cwd.clone());
                        self.chat.start_temporary();
                    }
                });
                if row(
                    ui,
                    Art::Search,
                    crate::i18n::text("搜索"),
                    self.nav.searching,
                    None,
                )
                .clicked()
                {
                    self.nav.searching = !self.nav.searching;
                    self.focus_search = self.nav.searching;
                }
                if row(
                    ui,
                    Art::Bot,
                    crate::i18n::text("自动化"),
                    self.page == Page::Routines,
                    None,
                )
                .navigated()
                {
                    self.page = Page::Routines;
                }
            },
        );
        let tasks = self.task_rows();
        let n = tasks
            .iter()
            .filter(|task| {
                matches!(
                    task.state,
                    crate::chat::Outcome::Running | crate::chat::Outcome::Review
                )
            })
            .count();
        let count = tasks.len();
        let max = panes.space(ui, 1, after - 1, reserve);
        panes.panel(
            ui,
            1,
            (max, 33. * count.clamp(1, 3) as f32),
            n,
            |_| {},
            |ui| self.background_rows(ui, tasks),
        );
        if self.nav.searching {
            ui.horizontal(|ui| {
                let field = ui.add(
                    crate::widgets::TextEdit::singleline(&mut self.search)
                        .hint_text(tr("标题、消息或项目", "Title, message or project"))
                        .char_limit(4096)
                        .desired_width(ui.available_width() - 54.0),
                );
                if field.changed() {
                    self.nav.search_time = Some(Instant::now());
                    self.chat.invalidate_search();
                }
                if self.focus_search {
                    field.request_focus();
                    self.focus_search = false;
                }
                if tool(ui, Icon::X, crate::i18n::text("退出搜索")).clicked()
                    || ui.input(|input| input.key_pressed(Key::Escape))
                {
                    self.nav.searching = false;
                    self.search.clear();
                    self.chat.invalidate_search();
                    self.focus_draft = true;
                }
            });
        }
        self.prepare_deletions(ui);
        self.selection_bar(ui);
        let library = self.history_modes(ui);
        let available = (ui.available_height() - 61.0).max(70.0);
        let mut open = None;
        let mut action = None;
        let mut project = None;
        let mut refresh = false;
        let query = if self.nav.searching {
            self.search.to_lowercase()
        } else {
            String::new()
        };
        if library {
            open = self.history_results(ui, available);
        } else {
            let mut reveal = self
                .nav
                .reveal
                .take()
                .filter(|(_, when)| when.elapsed().as_secs_f32() < 1.5);
            if reveal.is_some() && panes.folded[3] {
                panes.folded[3] = false;
                panes.save = true;
            }
            let mut groups: Vec<(String, Vec<&Thread>)> = Vec::new();
            let mut by_path: HashMap<&str, usize> = HashMap::new();
            let mut aliases: HashMap<String, usize> = HashMap::new();
            for path in &self.settings.projects {
                let index = *aliases.entry(folder_key(path)).or_insert_with(|| {
                    groups.push((path.clone(), Vec::new()));
                    groups.len() - 1
                });
                by_path.insert(path, index);
            }
            let pins: HashSet<_> = self.settings.pinned.iter().map(String::as_str).collect();
            let mut pinned = Vec::new();
            let drafts: Vec<_> = self
                .chat
                .recent_drafts
                .iter()
                .filter(|d| d.thread.is_empty())
                .map(|d| Thread {
                    draft_key: d.key.clone(),
                    cwd: d.cwd.clone(),
                    updated: d.updated,
                    title: d
                        .text
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .map(|l| short(l, 65))
                        .unwrap_or_else(|| tr("未发送的附件", "Unsent attachment").into()),
                    ..Default::default()
                })
                .collect();
            let temporary = std::iter::once((
                &self.chat.active,
                self.chat.temporary,
                self.chat.link_origin.is_empty(),
            ))
            .chain(
                self.chat
                    .background
                    .iter()
                    .map(|s| (&s.active, s.temporary, s.link_origin.is_empty())),
            )
            .filter_map(|(t, temp, local)| (temp && local).then_some(t));
            for thread in temporary.chain(&drafts).chain(&self.chat.history) {
                if !query.is_empty()
                    && !thread.title.to_lowercase().contains(&query)
                    && !thread.preview.to_lowercase().contains(&query)
                    && !thread.cwd.to_lowercase().contains(&query)
                {
                    continue;
                }
                if pins.contains(thread.id.as_str()) {
                    // Pins are shortcuts. Keep the conversation in its project too.
                    pinned.push(thread);
                }
                let index = *by_path.entry(thread.cwd.as_str()).or_insert_with(|| {
                    *aliases.entry(folder_key(&thread.cwd)).or_insert_with(|| {
                        groups.push((thread.cwd.clone(), Vec::new()));
                        groups.len() - 1
                    })
                });
                groups[index].1.push(thread);
            }
            if !pinned.is_empty() {
                let max = panes.space(ui, 2, 1, 0.);
                panes.panel(
                    ui,
                    2,
                    (max, 33. * pinned.len().min(3) as f32),
                    pinned.len(),
                    |_| {},
                    |ui| {
                        for thread in pinned {
                            if let Some(choice) = actions::history_row(
                                ui,
                                &self.chat,
                                thread,
                                true,
                                (false, None),
                                ("", 0, 0),
                                self.nav.selection.as_ref(),
                            ) {
                                action = Some((thread.clone(), choice));
                            }
                        }
                    },
                );
            }
            let max = panes.space(ui, 3, 0, 0.);
            let mut add = false;
            let mut pick_folder = false;
            let mut select = false;
            let ready = self.chat.ready;
            let mut more = false;
            panes.panel(
                ui,
                3,
                (max, max),
                groups.len(),
                |ui| {
                    let selecting = self.nav.selection.is_some();
                    let trash = tool(
                        ui,
                        Icon::Trash2,
                        if selecting {
                            tr("退出批量删除", "Exit bulk delete")
                        } else {
                            tr("批量删除会话", "Delete multiple conversations")
                        },
                    );
                    if selecting {
                        let tone = accent(ui);
                        crate::widgets::panel(
                            ui.painter(),
                            trash.rect,
                            tone.gamma_multiply(0.14),
                            Stroke::new(1.0_f32, tone.gamma_multiply(0.48)),
                        );
                        ui.painter().text(
                            trash.rect.center(),
                            Align2::CENTER_CENTER,
                            char::from(Icon::Trash2),
                            FontId::new(16.0, FontFamily::Name("icons".into())),
                            tone,
                        );
                    }
                    if trash.clicked() {
                        select = true;
                    }
                    if tool(ui, Icon::FolderPlus, crate::i18n::text("添加项目")).clicked() {
                        add = true;
                    }
                    if tool(ui, Icon::RefreshCw, crate::i18n::text("刷新会话")).clicked() && ready
                    {
                        refresh = true;
                    }
                },
                |ui| {
                    if groups.is_empty()
                        && query.is_empty()
                        && row(ui, Art::Folder, crate::i18n::text("打开项目"), false, None)
                            .clicked()
                    {
                        pick_folder = true;
                    }
                    let active_group = by_path
                        .get(self.chat.active.cwd.as_str())
                        .copied()
                        .or_else(|| aliases.get(&folder_key(&self.chat.active.cwd)).copied());
                    for (index, (cwd, threads)) in groups.into_iter().enumerate() {
                        let cwd_key = folder_key(&cwd);
                        let has_vanishing = self.nav.vanishing.iter().any(|v| v.cwd_key == cwd_key);
                        if !query.is_empty() && threads.is_empty() {
                            continue;
                        }
                        if let Some((ref target_id, _)) = reveal {
                            // Uncollapse any ancestor fork containing the reveal target.
                            let parents: HashMap<&str, &str> = threads
                                .iter()
                                .filter(|t| !t.id.is_empty() && !t.forked_from.is_empty())
                                .map(|t| (t.id.as_str(), t.forked_from.as_str()))
                                .collect();
                            let mut cur = target_id.as_str();
                            for _ in 0..32 {
                                let Some(&parent) = parents.get(cur) else {
                                    break;
                                };
                                self.nav.collapsed_forks.remove(parent);
                                cur = parent;
                            }
                        }
                        let rows = build_tree_rows(
                            &threads,
                            &self.chat.active.id,
                            &self.nav.collapsed_forks,
                            !query.is_empty() || self.nav.selection.is_some(),
                        );
                        let expanded = self
                            .nav
                            .expanded
                            .entry(cwd.clone())
                            .or_insert(index == 0 || Some(index) == active_group);
                        let locate = reveal
                            .as_ref()
                            .and_then(|(id, _)| rows.iter().position(|r| &r.thread.id == id));
                        if locate.is_some() {
                            *expanded = true;
                        }
                        let visible = *expanded || !query.is_empty();
                        let folder = if cwd.is_empty() {
                            crate::i18n::text("本地")
                        } else {
                            file_name(&cwd)
                        };
                        ui.push_id(&cwd, |ui| {
                            ui.horizontal(|ui| {
                                let (rect, click) =
                                    ui.allocate_exact_size(vec2(15.0, 29.0), Sense::click());
                                let angle = ui.ctx().animate_bool(click.id, visible)
                                    * std::f32::consts::FRAC_PI_2;
                                let rotate = emath::Rot2::from_angle(angle);
                                let points = [vec2(-3.0, -5.0), vec2(4.0, 0.0), vec2(-3.0, 5.0)]
                                    .into_iter()
                                    .map(|point| rect.center() + rotate * point)
                                    .collect();
                                ui.painter().add(Shape::convex_polygon(
                                    points,
                                    ink(ui),
                                    Stroke::NONE,
                                ));
                                // Give the shortcut its own hit area, including on collapsed rows.
                                let width =
                                    (ui.available_width() - ui.spacing().item_spacing.x - 28.)
                                        .max(1.);
                                let folder_row = ui
                                    .allocate_ui_with_layout(
                                        vec2(width, 35.),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            row(ui, Art::Folder, folder, false, None)
                                                .on_hover_text(&cwd)
                                        },
                                    )
                                    .inner;
                                if tool(ui, Icon::Plus, crate::i18n::text("在此新建对话")).clicked()
                                {
                                    project = Some(cwd.clone());
                                }
                                if click.clicked() {
                                    *expanded = !*expanded;
                                }
                                if folder_row.clicked() {
                                    if rows.is_empty() {
                                        project = Some(cwd.clone());
                                    } else {
                                        *expanded = !*expanded;
                                    }
                                }
                                folder_row.context_menu(|ui| {
                                    if ui.pixel_button(crate::i18n::text("在此新建对话")).clicked()
                                    {
                                        project = Some(cwd.clone());
                                        ui.close();
                                    }
                                });
                            });
                            let amount = ease(ui.ctx().animate_bool(ui.id().with("fold"), visible));
                            if amount > 0.0 && (!rows.is_empty() || has_vanishing) {
                                let mut ghost_extra = 0.0_f32;
                                let mut ghosts: Vec<usize> = Vec::new();
                                if has_vanishing {
                                    for (gi, g) in self.nav.vanishing.iter().enumerate() {
                                        if g.cwd_key == cwd_key {
                                            ghosts.push(gi);
                                            ghost_extra += g.slot_height();
                                        }
                                    }
                                    ghosts.sort_by_key(|&gi| self.nav.vanishing[gi].index);
                                }
                                let height =
                                    (rows.len() as f32 * 33.0 + ghost_extra - 2.0).max(0.0);
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), height * amount),
                                    Sense::hover(),
                                );
                                if let Some(i) = locate {
                                    // Scroll the virtual row even if its widgets are outside the clip.
                                    let row = Rect::from_min_size(
                                        rect.min + vec2(0., i as f32 * 33.),
                                        vec2(rect.width(), 31.),
                                    );
                                    ui.scroll_to_rect(row, Some(Align::Center));
                                    let center = ui.clip_rect().intersect(rect);
                                    if amount >= 0.999 && center.contains(row.center()) {
                                        reveal = None;
                                    } else {
                                        ui.ctx().request_repaint();
                                    }
                                }
                                let mut tree =
                                    ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
                                        rect.min + vec2(11.0, 0.0),
                                        vec2(rect.width() - 11.0, height.max(1.0)),
                                    )));
                                tree.set_clip_rect(ui.clip_rect().intersect(rect));
                                tree.multiply_opacity(amount);
                                let clip = tree.clip_rect();
                                let step = 14.0_f32;
                                let max_indent = tree.available_width() * 0.44;
                                let dim_guide =
                                    Stroke::new(1_f32, muted(&tree).gamma_multiply(0.38));
                                let lit_guide =
                                    Stroke::new(1_f32, accent(&tree).gamma_multiply(0.68));
                                let mut paint_tree_row =
                                    |tree: &mut Ui, row_idx: usize, entry: &TreeRow<'_>| {
                                        let indent =
                                            (entry.depth.min(8) as f32 * step).min(max_indent);
                                        let at = tree.next_widget_position();
                                        let row_y = at.y;
                                        let active_lineage = entry.in_active_branch
                                            || self.chat.active.id == entry.thread.id;
                                        for lvl in 1..entry.depth.min(8) {
                                            if (entry.ancestors_continue & (1u32 << lvl)) != 0 {
                                                let x =
                                                    at.x + (lvl as f32 * step).min(max_indent) - 7.;
                                                tree.painter().vline(
                                                    x,
                                                    row_y - 2. ..=row_y + 31.,
                                                    dim_guide,
                                                );
                                            }
                                        }
                                        if entry.depth > 0 {
                                            let x = at.x + indent - 7.;
                                            let mid_y = row_y + 15.5;
                                            let stroke =
                                                if active_lineage { lit_guide } else { dim_guide };
                                            let bottom_y = if entry.is_last_sibling {
                                                mid_y
                                            } else {
                                                row_y + 31.
                                            };
                                            tree.painter().vline(x, row_y - 2. ..=bottom_y, stroke);
                                            tree.painter().hline(
                                                x..=at.x + indent - 1.,
                                                mid_y,
                                                stroke,
                                            );
                                            if active_lineage {
                                                tree.painter().rect_filled(
                                                    Rect::from_center_size(
                                                        pos2(x, mid_y),
                                                        Vec2::splat(3.),
                                                    ),
                                                    0,
                                                    accent(tree),
                                                );
                                            }
                                        }
                                        if entry.total_descendants > 0 && !entry.collapsed {
                                            let child_x = at.x
                                                + ((entry.depth + 1).min(8) as f32 * step)
                                                    .min(max_indent)
                                                - 7.;
                                            let stem_stroke = if entry.in_active_branch {
                                                lit_guide
                                            } else {
                                                dim_guide
                                            };
                                            tree.painter().vline(
                                                child_x,
                                                row_y + 25. ..=row_y + 31.,
                                                stem_stroke,
                                            );
                                        }
                                        let rect = Rect::from_min_size(
                                            at + vec2(indent, 0.),
                                            vec2((tree.available_width() - indent).max(1.), 31.),
                                        );
                                        let mut child = tree.new_child(
                                            UiBuilder::new().max_rect(rect).id_salt((
                                                &entry.thread.id,
                                                &entry.thread.draft_key,
                                            )),
                                        );
                                        tree.advance_cursor_after_rect(rect);
                                        let fork_group = (entry.total_descendants > 0)
                                            .then_some((entry.total_descendants, entry.collapsed));
                                        if let Some(choice) = actions::history_row(
                                            &mut child,
                                            &self.chat,
                                            entry.thread,
                                            pins.contains(entry.thread.id.as_str()),
                                            (entry.depth > 0, fork_group),
                                            (&cwd_key, entry.depth, row_idx),
                                            self.nav.selection.as_ref(),
                                        ) {
                                            action = Some((entry.thread.clone(), choice));
                                        }
                                    };
                                if ghosts.is_empty() {
                                    // Keep the group's full extent for scrolling, but create
                                    // widgets only for rows in the viewport (plus one guard row).
                                    let first = (((clip.top() - rect.top()) / 33.).floor()
                                        as usize)
                                        .saturating_sub(1)
                                        .min(rows.len());
                                    let end = (((clip.bottom() - rect.top()) / 33.).ceil()
                                        as usize)
                                        .saturating_add(1)
                                        .min(rows.len())
                                        .max(first);
                                    tree.add_space(first as f32 * 33.);
                                    for (offset, entry) in rows[first..end].iter().enumerate() {
                                        paint_tree_row(&mut tree, first + offset, entry);
                                    }
                                } else {
                                    let mut next_ghost = 0usize;
                                    for (row_idx, entry) in rows.iter().enumerate() {
                                        while next_ghost < ghosts.len()
                                            && self.nav.vanishing[ghosts[next_ghost]].index
                                                <= row_idx
                                        {
                                            let gi = ghosts[next_ghost];
                                            next_ghost += 1;
                                            let g = &mut self.nav.vanishing[gi];
                                            let h = g.slot_height();
                                            let at = tree.next_widget_position();
                                            let slot = Rect::from_min_size(
                                                at,
                                                vec2(tree.available_width(), h),
                                            );
                                            tree.advance_cursor_after_rect(slot);
                                            let indent =
                                                (g.depth.min(8) as f32 * step).min(max_indent);
                                            let visual = Rect::from_min_size(
                                                at + vec2(indent, 0.),
                                                vec2(
                                                    (tree.available_width() - indent).max(1.),
                                                    (h - 2.0).max(0.0),
                                                ),
                                            );
                                            actions::paint_vanishing_row(&tree, visual, g);
                                            g.painted = true;
                                        }
                                        let at = tree.next_widget_position();
                                        if at.y + 33. < clip.top() || at.y > clip.bottom() + 33. {
                                            tree.add_space(33.);
                                        } else {
                                            paint_tree_row(&mut tree, row_idx, entry);
                                        }
                                    }
                                    while next_ghost < ghosts.len() {
                                        let gi = ghosts[next_ghost];
                                        next_ghost += 1;
                                        let g = &mut self.nav.vanishing[gi];
                                        let h = g.slot_height();
                                        let at = tree.next_widget_position();
                                        let slot = Rect::from_min_size(
                                            at,
                                            vec2(tree.available_width(), h),
                                        );
                                        tree.advance_cursor_after_rect(slot);
                                        let indent = (g.depth.min(8) as f32 * step).min(max_indent);
                                        let visual = Rect::from_min_size(
                                            at + vec2(indent, 0.),
                                            vec2(
                                                (tree.available_width() - indent).max(1.),
                                                (h - 2.0).max(0.0),
                                            ),
                                        );
                                        actions::paint_vanishing_row(&tree, visual, g);
                                        g.painted = true;
                                    }
                                }
                            }
                        });
                    }
                    if self.chat.cursor.is_some()
                        && ui.pixel_button(crate::i18n::text("加载更多")).clicked()
                    {
                        more = true;
                    }
                },
            );
            if select {
                if self.nav.selection.is_some() {
                    self.nav.selection = None;
                } else {
                    self.nav.selection = Some(HashMap::new());
                    self.nav.searching = false;
                    if panes.folded[3] {
                        panes.folded[3] = false;
                        panes.save = true;
                    }
                }
            }
            self.nav.reveal = reveal;
            if more {
                self.chat.list(true);
            }
            if add || pick_folder {
                self.project();
            }
        }
        if panes.save {
            self.settings.sidebar_sizes = panes.sizes;
            self.settings.sidebar_folded = panes.folded;
            self.edit.sidebar_sizes = panes.sizes;
            self.edit.sidebar_folded = panes.folded;
            self.persist();
        } else if panes.drag {
            self.settings.sidebar_sizes = panes.sizes;
        }
        self.paint_deletions(ui);
        if refresh {
            self.chat.list(false);
        }
        if let Some((thread, choice)) = action {
            self.history_action(thread, choice);
        }
        if let Some(cwd) = project {
            self.new_project_chat(cwd);
        }
        if let Some(thread) = open {
            self.follow_thread(thread);
            if library && self.chat.loading.is_none() && !self.search.trim().is_empty() {
                self.find.open(self.search.trim());
            }
        }
        ui.add_space((ui.available_height() - 58.).max(0.));
        ui.separator();
        ui.horizontal_centered_height(46.0, |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            self.avatar(ui);
            // Keep two rows for the project, even with an unbroken directory name.
            self.workspace_menu(ui, (ui.available_width() - 92.).max(36.), true);
            let (dot, status) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            status.on_hover_text(self.engine_status());
            ui.painter().circle_filled(
                dot.center(),
                3.0,
                if self.chat.ready {
                    accent(ui)
                } else {
                    muted(ui)
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let settings = tool(ui, Icon::Settings, crate::i18n::text("设置"));
                if matches!(
                    self.updater.state,
                    crate::update::State::Available(_) | crate::update::State::Ready(..)
                ) {
                    ui.painter().rect_filled(
                        Rect::from_center_size(
                            settings.rect.right_top() + vec2(-4.0, 4.0),
                            Vec2::splat(6.0),
                        ),
                        0,
                        accent(ui),
                    );
                }
                if settings.clicked() {
                    self.page = Page::Settings;
                }
                if tool(
                    ui,
                    if ui.visuals().dark_mode {
                        Icon::Sun
                    } else {
                        Icon::Moon
                    },
                    crate::i18n::text("切换深色 / 浅色"),
                )
                .clicked()
                {
                    self.switch_mode();
                }
                ui.separator();
            });
        });
    }
}

pub(super) trait Bar {
    fn horizontal_centered_height(&mut self, height: f32, body: impl FnOnce(&mut Ui));
}
impl Bar for Ui {
    fn horizontal_centered_height(&mut self, height: f32, body: impl FnOnce(&mut Ui)) {
        self.allocate_ui_with_layout(
            vec2(self.available_width(), height),
            Layout::left_to_right(Align::Center),
            body,
        );
    }
}

impl App {
    #[cfg(feature = "ui-smoke")]
    pub(super) fn preview_rename(&mut self) {
        self.history_action(self.chat.active.clone(), actions::Action::Rename);
    }

    pub(super) fn fork_current(&mut self, after: Option<&str>) {
        if !self.chat.can_branch() {
            self.notice = tr(
                "请等待对话加载、任务和队列完成后再创建分支。",
                "Wait for the chat, task and queue to finish before forking.",
            )
            .into();
            return;
        }
        let source = self.chat.active.clone();
        self.nav.collapsed_forks.remove(&source.id);
        let started = if let Some(turn) = after {
            self.chat.fork_after(turn)
        } else {
            self.chat.fork(&source.id, false);
            self.chat.busy
        };
        if started {
            self.nav.history.push(source);
            self.nav.forward.clear();
        }
    }

    pub(super) fn header(&mut self, ctx: &Context) {
        let max = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        TopBottomPanel::top("titlebar")
            .exact_height(39.0)
            .show_separator_line(false)
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.horizontal_centered_height(38.0, |ui| {
                    ui.add_space(9.0);
                    if (!self.sidebar
                        || self.details && ctx.content_rect().width() < self.both_width())
                        && !self.page.is_settings()
                        && sidebar_toggle(ui, false).clicked()
                    {
                        if ctx.content_rect().width() < self.both_width() {
                            self.details = false;
                        }
                        self.sidebar = true;
                    }
                    if self.page != Page::Chat && !self.page.is_settings() {
                        self.back_button(ui);
                    }
                    let mut open_project = false;
                    if !self.page.is_settings() {
                        let empty = self.chat.active.cwd.is_empty();
                        let folder = pixel::button(
                            ui,
                            Art::Folder,
                            crate::i18n::text(if empty {
                                "打开项目"
                            } else {
                                "在资源管理器中打开"
                            }),
                        );
                        open_project = folder.clicked();
                        folder.context_menu(|ui| {
                            if ui.pixel_button(crate::i18n::text("打开项目")).clicked() {
                                ui.close();
                                self.project();
                            }
                        });
                    }
                    let wide = ui.available_width() > 670.0;
                    // A fast switch keeps its normal header. A slow read gets a
                    // cancellable target here without shifting the transcript.
                    let opening = if self.page == Page::Chat {
                        self.chat
                            .opening_thread(ctx)
                            .map(|t| format!("{} · {}", tr("正在打开", "Opening"), t.title))
                    } else {
                        None
                    };
                    if opening.is_some()
                        && tool(ui, Icon::X, tr("取消打开", "Cancel opening chat")).clicked()
                    {
                        self.chat.cancel_navigation();
                        ctx.request_repaint();
                    }
                    let title = match self.page {
                        Page::Chat => opening.as_deref().unwrap_or(&self.chat.active.title),
                        Page::Plugins => crate::i18n::text("插件"),
                        Page::Routines => crate::i18n::text("自动化"),
                        _ => crate::i18n::text("设置"),
                    };
                    let name = file_name(&self.chat.active.cwd);
                    let show_fork = self.page == Page::Chat
                        && !self.chat.active.id.is_empty()
                        && !self.chat.temporary
                        && opening.is_none();
                    let fork_width = if !show_fork {
                        0.
                    } else if wide {
                        80.
                    } else {
                        34.
                    };
                    let space =
                        (ui.available_width() - fork_width - if wide { 351.0 } else { 274.0 })
                            .clamp(44., 640.);
                    let (lane, _) =
                        ui.allocate_exact_size(vec2(space + fork_width, 33.), Sense::hover());
                    let rect = lane.with_max_x(lane.right() - fork_width);
                    let mut start = rect.left();
                    if !name.is_empty()
                        && self.page == Page::Chat
                        && opening.is_none()
                        && space > 158.
                    {
                        let label = WidgetText::from(RichText::new(name).size(14.0)).into_galley(
                            ui,
                            Some(TextWrapMode::Truncate),
                            (space * 0.42).min(238.),
                            TextStyle::Body,
                        );
                        let area =
                            Rect::from_min_size(rect.min, vec2(label.size().x, rect.height()));
                        let response = ui
                            .interact(area, ui.id().with("project-name"), Sense::click_and_drag())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(&self.chat.active.cwd);
                        if response.drag_started() {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                        open_project |= response.clicked();
                        ui.painter().galley(
                            area.left_center() - vec2(0., label.size().y * 0.5),
                            label,
                            if response.hovered() {
                                accent(ui)
                            } else {
                                muted(ui)
                            },
                        );
                        ui.painter().text(
                            area.right_center() + vec2(11., 0.),
                            Align2::CENTER_CENTER,
                            "/",
                            FontId::proportional(14.),
                            muted(ui),
                        );
                        start = area.right() + 22.;
                    }
                    let label = WidgetText::from(RichText::new(title).size(16.0)).into_galley(
                        ui,
                        Some(TextWrapMode::Truncate),
                        rect.right() - start,
                        TextStyle::Body,
                    );
                    let area = Rect::from_min_size(
                        pos2(start, rect.top()),
                        vec2(label.size().x, rect.height()),
                    );
                    let can_rename = self.page == Page::Chat
                        && opening.is_none()
                        && !self.chat.active.id.is_empty()
                        && self.chat.loading.is_none();
                    let hit = ui.interact(
                        area,
                        ui.id().with("conversation-name"),
                        Sense::click_and_drag(),
                    );
                    let hot = can_rename && (hit.hovered() || hit.has_focus());
                    ui.painter().galley(
                        area.left_center() - vec2(0., label.size().y * 0.5),
                        label,
                        if hot || opening.is_some() {
                            accent(ui)
                        } else {
                            ink(ui)
                        },
                    );
                    let drag = ui.interact(
                        Rect::from_min_max(area.right_top() + vec2(fork_width, 0.), lane.max),
                        ui.id().with("title-space"),
                        Sense::click_and_drag(),
                    );
                    if drag.drag_started() || hit.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                    if drag.double_clicked() || (!can_rename && hit.double_clicked()) {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                    }
                    if can_rename
                        && hit
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{}\n{}",
                                title,
                                tr("单击重命名会话", "Click to rename conversation")
                            ))
                            .clicked()
                    {
                        self.history_action(self.chat.active.clone(), actions::Action::Rename);
                    }
                    if show_fork
                        && fork_button(
                            ui,
                            area.right_center() + vec2(6., 0.),
                            wide,
                            self.chat.can_branch(),
                        )
                        .clicked()
                    {
                        self.fork_current(None);
                    }
                    if open_project {
                        if self.chat.active.cwd.is_empty() {
                            self.project();
                        } else if let Err(error) = std::process::Command::new("explorer.exe")
                            .arg(&self.chat.active.cwd)
                            .spawn()
                        {
                            self.notice = error.to_string();
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (rect, x) = ui.allocate_exact_size(vec2(42., 38.), Sense::click());
                        self.close_area = Some((rect, ui.layer_id()));
                        let heat = ui.ctx().animate_bool(x.id, x.hovered() || x.has_focus());
                        let red = Color32::from_rgb(215, 48, 72);
                        ui.painter().rect_filled(rect, 0, red.gamma_multiply(heat));
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            char::from(Icon::X),
                            FontId::new(16., FontFamily::Name("icons".into())),
                            ink(ui).lerp_to_gamma(Color32::WHITE, heat),
                        );
                        if x.on_hover_text(crate::i18n::text("关闭窗口")).clicked() {
                            close_window(ctx);
                        }
                        if tool(
                            ui,
                            if max { Icon::Copy } else { Icon::Square },
                            crate::i18n::text("最大化 / 还原"),
                        )
                        .clicked()
                        {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                        }
                        if tool(ui, Icon::Minus, crate::i18n::text("最小化")).clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                        }
                        if self.page.is_settings() {
                            let drag = ui.allocate_response(
                                vec2(ui.available_width(), 34.0),
                                Sense::click_and_drag(),
                            );
                            if drag.drag_started() {
                                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                            }
                            if drag.double_clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                            }
                            return;
                        }
                        ui.separator();
                        if tool(ui, Icon::PanelRight, crate::i18n::text("工作详情")).clicked() {
                            self.page = Page::Chat;
                            self.details =
                                !self.details || self.agent_pane.open || self.reader.visible();
                            self.reader = Default::default();
                            self.agent_pane.open = false;
                            self.nav.git = false;
                        }
                        if !self.chat.children.is_empty()
                            && self.page == Page::Chat
                            && pixel::button(ui, Art::Network, tr("子代理", "Subagents")).clicked()
                        {
                            if self.agent_pane.open && self.details {
                                self.hide_agents();
                            } else {
                                self.show_agents();
                            }
                        }
                        let terminal = pixel::button(ui, Art::Terminal, "PowerShell  ·  Ctrl+`");
                        let energy = ctx.animate_bool(
                            terminal.id.with("terminal"),
                            self.console.open && self.page == Page::Chat,
                        );
                        let center = terminal.rect.center_bottom() + vec2(0.0, 2.0);
                        ui.painter().hline(
                            center.x - 11.0 * energy..=center.x + 11.0 * energy,
                            center.y,
                            Stroke::new(2.0_f32, accent(ui).gamma_multiply(energy)),
                        );
                        if terminal.clicked() {
                            self.toggle_console();
                        }
                        if wide {
                            if ui
                                .add(
                                    crate::widgets::Button::new(if crate::i18n::english() {
                                        format!("Commit  {}", char::from(Icon::ChevronDown))
                                    } else {
                                        format!("提交  {}", char::from(Icon::ChevronDown))
                                    })
                                    .frame_when_inactive(false),
                                )
                                .clicked()
                            {
                                self.open_git();
                            }
                            ui.label(icon(Icon::GitBranch, 17.0).color(accent(ui)));
                        } else if tool(ui, Icon::GitBranch, "Git").clicked() {
                            self.open_git();
                        }
                        let (_, drag) = ui.allocate_exact_size(
                            vec2(ui.available_width().max(1.0), 34.0),
                            Sense::click_and_drag(),
                        );
                        if drag.drag_started() {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                        if drag.double_clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                        }
                    });
                });
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.max_rect().bottom() - 0.5,
                    line(ui),
                );
            });
    }

    pub(super) fn resize(&self, ctx: &Context) {
        // Drags that started inside a control keep that control's cursor, even
        // at the window edge. A new press on the resize border still works.
        if ctx.input(|input| input.viewport().maximized.unwrap_or(false))
            || (ctx.is_using_pointer()
                && ctx.input(|i| i.pointer.primary_down() && !i.pointer.primary_pressed()))
        {
            return;
        }
        let Some(pos) = ctx.pointer_hover_pos() else {
            return;
        };
        let area = ctx.content_rect();
        // Keep the entire top-right close target clickable, including the corner.
        if pos.y < area.top() + 38. && pos.x >= area.right() - 42. {
            return;
        }
        use ResizeDirection::*;
        let edge = match (
            pos.x < 5.0,
            pos.x > area.right() - 5.0,
            pos.y < 5.0,
            pos.y > area.bottom() - 5.0,
        ) {
            (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
            (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
            (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
            (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
            (true, _, _, _) => (West, CursorIcon::ResizeHorizontal),
            (_, true, _, _) => (East, CursorIcon::ResizeHorizontal),
            (_, _, true, _) => (North, CursorIcon::ResizeVertical),
            (_, _, _, true) => (South, CursorIcon::ResizeVertical),
            _ => return,
        };
        ctx.set_cursor_icon(edge.1);
        if ctx.input(|input| input.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(edge.0));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_plugin_tab_returns_to_chat_in_one_click_and_ignores_late_replies() {
        use serde_json::json;

        let ctx = Context::default();
        let settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&ctx, settings, gateway);
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        app.chat = Chat::with_engine(engine, &app.settings);
        app.chat.dispatch_packet(&ctx, json!({"id":0,"result":{}}));
        ctx.style_mut(|s| s.animation_time = 0.);
        app.sidebar = false;

        let frame = |app: &mut App, click: Option<Pos2>| {
            let events = click
                .into_iter()
                .flat_map(|pos| {
                    [true, false].map(|pressed| Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    })
                })
                .collect();
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1140., 740.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.sidebar(ctx);
                    app.header(ctx);
                    if app.page.is_plugins() {
                        app.utilities(ctx);
                    }
                },
            )
        };
        let at = |frame: &FullOutput, label: &str| {
            frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing navigation target: {label}"))
        };
        let plugins = tr("插件、MCP 与技能", "Plugins, MCP & skills");
        let back = char::from(Icon::ArrowLeft).to_string();
        app.chat.active.id = "current".into();
        app.chat.draft = "unsent".into();
        let mut requests = Vec::new();
        for (origin, key, label) in [
            (Page::Account, "market", tr("插件市场", "Marketplace")),
            (Page::Settings, "plugins", tr("已安装", "Installed")),
            (Page::Shortcuts, "mcp", "MCP"),
            (Page::Providers, "skills", tr("技能", "Skills")),
            (Page::Projects, "agents.md", "AGENTS.md"),
            (Page::Log, "apps", tr("连接器", "Apps")),
            (Page::Updates, "hooks", "Hooks"),
        ] {
            app.page = origin;
            let from_settings = at(&frame(&mut app, None), plugins);
            let _ = frame(&mut app, Some(from_settings));
            assert!(app.page == Page::SettingsPlugins);
            let tab = at(&frame(&mut app, None), label);
            let _ = frame(&mut app, Some(tab));
            assert_eq!(app.extensions_ui.tab, key);
            let panel = frame(&mut app, None);
            if key == "mcp" {
                app.tools.filter = "local".into();
                let _ = frame(&mut app, Some(at(&panel, plugins)));
                assert_eq!(app.extensions_ui.tab, key);
                assert_eq!(app.tools.filter, "local");
            }
            let _ = frame(&mut app, Some(at(&panel, &back)));
            assert!(
                app.page == Page::Chat,
                "Back from {key} must go straight to chat"
            );
            if key == "market" {
                requests.extend(std::iter::from_fn(|| wire.try_recv().ok()));
                let request = requests
                    .iter()
                    .find(|p| p["method"] == "plugin/list")
                    .unwrap();
                app.chat.dispatch_packet(
                    &ctx,
                    json!({"id":request["id"],"result":{"marketplaces":[]}}),
                );
            }
            let _ = frame(&mut app, None);
            assert!(app.page == Page::Chat && !app.sidebar);
            assert_eq!(app.chat.active.id, "current");
            assert_eq!(app.chat.draft, "unsent");
        }

        app.page = Page::Settings;
        app.open_settings_plugins();
        let panel = frame(&mut app, None);
        let _ = frame(&mut app, Some(at(&panel, tr("项目", "Projects"))));
        let installed = requests
            .iter()
            .find(|p| p["method"] == "plugin/installed")
            .unwrap();
        app.chat.dispatch_packet(
            &ctx,
            json!({"id":installed["id"],"result":{"marketplaces":[]}}),
        );
        assert!(app.page == Page::Projects);
        let arrow = at(&frame(&mut app, None), &back);
        let _ = frame(&mut app, Some(arrow));
        assert!(app.page == Page::Chat && !app.sidebar);
        app.chat.draft = "/mcp".into();
        app.submit_draft();
        assert!(app.page.is_plugins() && !app.page.is_settings());
        assert_eq!(app.extensions_ui.tab, "mcp");
        let arrow = at(&frame(&mut app, None), &back);
        let _ = frame(&mut app, Some(arrow));
        assert!(app.page == Page::Chat);
    }

    #[tokio::test]
    async fn page_back_shortcuts_leave_chat_history_and_popups_alone() {
        let ctx = Context::default();
        let settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&ctx, settings, gateway);
        app.nav.history.push(app.chat.active.clone());
        let back = |app: &mut App, event, popup| {
            let _ = ctx.run(
                RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    if popup {
                        Popup::open_id(ctx, Id::new("menu"));
                    }
                    app.page_back_shortcut(ctx);
                },
            );
        };
        let key = Event::Key {
            key: Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::ALT,
        };
        app.page = Page::SettingsPlugins;
        back(&mut app, key.clone(), false);
        assert!(app.page == Page::Chat);
        app.page = Page::Settings;
        back(
            &mut app,
            Event::PointerButton {
                pos: pos2(120., 40.),
                pressed: true,
                button: PointerButton::Extra1,
                modifiers: Modifiers::NONE,
            },
            false,
        );
        assert!(app.page == Page::Chat);
        assert_eq!(app.nav.history.len(), 1);
        assert!(app.nav.forward.is_empty());
        app.page = Page::Plugins;
        back(&mut app, key, true);
        assert!(app.page == Page::Plugins);
    }

    #[test]
    fn rapid_navigation_uses_last_press_and_excludes_delete_and_drag_targets() {
        let ctx = Context::default();
        let frame = |events: Vec<Event>| {
            let mut hits = Vec::new();
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        for i in 0..3 {
                            let r = ui.interact(
                                Rect::from_min_size(
                                    pos2(20., 30. + i as f32 * 40.),
                                    vec2(150., 32.),
                                ),
                                Id::new(i),
                                Sense::click(),
                            );
                            if r.navigated_left_of(r.rect.right() - 30.) {
                                hits.push(i);
                            }
                        }
                    });
                },
            );
            hits
        };
        let click = |x, y, pressed| Event::PointerButton {
            pos: pos2(x, y),
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let _ = frame(vec![]);
        for i in 0..100 {
            let target = (i * 7 + 2) % 3;
            let y = 44. + target as f32 * 40.;
            assert_eq!(
                frame(vec![
                    click(55., 44., true),
                    click(55., 44., false),
                    click(55., y, true),
                    click(55., y, false),
                    Event::PointerMoved(pos2(55., 74.))
                ]),
                [target]
            );
        }
        assert!(frame(vec![click(150., 44., true), click(150., 44., false)]).is_empty());
        assert_eq!(frame(vec![click(65., 44., true)]), [0]);
        assert!(
            frame(vec![
                Event::PointerMoved(pos2(75., 125.)),
                click(75., 125., false)
            ])
            .is_empty()
        );
        assert!(
            frame(vec![
                click(5., 15., true),
                Event::PointerMoved(pos2(55., 80.))
            ])
            .is_empty()
        );
    }

    #[test]
    fn workspace_menu_deduplicates_current_saved_and_historical_paths() {
        let mut saved = vec![String::from("alpha"), String::from("beta")];
        let history = ["beta", "gamma", "alpha", ""].map(|path| Thread {
            cwd: path.into(),
            ..Default::default()
        });
        assert_eq!(
            workspace_choices("beta", &saved, &history),
            ["beta", "alpha", "gamma"]
        );
        remember_workspace(&mut saved, "beta");
        assert_eq!(saved, ["beta", "alpha"]);
        remember_workspace(&mut saved, "gamma");
        assert_eq!(
            workspace_choices("", &saved, &history),
            ["gamma", "beta", "alpha"]
        );
    }

    #[tokio::test]
    async fn project_shortcut_always_opens_a_fresh_draft_and_parks_running_turn() {
        let settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&Context::default(), settings, gateway);
        app.chat.active.id = "running".into();
        app.chat.active.cwd = "alpha".into();
        app.chat.turn = "turn".into();
        app.chat.busy = true;
        app.nav.expanded.insert("beta".into(), false);
        app.new_project_chat("beta".into());
        assert!(app.nav.expanded["beta"]);
        assert_eq!(app.chat.active.cwd, "beta");
        assert!(app.chat.active.id.is_empty() && app.focus_draft);
        assert!(
            app.chat
                .background
                .iter()
                .any(|s| s.busy && s.active.id == "running")
        );
        app.chat.active.id = "another".into();
        app.new_project_chat("beta".into());
        assert!(app.chat.active.id.is_empty());
        assert_eq!(app.nav.history.last().unwrap().id, "another");
    }

    #[tokio::test]
    async fn workspace_switch_keeps_draft_and_never_retargets_an_existing_thread() {
        let destination = tempfile::tempdir().unwrap();
        let cwd = destination.path().display().to_string();
        let mut settings = Settings::default();
        // The selected path is already first so no user settings are written.
        settings.projects.push(cwd.clone());
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&Context::default(), settings, gateway);
        app.chat.active.id = "old-thread".into();
        app.chat.active.cwd = "old-project".into();
        app.chat.draft = "测试 Hello".into();
        app.chat.images = vec!["sample.png".into()];
        app.chat.effort = "high".into();
        app.chat.model = "example".into();
        app.chat.tier = Some("priority".into());
        app.chat.pool = true;
        app.chat.plan_mode = true;
        app.chat.busy = true;
        app.select_workspace(cwd.clone());
        assert_eq!(app.chat.active.id, "old-thread");
        app.chat.busy = false;
        app.select_workspace("relative".into());
        assert_eq!(app.chat.active.id, "old-thread");
        app.select_workspace(cwd.clone());
        assert_eq!(app.chat.active.cwd, cwd);
        assert!(app.chat.active.id.is_empty());
        assert_eq!(app.chat.draft, "测试 Hello");
        assert_eq!(app.chat.images, ["sample.png"]);
        assert_eq!(app.chat.effort, "high");
        assert_eq!(app.chat.tier.as_deref(), Some("priority"));
        assert_eq!(app.chat.model, "example");
        assert!(app.chat.pool && app.chat.plan_mode);
        assert_eq!(app.nav.history.len(), 1);
        assert_eq!(app.nav.history[0].id, "old-thread");
        app.select_workspace(cwd);
        assert_eq!(app.nav.history.len(), 1);
    }
}
