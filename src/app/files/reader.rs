//! The reader shares the right pane with work details. Resolving a link is
//! separate from opening a document: an Explorer action, bad path or slow
//! page change must not blank the document already on screen.
use super::*;
use pulldown_cmark::{Event as Md, Options, Parser, Tag};
use std::ops::Range;

#[derive(Default)]
pub(in crate::app) struct Reader {
    cwd: String,
    job: Option<Task<links::Target>>,
    view: Option<Box<Preview>>,
    pub(super) opening: bool,
    history: Vec<FileHit>,
}

impl Reader {
    pub(in crate::app) fn visible(&self) -> bool {
        self.view.is_some() || self.opening
    }

    pub(in crate::app) fn loading(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn start(&mut self, cwd: String, job: Task<links::Target>) {
        if self.cwd != cwd {
            *self = Self {
                cwd,
                ..Default::default()
            };
        }
        self.job = Some(job);
    }

    fn load(&mut self, ctx: &Context, hit: FileHit, page: u32) {
        let root = PathBuf::from(&self.cwd);
        self.job = Some(Task::new(ctx, async move {
            read_local(move || {
                let preview = Preview::page(&root, &hit, page)?;
                Ok(links::Target::File(hit, Box::new(preview)))
            })
            .await
        }));
    }

    fn replace(&mut self, hit: FileHit, mut next: Box<Preview>) {
        if let Some(old) = &self.view {
            if old.name == hit.name {
                if let (Some(old_v), Some(new_v)) = (old.info.visual(), next.info.visual_mut()) {
                    new_v.zoom = old_v.zoom;
                    new_v.fit_mode = old_v.fit_mode;
                }
            } else if self
                .history
                .last()
                .is_some_and(|last| last.name == hit.name)
            {
                self.history.pop();
            } else if let Some(last) =
                FileHit::new(&old.name, old.is_source().then_some(old.cursor + 1), "")
            {
                if self.history.len() == 24 {
                    self.history.remove(0);
                }
                self.history.push(last);
            }
        }
        self.view = Some(next);
    }
}

impl App {
    pub(in crate::app) fn poll_reader(&mut self, ctx: &Context) {
        if !self.details && self.reader.visible() {
            self.reader.job = None;
        }
        if !self.reader.visible() && !self.reader.loading() {
            return;
        }
        if self.reader.cwd != self.chat.active.cwd {
            if self.reader.visible() {
                self.details = false;
            }
            self.reader = Reader::default();
            return;
        }
        let Some(result) = Task::poll(&mut self.reader.job) else {
            return;
        };
        if std::mem::take(&mut self.reader.opening) && !self.reader.visible() {
            self.details = false;
        }
        match result {
            Ok(links::Target::File(hit, preview)) => {
                self.reader.replace(hit, preview);
                self.files = Browser::default();
                self.details = true;
                self.nav.git = false;
                if self.agent_pane.open {
                    self.chat.clear_agent_preview();
                    self.agent_pane = Default::default();
                }
            }
            Ok(links::Target::Reveal(path, select)) => {
                let mut explorer = std::process::Command::new("explorer.exe");
                if select {
                    explorer.arg("/select,");
                }
                if let Err(e) = explorer.arg(path).spawn() {
                    self.notice = e.to_string();
                }
            }
            Ok(links::Target::Media(path)) => self.chat.media.expanded = Some(path),
            Err(_) => {
                self.notice = tr(
                    "无法预览，请检查文件、格式、页码或行号。",
                    "Cannot preview this file, format, page or line range.",
                )
                .into();
            }
        }
        ctx.request_repaint();
    }

    pub(in crate::app) fn reader_panel(&mut self, ui: &mut Ui) {
        let reader = &mut self.reader;
        let loading = reader.loading();
        let Some(view) = reader.view.as_mut() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("正在打开文件…", "Opening file…"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if tool(ui, Icon::X, tr("取消", "Cancel")).clicked() {
                        self.details = false;
                        reader.job = None;
                    }
                });
            });
            return;
        };
        let mut load = None;
        let mut attach = false;
        let mut reveal = false;
        let mut text = String::new();
        let path = Path::new(&reader.cwd).join(&view.name);
        let width = ui.available_width();
        ui.spacing_mut().item_spacing.x = if width < 350. { 3. } else { 6. };
        ui.horizontal(|ui| {
            if let Some(last) = reader.history.last()
                && tool(ui, Icon::ArrowLeft, tr("返回上一文件", "Previous file")).clicked()
            {
                load = Some((last.clone(), 0));
            }
            if loading {
                ui.spinner();
            } else {
                let (rect, _) = ui.allocate_exact_size(vec2(22., 26.), Sense::hover());
                pixel::paint(ui, view.art(), rect.center(), 20., 0.);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::X, tr("关闭预览", "Close preview")).clicked() {
                    self.details = false;
                    reader.job = None;
                }
                if tool(ui, Icon::RefreshCw, tr("重新读取", "Reload")).clicked() {
                    let page = view.info.visual().map_or(0, |v| v.page);
                    load =
                        FileHit::new(&view.name, view.is_source().then_some(view.cursor + 1), "")
                            .map(|hit| (hit, page));
                }
                if tool(
                    ui,
                    Icon::FolderOpen,
                    tr("在资源管理器中定位", "Show in Explorer"),
                )
                .clicked()
                {
                    reveal = true;
                }
                if tool(ui, Icon::Copy, tr("复制完整路径", "Copy full path")).clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                }
                if tool(ui, Icon::Paperclip, tr("添加附件", "Attach file")).clicked() {
                    attach = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        Label::new(RichText::new(file_name(&view.name)).strong().size(15.))
                            .truncate(),
                    )
                    .on_hover_text(format!(
                        "{}\n{}  ·  {}",
                        path.display(),
                        view.info.kind,
                        formats::format_size(view.info.size)
                    ));
                });
            });
        });
        // Compact metadata subtitle strip
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(&view.info.kind)
                    .size(11.5)
                    .strong()
                    .color(accent(ui)),
            );
            ui.weak("·");
            ui.weak(formats::format_size(view.info.size));
            if let Some(parent) = Path::new(&view.name)
                .parent()
                .and_then(Path::to_str)
                .filter(|s| !s.is_empty())
            {
                ui.weak("·");
                ui.add(Label::new(RichText::new(parent).small().color(muted(ui))).truncate());
            }
        });
        ui.separator();
        let room = ui.available_height();
        ui.allocate_ui_with_layout(vec2(width, room), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(width);
            ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
            if let Some(page) = view.body(ui, Some(&mut text)) {
                load = FileHit::new(&view.name, None, "").map(|hit| (hit, page));
            }
        });
        if let Some((hit, page)) = load {
            reader.load(ui.ctx(), hit, page);
        }
        if reveal
            && let Err(e) = std::process::Command::new("explorer.exe")
                .arg("/select,")
                .arg(&path)
                .spawn()
        {
            self.notice = e.to_string();
        }
        if attach {
            self.add_files(vec![path]);
        }
        if !text.is_empty() {
            append(&mut self.chat.draft, &text);
            self.focus_draft = true;
        }
    }
}

struct LocalMdImage {
    alt: String,
    pixels: Option<ColorImage>,
    handle: Option<TextureHandle>,
    orig_size: [u32; 2],
}

enum SectionKind {
    Markdown(Range<usize>),
    Image(LocalMdImage),
}

struct Section {
    kind: SectionKind,
    height: f32,
}

struct HeadingEntry {
    level: u8,
    title: String,
    section: usize,
}

pub(super) struct Markdown {
    pub rendered: bool,
    frontmatter: Vec<(String, String)>,
    headings: Vec<HeadingEntry>,
    jump_to: Option<usize>,
    text: String,
    cache: CommonMarkCache,
    sections: Vec<Section>,
    metrics: (f32, f32),
}

impl Markdown {
    pub(super) fn new(lines: &[String], root: &Path, src: &Path, rendered: bool) -> Self {
        let raw = lines.join("\n");
        let (frontmatter, body_str) = extract_frontmatter(&raw);
        let text = body_str.to_owned();
        let doc_dir = src.parent().unwrap_or(root);

        let mut sections: Vec<Section> = Vec::new();
        let mut headings: Vec<HeadingEntry> = Vec::new();
        let mut loaded_images = 0usize;

        // First detect standalone local relative image lines `![alt](path.png)` so they
        // render cleanly via our bounded project-scoped image decoder.
        let mut chunks: Vec<SectionKind> = Vec::new();
        let mut md_start = 0usize;
        let mut in_fence = false;
        let mut cursor = 0usize;
        for line in text.split_inclusive('\n') {
            let trimmed = line.trim();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
            } else if !in_fence
                && loaded_images < 16
                && let Some((alt, target)) = parse_standalone_md_image(trimmed)
                && let Some(img) = load_scoped_md_image(root, doc_dir, target, alt)
            {
                if cursor > md_start {
                    chunks.push(SectionKind::Markdown(md_start..cursor));
                }
                chunks.push(SectionKind::Image(img));
                loaded_images += 1;
                md_start = cursor + line.len();
            }
            cursor += line.len();
        }
        if md_start < text.len() || chunks.is_empty() {
            chunks.push(SectionKind::Markdown(md_start..text.len()));
        }

        // Split long Markdown chunks at top-level block boundaries & index headings.
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_DEFINITION_LIST;

        for chunk in chunks {
            match chunk {
                SectionKind::Image(img) => {
                    sections.push(Section {
                        kind: SectionKind::Image(img),
                        height: 0.,
                    });
                }
                SectionKind::Markdown(chunk_range) => {
                    let sub = &text[chunk_range.clone()];
                    let base = chunk_range.start;
                    let parser = Parser::new_ext(sub, options);
                    let can_split = parser.reference_definitions().iter().next().is_none()
                        && !sub.contains("[^");
                    let mut start = 0usize;
                    let mut depth = 0usize;
                    let mut active_heading: Option<(u8, String)> = None;
                    for (event, range) in parser.into_offset_iter() {
                        match event {
                            Md::Start(tag) => {
                                if depth == 0
                                    && can_split
                                    && range.start > start
                                    && (range.start - start > 3072
                                        || matches!(tag, Tag::Heading { .. } | Tag::Table(_))
                                            && range.start - start > 256)
                                {
                                    sections.push(Section {
                                        kind: SectionKind::Markdown(
                                            (base + start)..(base + range.start),
                                        ),
                                        height: 0.,
                                    });
                                    start = range.start;
                                }
                                if let Tag::Heading { level, .. } = tag
                                    && depth == 0
                                {
                                    active_heading = Some((level as u8, String::new()));
                                }
                                depth += 1;
                            }
                            Md::Text(t) | Md::Code(t) => {
                                if let Some((_, buf)) = &mut active_heading {
                                    buf.push_str(&t);
                                }
                            }
                            Md::End(_) => {
                                depth = depth.saturating_sub(1);
                                if depth == 0
                                    && let Some((lvl, title)) = active_heading.take()
                                {
                                    let trimmed = title.trim();
                                    if !trimmed.is_empty() && headings.len() < 120 {
                                        headings.push(HeadingEntry {
                                            level: lvl,
                                            title: trimmed.to_owned(),
                                            section: sections.len(),
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    sections.push(Section {
                        kind: SectionKind::Markdown((base + start)..chunk_range.end),
                        height: 0.,
                    });
                }
            }
        }

        Self {
            rendered,
            frontmatter,
            headings,
            jump_to: None,
            text,
            cache: CommonMarkCache::default(),
            sections,
            metrics: (0., 0.),
        }
    }

    pub(super) fn toggle(&mut self, ui: &mut Ui) {
        for (rendered, title) in [(true, tr("预览", "Preview")), (false, tr("源码", "Source"))]
        {
            if ui
                .pixel_selectable_label(self.rendered == rendered, title)
                .clicked()
            {
                self.rendered = rendered;
            }
        }
        if self.rendered && self.headings.len() >= 2 {
            ui.pixel_menu_button(
                format!("{} ({})", tr("目录", "Outline"), self.headings.len()),
                |ui| {
                    ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                        ui.set_min_width(210.);
                        for h in &self.headings {
                            let indent = "  ".repeat(h.level.saturating_sub(1).min(3) as usize);
                            let label = format!("{indent}{}", short(&h.title, 38));
                            if ui.pixel_small_button(label).clicked() {
                                self.jump_to = Some(h.section);
                                ui.close();
                            }
                        }
                    });
                },
            );
        }
        if !self.rendered {
            ui.separator();
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, name: &str) {
        let width = (ui.available_width() - 12.).max(32.);
        let row = ui.text_style_height(&TextStyle::Body);
        if self.metrics != (width, row) {
            self.metrics = (width, row);
            for section in &mut self.sections {
                section.height = 0.;
            }
        }
        let target_offset = self.jump_to.take().map(|idx| {
            self.sections
                .iter()
                .take(idx)
                .map(|s| {
                    if s.height > 0. {
                        s.height
                    } else {
                        match &s.kind {
                            SectionKind::Markdown(span) => {
                                let body = &self.text[span.clone()];
                                (row * ((body.len() as f32 * 6. / width).ceil()
                                    + body.lines().count() as f32))
                                    .max(row)
                            }
                            SectionKind::Image(_) => 220.,
                        }
                    }
                })
                .sum::<f32>()
        });

        let mut area = ScrollArea::vertical()
            .id_salt(("rendered", name))
            .auto_shrink([false, false]);
        if let Some(off) = target_offset {
            area = area.vertical_scroll_offset(off.max(0.));
        }
        area.show_viewport(ui, |ui, viewport| {
            ui.set_width(width);
            if !self.frontmatter.is_empty() {
                crate::widgets::card(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(12., 4.);
                        for (k, v) in &self.frontmatter {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                ui.label(RichText::new(k).small().strong().color(accent(ui)));
                                ui.label(RichText::new(v).small().color(ink(ui)));
                            });
                        }
                    });
                });
                ui.add_space(6.);
            }
            let info = UiStackInfo::default().with_tag_value("preview-document", name.to_owned());
            ui.scope_builder(UiBuilder::new().ui_stack_info(info), |ui| {
                let top = ui.cursor().top();
                for (sec_idx, section) in self.sections.iter_mut().enumerate() {
                    let y = ui.cursor().top() - top;
                    match &mut section.kind {
                        SectionKind::Markdown(span) => {
                            let body = &self.text[span.clone()];
                            if section.height == 0. {
                                section.height = (row
                                    * ((body.len() as f32 * 6. / width).ceil()
                                        + body.lines().count() as f32))
                                    .max(row);
                            }
                            if y > viewport.bottom() + row
                                || y + section.height < viewport.top() - row
                            {
                                ui.add_space(section.height);
                                continue;
                            }
                            ui.push_id(span.start, |ui| {
                                blocks::markdown(ui, &mut self.cache, body);
                            });
                            section.height = ui.cursor().top() - top - y;
                        }
                        SectionKind::Image(img) => {
                            if img.handle.is_none()
                                && let Some(px) = img.pixels.take()
                            {
                                img.handle = Some(ui.ctx().load_texture(
                                    format!("md-img-{name}-{sec_idx}"),
                                    px,
                                    TextureOptions::LINEAR,
                                ));
                            }
                            if let Some(tex) = img.handle.as_ref() {
                                let nat = tex.size_vec2();
                                let scale = (width / nat.x).min(380. / nat.y).min(1.);
                                let draw = nat * scale;
                                ui.add(Image::new(tex).fit_to_exact_size(draw).corner_radius(4));
                                if !img.alt.is_empty() {
                                    ui.weak(format!(
                                        "{} ({} × {})",
                                        img.alt, img.orig_size[0], img.orig_size[1]
                                    ));
                                }
                                ui.add_space(4.);
                            }
                            section.height = ui.cursor().top() - top - y;
                        }
                    }
                }
            });
        });
    }
}

fn extract_frontmatter(src: &str) -> (Vec<(String, String)>, &str) {
    let rest = src
        .strip_prefix("---\r\n")
        .or_else(|| src.strip_prefix("---\n"));
    let Some(rest) = rest else {
        return (Vec::new(), src);
    };
    let mut offset = 0usize;
    let mut pairs = Vec::new();
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim();
        offset += line.len();
        if trimmed == "---" || trimmed == "..." {
            if pairs.is_empty() {
                return (Vec::new(), src);
            }
            return (pairs, &rest[offset..]);
        }
        if pairs.len() >= 16 || offset > 2048 {
            return (Vec::new(), src);
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim();
            let val = v.trim().trim_matches(['"', '\'']);
            if !key.is_empty() && !val.is_empty() && !key.contains(' ') {
                pairs.push((key.to_owned(), short(val, 64)));
            }
        }
    }
    (Vec::new(), src)
}

fn parse_standalone_md_image(trimmed: &str) -> Option<(&str, &str)> {
    let rest = trimmed.strip_prefix("![")?;
    let (alt, after) = rest.split_once("](")?;
    let inner = after.strip_suffix(')')?.trim();
    let target = inner
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or_else(|| inner.split_whitespace().next().unwrap_or(""));
    if target.is_empty()
        || target.contains("://")
        || target.starts_with("data:")
        || target.starts_with('/')
    {
        return None;
    }
    Some((alt.trim(), target))
}

fn load_scoped_md_image(
    root: &Path,
    doc_dir: &Path,
    target: &str,
    alt: &str,
) -> Option<LocalMdImage> {
    let decoded = percent_encoding::percent_decode_str(target)
        .decode_utf8()
        .ok()?;
    let ext = crate::media::ext(&decoded);
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico"
    ) {
        return None;
    }
    let resolved = doc_dir.join(decoded.as_ref()).canonicalize().ok()?;
    if !resolved.starts_with(root) || !resolved.is_file() {
        return None;
    }
    if resolved.metadata().ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let abs = resolved.to_str()?;
    let normal = abs.strip_prefix(r"\\?\").unwrap_or(abs);
    let img = crate::media::read(normal).ok()?;
    let orig_size = [img.width(), img.height()];
    let img = if img.width().max(img.height()) > 1024 {
        img.thumbnail(1024, 1024)
    } else {
        img
    };
    let rgba = img.into_rgba8();
    let pixels = ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    Some(LocalMdImage {
        alt: alt.to_owned(),
        pixels: Some(pixels),
        handle: None,
        orig_size,
    })
}
