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
                if let (Some(old), Some(new)) = (&old.info.visual, &mut next.info.visual) {
                    new.zoom = old.zoom;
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
                let art = if view.markdown.is_some() {
                    Art::Write
                } else {
                    Art::Files
                };
                pixel::paint(ui, art, rect.center(), 20., 0.);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::X, tr("关闭预览", "Close preview")).clicked() {
                    self.details = false;
                    reader.job = None;
                }
                if tool(ui, Icon::RefreshCw, tr("重新读取", "Reload")).clicked() {
                    let page = view.info.visual.as_ref().map_or(0, |v| v.page);
                    load =
                        FileHit::new(&view.name, view.is_source().then_some(view.cursor + 1), "")
                            .map(|hit| (hit, page));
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
                        "{}\n{}  ·  {:.1} KiB",
                        path.display(),
                        view.info.kind,
                        view.info.size as f64 / 1024.
                    ));
                });
            });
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
        if attach {
            self.add_files(vec![path]);
        }
        if !text.is_empty() {
            append(&mut self.chat.draft, &text);
            self.focus_draft = true;
        }
    }
}

struct Section {
    span: Range<usize>,
    height: f32,
}

pub(super) struct Markdown {
    pub rendered: bool,
    text: String,
    cache: CommonMarkCache,
    sections: Vec<Section>,
    metrics: (f32, f32),
}

impl Markdown {
    pub(super) fn new(lines: &[String], rendered: bool) -> Self {
        let text = lines.join("\n");
        let mut sections = Vec::new();
        // Find real top-level block boundaries on the file worker, not each
        // frame. Never split a table, fenced example, list or reference set.
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_DEFINITION_LIST;
        let parser = Parser::new_ext(&text, options);
        let mut start = 0;
        if parser.reference_definitions().iter().next().is_none() && !text.contains("[^") {
            let mut depth = 0;
            for (event, range) in parser.into_offset_iter() {
                match event {
                    Md::Start(tag) => {
                        if depth == 0
                            && range.start > start
                            && (range.start - start > 3072
                                || matches!(tag, Tag::Heading { .. } | Tag::Table(_))
                                    && range.start - start > 512)
                        {
                            sections.push(Section {
                                span: start..range.start,
                                height: 0.,
                            });
                            start = range.start;
                        }
                        depth += 1;
                    }
                    Md::End(_) => depth -= 1,
                    _ => {}
                }
            }
        }
        sections.push(Section {
            span: start..text.len(),
            height: 0.,
        });
        Self {
            rendered,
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
        ScrollArea::vertical()
            .id_salt(("rendered", name))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                ui.set_width(width);
                let info =
                    UiStackInfo::default().with_tag_value("preview-document", name.to_owned());
                ui.scope_builder(UiBuilder::new().ui_stack_info(info), |ui| {
                    let top = ui.cursor().top();
                    for section in &mut self.sections {
                        let body = &self.text[section.span.clone()];
                        let y = ui.cursor().top() - top;
                        if section.height == 0. {
                            section.height = row
                                * ((body.len() as f32 * 6. / width).ceil()
                                    + body.lines().count() as f32);
                            section.height = section.height.max(row);
                        }
                        if y > viewport.bottom() + row || y + section.height < viewport.top() - row
                        {
                            ui.add_space(section.height);
                            continue;
                        }
                        ui.push_id(section.span.start, |ui| {
                            blocks::markdown(ui, &mut self.cache, body);
                        });
                        section.height = ui.cursor().top() - top - y;
                    }
                });
            });
    }
}
