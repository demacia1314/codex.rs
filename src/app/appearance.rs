use super::*;
use codex_theme::{MAX_BYTES, Palette, ThemePack};
use std::{fs::File, io::Read};

fn import(path: &std::path::Path) -> anyhow::Result<ThemePack> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ThemePack::from_json(&bytes)
}

fn export(path: &std::path::Path, theme: &ThemePack) -> anyhow::Result<()> {
    let contents = theme.to_json()?;
    std::fs::write(path, contents)?;
    Ok(())
}

fn scheme(ui: &mut Ui, colors: Palette, dark: bool, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::click());
    let hover = ui.ctx().animate_bool(response.id, response.hovered());
    let painter = ui.painter();
    let preview = rect.shrink(2.0);
    crate::widgets::panel(painter, preview, colors.background.color(), Stroke::NONE);
    let left = preview.left() + preview.width() * 0.23;
    let side = Rect::from_min_max(preview.min, pos2(left, preview.bottom()));
    painter.rect_filled(
        side,
        CornerRadius {
            nw: 0,
            sw: 0,
            ..Default::default()
        },
        colors.sidebar.color(),
    );
    let icon = if dark { Icon::Moon } else { Icon::Sun };
    painter.text(
        side.center() - vec2(0.0, hover * 2.0),
        Align2::CENTER_CENTER,
        char::from(icon),
        FontId::new(21.0, FontFamily::Name("icons".into())),
        colors.accent.color(),
    );
    let base = pos2(left + 14.0, preview.top() + 18.0);
    painter.text(
        base,
        Align2::LEFT_CENTER,
        if dark {
            crate::i18n::text("深色")
        } else {
            crate::i18n::text("浅色")
        },
        FontId::proportional(15.0),
        colors.text.color(),
    );
    let width = preview.right() - base.x - 14.0;
    for (offset, amount, color) in [(35.0, 0.72, colors.muted), (45.0, 0.46, colors.border)] {
        painter.rect_filled(
            Rect::from_min_size(
                pos2(base.x, preview.top() + offset),
                vec2(width * amount, 3.0),
            ),
            2,
            color.color(),
        );
    }
    let input = Rect::from_min_size(pos2(base.x, preview.bottom() - 28.0), vec2(width, 18.0));
    crate::widgets::panel(
        painter,
        input,
        colors.surface.color(),
        Stroke::new(1.0_f32, colors.border.color()),
    );
    painter.circle_filled(
        input.right_center() - vec2(10.0, 0.0),
        4.0,
        colors.accent.color(),
    );
    if selected {
        painter.text(
            preview.right_top() + vec2(-22.0, 18.0),
            Align2::CENTER_CENTER,
            char::from(Icon::Check),
            FontId::new(17.0, FontFamily::Name("icons".into())),
            colors.accent.color(),
        );
    }
    crate::widgets::panel(
        painter,
        preview,
        Color32::TRANSPARENT,
        if selected {
            Stroke::new(1.6_f32, accent(ui))
        } else {
            line(ui)
        },
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

impl App {
    pub(super) fn switch_mode(&mut self) {
        self.settings.dark = if self.page == Page::Settings {
            !self.edit.dark
        } else {
            !self.settings.dark
        };
        self.edit.dark = self.settings.dark;
        self.persist();
        self.ctx.request_repaint();
    }

    pub(super) fn appearance(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(icon(Icon::Palette, 18.0).color(accent(ui)));
            ui.label(crate::i18n::text("外观"));
            ui.separator();
            ui.pixel_selectable_value(
                &mut self.edit.custom_theme,
                false,
                crate::i18n::text("默认"),
            );
            ui.pixel_selectable_value(
                &mut self.edit.custom_theme,
                true,
                crate::i18n::text("自定义"),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::Download, crate::i18n::text("导出双模式主题")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("theme.json")
                        .add_filter(crate::i18n::text("主题"), &["json"])
                        .save_file()
                {
                    let builtin = ThemePack::default();
                    self.notice = match export(
                        &path,
                        if self.edit.custom_theme {
                            &self.edit.theme
                        } else {
                            &builtin
                        },
                    ) {
                        Ok(()) => crate::i18n::text("主题已导出").into(),
                        Err(error) => {
                            if crate::i18n::english() {
                                format!("Export failed · {error}")
                            } else {
                                format!("导出失败：{error}")
                            }
                        }
                    };
                }
                if tool(ui, Icon::Upload, crate::i18n::text("导入双模式主题")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(crate::i18n::text("主题"), &["json"])
                        .pick_file()
                {
                    match import(&path) {
                        Ok(theme) => {
                            self.edit.theme = theme;
                            self.edit.custom_theme = true;
                            self.notice.clear();
                        }
                        Err(error) => {
                            self.notice = if crate::i18n::english() {
                                format!("Import failed · {error}")
                            } else {
                                format!("导入失败：{error}")
                            }
                        }
                    }
                }
                if tool(ui, Icon::Undo2, crate::i18n::text("撤销未保存的外观修改")).clicked()
                {
                    self.edit.dark = self.settings.dark;
                    self.edit.theme = self.settings.theme.clone();
                    self.edit.custom_theme = self.settings.custom_theme;
                    self.edit.reduced_motion = self.settings.reduced_motion;
                }
            });
        });
        let builtin = ThemePack::default();
        let pack = if self.edit.custom_theme {
            &self.edit.theme
        } else {
            &builtin
        };
        ui.columns(2, |columns| {
            for (column, dark) in columns.iter_mut().zip([true, false]) {
                if scheme(column, pack.palette(dark), dark, self.edit.dark == dark).clicked() {
                    self.edit.dark = dark;
                }
            }
        });
        if self.edit.custom_theme {
            let theme = &mut self.edit.theme;
            let dark = self.edit.dark;
            ui.horizontal(|ui| {
                ui.label(crate::i18n::text("主题名"));
                ui.add(
                    crate::widgets::TextEdit::singleline(&mut theme.name)
                        .char_limit(48)
                        .desired_width(175.0),
                );
                if tool(ui, Icon::RotateCcw, crate::i18n::text("重置当前模式的配色")).clicked()
                {
                    if dark {
                        theme.dark = builtin.dark;
                    } else {
                        theme.light = builtin.light;
                    }
                }
            });
            let palette = if dark {
                &mut theme.dark
            } else {
                &mut theme.light
            };
            let columns = if ui.available_width() > 730.0 {
                4
            } else if ui.available_width() > 555.0 {
                3
            } else {
                2
            };
            let width = ui.available_width() / columns as f32;
            Grid::new("palette")
                .num_columns(columns)
                .min_col_width(width - 4.0)
                .spacing(vec2(4.0, 4.0))
                .show(ui, |ui| {
                    let fields = [
                        (crate::i18n::text("背景"), &mut palette.background),
                        (crate::i18n::text("侧栏"), &mut palette.sidebar),
                        (crate::i18n::text("输入区"), &mut palette.surface),
                        (crate::i18n::text("气泡"), &mut palette.bubble),
                        (crate::i18n::text("正文"), &mut palette.text),
                        (crate::i18n::text("次要文字"), &mut palette.muted),
                        (crate::i18n::text("强调色"), &mut palette.accent),
                        (crate::i18n::text("边框"), &mut palette.border),
                        (crate::i18n::text("选区"), &mut palette.selection),
                        (crate::i18n::text("错误"), &mut palette.danger),
                        (crate::i18n::text("终端底色"), &mut palette.terminal),
                        (crate::i18n::text("终端文字"), &mut palette.terminal_text),
                    ];
                    for (index, (title, color)) in fields.into_iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            vec2(width - 6.0, 30.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().interact_size.x = 28.0;
                                crate::widgets::color(ui, &mut color.0);
                                ui.label(RichText::new(title).size(14.0));
                                ui.label(
                                    RichText::new(color.to_string())
                                        .monospace()
                                        .size(12.0)
                                        .color(muted(ui)),
                                );
                            },
                        );
                        if (index + 1) % columns == 0 {
                            ui.end_row();
                        }
                    }
                });
            if let Err(error) = theme.validate() {
                ui.colored_label(ui.visuals().error_fg_color, error.to_string());
            }
        }
        ui.horizontal(|ui| {
            ui.pixel_checkbox(
                &mut self.edit.reduced_motion,
                crate::i18n::text("减少动态效果"),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary(ui, crate::i18n::text("保存外观")).clicked() {
                    let mut updated = self.settings.clone();
                    updated.language = self.edit.language;
                    updated.dark = self.edit.dark;
                    updated.reduced_motion = self.edit.reduced_motion;
                    updated.custom_theme = self.edit.custom_theme;
                    if updated.custom_theme {
                        updated.theme = self.edit.theme.clone();
                    }
                    match updated.save() {
                        Ok(()) => {
                            self.settings = updated;
                            self.notice = crate::i18n::text("外观已保存").into();
                        }
                        Err(error) => self.notice = error.to_string(),
                    }
                }
            });
        });
    }
}
