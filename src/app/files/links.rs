//! Only handle explicit link activations. A model-produced path must never
//! trigger a shell action or a scan of the entire workspace.
use super::*;
use std::os::windows::fs::MetadataExt;

pub(super) enum Target {
    File(FileHit, Box<Preview>),
    Media(String),
}

fn web(s: &str) -> bool {
    s.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    })
}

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
        let Some(url) = take_link(ctx) else { return };
        let cwd = self.chat.active.cwd.clone();
        let root = PathBuf::from(&cwd);
        self.files = Browser {
            open: true,
            direct: true,
            cwd,
            link: Some(Task::new(ctx, async move {
                read_local(move || resolve(&root, &url)).await
            })),
            ..Default::default()
        };
    }
}

fn local(root: &Path) -> bool {
    use std::path::{Component, Prefix};
    root.is_absolute()
        && matches!(root.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
}

fn line_no(s: &str) -> Result<usize> {
    let n = s.strip_prefix('L').unwrap_or(s).parse::<usize>()?;
    ensure!(n > 0);
    Ok(n)
}

fn resolve(root: &Path, link: &str) -> Result<Target> {
    ensure!(local(root) && link.len() <= 32_768);
    let (path, fragment) = link.split_once('#').unwrap_or((link, ""));
    let mut line = None;
    let mut end = None;
    if fragment.starts_with('L') && fragment.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        let (start, finish) = fragment.split_once('-').unwrap_or((fragment, fragment));
        line = Some(line_no(start)?);
        end = Some(line_no(finish)?);
        ensure!(end >= line);
    }
    let path = if path
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("file:///"))
    {
        &path[8..]
    } else {
        path
    };
    let path = percent_encoding::percent_decode_str(path).decode_utf8()?;
    ensure!(!path.chars().any(char::is_control));
    let mut path = path.as_ref();
    if path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
        path = &path[1..];
    }
    // VS Code style suffixes. The drive colon is never a line separator.
    if line.is_none()
        && let Some((base, number)) = path.rsplit_once(':')
        && !number.is_empty()
        && number.bytes().all(|c| c.is_ascii_digit())
    {
        line = Some(line_no(number)?);
        path = base;
        if let Some((base, number)) = path.rsplit_once(':')
            && !number.is_empty()
            && number.bytes().all(|c| c.is_ascii_digit())
        {
            line = Some(line_no(number)?);
            path = base;
        }
    }
    let path = Path::new(path);
    let relative = if local(path) {
        // Reject outside paths before any filesystem call.
        let mut parts = path.components();
        for prefix in root.components() {
            let next = parts.next().context("Missing path component")?;
            ensure!(next.as_os_str().eq_ignore_ascii_case(prefix.as_os_str()));
        }
        parts.as_path()
    } else {
        path
    };
    let name = relative.to_str().context("Invalid path")?;
    ensure!(!name.contains(':'));
    let hit = FileHit::new(name, line, "").context("Invalid file link")?;
    let mut src = root.to_owned();
    for part in Path::new(&hit.name).components() {
        let name = part.as_os_str().to_string_lossy();
        ensure!(!name.ends_with(['.', ' ']));
        src.push(part);
        // Do not follow junctions or symbolic links, including links to shares.
        let meta = src.symlink_metadata()?;
        ensure!(meta.file_attributes() & 0x400 == 0);
    }
    let ext = crate::media::ext(&hit.name);
    if crate::media::TYPES.contains(&ext.as_str()) && !crate::media::audio(&hit.name) {
        ensure!(src.is_file() && src.canonicalize()?.starts_with(root.canonicalize()?));
        return Ok(Target::Media(src.display().to_string()));
    }
    let mut preview = Preview::read(root, &hit)?;
    if let Some(end) = end {
        ensure!(end <= preview.lines.len());
        preview.cursor = end - 1;
    }
    Ok(Target::File(hit, Box::new(preview)))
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
            (format!("/{path}:4:1"), "three"),
            (format!("{path}:2"), "one"),
        ] {
            let Target::File(_, preview) = resolve(root, &url)? else {
                panic!()
            };
            assert_eq!(preview.selected(), expected);
        }
        for name in ["image.png", "video.mp4"] {
            std::fs::write(root.join(name), b"fixture")?;
            assert!(matches!(resolve(root, name)?, Target::Media(_)));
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
