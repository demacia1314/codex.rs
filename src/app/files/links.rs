//! Only handle explicit link activations. A model-produced path must never
//! trigger a shell action or a scan of the entire workspace.
use super::*;
use std::os::windows::fs::MetadataExt;

pub(super) enum Target {
    File(FileHit, Box<Preview>),
    Media(String),
    Reveal(PathBuf, bool),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Action {
    #[default]
    Open,
    Reveal,
    CopyPath,
}

#[derive(Clone, Default)]
struct Follow {
    value: String,
    action: Action,
    literal: bool,
    document: Option<String>,
}
fn pending() -> Id {
    Id::new("follow-conversation-link")
}

fn web(s: &str) -> bool {
    s.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    })
}

pub(in crate::app) fn markdown(ui: &mut Ui, job: text::LayoutJob, url: &str) {
    let label = job.text.clone();
    let r = ui.link(job);
    #[cfg(feature = "ui-smoke")]
    if url == "src/startup.rs#L42-L48" {
        ui.data_mut(|d| d.insert_temp(Id::new("link-probe"), r.rect.center()));
    }
    let document = ui
        .stack()
        .iter()
        .find_map(|node| node.tags().get_downcast::<String>("preview-document"));
    actions(&r, &label, url, false, document);
    if !r.context_menu_opened() {
        r.on_hover_ui(|ui| {
            ui.set_max_width(440.);
            ui.add(Label::new(url).wrap());
        });
    }
}

pub(in crate::app) fn interact(r: &Response, label: &str, url: &str) {
    actions(r, label, url, false, None);
}

pub(in crate::app) fn file_card(r: &Response, label: &str, path: &str) {
    actions(r, label, path, true, None);
}

fn actions(r: &Response, label: &str, url: &str, literal: bool, document: Option<&String>) {
    let target = (!literal).then(|| codex_link::hyperlink::normalize(url));
    let url = target.as_deref().unwrap_or(url);
    let mut action = (r.clicked() || r.middle_clicked()).then_some(Action::Open);
    r.context_menu(|ui| {
        let remote = !literal && web(url);
        let thread = crate::chat::thread_reference(url).filter(|(_, tail)| tail.trim().is_empty());
        let file = !remote && thread.is_none();
        ui.set_width(222.);
        let item = shell::menu_item;
        let (icon, title) = if remote {
            (Icon::Monitor, tr("在浏览器中打开", "Open in browser"))
        } else if thread.is_some() {
            (Icon::ArrowRight, tr("打开对话", "Open conversation"))
        } else {
            (Icon::ZoomIn, tr("打开文件或文件夹", "Open file or folder"))
        };
        if item(ui, icon, title, "", false) {
            action = Some(Action::Open);
        }
        if file
            && item(
                ui,
                Icon::FolderOpen,
                tr("在资源管理器中定位", "Show in Explorer"),
                "",
                false,
            )
        {
            action = Some(Action::Reveal);
        }
        ui.separator();
        if file
            && item(
                ui,
                Icon::Copy,
                tr("复制完整路径", "Copy full path"),
                "",
                false,
            )
        {
            action = Some(Action::CopyPath);
        }
        if !literal
            && item(
                ui,
                Icon::Link,
                tr("复制链接地址", "Copy link address"),
                "",
                false,
            )
        {
            ui.ctx().copy_text(url.to_owned());
        }
        if let Some((id, _)) = thread
            && item(
                ui,
                Icon::Copy,
                tr("复制对话 ID", "Copy thread ID"),
                "",
                false,
            )
        {
            ui.ctx().copy_text(id.into());
        }
        if !label.is_empty()
            && label != url
            && item(
                ui,
                Icon::Pencil,
                tr("复制显示文字", "Copy label"),
                "",
                false,
            )
        {
            ui.ctx().copy_text(label.into());
        }
        if !literal
            && item(
                ui,
                Icon::GitBranch,
                tr("复制 Markdown 链接", "Copy Markdown link"),
                "",
                false,
            )
        {
            let caption = label
                .replace('\\', "\\\\")
                .replace('[', "\\[")
                .replace(']', "\\]");
            ui.ctx().copy_text(format!(
                "[{caption}](<{}>)",
                url.replace('<', "%3C").replace('>', "%3E")
            ));
        }
    });
    if let Some(action) = action {
        if !literal && codex_link::hyperlink::web(url) {
            r.ctx.open_url(OpenUrl::new_tab(url));
        } else {
            r.ctx.data_mut(|d| {
                d.insert_temp(
                    pending(),
                    Follow {
                        value: url.to_owned(),
                        action,
                        literal,
                        document: document.cloned(),
                    },
                )
            });
            r.ctx.request_repaint();
        }
    }
}

// Also consume non-browser destinations emitted by older markdown widgets.
// Neither an arbitrary scheme nor a local path ever reaches a browser launcher.
fn take_link(ctx: &Context) -> Option<String> {
    let mut link = None;
    ctx.output_mut(|out| {
        out.commands.retain(|cmd| {
            if let OutputCommand::OpenUrl(url) = cmd
                && !web(&url.url)
            {
                link = Some(url.url.clone());
                return false;
            }
            true
        })
    });
    link
}

impl App {
    pub(in crate::app) fn conversation_links(&mut self, ctx: &Context) {
        let emitted = take_link(ctx);
        let Some(follow) = ctx
            .data_mut(|d| d.remove_temp::<Follow>(pending()))
            .or_else(|| {
                emitted.map(|value| Follow {
                    value,
                    action: Action::Open,
                    ..Default::default()
                })
            })
        else {
            return;
        };
        let cwd = self.chat.active.cwd.clone();
        if !follow.literal
            && let Some((id, tail)) = crate::chat::thread_reference(&follow.value)
            && tail.trim().is_empty()
        {
            if self.chat.active.id != id {
                let next = self
                    .chat
                    .history
                    .iter()
                    .chain(self.chat.background.iter().map(|d| &d.active))
                    .find(|t| t.id == id)
                    .cloned()
                    .unwrap_or_else(|| Thread {
                        id: id.into(),
                        title: tr("关联对话", "Linked chat").into(),
                        ..Default::default()
                    });
                self.follow_thread(next);
            }
            return;
        }
        let root = PathBuf::from(&cwd);
        let Some(location) =
            Location::relative_to(&follow.value, follow.literal, follow.document.as_deref())
        else {
            self.notice = tr("链接格式不受支持", "Unsupported link").into();
            return;
        };
        if follow.action == Action::CopyPath {
            ctx.copy_text(root.join(location.path).display().to_string());
            return;
        }
        let opening = follow.action == Action::Open
            && !self.details
            && !self.files.open
            && location
                .path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
        self.reader.start(
            cwd,
            Task::new(ctx, async move {
                read_local(move || location.open(&root, follow.action, true)).await
            }),
        );
        if opening {
            self.reader.opening = true;
            self.details = true;
        }
    }
}

fn local(root: &Path) -> bool {
    use std::path::{Component, Prefix};
    root.is_absolute()
        && matches!(root.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
}

#[derive(Debug)]
struct Location {
    path: PathBuf,
    line: Option<usize>,
    end: Option<usize>,
    page: Option<u32>,
}

fn line_no(s: &str) -> Option<usize> {
    let digits = s.strip_prefix(['L', 'l']).unwrap_or(s);
    let left = digits
        .split_once(['C', 'c', ':'])
        .map_or(digits, |(l, _)| l);
    left.parse().ok().filter(|n| *n > 0)
}

fn safe_name(name: &std::ffi::OsStr) -> bool {
    let Some(s) = name.to_str() else { return false };
    if s.is_empty() || s.ends_with(['.', ' ']) || s.contains([':', '"', '<', '>', '|', '?', '*']) {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "NUL" | "CON" | "PRN" | "AUX" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return false;
    }
    !((stem.starts_with("LPT") || stem.starts_with("COM"))
        && stem[3..].chars().count() == 1
        && stem.ends_with([
            '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
        ]))
}

impl Location {
    // Parsing and copying do not touch the disk. Decoding is performed once,
    // never on literal attachment paths (which can legitimately contain % or #).
    #[cfg(test)]
    fn parse(link: &str, literal: bool) -> Option<Self> {
        Self::relative_to(link, literal, None)
    }

    fn relative_to(link: &str, literal: bool, document: Option<&str>) -> Option<Self> {
        use std::path::Component;
        if link.len() > 32768 {
            return None;
        }
        let mut path = link;
        let mut line = None;
        let mut end = None;
        let mut page = None;
        let decoded;
        if !literal {
            path = path.trim().trim_start_matches('<').trim_end_matches('>');
            if let Some((base, frag)) = path.rsplit_once('#') {
                if let Some(number) = frag.strip_prefix("page=") {
                    page = Some(
                        number
                            .split('&')
                            .next()?
                            .parse::<u32>()
                            .ok()?
                            .checked_sub(1)?,
                    );
                } else if frag.starts_with(['L', 'l'])
                    && frag.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
                    || !frag.is_empty() && frag.bytes().all(|v| v.is_ascii_digit())
                {
                    let (start, stop) = frag.split_once('-').unwrap_or((frag, frag));
                    line = Some(line_no(start)?);
                    end = Some(line_no(stop)?);
                    if end < line {
                        return None;
                    }
                }
                path = base;
            }
            if let Some((base, query)) = path.split_once('?') {
                for parameter in query.split('&') {
                    if let Some(raw) = parameter.strip_prefix("line=") {
                        line = Some(line_no(raw)?);
                    }
                }
                path = base;
            }
            if path
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
            {
                path = &path[5..];
                if let Some(rest) = path.strip_prefix("//") {
                    path = if rest
                        .get(..10)
                        .is_some_and(|v| v.eq_ignore_ascii_case("localhost/"))
                    {
                        &rest[10..]
                    } else {
                        rest
                    };
                }
                let test = path.strip_prefix('/').unwrap_or(path);
                if test.as_bytes().get(1) != Some(&b':')
                    && !test
                        .get(1..4)
                        .is_some_and(|s| s.eq_ignore_ascii_case("%3a"))
                {
                    return None;
                }
            }
            decoded = percent_encoding::percent_decode_str(path)
                .decode_utf8()
                .ok()?;
            path = &decoded;
            if path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
                path = &path[1..];
            }
            if line.is_none() {
                for _ in 0..2 {
                    let Some((base, number)) = path.rsplit_once(':') else {
                        break;
                    };
                    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                        break;
                    }
                    line = Some(line_no(number)?);
                    path = base;
                }
            }
        }
        if path.is_empty() && link.starts_with('#') && line.is_some() {
            path = document?;
        }
        if path.is_empty() || path.chars().any(char::is_control) {
            return None;
        }
        let mut path = PathBuf::from(path);
        let absolute = local(&path);
        // Only a link from a document may walk back up its own subfolders.
        // Validate each input component before popping it, then walk the
        // resolved project path with the normal reparse-point checks.
        if let Some(doc) = document
            && !absolute
            && !link.starts_with('#')
        {
            let mut resolved = Path::new(doc).parent()?.to_path_buf();
            for part in path.components() {
                match part {
                    Component::Normal(name) if safe_name(name) => resolved.push(name),
                    Component::CurDir => {}
                    Component::ParentDir if resolved.pop() => {}
                    _ => return None,
                }
            }
            path = if resolved.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                resolved
            };
        }
        if page.is_some() && (line.is_some() || !path.extension()?.eq_ignore_ascii_case("pdf")) {
            return None;
        }
        if !path.components().all(|part| match part {
            Component::Prefix(_) | Component::RootDir => absolute,
            Component::CurDir => true,
            Component::Normal(s) => safe_name(s),
            Component::ParentDir => false,
        }) {
            return None;
        }
        Some(Self {
            path,
            line,
            end,
            page,
        })
    }

    fn open(self, root: &Path, action: Action, allow_external: bool) -> Result<Target> {
        let absolute = local(&self.path);
        ensure!(absolute || local(root));
        let src = root.join(&self.path);
        // Compare components (including the drive), not text prefixes. A link
        // to a sibling folder never grants the project browser access to it.
        let mut parts = src.components();
        let inside = local(root)
            && root.components().all(|prefix| {
                parts
                    .next()
                    .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(prefix.as_os_str()))
            });
        ensure!(inside || absolute && allow_external);
        let relative = inside.then_some(parts.as_path());
        let mut checked = if inside {
            root.to_owned()
        } else {
            PathBuf::new()
        };
        for part in relative.unwrap_or(&src).components() {
            checked.push(part);
            if !matches!(part, std::path::Component::Normal(_)) {
                continue;
            }
            // No device paths, streams, symlinks, junctions or shell verbs.
            let meta = checked.symlink_metadata()?;
            ensure!(meta.file_attributes() & 0x400 == 0);
        }
        if src.is_dir() {
            ensure!(self.line.is_none());
            return Ok(Target::Reveal(src, false));
        }
        ensure!(src.is_file());
        let ext = crate::media::ext(src.to_str().context("Invalid path")?);
        if !inside
            || action == Action::Reveal
            || matches!(
                ext.as_str(),
                "bat"
                    | "cmd"
                    | "exe"
                    | "scr"
                    | "msi"
                    | "lnk"
                    | "url"
                    | "com"
                    | "pif"
                    | "dll"
                    | "sys"
                    | "reg"
                    | "hta"
            )
        {
            return Ok(Target::Reveal(src, true));
        }
        let name = relative.and_then(Path::to_str).context("Invalid path")?;
        let hit = FileHit::new(name, self.line, "").context("Invalid file link")?;
        if crate::media::TYPES.contains(&ext.as_str()) && !crate::media::audio(&hit.name) {
            ensure!(src.canonicalize()?.starts_with(root.canonicalize()?));
            return Ok(Target::Media(src.display().to_string()));
        }
        let mut preview = match Preview::page(root, &hit, self.page.unwrap_or(0)) {
            Ok(p) => p,
            Err(_) if self.line.is_none() && allow_external && ext != "pdf" => {
                return Ok(Target::Reveal(src, true));
            }
            Err(e) => return Err(e),
        };
        if let Some(end) = self.end {
            ensure!(end <= preview.lines.len());
            preview.cursor = end - 1;
        }
        Ok(Target::File(hit, Box::new(preview)))
    }
}

#[cfg(test)]
fn resolve(root: &Path, link: &str) -> Result<Target> {
    Location::parse(link, false)
        .context("Invalid link")?
        .open(root, Action::Open, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_links_keep_browser_and_clipboard_actions() {
        let ctx = Context::default();
        let out = ctx.run(RawInput::default(), |ctx| {
            ctx.open_url(OpenUrl::new_tab("HTTPS://example.org/page"));
            ctx.open_url(OpenUrl::new_tab("src/foo.rs#L8"));
            ctx.copy_text("sample".into());
            assert_eq!(take_link(ctx).as_deref(), Some("src/foo.rs#L8"));
        });
        assert!(
            matches!(&out.platform_output.commands[..], [OutputCommand::OpenUrl(u),OutputCommand::CopyText(_)] if web(&u.url))
        );
    }

    #[test]
    fn preview_links_resolve_encoded_paths_lines_and_media() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("a 中文.rs");
        std::fs::write(&file, "zero\none\ntwo\nthree")?;
        let path = file.to_string_lossy().replace('\\', "/");
        for (url, expected) in [
            ("./a%20%E4%B8%AD%E6%96%87.rs#L2-L3".to_string(), "one\ntwo"),
            (format!("file:///{path}#L3"), "two"),
            (format!("file://localhost/{path}#L2C1-L3C2"), "one\ntwo"),
            (format!("file:///{path}?line=3&column=5"), "two"),
            (format!("/{path}:4:1"), "three"),
            (format!("{path}:2"), "one"),
        ] {
            let Target::File(_, preview) = resolve(root, &url)? else {
                panic!()
            };
            assert_eq!(preview.selected(), expected);
        }
        assert!(matches!(resolve(root, ".")?, Target::Reveal(_, false)));
        let child = root.join("new folder");
        std::fs::create_dir(&child)?;
        assert!(matches!(resolve(root,"new%20folder/")?,Target::Reveal(p,false) if p==child));
        for name in ["image.png", "video.mp4"] {
            std::fs::write(root.join(name), b"fixture")?;
            assert!(matches!(resolve(root, name)?, Target::Media(_)));
        }
        Ok(())
    }

    #[test]
    fn linked_documents_preserve_project_scope_and_choose_the_right_view() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let source = "# 标题\n\n|a|b|\n|---|---|\n|1|2|";
        std::fs::write(root.join("one 中文.MD"), source)?;
        let parse = |url| Location::relative_to(url, false, Some("docs/guide.md"));
        let link = parse("../one%20中文.MD").unwrap();
        let Target::File(_, doc) = link.open(root, Action::Open, false)? else {
            panic!()
        };
        assert!(!doc.is_source());
        let Target::File(_, mut doc) = resolve(root, "one%20中文.MD#L3-L5")? else {
            panic!()
        };
        assert!(doc.is_source());
        assert_eq!(doc.selected(), "|a|b|\n|---|---|\n|1|2|");
        doc.markdown.as_mut().unwrap().rendered = true;
        assert_eq!(doc.lines.join("\n"), source);
        assert_eq!(parse("#L3").unwrap().path, Path::new("docs/guide.md"));
        assert_eq!(parse("report.pdf#page=2").unwrap().page, Some(1));
        for bad in [
            "../../outside.md",
            "%2e%2e/%2e%2e/data",
            "nul/../a.md",
            "a.md#page=3",
            "a.pdf#page=0",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn disallow_escape_devices_streams_and_invalid_ranges() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("workspace");
        std::fs::create_dir(&root)?;
        std::fs::write(dir.path().join("private"), "no")?;
        std::fs::write(root.join("a"), "text")?;
        for url in [
            "../private",
            "%2e%2e%5cprivate",
            "file://server/share",
            "//server/share",
            r"\\?\C:\device",
            r"\\.\CON",
            "javascript:alert(1)",
            "a:secret",
            "nul.txt",
            "subdir/con",
            "file://remote/share/b.txt",
            "file:///%2fserver/share/a",
            "a#L0",
            "a#L1-L2",
            "a#L99",
            "a%00",
            "a.",
            &dir.path().join("private").display().to_string(),
        ] {
            assert!(resolve(&root, url).is_err(), "{url}");
        }
        Ok(())
    }
}
