//! Only activate links on user input. Tool results, shell commands and
//! truncated text remain literal. Images are never fetched automatically.
use super::*;
use crate::snippet::{self, Kind};
use pulldown_cmark::{CodeBlockKind, CowStr, Event as Md, Options, Parser, Tag, TagEnd};
mod math;

#[derive(Debug)]
enum Part<'a> {
    Text(CowStr<'a>),
    Inline(CowStr<'a>),
    Block(Option<CowStr<'a>>, String),
    Mark(Md<'a>),
}
fn split(source: &str) -> Vec<Part<'_>> {
    let flags = Options::ENABLE_MATH
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS;
    let mut events = Parser::new_ext(source, flags).into_offset_iter();
    let mut parts = Vec::new();
    while let Some((event, _)) = events.next() {
        let part = match event {
            Md::Start(Tag::Paragraph) => continue,
            Md::Text(t) | Md::Html(t) | Md::InlineHtml(t) => Part::Text(t),
            Md::Code(text) => Part::Inline(text),
            Md::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => Some(info),
                    CodeBlockKind::Indented => None,
                };
                let mut code = String::new();
                for (line, offset) in events.by_ref() {
                    match line {
                        Md::End(TagEnd::CodeBlock) => break,
                        Md::Text(s) => {
                            // CRLF is normalized; LF may share the following
                            // text event. Restore CR without restoring indents.
                            if s.starts_with('\n') && source[..offset.start].ends_with('\r') {
                                code.push('\r');
                            }
                            code.push_str(&s);
                        }
                        _ => {}
                    }
                }
                Part::Block(language, code)
            }
            other => Part::Mark(other),
        };
        parts.push(part);
    }
    parts
}

// File summaries in a shared transcript are inert, even if a name looks
// like a URL. Keep the extension legible when the name is clipped.
/// Strip only the relay's collision-resistant filename prefix. This is
/// display text only, never a replacement path or an upload identifier.
pub fn attachment_label(name: &str) -> &str {
    name.split_once('-')
        .filter(|(id, rest)| {
            !rest.is_empty() && id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
        })
        .map_or(name, |(_, rest)| rest)
}
/// A zero duration denotes a note from a client before duration tagging.
pub fn voice_note(name: &str) -> Option<u32> {
    let name = name.rsplit(['/', '\\']).next()?;
    let stem = attachment_label(name).strip_suffix(".wav")?;
    let body = stem
        .strip_prefix("voice-")
        .or_else(|| stem.strip_prefix("Voice-"))?;
    if body.is_empty()
        || !body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return None;
    }
    Some(
        body.split_once("s-")
            .and_then(|(n, _)| n.parse::<u32>().ok())
            .filter(|n| *n <= 90)
            .unwrap_or_default(),
    )
}
pub(super) fn files(ui: &mut Ui, item: &V, en: bool) {
    files_with_player(ui, item, en, |_| None);
}
pub(super) fn files_with_player(
    ui: &mut Ui,
    item: &V,
    en: bool,
    playback: impl Fn(&str) -> Option<bool>,
) -> Option<String> {
    let mut clicked = None;
    for name in array(&item["files"]).iter().take(16).filter_map(V::as_str) {
        let name: String = attachment_label(name)
            .chars()
            .take(96)
            .filter(|c| !c.is_control())
            .collect();
        if name.is_empty() {
            continue;
        }
        let voice = voice_note(&name);
        let ext = name
            .rsplit_once('.')
            .map(|(_, ext)| ext)
            .filter(|s| {
                !s.is_empty() && s.len() <= 6 && s.chars().all(|c| c.is_ascii_alphanumeric())
            })
            .map(str::to_ascii_uppercase)
            .unwrap_or_default();
        let w = ui
            .available_width()
            .min(if voice.is_some() { 196. } else { 336. });
        if w < 60. {
            continue;
        }
        let playing = voice.and_then(|_| playback(&name));
        let h = if playing.is_some() { 44. } else { 36. };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        if !ui.is_rect_visible(r) {
            continue;
        }
        let r = r.with_min_x(r.right() - w);
        let p = ui.painter();
        let accent = if ui.visuals().dark_mode {
            Color32::from_rgb(99, 223, 188)
        } else {
            Color32::from_rgb(12, 102, 83)
        };
        panel(
            p,
            r,
            ui.visuals().faint_bg_color,
            Stroke::new(1_f32, accent.gamma_multiply(0.33)),
        );
        if let Some(sec) = voice {
            if let Some(active) = playing {
                let response = ui.interact(r, resp.id.with("listen"), Sense::click());
                let hint = if active {
                    tr(en, "停止播放", "Stop playback")
                } else {
                    tr(en, "播放录音", "Play recording")
                };
                response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
                if response.clicked() {
                    clicked = Some(name.clone());
                }
                if r.width() >= 145. {
                    let c = r.right_center() - vec2(21., 0.);
                    if active {
                        p.rect_filled(Rect::from_center_size(c, Vec2::splat(11.)), 1., accent);
                    } else {
                        p.add(Shape::convex_polygon(
                            vec![c + vec2(-4., -7.), c + vec2(6., 0.), c + vec2(-4., 7.)],
                            accent,
                            Stroke::NONE,
                        ));
                    }
                }
            }
            let center = r.left_center() + vec2(10., 0.);
            for (i, h) in [3., 6., 9., 4., 7., 3.].iter().enumerate() {
                p.vline(
                    center.x + 4. * i as f32,
                    center.y - h..=center.y + h,
                    Stroke::new(2_f32, accent),
                );
            }
            let label = if en { "Voice" } else { "语音" };
            let label = if sec > 0 {
                format!("{label}   {sec}″")
            } else {
                label.into()
            };
            p.with_clip_rect(r).text(
                center + vec2(32., 0.),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(15.),
                accent,
            );
            continue;
        }
        paint(ui, Art::Files, r.left_center() + vec2(18., 0.), 21., 0.);
        let mut text = r.shrink2(vec2(10., 0.)).with_min_x(r.left() + 35.);
        if !ext.is_empty() && w > 170. {
            let badge = p.text(
                text.right_center(),
                Align2::RIGHT_CENTER,
                ext,
                FontId::monospace(12.),
                accent,
            );
            text.max.x = badge.left() - 10.;
        }
        let galley = p.layout_no_wrap(
            name.clone(),
            FontId::proportional(14.),
            ui.visuals().text_color(),
        );
        p.with_clip_rect(text).galley(
            text.left_center() - vec2(0., galley.size().y / 2.),
            galley,
            ui.visuals().text_color(),
        );
        resp.on_hover_text(name);
    }
    clicked
}
// Never render provider bodies, credentials or unrecognized diagnostics.
fn failure_title(en: bool, reason: &str) -> &'static str {
    match reason {
        "AUTH" => tr(
            en,
            "服务未授权，请检查登录状态或密钥",
            "Check your sign-in or API key.",
        ),
        "ACCESS" => tr(
            en,
            "没有使用此服务或模型的权限",
            "This service or model is not available to this account.",
        ),
        "LIMIT" => tr(
            en,
            "已达到用量限制，请检查服务额度",
            "Usage limit reached. Check your service allowance.",
        ),
        "RATE" => tr(
            en,
            "请求过于频繁，请稍后重试",
            "Rate limited. Try again later.",
        ),
        "BUSY" => tr(en, "服务繁忙，请稍后重试", "Service busy. Try again later."),
        "MODEL" => tr(
            en,
            "找不到所选模型，请检查模型 ID",
            "Model unavailable. Check the model ID.",
        ),
        "ENDPOINT" => tr(
            en,
            "找不到服务地址，请检查基础地址和协议",
            "Service unavailable. Check the base URL and API type.",
        ),
        "AUDIO" => tr(
            en,
            "服务拒绝了语音请求，请选择支持原生音频输入的模型和接口。",
            "Voice request rejected. Choose a model and endpoint supporting native audio input.",
        ),
        "INPUT" => tr(
            en,
            "服务未接受本次输入，请检查模型和协议",
            "Request rejected. Check the model and API type.",
        ),
        "LENGTH" => tr(
            en,
            "已超出上下文窗口，请精简输入或新建对话",
            "Context full. Shorten the input or start a new chat.",
        ),
        "PARTIAL" => tr(
            en,
            "回复未完成，已保留收到的内容",
            "Reply incomplete. Received content was kept.",
        ),
        "LINK" => tr(
            en,
            "未能连接模型服务，请检查网络和代理",
            "Could not connect. Check the network and proxy.",
        ),
        "UNKNOWN" => tr(
            en,
            "本轮未完成，请核对服务设置后重试",
            "This turn did not finish. Check your provider and retry.",
        ),
        _ => tr(en, "本轮执行失败", "Turn failed"),
    }
}

/// Turn-level status has no sender, file access, tool output or fork action.
/// Never interpret text from a remote error as markup.
pub(super) fn notice(ui: &mut Ui, row: &V, en: bool) -> bool {
    if row["user"] == true {
        return false;
    }
    let kind = txt(&row["kind"]);
    let title = match kind {
        "missing" => tr(
            en,
            "本轮已结束，未收到最终回复",
            "Turn ended without a final reply",
        ),
        "failed" => failure_title(en, txt(&row["reason"])),
        "interrupted" => tr(en, "本轮已中断", "Turn interrupted"),
        _ => return false,
    };
    let reason = txt(&row["reason"]);
    let title = if kind == "failed"
        && matches!(
            reason,
            "AUTH"
                | "ACCESS"
                | "LIMIT"
                | "RATE"
                | "BUSY"
                | "MODEL"
                | "ENDPOINT"
                | "AUDIO"
                | "INPUT"
                | "LENGTH"
                | "PARTIAL"
                | "LINK"
                | "UNKNOWN"
        ) {
        format!("[{reason}] {title}")
    } else {
        title.to_owned()
    };
    let color = if kind == "failed" {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().warn_fg_color
    };
    let painter = ui.painter().clone();
    let under = painter.add(Shape::Noop);
    let bounds = Frame::new()
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let (r, _) = ui.allocate_exact_size(vec2(14., 18.), Sense::hover());
                let p = ui.painter();
                let center = r.center().round();
                let bar = |x, y, w, h| {
                    p.rect_filled(
                        Rect::from_center_size(center + vec2(x, y), vec2(w, h)),
                        0,
                        color,
                    );
                };
                match kind {
                    "interrupted" => {
                        bar(-3., 0., 3., 12.);
                        bar(3., 0., 3., 12.);
                    }
                    "failed" => {
                        for i in -2..=2 {
                            let y = i as f32 * 2.5;
                            bar(y, y, 3., 3.);
                            bar(-y, y, 3., 3.);
                        }
                    }
                    _ => {
                        bar(0., -2., 3., 8.);
                        bar(0., 5., 3., 3.);
                    }
                }
                ui.add(Label::new(RichText::new(title).size(14.).color(color)).wrap());
            })
        })
        .response
        .rect;
    if ui.is_rect_visible(bounds) {
        painter.set(
            under,
            pixel::panel_shape(&painter, bounds, color.gamma_multiply(0.085), Stroke::NONE),
        );
    }
    true
}

pub(super) fn partial(ui: &mut Ui, en: bool) {
    let warning = tr(
        en,
        "仅同步了消息末尾，完整内容请在原设备查看。",
        "Only the end was shared. View the full message on the host.",
    );
    ui.add(
        Label::new(
            RichText::new(warning)
                .size(13.)
                .color(ui.visuals().warn_fg_color),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(5.);
}

// A truncated prefix may have contained an opening fence. Never interpret a
// closing fence in the remaining tail as a new block or offer a full-copy key.
pub(super) fn reply(ui: &mut Ui, row: &V, en: bool, touch: bool) {
    let text = txt(&row["text"]);
    if row["truncated"] == true {
        partial(ui, en);
        ui.add(
            Label::new(RichText::new(text).monospace().size(14.))
                .wrap()
                .selectable(!touch),
        );
        return;
    }
    match txt(&row["kind"]) {
        "diff" => return snippet::show(ui, text, Kind::Diff, en, touch),
        "output" => return snippet::show(ui, text, Kind::Output, en, touch),
        _ => {}
    }
    let linked = crate::hyperlink::decorated(ui, text);
    let normalized = math::delimiters(linked.as_deref().unwrap_or(text));
    let parts = split(&normalized);
    let mut job = text::LayoutJob::default();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let (mut strong, mut italic, mut strike, mut quote) = (0_usize, 0_usize, 0_usize, 0_usize);
    let mut link = None;
    let mut targets = Vec::new();
    let mut size = 16.;
    let mut cells = Vec::new();
    let mut columns = 0;
    let mut header = false;
    let flush = |ui: &mut Ui, job: &mut text::LayoutJob, targets: &mut Vec<Target>| {
        paragraph(ui, std::mem::take(job), std::mem::take(targets), en, touch);
    };
    for (i, part) in parts.into_iter().enumerate() {
        let ink = ui.visuals().text_color();
        let mut fmt = TextFormat::simple(FontId::proportional(size), ink);
        if quote > 0 {
            fmt.color = ui.visuals().weak_text_color();
        }
        if strong > 0 || header {
            fmt.color = tint(ui);
            fmt.font_id.size += 0.5;
        }
        if italic > 0 {
            fmt.italics = true;
        }
        if strike > 0 {
            fmt.strikethrough = Stroke::new(1_f32, ink);
        }
        if link.is_some() {
            fmt.color = ui.visuals().hyperlink_color;
            fmt.underline = Stroke::new(1_f32, fmt.color);
        }
        match part {
            Part::Text(text) => job.append(&text, 0., fmt),
            Part::Inline(text) => {
                fmt.font_id = FontId::monospace(15.);
                fmt.color = tint(ui);
                fmt.background = tint(ui).gamma_multiply(0.09);
                job.append(&text, 0., fmt);
            }
            Part::Block(info, code) => {
                flush(ui, &mut job, &mut targets);
                if i > 0 {
                    ui.add_space(6.);
                }
                let language = info.as_deref().and_then(|s| s.split_whitespace().next());
                ui.push_id(("block", i), |ui| {
                    snippet::show(ui, &code, Kind::Code(language), en, touch)
                });
            }
            Part::Mark(event) => match event {
                Md::Start(Tag::Heading { level, .. }) => {
                    size = match level as u8 {
                        1 => 22.,
                        2 => 20.,
                        _ => 18.,
                    }
                }
                Md::End(TagEnd::Heading(_)) => {
                    flush(ui, &mut job, &mut targets);
                    size = 16.;
                }
                Md::Start(Tag::Strong) => strong += 1,
                Md::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
                Md::Start(Tag::Emphasis) => italic += 1,
                Md::End(TagEnd::Emphasis) => italic = italic.saturating_sub(1),
                Md::Start(Tag::Strikethrough) => strike += 1,
                Md::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
                Md::Start(Tag::BlockQuote(_)) => {
                    quote += 1;
                    job.append(
                        "│ ",
                        0.,
                        TextFormat::simple(FontId::proportional(16.), tint(ui)),
                    );
                }
                Md::End(TagEnd::BlockQuote(_)) => {
                    quote = quote.saturating_sub(1);
                    flush(ui, &mut job, &mut targets);
                }
                Md::Start(Tag::List(start)) => {
                    flush(ui, &mut job, &mut targets);
                    lists.push(start);
                }
                Md::End(TagEnd::List(_)) => {
                    lists.pop();
                }
                Md::Start(Tag::Item) => {
                    let marker = if let Some(Some(n)) = lists.last_mut() {
                        let marker = format!("{n}. ");
                        *n = n.saturating_add(1);
                        marker
                    } else {
                        "• ".to_owned()
                    };
                    fmt.color = tint(ui);
                    job.append(
                        &marker,
                        (lists.len().saturating_sub(1).min(4) * 14) as f32,
                        fmt,
                    );
                }
                Md::TaskListMarker(done) => job.append(if done { "[x] " } else { "[ ] " }, 0., fmt),
                Md::End(TagEnd::Item | TagEnd::Paragraph) => flush(ui, &mut job, &mut targets),
                Md::Rule => {
                    flush(ui, &mut job, &mut targets);
                    ui.separator();
                }
                Md::SoftBreak | Md::HardBreak => job.append("\n", 0., fmt),
                Md::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                    link = Some((dest_url, job.text.len()))
                }
                Md::End(TagEnd::Link | TagEnd::Image) => {
                    if let Some((url, start)) = link.take()
                        && !url.is_empty()
                    {
                        if start == job.text.len() {
                            job.append(url.as_ref(), 0., fmt);
                        }
                        if start < job.text.len() {
                            targets.push(Target {
                                range: start..job.text.len(),
                                label: job.text[start..].to_owned(),
                                value: url.into_string(),
                                formula: false,
                            });
                        }
                    }
                }
                Md::Start(Tag::Table(cols)) => {
                    flush(ui, &mut job, &mut targets);
                    columns = cols.len();
                }
                Md::Start(Tag::TableHead) => header = true,
                Md::End(TagEnd::TableHead) => header = false,
                Md::End(TagEnd::TableCell) => {
                    cells.push((std::mem::take(&mut job), std::mem::take(&mut targets)))
                }
                Md::End(TagEnd::Table) => {
                    ui.push_id(("table", i), |ui| {
                        table(ui, std::mem::take(&mut cells), columns, touch, en)
                    });
                    columns = 0;
                    ui.add_space(9.);
                }
                Md::DisplayMath(body) if columns == 0 => {
                    flush(ui, &mut job, &mut targets);
                    if i > 0 {
                        ui.add_space(6.);
                    }
                    ui.push_id(("formula", i), |ui| math::display(ui, &body, en, touch));
                    ui.add_space(6.);
                }
                Md::InlineMath(body) | Md::DisplayMath(body) => {
                    fmt.color = if ui.visuals().dark_mode {
                        Color32::from_rgb(178, 208, 255)
                    } else {
                        Color32::from_rgb(36, 67, 153)
                    };
                    let start = job.text.len();
                    job.append(&math::inline(&body), 0., fmt);
                    if columns == 0 && link.is_none() && start < job.text.len() {
                        targets.push(Target {
                            range: start..job.text.len(),
                            value: body.into_string(),
                            formula: true,
                            label: String::new(),
                        });
                    }
                }
                _ => {}
            },
        }
    }
    flush(ui, &mut job, &mut targets);
}

struct Target {
    range: std::ops::Range<usize>,
    value: String,
    formula: bool,
    label: String,
}

// Hit-test only the glyphs on each wrapped line, including in table cells.
fn paragraph(ui: &mut Ui, mut job: text::LayoutJob, targets: Vec<Target>, en: bool, touch: bool) {
    if job.text.trim().is_empty() {
        return;
    }
    if targets.is_empty() {
        ui.add(Label::new(job).wrap().selectable(!touch));
        return;
    }
    job.wrap.max_width = ui.available_width().max(1.);
    let body = ui.fonts_mut(|f| f.layout_job(job));
    let r = ui.add(Label::new(body.clone()).selectable(!touch));
    if !ui.is_rect_visible(r.rect) {
        return;
    }
    let mut targets = targets;
    if !char_ranges(body.text(), &mut targets) {
        return;
    }
    hits(ui, &body, r.rect.min, r.id, &targets, |response, target| {
        if target.formula {
            if response.clicked() {
                ui.ctx().copy_text(target.value.clone());
            }
            if !touch {
                response.on_hover_text(tr(en, "复制公式", "Copy LaTeX"));
            }
        } else {
            crate::hyperlink::handle(response, &target.value, &target.label, en, touch);
        }
    });
}

#[derive(Default)]
struct PlainLinks;
impl egui::cache::ComputerMut<&str, Arc<[Target]>> for PlainLinks {
    fn compute(&mut self, text: &str) -> Arc<[Target]> {
        let mut targets = Vec::new();
        crate::hyperlink::scan(text, true, |range, label, value| {
            targets.push(Target {
                range,
                label: label.to_owned(),
                value: value.to_owned(),
                formula: false,
            });
        });
        if !char_ranges(text, &mut targets) {
            targets.clear();
        }
        targets.into()
    }
}

/// Overlay link hits without replacing a user's original message with
/// formatted Markdown or disturbing the selection/clipboard contents.
pub fn plain_links(
    ui: &Ui,
    body: &Galley,
    origin: Pos2,
    id: Id,
    mut activate: impl FnMut(Response, &str, &str),
) {
    if !ui.is_rect_visible(Rect::from_min_size(origin, body.size())) {
        return;
    }
    if !crate::hyperlink::likely(body.text(), true) {
        return;
    }
    type Plain = egui::cache::FrameCache<Arc<[Target]>, PlainLinks>;
    let targets = ui.memory_mut(|m| m.caches.cache::<Plain>().get(body.text()));
    if targets.is_empty() {
        return;
    }
    hits(ui, body, origin, id, &targets, |r, target| {
        let tint = ui.visuals().hyperlink_color;
        ui.painter().hline(
            r.rect.x_range(),
            r.rect.bottom() - 1.,
            Stroke::new(
                1_f32,
                if r.hovered() {
                    tint
                } else {
                    tint.gamma_multiply(0.72)
                },
            ),
        );
        activate(r, &target.label, &target.value);
    });
}

fn char_ranges(text: &str, targets: &mut [Target]) -> bool {
    let (mut byte, mut chars) = (0, 0);
    for target in targets {
        let start = target.range.start;
        let stop = target.range.end;
        let Some(prefix) = text.get(byte..start) else {
            return false;
        };
        let Some(value) = text.get(start..stop) else {
            return false;
        };
        chars += prefix.chars().count();
        let count = value.chars().count();
        target.range = chars..chars + count;
        chars += count;
        byte = stop;
    }
    true
}

fn hits(
    ui: &Ui,
    body: &Galley,
    origin: Pos2,
    id: Id,
    targets: &[Target],
    mut register: impl FnMut(Response, &Target),
) {
    let mut first = 0;
    let mut index = 0;
    for (line, row) in body.rows.iter().enumerate() {
        let end = first + row.char_count_excluding_newline();
        while let Some(target) = targets.get(index) {
            if target.range.start >= end {
                break;
            }
            let start = target.range.start.max(first);
            let stop = target.range.end.min(end);
            if start < stop {
                let x0 = row.x_offset(start - first);
                let x1 = row.x_offset(stop - first);
                let hit = Rect::from_min_size(
                    origin + row.pos.to_vec2() + vec2(x0, 0.),
                    vec2(x1 - x0, row.height()),
                );
                let response = ui
                    .interact(hit, id.with((line, index)), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if ui.is_rect_visible(hit) {
                    register(response, target);
                }
            }
            if target.range.end > end {
                break;
            }
            index += 1;
        }
        first += row.char_count_including_newline();
    }
}
fn table(
    ui: &mut Ui,
    cells: Vec<(text::LayoutJob, Vec<Target>)>,
    columns: usize,
    touch: bool,
    en: bool,
) {
    if columns == 0 {
        return;
    }
    let col = ((ui.available_width() - 8.) / columns as f32 - 12.).clamp(94., 260.);
    ScrollArea::horizontal()
        .id_salt("table-scroll")
        .show(ui, |ui| {
            Grid::new("cells")
                .num_columns(columns)
                .striped(true)
                .min_col_width(col)
                .max_col_width(col)
                .spacing(vec2(12., 8.))
                .show(ui, |ui| {
                    for (i, cell) in cells.into_iter().enumerate() {
                        if cell.0.text.is_empty() {
                            ui.label("");
                        } else {
                            paragraph(ui, cell.0, cell.1, en, touch);
                        }
                        if (i + 1) % columns == 0 {
                            ui.end_row();
                        }
                    }
                });
        });
}

pub(super) fn approval(ui: &mut Ui, en: bool, touch: bool, request: &str) {
    // A shell command can contain backticks, links, fences and indentation.
    // Pass it verbatim to the same widget in the history and confirmation.
    snippet::show(ui, request, Kind::Command, en, touch);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_preserves_code_boundaries_and_crlf() {
        let source = "前言 `foo()`\n\n~~~~rust title=demo\r\nfn main() {}\r\n~~~\r\n~~~~\r\n尾部";
        let parts = split(source);
        assert!(matches!(&parts[1],Part::Inline(s) if s.as_ref()=="foo()"));
        assert!(
            matches!(&parts[3],Part::Block(Some(lang),code) if lang.as_ref()=="rust title=demo" && code=="fn main() {}\r\n~~~\r\n"),
            "{parts:?}"
        );
        assert!(
            parts
                .iter()
                .any(|p| matches!(p,Part::Text(s) if s.trim()=="尾部"))
        );
    }

    #[test]
    fn split_distinguishes_nested_indents_and_an_open_fence() {
        let parts = split(
            "    alpha\n      beta\n\nbody\n\n> ~~~js\n> one()\n> ~~~\n\n```sh\necho partial",
        );
        assert!(
            !parts
                .iter()
                .any(|part| matches!(part, Part::Text(s) if s.ends_with("> ")))
        );
        let code: Vec<_> = parts
            .iter()
            .filter_map(|part| match part {
                Part::Block(_, body) => Some(body.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(code, ["alpha\n  beta\n", "one()\n", "echo partial"]);
    }

    #[test]
    fn inline_json_and_back_to_back_fences_do_not_consume_indented_text() {
        let parts = split(concat!(
            "Send `{\"key\":1}` now\n",
            "```json\n{\"list\":[]}\n```\n",
            "~~~ps1\r\nGet-Date\r\n~~~\r\n",
            "\n    final line\n",
        ));
        let rendered: Vec<_> = parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(_) | Part::Mark(_) => None,
                Part::Inline(s) => Some(("inline", s.as_ref())),
                Part::Block(lang, code) => {
                    Some((lang.as_deref().unwrap_or("indent"), code.as_str()))
                }
            })
            .collect();
        assert_eq!(
            rendered,
            [
                ("inline", "{\"key\":1}"),
                ("json", "{\"list\":[]}\n"),
                ("ps1", "Get-Date\r\n"),
                ("indent", "final line\n"),
            ]
        );
    }

    #[test]
    fn desktop_tool_output_stays_literal_and_copies_once_in_both_themes() {
        for (visuals, kind, title) in [
            (Visuals::dark(), "output", "Output"),
            (Visuals::light(), "diff", "Diff"),
        ] {
            let source = "~~~sh\r\n- before\r\n+ after  \r\n~~~\r\n";
            let row = json!({"text":source,"kind":kind});
            let ctx = Context::default();
            ctx.set_visuals(visuals);
            let draw = |events| {
                ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(348., 420.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| reply(ui, &row, true, false));
                    },
                )
            };
            let out = draw(vec![]);
            let label = |s: &str| {
                out.shapes
                    .iter()
                    .find_map(|item| match &item.shape {
                        Shape::Text(t) if t.galley.text() == s => Some(t.visual_bounding_rect()),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {s} in {kind}"))
            };
            let copy = label("Copy");
            assert!(label(title).right() < copy.left());
            assert!(copy.bottom() < label(source).top());
            let pos = copy.center();
            let mut commands = Vec::new();
            for pressed in [true, false] {
                let frame = draw(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                commands.extend(frame.platform_output.commands);
            }
            assert!(matches!(&commands[..], [OutputCommand::CopyText(s)] if s == source));
        }
    }
}

#[cfg(test)]
mod math_checks {
    use super::*;
    #[test]
    fn escaped_math_delimiters_do_not_modify_code_links_or_currency() {
        let src = r"成本 \$5，另有 $10 和 $12，\(x_1^2\) 与 \[\frac{1}{2}\]";
        let normalized = math::delimiters(src);
        let parts = split(&normalized);
        let formulas = parts
            .iter()
            .filter_map(|p| match p {
                Part::Mark(Md::InlineMath(t) | Md::DisplayMath(t)) => Some(t.as_ref()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(formulas, ["x_1^2", r"\frac{1}{2}"]);
        let code = "~~~tex\r\n\\[x\\]\r\n~~~\n";
        assert_eq!(math::delimiters(code), code);
        let literal = r"[\(literal\)](file:///a) and \\(x\\)";
        assert_eq!(math::delimiters(literal), literal);
        assert_eq!(math::inline(r"\alpha^2+\sqrt{x}"), "α²+√(x)");
        let invalid = r"\frac{a}";
        assert_eq!(math::inline(invalid), invalid);
        let deep = format!("{}x{}", "{".repeat(128), "}".repeat(128));
        assert_eq!(math::inline(&deep), deep);

        // Shell/awk variables and unescaped `$` must never turn into inline math or lose `$`.
        let shell = r#"awk -F: '$6 ~ /^\// {print $1 ":" $3 ":" $6}' && do [ -e "$d" ] && { echo ===$d; ls -lad "$d"; find "$d""#;
        let shell_norm = math::delimiters(shell);
        let shell_parts = split(&shell_norm);
        assert!(
            !shell_parts
                .iter()
                .any(|p| matches!(p, Part::Mark(Md::InlineMath(_) | Md::DisplayMath(_)))),
            "shell variables misparsed as math: {shell_parts:?}"
        );
        let reconstructed: String = shell_parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(t) => Some(t.as_ref()),
                _ => None,
            })
            .collect();
        assert!(reconstructed.contains("$6") && reconstructed.contains("$d"));
    }

    #[test]
    fn narrow_math_copies_and_web_link_navigates_only_on_click() {
        for touch in [true, false] {
            let ctx = Context::default();
            let input = json!({"text":"[site](https://example.org)\n\n$x^2$\n\n$$\\frac{3}{4}$$\n\n| title | value |\n|--|--|\n| a | b |\n\n- one\n- two"});
            let draw = |events| {
                ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(284., 640.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| reply(ui, &input, true, touch));
                    },
                )
            };
            draw(vec![]);
            for (label, source) in [
                ("site", "https://example.org"),
                ("x²", "x^2"),
                ("3", r"\frac{3}{4}"),
            ] {
                let out = draw(vec![]);
                let pos = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Text(t) if t.galley.text().starts_with(label) => {
                            Some(t.visual_bounding_rect().center())
                        }
                        Shape::Vec(v)
                            if label == "3"
                                && v.iter().any(
                                    |s| matches!(s,Shape::Text(t) if t.galley.text()=="3"),
                                ) =>
                        {
                            Some(pos2(254., v[0].visual_bounding_rect().center().y))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"));
                let mut outputs = Vec::new();
                for pressed in [true, false] {
                    let out = draw(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ]);
                    outputs.extend(out.platform_output.commands);
                }
                assert!(
                    if label == "site" {
                        matches!(outputs.as_slice(),[OutputCommand::OpenUrl(u)] if u.url==source)
                    } else {
                        matches!(outputs.as_slice(),[OutputCommand::CopyText(v)] if v==source)
                    },
                    "{source} {outputs:?}"
                );
            }
        }
    }
}
