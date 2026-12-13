use super::*;
use crate::terminal::{PowerShell, Session, Size};
use std::path::Path;

mod grid;

#[derive(Default)]
pub(super) struct Dock {
    pub open: bool,
    tabs: Vec<Session>,
    selected: usize,
    height: f32,
    maximized: bool,
    view: grid::View,
    focus: bool,
    project: String,
}

impl App {
    pub(super) fn open_cli(&mut self, resume: bool, command: &str) {
        if self.chat.active.cwd.is_empty() {
            self.project();
        }
        let cwd = &self.chat.active.cwd;
        if cwd.is_empty() {
            return;
        }
        if self.console.tabs.len() >= 10 {
            self.notice = crate::i18n::text("最多同时打开 10 个终端，请先结束一个会话").into();
            return;
        }
        let backend = crate::terminal::CodexCli {
            engine: self.settings.engine.clone(),
            runtime: tokio::runtime::Handle::current(),
            resume: resume.then(|| self.chat.active.id.clone()),
        };
        self.console.tabs.push(Session::start(
            backend,
            cwd.into(),
            Size::new(26, 105),
            self.ctx.clone(),
        ));
        self.console.select(self.console.tabs.len() - 1);
        self.console.tabs[self.console.selected].draft = grid::clean_paste(command);
        self.console.project = cwd.clone();
        self.console.open = true;
        self.console.maximized = true;
        self.page = Page::Chat;
        self.focus_draft = false;
    }

    pub(super) fn toggle_console(&mut self) {
        if self.page == Page::Chat && self.console.open {
            self.console.open = false;
            self.focus_draft = true;
            return;
        }
        if self.chat.active.cwd.is_empty() {
            self.project();
        }
        let cwd = &self.chat.active.cwd;
        if cwd.is_empty() {
            return;
        }
        self.page = Page::Chat;
        self.focus_draft = false;
        self.console.project = cwd.clone();
        self.console.open = true;
        if let Some(index) = self
            .console
            .tabs
            .iter()
            .rposition(|tab| tab.cwd == Path::new(cwd))
        {
            if self.console.tabs[self.console.selected].cwd != Path::new(cwd) {
                self.console.select(index);
            }
            self.console.focus = true;
        } else {
            self.console.create(&self.ctx, cwd, &mut self.notice);
        }
    }
}

impl Dock {
    pub(super) fn has_sessions(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn focused(&self, ctx: &Context) -> bool {
        self.open && ctx.memory(|memory| memory.has_focus(grid::id()))
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        self.focus = true;
        self.view = Default::default();
    }

    fn create(&mut self, ctx: &Context, cwd: &str, notice: &mut String) {
        if self.tabs.len() >= 10 {
            *notice = crate::i18n::text("最多同时打开 10 个终端，请先结束一个会话").into();
            if self.tabs[self.selected].cwd != Path::new(cwd) {
                self.open = false;
            }
            return;
        }
        let size = self
            .tabs
            .get(self.selected)
            .map(|session| session.size)
            .unwrap_or(Size::new(10, 105));
        self.tabs
            .push(Session::start(PowerShell, cwd.into(), size, ctx.clone()));
        self.select(self.tabs.len() - 1);
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        cwd: &str,
        chat: bool,
        can_type: bool,
        notice: &mut String,
    ) {
        if self.project != cwd {
            self.project = cwd.into();
            self.open = false;
            self.focus = false;
        }
        for (index, session) in self.tabs.iter().enumerate() {
            session.visible(chat && self.open && index == self.selected);
        }
        if !chat {
            return;
        }
        let progress = ease(ctx.animate_bool_with_time(
            Id::new("console-drawer"),
            self.open,
            ctx.style().animation_time * 1.25,
        ));
        if progress <= 0.0 || self.tabs.is_empty() {
            return;
        }
        let limit = (ctx.available_rect().height() - 237.0).max(110.0);
        if self.height == 0.0 {
            self.height = (ctx.available_rect().height() * 0.31).clamp(140.0, 260.0);
        }
        let zoom = ease(ctx.animate_bool(Id::new("console-zoom"), self.maximized));
        let height = lerp(self.height.min(limit)..=limit, zoom);
        TopBottomPanel::bottom("terminal")
            .show_separator_line(false)
            .exact_height(height * progress)
            .frame(Frame::NONE.fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                let mut content = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
                    bounds.min,
                    vec2(bounds.width(), height),
                )));
                content.set_clip_rect(bounds);
                content.multiply_opacity(progress.sqrt());
                content.spacing_mut().item_spacing = vec2(4.0, 2.0);
                let (bar, drag) =
                    content.allocate_exact_size(vec2(bounds.width(), 6.0), Sense::drag());
                let highlight = ctx.animate_bool(drag.id, drag.hovered() || drag.dragged());
                content
                    .painter()
                    .hline(bar.x_range(), bar.top() + 1.0, line(&content));
                content.painter().hline(
                    bar.x_range(),
                    bar.top() + 1.0,
                    Stroke::new(2.0_f32, accent(&content).gamma_multiply(highlight)),
                );
                if drag.dragged()
                    && let Some(pos) = drag.interact_pointer_pos()
                {
                    self.height = (bounds.bottom() - pos.y + 3.0).clamp(110.0, limit);
                    self.maximized = false;
                }
                drag.on_hover_cursor(CursorIcon::ResizeVertical);
                let mut close = false;
                content.horizontal(|ui| {
                    ui.add_space(8.0);
                    let tab = &self.tabs[self.selected];
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(23.0), Sense::hover());
                    pixel::paint(ui, Art::Terminal, rect.center(), 22.0, 0.0);
                    let mut switch = None;
                    ui.pixel_menu_button(
                        format!(
                            "{} {}  {}",
                            tab.name,
                            self.selected + 1,
                            char::from(Icon::ChevronDown)
                        ),
                        |ui| {
                            for (index, item) in self.tabs.iter().enumerate() {
                                let label = format!(
                                    "{} {}   ·   {}",
                                    item.name,
                                    index + 1,
                                    short(file_name(&item.cwd.to_string_lossy()), 24)
                                );
                                if ui
                                    .pixel_selectable_label(self.selected == index, label)
                                    .on_hover_text(item.cwd.display().to_string())
                                    .clicked()
                                {
                                    switch = Some(index);
                                    ui.close();
                                }
                            }
                        },
                    );
                    if !tab.draft.is_empty() {
                        if ui
                            .add_enabled(
                                can_type && tab.exit.is_none(),
                                crate::widgets::Button::new(format!(
                                    "{} {}",
                                    tr("填入", "Insert"),
                                    short(&tab.draft, 16)
                                )),
                            )
                            .on_hover_text(&tab.draft)
                            .clicked()
                            && tab.input(tab.draft.as_bytes().to_vec())
                        {
                            self.tabs[self.selected].draft.clear();
                            self.focus = true;
                        }
                    } else if ui.available_width() > 295.0 {
                        let path = tab.cwd.to_string_lossy();
                        let status = tab
                            .exit
                            .clone()
                            .unwrap_or_else(|| file_name(&path).to_string());
                        let color = if tab.exit.is_some() || tab.cwd != Path::new(cwd) {
                            ui.visuals().warn_fg_color
                        } else {
                            muted(ui)
                        };
                        ui.label(
                            RichText::new(short(
                                &status,
                                ((ui.available_width() - 205.0) / 15.0) as usize,
                            ))
                            .size(13.0)
                            .color(color),
                        )
                        .on_hover_text(tab.exit.as_deref().unwrap_or(&path));
                    }
                    if let Some(index) = switch {
                        self.select(index);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        if tool(ui, Icon::X, crate::i18n::text("隐藏终端")).clicked() {
                            self.open = false;
                        }
                        if tool(
                            ui,
                            if self.maximized {
                                Icon::ChevronsDown
                            } else {
                                Icon::ChevronsUp
                            },
                            crate::i18n::text("调整面板高度"),
                        )
                        .clicked()
                        {
                            self.maximized = !self.maximized;
                        }
                        close =
                            tool(ui, Icon::Trash2, crate::i18n::text("结束此终端会话")).clicked();
                        if tool(ui, Icon::Square, crate::i18n::text("中断  ·  Ctrl+C")).clicked()
                        {
                            self.tabs[self.selected].input(vec![3]);
                            self.focus = true;
                        }
                        if tool(
                            ui,
                            Icon::Plus,
                            crate::i18n::text("在当前项目中新建 PowerShell"),
                        )
                        .clicked()
                        {
                            self.create(ctx, cwd, notice);
                        }
                    });
                });
                if close {
                    self.tabs.remove(self.selected);
                    if self.tabs.is_empty() {
                        self.open = false;
                        return;
                    }
                    self.select(self.selected.min(self.tabs.len() - 1));
                }
                let focus = std::mem::take(&mut self.focus);
                content.painter().rect_filled(
                    content.available_rect_before_wrap(),
                    0,
                    current(ctx).terminal.color(),
                );
                let session = &mut self.tabs[self.selected];
                self.view
                    .show(&mut content, session, self.open && can_type, focus, notice);
            });
    }
}
