//! Inert until a click. Only explicit HTTP(S) links can leave the client.
//! A controller resolves thread and file identifiers in its own scope.
use super::*;
use pulldown_cmark::{Event as Md, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;

pub fn web(target: &str) -> bool {
    target.len() <= 8192
        && !target.chars().any(char::is_control)
        && target.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
        })
        && reqwest::Url::parse(target)
            .is_ok_and(|u| u.host().is_some() && u.username().is_empty() && u.password().is_none())
}

// Resolve only an explicit, numeric loopback port. A host prefix ending
// in userinfo, a backslash, or a different domain must never become a URL.
fn loopback(s: &str) -> bool {
    if !matches!(s.as_bytes().first(), Some(b'l' | b'L' | b'1' | b'['))
        || s.len() > 8192
        || s.contains('\\')
        || s.chars().any(char::is_whitespace)
    {
        return false;
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or_default();
    let Some((name, port)) = host.rsplit_once(':') else {
        return false;
    };
    (name.eq_ignore_ascii_case("localhost") || matches!(name, "127.0.0.1" | "[::1]"))
        && !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|v| v > 0)
}

pub fn normalize(s: &str) -> Cow<'_, str> {
    if loopback(s) {
        Cow::Owned(format!("http://{s}"))
    } else {
        Cow::Borrowed(s)
    }
}

fn bare(s: &str) -> bool {
    ["https://", "http://", "file://", "codex://threads/"]
        .iter()
        .any(|p| {
            s.get(..p.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(p))
        })
        || loopback(s)
        || matches!(s.as_bytes(),[drive,b':',b'/'|b'\\',_,..] if drive.is_ascii_alphabetic())
}

fn filename(s: &str) -> bool {
    let base = s.split(['#', ':']).next().unwrap_or("");
    base.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=12).contains(&ext.len())
            && ext.as_bytes()[0].is_ascii_alphabetic()
            && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

fn code_path(s: &str) -> bool {
    !s.chars().any(char::is_control)
        && !s.contains(['<', '>', '"', '|', '*'])
        && (bare(s)
            || ((filename(s)
                || s.contains('/')
                || s.contains('\\')
                || s.contains("#L")
                || s.rsplit_once(':')
                    .is_some_and(|(base, n)| base.contains('.') && n.parse::<usize>().is_ok()))
                && !s.starts_with(['-', '/'])
                && !s.contains([' ', '='])
                && !s.contains("://")))
}

fn boundary(c: char) -> bool {
    c.is_whitespace() || "<>\"'“”‘’。，！？；：（）【】、".contains(c)
}

pub(super) fn likely(s: &str, explicit: bool) -> bool {
    s.contains(":/")
        || (s.contains(':')
            && (s.contains("::1]")
                || s.match_indices(':').any(|(i, _)| {
                    i >= 9 && s.as_bytes()[i - 9..i].eq_ignore_ascii_case(b"localhost")
                })))
        || s.contains(":\\")
        || (s.contains('`') && s.contains(['/', '\\', '#', ':', '.']))
        || (explicit && s.contains("]("))
        || (s.contains('.') && s.contains(['/', '\\', ':', '#']))
}

#[derive(Default)]
struct Recognizer;
impl egui::cache::ComputerMut<&str, Option<Arc<str>>> for Recognizer {
    fn compute(&mut self, s: &str) -> Option<Arc<str>> {
        match recognize(s) {
            Cow::Borrowed(_) => None,
            Cow::Owned(text) => Some(text.into()),
        }
    }
}

/// Keep the decorated version only while the entry is on screen. Most
/// messages have neither links nor paths and do not need a cache entry.
pub fn decorated(ui: &Ui, text: &str) -> Option<Arc<str>> {
    if !likely(text, false) {
        return None;
    }
    type Decorated = egui::cache::FrameCache<Option<Arc<str>>, Recognizer>;
    ui.memory_mut(|m| m.caches.cache::<Decorated>().get(text))
}

/// Find destinations in the original source. Plain user bubbles retain
/// every character, including Markdown, while rich replies only need new
/// anchors for previously unmarked destinations.
pub(super) fn scan(
    s: &str,
    explicit: bool,
    mut visit: impl FnMut(std::ops::Range<usize>, &str, &str),
) {
    let mut at = 0;
    let mut skip = 0u32;
    let mut count = 0;
    let flags = Options::ENABLE_TABLES | Options::ENABLE_MATH | Options::ENABLE_STRIKETHROUGH;
    for (event, span) in Parser::new_ext(s, flags).into_offset_iter() {
        if count >= 96 {
            break;
        }
        match event {
            Md::Start(Tag::Link { ref dest_url, .. }) if explicit && skip == 0 => {
                if !dest_url.is_empty() && dest_url.len() <= 8192 && span.start >= at {
                    let raw = &s[span.clone()];
                    let label = raw
                        .strip_prefix('[')
                        .and_then(|v| v.split_once("]("))
                        .map_or(dest_url.as_ref(), |(caption, _)| caption);
                    at = span.end;
                    visit(span, label, &normalize(dest_url));
                    count += 1;
                }
                skip += 1;
                continue;
            }
            Md::Start(Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_)) => {
                skip += 1;
                continue;
            }
            Md::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock) => {
                skip = skip.saturating_sub(1);
                continue;
            }
            _ if skip > 0 || span.start < at => continue,
            _ => {}
        }
        let mut append = |range: std::ops::Range<usize>, path: &str| {
            if path.is_empty()
                || path.len() > 8192
                || path.contains(['<', '>', '\n', '\r'])
                || path.contains(['[', ']']) && !loopback(path)
                || range.start < at
                || count >= 96
            {
                return;
            }
            at = range.end;
            visit(range, path, &normalize(path));
            count += 1;
        };
        match event {
            Md::Code(text) if code_path(&text) => append(span, &text),
            Md::Text(_) => {
                let raw = &s[span.clone()];
                if !raw.contains([':', '/', '\\', '#']) {
                    continue;
                }
                let mut start = 0;
                for piece in raw.split_inclusive(boundary) {
                    let word = piece.trim_start_matches(['(', '[', '{']);
                    let value = word.trim_end_matches(|c| {
                        boundary(c) || matches!(c, ')' | ']' | '}' | '.' | ',' | ';' | '!')
                    });
                    if bare(value)
                        || (value.contains(['/', '\\', '#', ':'])
                            && filename(value)
                            && code_path(value))
                    {
                        let a = span.start + start + piece.len() - word.len();
                        append(a..a + value.len(), value);
                    }
                    start += piece.len();
                }
            }
            _ => {}
        }
    }
}

/// Only wrap standalone URLs and path-shaped inline code. Never change
/// fenced code, existing link labels or image alt text.
fn recognize(s: &str) -> Cow<'_, str> {
    let mut output = String::new();
    let mut at = 0;
    scan(s, false, |range, _, path| {
        output.push_str(&s[at..range.start]);
        output.push('[');
        output.push_str(&s[range.clone()]);
        output.push_str("](<");
        output.push_str(
            &path
                .replace('\\', "/")
                .replace(' ', "%20")
                .replace('|', "%7C"),
        );
        output.push_str(">)");
        at = range.end;
    });
    if at == 0 {
        return Cow::Borrowed(s);
    }
    output.push_str(&s[at..]);
    Cow::Owned(output)
}

fn target_key(ctx: &Context) -> Id {
    Id::new(("transcript-link", ctx.viewport_id()))
}
pub(super) fn take(ctx: &Context) -> Option<String> {
    let key = target_key(ctx);
    ctx.data_mut(|d| d.remove_temp::<String>(key))
}
fn open(ctx: &Context, value: &str) {
    if web(value) {
        ctx.open_url(OpenUrl::new_tab(value));
    } else {
        let key = target_key(ctx);
        ctx.data_mut(|d| d.insert_temp(key, value.to_owned()));
        ctx.request_repaint();
    }
}
pub(super) fn handle(r: Response, value: &str, label: &str, en: bool, touch: bool) {
    let destination = normalize(value);
    let value = destination.as_ref();
    if r.clicked() || r.middle_clicked() {
        open(&r.ctx, value);
    }
    r.context_menu(|ui| {
        ui.set_width(if touch { 212. } else { 196. });
        ui.add(Label::new(RichText::new(value).small().weak()).truncate());
        ui.separator();
        let mut row = |symbol: Art, text: &str| {
            let (rect, hit) = ui.allocate_exact_size(
                vec2(ui.available_width(), if touch { 44. } else { 32. }),
                Sense::click(),
            );
            if hit.hovered() || hit.has_focus() {
                panel(
                    ui.painter(),
                    rect,
                    ui.visuals().faint_bg_color,
                    Stroke::NONE,
                );
            }
            paint(ui, symbol, rect.left_center() + vec2(15., 0.), 19., 0.);
            ui.painter().text(
                rect.left_center() + vec2(31., 0.),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(14.),
                ui.visuals().text_color(),
            );
            hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, text));
            if hit.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                ui.close();
                true
            } else {
                false
            }
        };
        if row(Art::Globe, tr(en, "打开链接", "Open link")) {
            open(&r.ctx, value);
        }
        if row(Art::Files, tr(en, "复制链接地址", "Copy address")) {
            r.ctx.copy_text(value.into());
        }
        if value != label && row(Art::Write, tr(en, "复制显示文字", "Copy label")) {
            r.ctx.copy_text(label.into());
        }
        if row(
            Art::Clipboard,
            tr(en, "复制 Markdown 链接", "Copy Markdown link"),
        ) {
            r.ctx.copy_text(format!(
                "[{}](<{}>)",
                label
                    .replace('\\', "\\\\")
                    .replace('[', "\\[")
                    .replace(']', "\\]"),
                value.replace('<', "%3C").replace('>', "%3E")
            ));
        }
    });
    if !touch {
        r.on_hover_text(value);
    }
}

#[cfg(test)]
#[test]
fn raw_links_ignore_commands_and_existing_destinations() {
    let markdown = "Check `src/main.rs:123` and http://localhost:3000.\n\n[docs](https://example.org)\n\n```\nhttp://localhost:4000\n```";
    let result = recognize(markdown);
    assert!(result.contains("[`src/main.rs:123`](<src/main.rs:123>)"));
    assert!(result.contains("[http://localhost:3000](<http://localhost:3000>)."));
    assert!(result.ends_with(&markdown[markdown.find("[docs]").unwrap()..]));
    assert!(web("http://127.0.0.1:3000"));
    let text = "看[第 3 行](src/a.rs#L3)，再看 `G:\\项目 文件\\a.txt` 和 http://localhost:8077。\n\n```\nhttps://ignore.me\n```";
    let mut links = Vec::new();
    scan(text, true, |span, label, path| {
        links.push((&text[span], label.to_owned(), path.to_owned()))
    });
    assert_eq!(links.len(), 3);
    assert_eq!(
        links[0],
        (
            "[第 3 行](src/a.rs#L3)",
            "第 3 行".into(),
            "src/a.rs#L3".into()
        )
    );
    assert_eq!(links[1].2, r"G:\项目 文件\a.txt");
    assert_eq!(links[2].2, "http://localhost:8077");
    let local = recognize("预览：localhost:3000/docs，127.0.0.1:8888?a=2。");
    assert!(local.contains("(<http://localhost:3000/docs>)"));
    assert!(local.contains("(<http://127.0.0.1:8888?a=2>)"));
    assert_eq!(normalize("[::1]:5173"), "http://[::1]:5173");
    assert!(likely("LOCALHOST:1234", false));
    for invalid in [
        "localhost:0",
        "localhost:88888",
        "localhost:8080@elsewhere.invalid",
        "localhost.evil:80",
        "localhost:90\\abc",
        "file.rs:200",
    ] {
        assert!(!loopback(invalid));
    }
    for bad in [
        "file:///root",
        "https://user:secret@example.org",
        "intent://demo",
        "javascript:alert(1)",
    ] {
        assert!(!web(bad));
    }
}
