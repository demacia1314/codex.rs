use super::*;
use crate::media::{Media, Preview, audio, video};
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
    ui.horizontal(|ui| match media.preview(ui.ctx(), path) {
        Preview::Loading(_) => {
            ui.spinner();
        }
        Preview::Ready {
            texture, source, ..
        } => {
            if image(ui, texture, bounds)
                .on_hover_text(file_name(path))
                .clicked()
            {
                media.expanded = Some(source.clone());
            }
        }
        Preview::Failed(error) => {
            ui.weak(tr("图片无法预览", "Image unavailable"))
                .on_hover_text(format!("{}\n{error}", file_name(path)));
        }
    });
}

pub(super) fn thumbnail(ui: &mut Ui, media: &mut Media, path: &str, removable: bool) -> bool {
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
    let name = file_name(key);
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

impl App {
    pub(super) fn attachment_strip(&mut self, ui: &mut Ui) {
        if self.chat.images.is_empty() {
            return;
        }
        let mut remove = None;
        ScrollArea::horizontal()
            .id_salt("attachments")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.;
                    for (index, path) in self.chat.images.iter().enumerate() {
                        if !audio(path) {
                            if thumbnail(ui, &mut self.chat.media, path, true) {
                                remove = Some(index);
                            }
                            continue;
                        }
                        Frame::NONE
                            .fill(ink(ui).gamma_multiply(0.065))
                            .corner_radius(8)
                            .inner_margin(6)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(112.);
                                        ui.add(
                                            Label::new(RichText::new(file_name(path)).size(13.5))
                                                .truncate(),
                                        )
                                        .on_hover_text(path);
                                        ui.small(tr("音频 · 需模型支持", "Audio input"));
                                    });
                                    if tool(ui, Icon::X, tr("移除附件", "Remove attachment"))
                                        .clicked()
                                    {
                                        remove = Some(index);
                                    }
                                });
                            });
                    }
                });
            });
        if let Some(i) = remove {
            self.chat.images.remove(i);
            self.focus_draft = true;
        }
        ui.add_space(4.);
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
                            |d| d.set_file_name(file_name(&path)),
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
            let name = file_name(self.chat.media.original(&path)).to_owned();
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
