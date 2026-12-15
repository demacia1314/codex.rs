use super::*;
use crate::media::{Media, Preview, audio, file, video};
use eframe::egui::emath::GuiRounding;
fn image(ui: &mut Ui, texture: &TextureHandle, bounds: Vec2) -> Response {
    let size = texture.size_vec2();
    let scale = (bounds.x / size.x).min(bounds.y / size.y).min(2.);
    ui.add(
        Image::new(texture)
            .fit_to_exact_size(size * scale)
            .corner_radius(6)
            .sense(Sense::click()),
    )
    .on_hover_cursor(CursorIcon::ZoomIn)
}
pub(super) fn inline(ui: &mut Ui, media: &mut Media, path: &str) {
    let bounds = vec2(ui.available_width().min(430.), 300.);
    // Keep the measured row height while scrolling past a tall image.
    // An offscreen measurement pass must not start new decoders or evict a
    // visible texture just to discover that the row is clipped.
    let id = Id::new(("inline-image-height", path, bounds.x.to_bits()));
    if !ui.is_rect_visible(Rect::from_min_size(ui.next_widget_position(), bounds)) {
        let height = ui
            .data(|data| data.get_temp::<f32>(id))
            .unwrap_or(ui.spacing().interact_size.y);
        ui.allocate_exact_size(vec2(bounds.x, height), Sense::hover());
        return;
    }
    let row = ui.horizontal(|ui| match media.preview(ui.ctx(), path) {
        Preview::Loading(_) => {
            ui.spinner();
        }
        Preview::Ready {
            texture, source, ..
        } => {
            if image(ui, texture, bounds)
                .on_hover_text(display_name(path))
                .clicked()
            {
                media.expanded = Some(source.clone());
            }
        }
        Preview::Failed(error) => {
            ui.weak(tr("图片无法预览", "Image unavailable"))
                .on_hover_text(format!("{}\n{error}", display_name(path)));
        }
    });
    ui.data_mut(|data| data.insert_temp(id, row.response.rect.height()));
}

fn display_name(path: &str) -> &str {
    let name = file_name(path);
    if std::path::Path::new(path)
        .parent()
        .is_some_and(|dir| dir.ends_with("media/link"))
    {
        codex_link::attachment_label(name)
    } else {
        name
    }
}

pub(super) fn thumbnail(ui: &mut Ui, media: &mut Media, path: &str, removable: bool) -> bool {
    if let Some(seconds) = codex_link::voice_note(display_name(path)) {
        return voice::note(ui, path, seconds, removable);
    }
    if file(path) || audio(path) {
        return file_card(ui, path, removable);
    }
    let size = if removable {
        vec2(80., 64.)
    } else {
        vec2(110., 88.)
    };
    let (r, response) = ui.allocate_exact_size(size, Sense::click());
    // Offscreen composer tiles still need to start preparing clipboard and video inputs.
    if !ui.is_rect_visible(r) && !removable {
        return false;
    }
    let original = media.original(path);
    let mapped = (original != path).then(|| original.to_owned());
    let key = mapped.as_deref().unwrap_or(path);
    let movie = video(key);
    let name = display_name(key);
    let hover = ui.rect_contains_pointer(r) || response.has_focus();
    #[cfg(feature = "ui-smoke")]
    if movie && removable {
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("cover-probe"), r.center()));
    }
    let energy = ease(ui.ctx().animate_bool(response.id.with("cover"), hover));
    let p = ui.painter().clone();
    let base = ui.visuals().panel_fill;
    let border = base
        .lerp_to_gamma(ink(ui), 0.23)
        .lerp_to_gamma(accent(ui), energy);
    crate::widgets::panel(&p, r, base, Stroke::new(1.0_f32, border));
    let mut zoom = None;
    let mut error = None;
    match media.preview(ui.ctx(), key) {
        Preview::Loading(_) => Spinner::new().size(18.).paint_at(ui, r),
        Preview::Failed(message) => {
            error = Some(message.clone());
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                "!",
                FontId::proportional(22.),
                ui.visuals().error_fg_color,
            );
        }
        Preview::Ready {
            texture, source, ..
        } => {
            let target = r.shrink(3. - energy);
            let fitted = texture.size_vec2();
            let scale = (target.width() / fitted.x).min(target.height() / fitted.y);
            let img = Rect::from_center_size(target.center(), fitted * scale);
            Image::new(texture).corner_radius(4).paint_at(ui, img);
            if movie {
                let pos = r.left_bottom() + vec2(13., -13.);
                p.circle_filled(pos, 9., Color32::from_black_alpha(190));
                for i in -4_i32..=4 {
                    p.rect_filled(
                        Rect::from_min_size(
                            pos + vec2(-2., i as f32),
                            vec2(7. - 1.4 * i.abs() as f32, 1.),
                        ),
                        0,
                        Color32::WHITE,
                    );
                }
            }
            if response.clicked() {
                zoom = Some(source.clone());
            }
        }
    }
    let mut over_remove = false;
    if removable && (hover || energy > 0.) {
        let center = r.right_top() + vec2(-11., 11.);
        let button = ui
            .interact(
                Rect::from_center_size(center, Vec2::splat(22.)),
                response.id.with("remove"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tr("移除附件", "Remove attachment"));
        over_remove = button.hovered() || button.is_pointer_button_down_on();
        let color = if over_remove {
            Color32::from_rgb(209, 55, 75)
        } else {
            Color32::from_black_alpha(210)
        };
        p.circle_filled(center, 9., color.gamma_multiply(energy));
        p.text(
            center,
            Align2::CENTER_CENTER,
            char::from(Icon::X),
            FontId::new(12., FontFamily::Name("icons".into())),
            Color32::WHITE.gamma_multiply(energy),
        );
        if button.clicked() {
            return true;
        }
    }
    if !over_remove {
        let response = response.on_hover_cursor(CursorIcon::ZoomIn);
        // Filename is the only label for this tile. Show it immediately,
        // even when the pointer is still moving inside the image.
        if ui.rect_contains_pointer(r) && !response.is_pointer_button_down_on() {
            Tooltip::for_widget(&response).gap(6.).show(|ui| {
                ui.set_max_width(330.);
                ui.label(name);
                ui.weak(key);
                if let Some(message) = error {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                } else if movie {
                    ui.weak(tr("视频 · 6 帧 · 不含音轨", "Video · 6 frames · no audio"));
                }
            });
        }
        if let Some(path) = zoom {
            media.expanded = Some(path);
        }
    }
    false
}

#[derive(Clone, Copy)]
enum Mark {
    Page,
    Grid,
    Zip,
    Wave,
    Code,
}

// Draw the fold and the format-specific mark on the physical pixel grid.
// Cards never open the file or attempt to infer its type from its contents.
fn file_icon(p: &Painter, center: Pos2, tint: Color32, paper: Color32, mark: Mark) {
    let ppp = p.pixels_per_point();
    let step = (2. * ppp).round().max(1.) / ppp;
    let origin = (center - vec2(7., 8.) * step).round_to_pixels(ppp);
    let mut mesh = Mesh::default();
    let mut rect = |x: i32, y: i32, w: i32, h: i32, c| {
        mesh.add_colored_rect(
            Rect::from_min_size(
                origin + vec2(x as f32, y as f32) * step,
                vec2(w as f32, h as f32) * step,
            ),
            c,
        );
    };
    let mid = paper.lerp_to_gamma(tint, 0.32);
    rect(2, 0, 7, 1, tint);
    rect(1, 1, 8, 14, tint);
    rect(2, 15, 10, 1, tint);
    rect(9, 4, 4, 11, tint);
    rect(2, 1, 6, 13, paper);
    rect(8, 5, 4, 9, paper);
    rect(2, 14, 10, 1, mid);
    for y in 1..=3 {
        rect(9, y, y, 1, tint);
    }
    match mark {
        Mark::Page => {
            rect(4, 3, 3, 1, tint);
            rect(4, 7, 6, 1, tint);
            rect(4, 9, 6, 1, tint);
            rect(4, 11, 4, 1, tint);
        }
        Mark::Grid => {
            rect(3, 6, 8, 2, tint);
            for y in [9, 12] {
                rect(3, y, 3, 2, tint);
                rect(7, y, 4, 2, mid);
            }
        }
        Mark::Zip => {
            for y in 1..10 {
                rect(5 + y % 2, y, 2, 1, tint);
            }
            rect(5, 10, 4, 3, tint);
            rect(6, 11, 2, 1, paper);
        }
        Mark::Wave => {
            for (i, h) in [1, 3, 4, 2, 1].into_iter().enumerate() {
                rect(3 + i as i32 * 2, 9 - h, 1, 1 + h * 2, tint);
            }
        }
        Mark::Code => {
            for dy in -2_i32..=2 {
                rect(3 + dy.abs(), 9 + dy, 1, 1, tint);
                rect(10 - dy.abs(), 9 + dy, 1, 1, tint);
            }
        }
    }
    p.add(Shape::mesh(mesh));
}

fn file_card(ui: &mut Ui, path: &str, removable: bool) -> bool {
    let width = if removable {
        214.
    } else {
        ui.max_rect().width().clamp(94., 228.)
    };
    let (r, response) = ui.allocate_exact_size(
        vec2(width, if removable { 64. } else { 58. }),
        Sense::hover(),
    );
    if !ui.is_rect_visible(r) {
        return false;
    }
    let ext = crate::media::ext(path);
    let (mark, kind, color) = match ext.as_str() {
        "pdf" => (
            Mark::Page,
            tr("文档", "Document"),
            Color32::from_rgb(255, 122, 139),
        ),
        "doc" | "docx" | "odt" | "rtf" | "txt" | "md" => (
            Mark::Page,
            tr("文档", "Document"),
            Color32::from_rgb(112, 177, 255),
        ),
        "xlsx" | "xls" | "csv" | "tsv" | "ods" => (
            Mark::Grid,
            tr("表格", "Table"),
            Color32::from_rgb(72, 213, 155),
        ),
        "zip" | "7z" | "rar" | "gz" | "tar" | "bz2" | "xz" => (
            Mark::Zip,
            tr("压缩包", "Archive"),
            Color32::from_rgb(255, 198, 94),
        ),
        "mp3" | "wav" => (
            Mark::Wave,
            tr("音频", "Audio"),
            Color32::from_rgb(186, 152, 255),
        ),
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "go" | "java" | "json" | "html" | "css"
        | "toml" => (
            Mark::Code,
            tr("代码", "Code"),
            Color32::from_rgb(84, 207, 239),
        ),
        _ => (Mark::Page, tr("文件", "File"), accent(ui)),
    };
    let tint = if ui.visuals().dark_mode {
        color
    } else {
        color.lerp_to_gamma(ink(ui), 0.43)
    };
    let p = ui.painter();
    let hot = ease(
        ui.ctx()
            .animate_bool(response.id.with("card"), ui.rect_contains_pointer(r)),
    );
    let fill = ui
        .visuals()
        .panel_fill
        .lerp_to_gamma(tint, 0.055 + 0.045 * hot);
    let edge = fill.lerp_to_gamma(tint, 0.25 + 0.37 * hot);
    crate::widgets::panel(p, r, fill, Stroke::new(1_f32, edge));
    file_icon(p, r.left_center() + vec2(24., 0.), tint, fill, mark);
    let name = display_name(path);
    let label = if ext.is_empty() {
        kind.to_string()
    } else {
        format!("{} · {kind}", short(&ext, 10).to_ascii_uppercase())
    };
    let x = r.left() + 46.;
    let right = r.right() - if removable { 35. } else { 10. };
    let line = |s: &str, dy: f32, size: f32, color| {
        let mut job =
            text::LayoutJob::simple_singleline(s.to_owned(), FontId::proportional(size), color);
        job.wrap = text::TextWrapping::truncate_at_width((right - x).max(1.));
        let galley = p.layout_job(job);
        p.galley(
            pos2(x, r.center().y + dy - galley.size().y * 0.5),
            galley,
            color,
        );
    };
    line(name, -10., 14.5, ink(ui));
    line(&label, 11., 12.5, tint);
    if removable {
        let rect = Rect::from_center_size(r.right_center() - vec2(19., 0.), Vec2::splat(28.));
        let remove = ui.interact(rect, response.id.with("remove"), Sense::click());
        let hint = tr("移除附件", "Remove attachment");
        remove.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, true, format!("{hint} {name}"))
        });
        let active = remove.hovered() || remove.has_focus();
        let heat = ease(ui.ctx().animate_bool(remove.id.with("hover"), active));
        let tint = muted(ui).lerp_to_gamma(ui.visuals().error_fg_color, heat);
        if heat > 0. {
            crate::widgets::panel(
                p,
                rect.shrink(2.),
                tint.gamma_multiply(0.1 * heat),
                Stroke::NONE,
            );
        }
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            char::from(Icon::X),
            FontId::new(15., FontFamily::Name("icons".into())),
            tint,
        );
        if remove
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint)
            .clicked()
        {
            return true;
        }
        if active {
            return false;
        }
    }
    response.on_hover_ui(|ui| {
        ui.set_max_width((ui.ctx().content_rect().width() - 40.).clamp(1., 400.));
        ui.strong(name);
        ui.add(Label::new(path).wrap());
        if matches!(mark, Mark::Wave) {
            ui.weak(tr(
                "音频输入需模型支持",
                "Requires a model that supports audio input",
            ));
        }
    });
    false
}

fn strip(ui: &mut Ui, media: &mut Media, paths: &[String]) -> Option<usize> {
    if paths.is_empty() {
        return None;
    }
    let mut remove = None;
    ScrollArea::horizontal()
        .id_salt("attachments")
        .auto_shrink([false, true])
        .stick_to_right(true)
        .max_height(72.)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.;
                for (index, path) in paths.iter().enumerate() {
                    if thumbnail(ui, media, path, true) {
                        remove = Some(index);
                    }
                }
            });
        });
    ui.add_space(4.);
    remove
}

impl App {
    pub(super) fn attachment_strip(&mut self, ui: &mut Ui) {
        if let Some(i) = strip(ui, &mut self.chat.media, &self.chat.images) {
            self.chat.images.remove(i);
            self.focus_draft = true;
        }
    }
    pub(super) fn media_dialog(&mut self, ctx: &Context) {
        if let Some(job) = &self.media_export {
            match job.try_recv() {
                Ok(Ok(())) => self.media_export = None,
                Ok(Err(err)) => {
                    self.notice = err;
                    self.media_export = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.notice = tr("另存失败", "Save failed").into();
                    self.media_export = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(path) = self.chat.media.expanded.clone() else {
            return;
        };
        let mut close = false;
        let bounds = ctx.content_rect().size() * 0.80;
        let modal = crate::app::overlay(ctx, Id::new("image-preview")).show(ctx, |ui| {
            ui.set_width(bounds.x);
            ui.horizontal(|ui| {
                ui.strong(tr("预览", "Preview"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = tool(ui, Icon::X, tr("关闭", "Close")).clicked();
                    if self.media_export.is_some() {
                        ui.spinner();
                    } else if tool(ui, Icon::Download, tr("另存为", "Save as")).clicked() {
                        let src = path.clone();
                        self.file_dialog(
                            FileAction::Save,
                            |d| d.set_file_name(display_name(&path)),
                            move |app, dest| {
                                if dest == std::path::Path::new(&src) {
                                    return;
                                }
                                let ctx = app.ctx.clone();
                                let (tx, rx) = mpsc::channel();
                                app.media_export = Some(rx);
                                tokio::task::spawn_blocking(move || {
                                    let result = export_image(std::path::Path::new(&src), &dest);
                                    let _ = tx.send(result.map_err(|err| err.to_string()));
                                    ctx.request_repaint();
                                });
                            },
                        );
                    }
                    if tool(ui, Icon::Copy, tr("复制路径", "Copy path")).clicked() {
                        ctx.copy_text(path.clone());
                    }
                });
            });
            ui.separator();
            let name = display_name(self.chat.media.original(&path)).to_owned();
            match self.chat.media.zoom(ctx, &path) {
                Preview::Loading(_) => {
                    ui.spinner();
                }
                Preview::Failed(error) => {
                    ui.weak(error);
                }
                Preview::Ready {
                    texture,
                    dimensions,
                    ..
                } => {
                    ui.vertical_centered(|ui| {
                        if image(ui, texture, bounds - vec2(0., 65.))
                            .on_hover_cursor(CursorIcon::ZoomOut)
                            .on_hover_text(name)
                            .clicked()
                        {
                            close = true;
                        }
                        ui.weak(format!("{} × {}", dimensions.0, dimensions.1));
                    });
                }
            }
        });
        if close || modal.should_close() {
            self.chat.media.close();
        }
    }
}

#[test]
fn document_cards_remain_one_row_and_remove_only_the_requested_file() {
    // This synchronous test has no runtime. Accidentally scheduling a
    // document or audio preview would fail here.
    let ctx = Context::default();
    fonts(&ctx);
    let mut media = Media::default();
    let paths = (0..16)
        .map(|i| {
            format!(
                r"C:\example\{}-{i}.{}",
                "完整名称".repeat(10),
                ["PDF", "xlsx", "zip", "wav", "rs", "mp3", "other"][i % 7]
            )
        })
        .collect::<Vec<_>>();
    for (dark, width) in [(true, 310_f32), (false, 740.)] {
        ctx.set_visuals(if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        });
        let mut render = |paths: &[String], events| {
            let mut start = Pos2::ZERO;
            let mut removed = None;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 240.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        start = ui.next_widget_position();
                        removed = strip(ui, &mut media, paths);
                        let delta = ui.next_widget_position().y - start.y;
                        if paths.is_empty() {
                            assert_eq!(delta, 0.)
                        } else {
                            assert!((64.0..=90.).contains(&delta), "strip height {delta}");
                        }
                        assert!(ui.min_rect().width() <= width + 1.);
                    });
                },
            );
            (start, removed)
        };
        render(&[], vec![]);
        for _ in 0..3 {
            render(&paths, vec![]);
        }
        let (origin, _) = render(&paths[..1], vec![]);
        render(&paths[..1], vec![]);
        let pos = origin + vec2(195., 32.);
        let click = |pressed| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        render(&paths[..1], click(true));
        assert_eq!(render(&paths[..1], click(false)).1, Some(0));
    }
}

// A destination alias or a failed write must never truncate the source image.
fn export_image(src: &std::path::Path, dest: &std::path::Path) -> anyhow::Result<()> {
    let mut input = std::fs::File::open(src)?;
    let mut output = tempfile::NamedTempFile::new_in(
        dest.parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid path"))?,
    )?;
    std::io::copy(&mut input, &mut output)?;
    output.as_file().sync_all()?;
    drop(input);
    output.persist(dest)?;
    Ok(())
}
#[test]
fn saving_a_preview_is_atomic_even_for_a_source_alias() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("p.png");
    let dest = dir.path().join("out.png");
    std::fs::write(&src, b"preview").unwrap();
    export_image(&src, &src).unwrap();
    export_image(&src, &dest).unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"preview");
    assert!(export_image(&dir.path().join("missing"), &dest).is_err());
    assert_eq!(std::fs::read(&dest).unwrap(), b"preview");
}
