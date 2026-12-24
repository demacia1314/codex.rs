//! All image entry points run the same commands on the original local file.
use super::*;
use std::path::Path;

pub(in crate::app) struct Export {
    copy: bool,
    result: mpsc::Receiver<Result<(), String>>,
}

fn preview_id() -> Id {
    Id::new("image-preview")
}

pub(in crate::app) fn copy_shortcut(ctx: &Context) -> bool {
    if ctx.memory(|m| m.top_modal_layer()) != Some(Modal::default_area(preview_id()).layer()) {
        return false;
    }
    ctx.input_mut(|i| {
        let mut copy = false;
        i.events.retain(|event| match event {
            Event::Copy => {
                copy = true;
                false
            }
            Event::Key {
                key: Key::C,
                pressed: true,
                repeat,
                modifiers,
                ..
            } if (modifiers.ctrl || modifiers.command) && !modifiers.alt && !modifiers.shift => {
                copy |= !repeat;
                false
            }
            _ => true,
        });
        copy
    })
}

pub(super) fn image_menu(response: &Response, expanded: bool) -> Option<ImageAction> {
    let mut action = None;
    response.context_menu(|ui| {
        ui.set_width(226.);
        let item = shell::menu_item;
        if !expanded && item(ui, Icon::ZoomIn, tr("查看大图", "Preview image"), "", false) {
            action = Some(ImageAction::Preview);
        }
        if item(
            ui,
            Icon::Copy,
            tr("复制图片", "Copy image"),
            if expanded { "Ctrl+C" } else { "" },
            false,
        ) {
            action = Some(ImageAction::Copy);
        }
        if item(
            ui,
            Icon::Download,
            tr("图片另存为…", "Save image as…"),
            "",
            false,
        ) {
            action = Some(ImageAction::Save);
        }
        ui.separator();
        if item(ui, Icon::Link, tr("复制路径", "Copy path"), "", false) {
            action = Some(ImageAction::CopyPath);
        }
        if item(
            ui,
            Icon::FolderOpen,
            tr("打开所在文件夹", "Show in folder"),
            "",
            false,
        ) {
            action = Some(ImageAction::Reveal);
        }
    });
    action
}

fn feedback(ctx: &Context, message: &'static str, error: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::new("image-feedback"), (Instant::now(), message, error)));
    ctx.request_repaint();
}

fn show_feedback(ctx: &Context) {
    let id = Id::new("image-feedback");
    let Some((at, message, error)) = ctx.data(|d| d.get_temp::<(Instant, &'static str, bool)>(id))
    else {
        return;
    };
    let Some(left) = Duration::from_millis(1450).checked_sub(at.elapsed()) else {
        ctx.data_mut(|d| d.remove::<(Instant, &'static str, bool)>(id));
        return;
    };
    Area::new(id)
        .order(Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, vec2(0., -58.))
        .interactable(false)
        .show(ctx, |ui| {
            Frame::popup(ui.style())
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    ui.colored_label(
                        if error {
                            ui.visuals().error_fg_color
                        } else {
                            accent(ui)
                        },
                        message,
                    );
                });
        });
    ctx.request_repaint_after(left);
}

impl App {
    fn export_pixels(
        &mut self,
        work: impl FnOnce() -> anyhow::Result<()> + Send + 'static,
        copy: bool,
    ) {
        if self.media_export.is_some() {
            feedback(&self.ctx, tr("图片处理中", "Processing image"), false);
            return;
        }
        let (tx, result) = mpsc::channel();
        self.media_export = Some(Export { copy, result });
        let ctx = self.ctx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(work().map_err(|err| err.to_string()));
            ctx.request_repaint();
        });
    }

    fn finish_export(&mut self, ctx: &Context) {
        let Some(job) = &self.media_export else {
            return;
        };
        let copy = job.copy;
        let failed = if copy {
            tr("图片复制失败", "Could not copy image")
        } else {
            tr("图片保存失败", "Could not save image")
        };
        let result = match job.result.try_recv() {
            Ok(res) => res,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(String::new()),
        };
        self.media_export = None;
        if let Err(reason) = result {
            self.notice = format!("{failed}  {reason}");
            feedback(ctx, failed, true);
        } else {
            let message = if copy {
                tr("已复制图片", "Image copied")
            } else {
                tr("图片已保存", "Image saved")
            };
            feedback(ctx, message, false);
        }
    }

    fn image_command(&mut self, action: ImageAction, path: String) {
        if !crate::media::local_path(&path) {
            feedback(
                &self.ctx,
                tr("本地图片不可用", "Local image unavailable"),
                true,
            );
            return;
        }
        match action {
            ImageAction::Preview => self.chat.media.expanded = Some(path),
            ImageAction::Copy => self.export_pixels(move || crate::media::copy_image(&path), true),
            ImageAction::Save => {
                let name = display_name(&path).to_owned();
                self.file_dialog(
                    FileAction::Save,
                    |d| d.set_file_name(name),
                    move |app, dest| {
                        if dest != Path::new(&path) {
                            app.export_pixels(move || export_image(Path::new(&path), &dest), false);
                        }
                    },
                );
            }
            ImageAction::CopyPath => self.ctx.copy_text(path),
            ImageAction::Reveal => {
                if let Err(error) = std::process::Command::new("explorer.exe")
                    .arg("/select,")
                    .arg(&path)
                    .spawn()
                {
                    self.notice = error.to_string();
                }
            }
        }
    }

    pub(in crate::app) fn media_dialog(&mut self, ctx: &Context) {
        self.finish_export(ctx);
        if let Some((action, path)) = self.chat.media.image_action.take() {
            self.image_command(action, path);
        }
        show_feedback(ctx);
        let Some(path) = self.chat.media.expanded.clone() else {
            return;
        };
        let mut close = false;
        let mut action = None;
        let zoom_id = Id::new(("image-lightbox-zoom", &path));
        let grid_id = Id::new(("image-lightbox-grid", &path));
        let mut zoom = ctx.data(|d| d.get_temp::<f32>(zoom_id)).unwrap_or(1.0_f32);
        let mut grid = ctx.data(|d| d.get_temp::<bool>(grid_id)).unwrap_or(false);
        let mut reset_scroll = false;
        let max_bounds = ctx.content_rect().size() * 0.84;
        let mut bounds = max_bounds;
        let name = display_name(self.chat.media.original(&path)).to_owned();
        let preview = self.chat.media.zoom(ctx, &path);
        if let Preview::Ready { texture, .. } = preview {
            if (zoom - 1.0).abs() < 0.01 {
                let size = texture.size_vec2();
                let scale = ((bounds.y - 78.).max(1.) / size.y).min(2.);
                bounds.x = bounds.x.min((size.x * scale).ceil().max(380.));
            }
        } else {
            bounds.x = bounds.x.min(340.);
        }
        let modal = crate::app::overlay(ctx, preview_id()).show(ctx, |ui| {
            ui.set_width(bounds.x);
            ui.horizontal(|ui| {
                ui.strong(tr("预览", "Preview"));
                if let Preview::Ready { dimensions, .. } = preview {
                    ui.weak(format!("{} × {}", dimensions.0, dimensions.1));
                    ui.separator();
                    if ui.pixel_small_button("−").clicked() {
                        zoom = (zoom / 1.25).max(0.25);
                    }
                    if ui
                        .pixel_selectable_label((zoom - 1.0).abs() < 0.01, tr("适应", "Fit"))
                        .clicked()
                    {
                        zoom = 1.0;
                        reset_scroll = true;
                    }
                    if ui.pixel_small_button("+").clicked() {
                        zoom = (zoom * 1.25).min(8.0);
                    }
                    ui.weak(format!("{:.0}%", zoom * 100.));
                    if ui
                        .pixel_selectable_label(grid, tr("透明底", "Grid"))
                        .clicked()
                    {
                        grid = !grid;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = tool(ui, Icon::X, tr("关闭", "Close")).clicked();
                    if self.media_export.is_some() {
                        ui.spinner();
                    } else {
                        if tool(ui, Icon::Download, tr("图片另存为", "Save image as")).clicked()
                        {
                            action = Some(ImageAction::Save);
                        }
                        if tool(ui, Icon::Copy, tr("复制图片  Ctrl+C", "Copy image  Ctrl+C"))
                            .clicked()
                        {
                            action = Some(ImageAction::Copy);
                        }
                    }
                });
            });
            ui.separator();
            match preview {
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
                    let view_bounds = vec2(bounds.x, (bounds.y - 78.).max(120.));
                    let native = texture.size_vec2();
                    let base_scale = (view_bounds.x / native.x)
                        .min(view_bounds.y / native.y)
                        .min(2.);
                    let draw_size = native * base_scale * zoom;
                    let zoomed = zoom > 1.02
                        || draw_size.x > view_bounds.x + 1.
                        || draw_size.y > view_bounds.y + 1.;
                    if !zoomed {
                        ui.vertical_centered(|ui| {
                            let (rect, response) =
                                ui.allocate_exact_size(draw_size, Sense::click());
                            if grid {
                                crate::app::files::paint_checkerboard(
                                    ui.painter(),
                                    rect,
                                    ui.visuals().dark_mode,
                                );
                            }
                            ui.painter().image(
                                texture.id(),
                                rect,
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                Color32::WHITE,
                            );
                            let response = response
                                .on_hover_cursor(CursorIcon::ZoomOut)
                                .on_hover_text(&name);
                            if response.hovered() {
                                let dy = ui.input(|i| {
                                    if i.modifiers.ctrl || i.modifiers.command {
                                        i.smooth_scroll_delta.y
                                    } else {
                                        0.
                                    }
                                });
                                if dy.abs() > 0.1 {
                                    zoom = (zoom * (1. + dy * 0.0025).clamp(0.75, 1.35))
                                        .clamp(0.25, 8.);
                                }
                            }
                            #[cfg(feature = "ui-smoke")]
                            ctx.data_mut(|d| {
                                d.insert_temp(Id::new("image-probe"), response.rect.center())
                            });
                            if let Some(cmd) = image_menu(&response, true) {
                                action = Some(cmd);
                            } else if response.double_clicked() {
                                zoom = 2.0;
                            } else if response.clicked() {
                                close = true;
                            }
                            ui.weak(format!("{}  ·  {} × {}", name, dimensions.0, dimensions.1));
                        });
                    } else {
                        let mut area = ScrollArea::both()
                            .id_salt(("lightbox-scroll", &path))
                            .auto_shrink([false, false])
                            .max_height(view_bounds.y);
                        if reset_scroll {
                            area = area.scroll_offset(Vec2::ZERO);
                        }
                        area.show(ui, |ui| {
                            let canvas = draw_size.max(view_bounds);
                            let (slot, response) =
                                ui.allocate_exact_size(canvas, Sense::click_and_drag());
                            if response.hovered() {
                                let dy = ui.input(|i| {
                                    if i.modifiers.ctrl || i.modifiers.command {
                                        i.smooth_scroll_delta.y
                                    } else {
                                        0.
                                    }
                                });
                                if dy.abs() > 0.1 {
                                    zoom = (zoom * (1. + dy * 0.0025).clamp(0.75, 1.35))
                                        .clamp(0.25, 8.);
                                }
                                ui.ctx().set_cursor_icon(if response.dragged() {
                                    CursorIcon::Grabbing
                                } else {
                                    CursorIcon::Grab
                                });
                            }
                            if response.dragged() {
                                ui.scroll_with_delta(response.drag_delta());
                            }
                            if response.double_clicked() {
                                zoom = 1.0;
                            }
                            let rect = Rect::from_center_size(slot.center(), draw_size);
                            if grid {
                                crate::app::files::paint_checkerboard(
                                    ui.painter(),
                                    rect,
                                    ui.visuals().dark_mode,
                                );
                            }
                            ui.painter().image(
                                texture.id(),
                                rect,
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                Color32::WHITE,
                            );
                            if let Some(cmd) = image_menu(&response, true) {
                                action = Some(cmd);
                            }
                        });
                    }
                }
            }
        });
        ctx.data_mut(|d| {
            d.insert_temp(zoom_id, zoom);
            d.insert_temp(grid_id, grid);
        });
        if let Some(action) = action {
            self.image_command(action, path);
        }
        if close || modal.should_close() {
            ctx.data_mut(|d| {
                d.remove::<f32>(zoom_id);
                d.remove::<bool>(grid_id);
            });
            self.chat.media.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_consumed_once_and_only_by_the_top_image_modal() {
        let ctx = Context::default();
        let show = |id, events: Vec<Event>| {
            let mut count = 0;
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    count += usize::from(copy_shortcut(ctx));
                    assert!(!copy_shortcut(ctx));
                    crate::app::overlay(ctx, id).show(ctx, |ui| {
                        ui.label("sample");
                    });
                },
            );
            count
        };
        assert_eq!(show(preview_id(), vec![Event::Copy]), 0);
        assert_eq!(show(preview_id(), vec![Event::Copy]), 1);
        assert_eq!(
            show(
                preview_id(),
                vec![
                    Event::Key {
                        key: Key::C,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::CTRL
                    },
                    Event::Copy
                ]
            ),
            1
        );
        let other = Id::new("native-dialog");
        show(other, vec![]);
        show(other, vec![]);
        assert_eq!(show(other, vec![Event::Copy]), 0);
    }

    #[test]
    fn context_menu_dispatches_each_image_action_without_triggering_primary_click() {
        for (action, label) in [
            (ImageAction::Preview, tr("查看大图", "Preview image")),
            (ImageAction::Copy, tr("复制图片", "Copy image")),
            (ImageAction::CopyPath, tr("复制路径", "Copy path")),
            (ImageAction::Save, tr("图片另存为…", "Save image as…")),
            (ImageAction::Reveal, tr("打开所在文件夹", "Show in folder")),
        ] {
            let ctx = Context::default();
            crate::theme::fonts(&ctx);
            ctx.style_mut(|s| s.animation_time = 0.);
            let expanded = matches!(action, ImageAction::Copy | ImageAction::Save);
            let draw = |events| {
                let mut selected = None;
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 420.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            let (_, r) = ui.allocate_exact_size(vec2(380., 300.), Sense::click());
                            if let Some(command) = image_menu(&r, expanded) {
                                selected = Some(command);
                            }
                            assert!(!r.clicked());
                        });
                    },
                );
                (out, selected)
            };
            let pointer = |pos, button, pressed| {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]
            };
            draw(vec![]);
            for pressed in [true, false] {
                draw(pointer(pos2(93., 85.), PointerButton::Secondary, pressed));
            }
            draw(vec![]);
            let out = draw(vec![]).0;
            let location = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(g) if g.galley.text() == label => {
                        Some(g.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing item {label}"));
            draw(pointer(location, PointerButton::Primary, true));
            assert_eq!(
                draw(pointer(location, PointerButton::Primary, false)).1,
                Some(action)
            );
        }
    }
}
