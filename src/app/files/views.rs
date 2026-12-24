//! High-performance native viewers for rich preview formats:
//! Visual (Images/GIF/PDF/Video), Tables (XLSX/ODS/CSV/TSV), Documents & Slides
//! (DOCX/ODT/PPTX/ODP/EPUB/HTML), JSON Tree, Archive Browser, Audio Card, Hex Inspector.
use super::*;
use super::{formats::*, highlight, office};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum FitMode {
    #[default]
    Contain,
    Width,
    Actual,
}

/// Draw a subtle checkerboard pattern behind transparent images / SVGs.
pub(in crate::app) fn paint_checkerboard(p: &Painter, rect: Rect, dark: bool) {
    let cell = 10.0_f32;
    let (c1, c2) = if dark {
        (Color32::from_rgb(30, 34, 40), Color32::from_rgb(42, 47, 55))
    } else {
        (
            Color32::from_rgb(236, 239, 243),
            Color32::from_rgb(218, 223, 230),
        )
    };
    p.rect_filled(rect, 0., c1);
    let cols = (rect.width() / cell).ceil() as usize;
    let rows = (rect.height() / cell).ceil() as usize;
    if cols.saturating_mul(rows) > 12_000 {
        return;
    }
    let mut mesh = Mesh::default();
    for r in 0..rows {
        let y0 = rect.top() + r as f32 * cell;
        let y1 = (y0 + cell).min(rect.bottom());
        for c in (r % 2..cols).step_by(2) {
            let x0 = rect.left() + c as f32 * cell;
            let x1 = (x0 + cell).min(rect.right());
            mesh.add_colored_rect(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), c2);
        }
    }
    p.add(Shape::mesh(mesh));
}

pub(super) fn rotate_color_image(src: &ColorImage, rot: u8) -> ColorImage {
    let [w, h] = src.size;
    match rot % 4 {
        0 => src.clone(),
        1 => {
            let mut out = vec![Color32::TRANSPARENT; w * h];
            for y in 0..h {
                for x in 0..w {
                    out[x * h + (h - 1 - y)] = src.pixels[y * w + x];
                }
            }
            ColorImage {
                size: [h, w],
                source_size: vec2(h as f32, w as f32),
                pixels: out,
            }
        }
        2 => {
            let mut out = vec![Color32::TRANSPARENT; w * h];
            for y in 0..h {
                for x in 0..w {
                    out[(h - 1 - y) * w + (w - 1 - x)] = src.pixels[y * w + x];
                }
            }
            ColorImage {
                size: [w, h],
                source_size: vec2(w as f32, h as f32),
                pixels: out,
            }
        }
        _ => {
            let mut out = vec![Color32::TRANSPARENT; w * h];
            for y in 0..h {
                for x in 0..w {
                    out[(w - 1 - x) * h + y] = src.pixels[y * w + x];
                }
            }
            ColorImage {
                size: [h, w],
                source_size: vec2(h as f32, w as f32),
                pixels: out,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Visual Viewer (Images, Animated GIF, PDF, Video Contact Sheet)
// ---------------------------------------------------------------------------

pub(super) fn show_visual(ui: &mut Ui, v: &mut Visual, name: &str) -> Option<u32> {
    let reduced_motion = ui.style().animation_time == 0.0;

    // Prefetch next PDF page once displayed for 0ms page turns.
    if v.is_pdf
        && v.page + 1 < v.pages
        && let Some(path) = v.pdf_path.clone()
    {
        let tag = Id::new(("pdf-prefetched", name, v.page + 1));
        if ui.data(|d| d.get_temp::<bool>(tag)).is_none() {
            ui.data_mut(|d| d.insert_temp(tag, true));
            prefetch_pdf_page(path, v.page + 1);
        }
    }

    // Animated GIF frame scheduling
    let is_anim = !v.frames.is_empty();
    if is_anim {
        if reduced_motion {
            v.playing = false;
        }
        if v.playing {
            let delay = v.frames[v.frame_idx].2;
            let now = Instant::now();
            match v.last_tick {
                None => {
                    v.last_tick = Some(now);
                    ui.ctx().request_repaint_after(delay);
                }
                Some(prev) => {
                    let elapsed = prev.elapsed();
                    if elapsed >= delay {
                        v.frame_idx = (v.frame_idx + 1) % v.frames.len();
                        v.last_tick = Some(now);
                        ui.ctx().request_repaint_after(v.frames[v.frame_idx].2);
                    } else {
                        ui.ctx().request_repaint_after(delay - elapsed);
                    }
                }
            }
        }
        let frame = &mut v.frames[v.frame_idx];
        if frame.1.is_none()
            && let Some(pixels) = frame.0.as_ref()
        {
            let img = if v.rotation == 0 {
                pixels.clone()
            } else {
                rotate_color_image(pixels, v.rotation)
            };
            frame.1 = Some(ui.ctx().load_texture(
                format!("gif-frame-{}", v.frame_idx),
                img,
                TextureOptions::LINEAR,
            ));
        }
    } else if v.handle.is_none()
        && let Some(pixels) = v.pixels.as_ref()
    {
        let img = if v.rotation == 0 {
            pixels.clone()
        } else {
            rotate_color_image(pixels, v.rotation)
        };
        v.handle = Some(
            ui.ctx()
                .load_texture("file-preview", img, TextureOptions::LINEAR),
        );
    }

    let mut next_page = None;
    let mut reset_scroll = false;

    // Keyboard shortcuts when no text widget holds focus
    let no_text_focus = !ui.ctx().wants_keyboard_input();
    if no_text_focus && ui.is_enabled() {
        ui.input(|i| {
            if v.pages > 1 {
                if (i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp)) && v.page > 0 {
                    next_page = Some(v.page - 1);
                } else if (i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown))
                    && v.page + 1 < v.pages
                {
                    next_page = Some(v.page + 1);
                } else if i.key_pressed(Key::Home) && v.page > 0 {
                    next_page = Some(0);
                } else if i.key_pressed(Key::End) && v.page + 1 < v.pages {
                    next_page = Some(v.pages - 1);
                }
            }
            if i.modifiers.ctrl || i.modifiers.command {
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    v.zoom = (v.zoom * 1.25).min(8.);
                } else if i.key_pressed(Key::Minus) {
                    v.zoom = (v.zoom / 1.25).max(0.2);
                } else if i.key_pressed(Key::Num0) {
                    v.zoom = 1.;
                    v.fit_mode = FitMode::Contain;
                    reset_scroll = true;
                }
            }
        });
    }

    ui.horizontal_wrapped(|ui| {
        if v.pages > 1 {
            if ui
                .add_enabled(
                    v.page > 0,
                    crate::widgets::Button::new(icon(Icon::ChevronLeft, 15.)),
                )
                .on_hover_text(tr("上一页 (← / PageUp)", "Previous page (← / PageUp)"))
                .clicked()
            {
                next_page = Some(v.page.saturating_sub(1));
            }
            let mut page = v.page + 1;
            let edit = ui
                .add(
                    DragValue::new(&mut page)
                        .range(1..=v.pages)
                        .update_while_editing(false),
                )
                .on_hover_text(tr("输入页码", "Go to page"));
            if edit.changed() {
                next_page = Some(page.saturating_sub(1));
            }
            ui.weak(format!("/ {}", v.pages));
            if ui
                .add_enabled(
                    v.page + 1 < v.pages,
                    crate::widgets::Button::new(icon(Icon::ChevronRight, 15.)),
                )
                .on_hover_text(tr("下一页 (→ / PageDown)", "Next page (→ / PageDown)"))
                .clicked()
            {
                next_page = Some(v.page + 1);
            }
            ui.separator();
        }
        if ui.pixel_small_button("−").clicked() {
            v.zoom = (v.zoom / 1.25).max(0.2);
        }
        if ui
            .pixel_selectable_label(
                v.fit_mode == FitMode::Contain && (v.zoom - 1.).abs() < 0.01,
                tr("适应", "Fit"),
            )
            .clicked()
        {
            v.fit_mode = FitMode::Contain;
            v.zoom = 1.;
            reset_scroll = true;
        }
        if ui
            .pixel_selectable_label(
                v.fit_mode == FitMode::Width && (v.zoom - 1.).abs() < 0.01,
                tr("适宽", "Fit width"),
            )
            .clicked()
        {
            v.fit_mode = FitMode::Width;
            v.zoom = 1.;
            reset_scroll = true;
        }
        if !v.is_pdf
            && ui
                .pixel_selectable_label(
                    v.fit_mode == FitMode::Actual && (v.zoom - 1.).abs() < 0.01,
                    "1:1",
                )
                .on_hover_text(tr("原始像素尺寸", "Actual pixels (1:1)"))
                .clicked()
        {
            v.fit_mode = FitMode::Actual;
            v.zoom = 1.;
            reset_scroll = true;
        }
        if ui.pixel_small_button("+").clicked() {
            v.zoom = (v.zoom * 1.25).min(8.);
        }
        ui.weak(format!("{:.0}%", v.zoom * 100.));

        if !v.is_pdf {
            ui.separator();
            if tool(ui, Icon::RotateCw, tr("顺时针旋转 90°", "Rotate 90° CW")).clicked() {
                v.rotate_cw();
                for frame in &mut v.frames {
                    frame.1 = None;
                }
            }
            if v.has_alpha
                && ui
                    .pixel_selectable_label(v.checkerboard, tr("透明底", "Grid"))
                    .clicked()
            {
                v.checkerboard = !v.checkerboard;
            }
        }
        if is_anim {
            ui.separator();
            let label = if v.playing {
                tr("暂停", "Pause")
            } else {
                tr("播放", "Play")
            };
            if ui.pixel_small_button(label).clicked() {
                v.playing = !v.playing;
                v.last_tick = Some(Instant::now());
            }
            ui.weak(format!("{} / {}", v.frame_idx + 1, v.frames.len()));
        }
        if !v.caption.is_empty() {
            ui.separator();
            ui.weak(&v.caption);
        }
    });

    let handle = if is_anim {
        v.frames[v.frame_idx].1.as_ref()
    } else {
        v.handle.as_ref()
    };
    let Some(handle) = handle else {
        return next_page;
    };

    let available = vec2(
        (ui.available_width() - 10.).max(32.),
        ui.available_height().max(32.),
    );
    let native = handle.size_vec2();
    let base_scale = match v.fit_mode {
        FitMode::Contain => (available.x / native.x).min(available.y / native.y).min(1.),
        FitMode::Width => (available.x - 12.).max(32.) / native.x,
        FitMode::Actual => 1.,
    };
    let size = native * base_scale * v.zoom;

    let mut area = ScrollArea::both()
        .id_salt(("visual", name, v.page))
        .auto_shrink([false, false])
        .max_height(available.y);
    if reset_scroll {
        area = area.scroll_offset(Vec2::ZERO);
    }
    area.show(ui, |ui| {
        let canvas = size.max(available);
        let (slot, response) = ui.allocate_exact_size(canvas, Sense::click_and_drag());
        if response.hovered() {
            let scroll_y = ui.input(|i| {
                if i.modifiers.ctrl || i.modifiers.command {
                    i.smooth_scroll_delta.y
                } else {
                    0.
                }
            });
            if scroll_y.abs() > 0.1 {
                let factor = (1.0 + scroll_y * 0.0025).clamp(0.75, 1.35);
                v.zoom = (v.zoom * factor).clamp(0.2, 8.);
            }
        }
        if response.double_clicked() {
            if v.fit_mode == FitMode::Contain && (v.zoom - 1.).abs() < 0.05 {
                v.fit_mode = FitMode::Actual;
                v.zoom = 1.;
            } else {
                v.fit_mode = FitMode::Contain;
                v.zoom = 1.;
            }
        }
        if response.dragged() {
            ui.scroll_with_delta(response.drag_delta());
        }
        if response.hovered() && (size.x > available.x + 1. || size.y > available.y + 1.) {
            ui.ctx().set_cursor_icon(if response.dragged() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            });
        }
        let rect = Rect::from_center_size(slot.center(), size);
        let p = ui.painter();
        p.rect_filled(slot, 2, muted(ui).gamma_multiply(0.055));
        if v.checkerboard {
            paint_checkerboard(p, rect, ui.visuals().dark_mode);
        } else if v.is_pdf {
            p.rect_filled(rect.expand(1.), 0., Color32::WHITE);
        }
        p.image(
            handle.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        p.rect_stroke(rect, 0., line(ui), StrokeKind::Outside);
    });
    next_page
}

// ---------------------------------------------------------------------------
// 2. Native Virtualized Spreadsheet / CSV Table Viewer
// ---------------------------------------------------------------------------

pub(super) fn show_table(ui: &mut Ui, table: &mut office::TableData, name: &str) {
    if table.sheets.is_empty() {
        ui.weak(tr("表格为空", "Empty table"));
        return;
    }
    if table.active >= table.sheets.len() {
        table.active = 0;
    }

    // Sheet switcher tabs (for multi-sheet XLSX / ODS workbooks)
    if table.sheets.len() > 1 {
        ScrollArea::horizontal()
            .id_salt(("sheet-tabs", name))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    for (idx, sheet) in table.sheets.iter().enumerate() {
                        let label = format!("{} ({})", sheet.name, sheet.rows.len());
                        if ui
                            .pixel_selectable_label(table.active == idx, label)
                            .clicked()
                            && table.active != idx
                        {
                            table.active = idx;
                            table.selected = None;
                        }
                    }
                });
            });
    }

    let sheet = &table.sheets[table.active];
    let filter_lower = table.filter.trim().to_ascii_lowercase();

    // Filter & stats bar
    ui.horizontal(|ui| {
        ui.add(
            crate::widgets::TextEdit::singleline(&mut table.filter)
                .hint_text(tr("筛选表格行…", "Filter rows…"))
                .desired_width((ui.available_width() - 190.).clamp(96., 240.))
                .char_limit(128),
        );
        if !table.filter.is_empty() && tool(ui, Icon::X, tr("清除筛选", "Clear filter")).clicked()
        {
            table.filter.clear();
        }
        ui.weak(format!(
            "{} {} × {} {}",
            sheet.rows.len(),
            tr("行", "rows"),
            sheet.headers.len(),
            tr("列", "cols")
        ));
        if sheet.limited {
            ui.colored_label(ui.visuals().warn_fg_color, tr("已截断", "Truncated"));
        }
    });

    // Compute filtered row indices
    let visible_rows: Vec<usize> = if filter_lower.is_empty() {
        (0..sheet.rows.len()).collect()
    } else {
        sheet
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                row.iter()
                    .any(|cell| cell.to_ascii_lowercase().contains(&filter_lower))
                    .then_some(i)
            })
            .collect()
    };

    if !filter_lower.is_empty() {
        ui.weak(format!(
            "{}: {} / {}",
            tr("匹配", "Matched"),
            visible_rows.len(),
            sheet.rows.len()
        ));
    }

    // Reserve space for bottom cell inspector when a cell is selected
    let inspector_h = if table.selected.is_some() { 68. } else { 0. };
    let grid_h = (ui.available_height() - inspector_h - 6.).max(80.);

    // Measure column widths (cached per sheet & font size using first 64 rows)
    let font = TextStyle::Body.resolve(ui.style());
    let mono = TextStyle::Monospace.resolve(ui.style());
    let gutter_w = ((sheet.rows.len().max(99).to_string().len() as f32) * mono.size * 0.65 + 18.)
        .clamp(38., 64.);
    let pad_x = 10.0_f32;
    let col_count = sheet.headers.len();
    let mut col_widths = vec![72.0_f32; col_count];
    for (c, header) in sheet.headers.iter().enumerate() {
        let w = ui
            .painter()
            .layout_no_wrap(short(header, 40), font.clone(), ink(ui))
            .size()
            .x
            + pad_x * 2.
            + 8.;
        col_widths[c] = col_widths[c].max(w.clamp(60., 260.));
    }
    for row in sheet.rows.iter().take(64) {
        for (c, cell) in row.iter().enumerate().take(col_count) {
            let sample = cell.lines().next().unwrap_or("");
            let w = ui
                .painter()
                .layout_no_wrap(short(sample, 42), font.clone(), ink(ui))
                .size()
                .x
                + pad_x * 2.
                + 6.;
            col_widths[c] = col_widths[c].max(w).min(280.);
        }
    }
    let total_w = (gutter_w + col_widths.iter().sum::<f32>()).max(ui.available_width() - 10.);
    let row_h = (ui.text_style_height(&TextStyle::Body) + 10.).max(26.);
    let header_h = if sheet.col_letters {
        row_h + 18.
    } else {
        row_h + 4.
    };

    let bg = ui.visuals().panel_fill;
    let header_bg = bg.lerp_to_gamma(accent(ui), if ui.visuals().dark_mode { 0.13 } else { 0.09 });
    let zebra_bg = bg.lerp_to_gamma(ink(ui), if ui.visuals().dark_mode { 0.035 } else { 0.025 });
    let border_col = line(ui).color;
    let grid_stroke = Stroke::new(1.0_f32, border_col.gamma_multiply(0.7));

    // Shared horizontal scroll wrapping sticky header + virtualized body rows
    ScrollArea::horizontal()
        .id_salt(("table-h", name, table.active))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(total_w);
            ui.spacing_mut().item_spacing.y = 0.;

            // Sticky header row
            let (h_rect, _) = ui.allocate_exact_size(vec2(total_w, header_h), Sense::hover());
            let hp = ui
                .painter()
                .with_clip_rect(h_rect.intersect(ui.clip_rect()));
            hp.rect_filled(h_rect, 0., header_bg);
            hp.hline(h_rect.x_range(), h_rect.top(), grid_stroke);
            hp.hline(
                h_rect.x_range(),
                h_rect.bottom(),
                Stroke::new(1.5_f32, border_col),
            );
            hp.text(
                pos2(h_rect.left() + gutter_w * 0.5, h_rect.center().y),
                Align2::CENTER_CENTER,
                "#",
                FontId::monospace(11.5),
                muted(ui),
            );
            let mut x = h_rect.left() + gutter_w;
            hp.vline(x, h_rect.y_range(), grid_stroke);
            for (c, &w) in col_widths.iter().enumerate() {
                let cell_rect = Rect::from_min_size(pos2(x, h_rect.top()), vec2(w, header_h));
                if sheet.col_letters {
                    hp.text(
                        pos2(cell_rect.center().x, cell_rect.top() + 9.),
                        Align2::CENTER_CENTER,
                        office::col_name(c),
                        FontId::monospace(10.5),
                        accent(ui).gamma_multiply(0.85),
                    );
                }
                let text_y = if sheet.col_letters {
                    cell_rect.top() + 18. + (header_h - 18.) * 0.5
                } else {
                    cell_rect.center().y
                };
                let mut job = text::LayoutJob::simple_singleline(
                    sheet.headers.get(c).cloned().unwrap_or_default(),
                    font.clone(),
                    ink(ui),
                );
                job.wrap = text::TextWrapping::truncate_at_width((w - pad_x * 2.).max(8.));
                let galley = hp.layout_job(job);
                hp.galley(
                    pos2(cell_rect.left() + pad_x, text_y - galley.size().y * 0.5),
                    galley,
                    ink(ui),
                );
                x += w;
                hp.vline(x, h_rect.y_range(), grid_stroke);
            }

            // Virtualized rows body
            let body_h = (grid_h - header_h).max(48.);
            ScrollArea::vertical()
                .id_salt(("table-v", name, table.active, &table.filter))
                .auto_shrink([false, false])
                .max_height(body_h)
                .show_rows(ui, row_h, visible_rows.len(), |ui, range| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    for vis_i in range {
                        let real_row = visible_rows[vis_i];
                        let row = &sheet.rows[real_row];
                        let (r_rect, r_resp) =
                            ui.allocate_exact_size(vec2(total_w, row_h), Sense::click());
                        let hovered_row = r_resp.hovered();
                        let row_selected = table.selected.is_some_and(|(sr, _)| sr == real_row);
                        let p = ui
                            .painter()
                            .with_clip_rect(r_rect.intersect(ui.clip_rect()));
                        let fill = if row_selected {
                            accent(ui).gamma_multiply(0.11)
                        } else if hovered_row {
                            accent(ui).gamma_multiply(0.06)
                        } else if vis_i % 2 == 1 {
                            zebra_bg
                        } else {
                            bg
                        };
                        p.rect_filled(r_rect, 0., fill);
                        p.hline(r_rect.x_range(), r_rect.bottom(), grid_stroke);
                        p.text(
                            pos2(r_rect.left() + gutter_w - 8., r_rect.center().y),
                            Align2::RIGHT_CENTER,
                            (real_row + 1).to_string(),
                            FontId::monospace(11.5),
                            muted(ui),
                        );

                        let mut cx = r_rect.left() + gutter_w;
                        p.vline(cx, r_rect.y_range(), grid_stroke);
                        let click_x = if r_resp.clicked() {
                            r_resp.interact_pointer_pos().map(|pt| pt.x)
                        } else {
                            None
                        };
                        for (c, &w) in col_widths.iter().enumerate() {
                            let c_rect =
                                Rect::from_min_size(pos2(cx, r_rect.top()), vec2(w, row_h));
                            if click_x.is_some_and(|px| px >= c_rect.left() && px < c_rect.right())
                            {
                                table.selected = Some((real_row, c));
                            }
                            if table.selected == Some((real_row, c)) {
                                p.rect_stroke(
                                    c_rect.shrink(1.),
                                    0.,
                                    Stroke::new(1.5_f32, accent(ui)),
                                    StrokeKind::Inside,
                                );
                            }
                            if let Some(raw_val) = row.get(c)
                                && !raw_val.is_empty()
                            {
                                let single = if raw_val.contains('\n') {
                                    raw_val.replace('\n', " ↵ ")
                                } else {
                                    raw_val.clone()
                                };
                                let numeric = sheet.numeric_cols.get(c).copied().unwrap_or(false);
                                let col_font = if numeric { mono.clone() } else { font.clone() };
                                let mut job =
                                    text::LayoutJob::simple_singleline(single, col_font, ink(ui));
                                job.wrap =
                                    text::TextWrapping::truncate_at_width((w - pad_x * 2.).max(8.));
                                let galley = p.layout_job(job);
                                let gx = if numeric {
                                    (c_rect.right() - pad_x - galley.size().x)
                                        .max(c_rect.left() + pad_x)
                                } else {
                                    c_rect.left() + pad_x
                                };
                                p.galley(
                                    pos2(gx, c_rect.center().y - galley.size().y * 0.5),
                                    galley,
                                    ink(ui),
                                );
                            }
                            cx += w;
                            p.vline(cx, r_rect.y_range(), grid_stroke);
                        }
                    }
                });
        });

    // Selected cell inspector bar (shows full untruncated cell value + Copy Cell / Copy Row)
    if let Some((sr, sc)) = table.selected {
        let cell_val = sheet
            .rows
            .get(sr)
            .and_then(|r| r.get(sc))
            .map(String::as_str)
            .unwrap_or("");
        let col_label = if sheet.col_letters {
            format!("{}{}", office::col_name(sc), sr + 2)
        } else {
            let hdr = sheet.headers.get(sc).map(String::as_str).unwrap_or("");
            format!("R{} · {hdr}", sr + 1)
        };
        ui.add_space(4.);
        crate::widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(col_label)
                        .monospace()
                        .strong()
                        .color(accent(ui)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.pixel_small_button(tr("复制整行", "Copy row")).clicked()
                        && let Some(row) = sheet.rows.get(sr)
                    {
                        ui.ctx().copy_text(row.join("\t"));
                    }
                    if ui
                        .pixel_small_button(tr("复制单元格", "Copy cell"))
                        .clicked()
                    {
                        ui.ctx().copy_text(cell_val.to_owned());
                    }
                });
            });
            ScrollArea::vertical()
                .id_salt(("cell-inspect", name, sr, sc))
                .max_height(32.)
                .show(ui, |ui| {
                    ui.add(Label::new(cell_val).wrap().selectable(true));
                });
        });
    }
}

// ---------------------------------------------------------------------------
// 3. Structured Document & Slide Deck Viewer (DOCX/ODT/PPTX/ODP/EPUB/HTML)
// ---------------------------------------------------------------------------

pub(super) fn show_document(ui: &mut Ui, doc: &mut office::DocumentData, name: &str) {
    if doc.sections.is_empty() {
        ui.weak(tr("文档为空", "Empty document"));
        return;
    }
    if doc.active_section >= doc.sections.len() {
        doc.active_section = 0;
    }

    let multi = doc.sections.len() > 1;
    let mut show_all_slides = ui.data(|d| {
        d.get_temp::<bool>(Id::new(("slides-all", name)))
            .unwrap_or(false)
    });

    // Top navigation bar (for slides or multi-chapter EPUB)
    if multi {
        let total = doc.sections.len();
        if doc.slides && !show_all_slides && !ui.ctx().wants_keyboard_input() {
            ui.input(|i| {
                if (i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp))
                    && doc.active_section > 0
                {
                    doc.active_section -= 1;
                } else if (i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown))
                    && doc.active_section + 1 < total
                {
                    doc.active_section += 1;
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    doc.active_section > 0,
                    crate::widgets::Button::new(icon(Icon::ChevronLeft, 14.)),
                )
                .clicked()
            {
                doc.active_section = doc.active_section.saturating_sub(1);
                show_all_slides = false;
            }
            let cur_title = short(&doc.sections[doc.active_section].title, 28);
            ui.pixel_menu_button(
                format!("{} / {}  ·  {cur_title}", doc.active_section + 1, total),
                |ui| {
                    ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                        for (i, sec) in doc.sections.iter().enumerate() {
                            if ui
                                .pixel_selectable_label(
                                    doc.active_section == i,
                                    short(&sec.title, 44),
                                )
                                .clicked()
                            {
                                doc.active_section = i;
                                show_all_slides = false;
                                ui.close();
                            }
                        }
                    });
                },
            );
            if ui
                .add_enabled(
                    doc.active_section + 1 < total,
                    crate::widgets::Button::new(icon(Icon::ChevronRight, 14.)),
                )
                .clicked()
            {
                doc.active_section = (doc.active_section + 1).min(total - 1);
                show_all_slides = false;
            }
            if doc.slides {
                ui.separator();
                if ui
                    .pixel_selectable_label(!show_all_slides, tr("单页", "Single"))
                    .clicked()
                {
                    show_all_slides = false;
                }
                if ui
                    .pixel_selectable_label(show_all_slides, tr("全部", "All"))
                    .clicked()
                {
                    show_all_slides = true;
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(Id::new(("slides-all", name)), show_all_slides));
    }

    let width = (ui.available_width() - 12.).max(64.);
    ScrollArea::vertical()
        .id_salt(("doc-view", name, doc.active_section, show_all_slides))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(width);
            if doc.slides {
                let range = if show_all_slides {
                    0..doc.sections.len()
                } else {
                    doc.active_section..doc.active_section + 1
                };
                let total = doc.sections.len();
                for idx in range {
                    let sec = &mut doc.sections[idx];
                    paint_slide_card(ui, idx + 1, total, sec, width);
                    ui.add_space(10.);
                }
            } else {
                // Header strip for Word / ODT / EPUB / HTML
                if !doc.title.is_empty() {
                    ui.label(RichText::new(&doc.title).heading().strong());
                    if !doc.subtitle.is_empty() {
                        ui.weak(&doc.subtitle);
                    }
                    ui.add_space(4.);
                    ui.separator();
                    ui.add_space(4.);
                }
                let sec = &mut doc.sections[doc.active_section];
                paint_doc_blocks(ui, &mut sec.blocks, width);
            }
        });
}

fn paint_slide_card(
    ui: &mut Ui,
    num: usize,
    total: usize,
    sec: &mut office::DocSection,
    width: f32,
) {
    let layer = ui.painter().add(Shape::Noop);
    let inner_w = (width - 28.).max(64.);
    let out = Frame::NONE
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("SLIDE {num:02} / {total:02}"))
                        .monospace()
                        .size(11.5)
                        .strong()
                        .color(accent(ui)),
                );
            });
            ui.add_space(6.);
            if sec.blocks.is_empty() {
                ui.weak(tr("（空白幻灯片）", "(Empty slide)"));
            } else {
                paint_doc_blocks(ui, &mut sec.blocks, inner_w);
            }
            if let Some(notes) = &sec.notes {
                ui.add_space(8.);
                ui.separator();
                ui.add_space(4.);
                ui.label(
                    RichText::new(tr("演讲者备注", "Speaker notes"))
                        .small()
                        .strong()
                        .color(muted(ui)),
                );
                ui.add(
                    Label::new(RichText::new(notes).small().color(muted(ui)))
                        .wrap()
                        .selectable(true),
                );
            }
        });
    let rect = out.response.rect;
    let fill = ui
        .visuals()
        .panel_fill
        .lerp_to_gamma(ink(ui), if ui.visuals().dark_mode { 0.055 } else { 0.02 });
    let stroke = Stroke::new(1.0_f32, line(ui).color.lerp_to_gamma(accent(ui), 0.25));
    ui.painter()
        .set(layer, pixel::panel_shape(ui.painter(), rect, fill, stroke));
    ui.painter().hline(
        (rect.left() + 2.)..=(rect.right() - 2.),
        rect.top() + 1.5,
        Stroke::new(3.0_f32, accent(ui)),
    );
}

fn paint_doc_blocks(ui: &mut Ui, blocks: &mut [office::DocBlock], width: f32) {
    let body_size = TextStyle::Body.resolve(ui.style()).size;
    for (idx, block) in blocks.iter_mut().enumerate() {
        match block {
            office::DocBlock::Heading { level, text } => {
                ui.add_space(if *level == 1 { 10. } else { 7. });
                let size = match *level {
                    1 => body_size + 6.,
                    2 => body_size + 3.5,
                    3 => body_size + 1.5,
                    _ => body_size + 0.5,
                };
                let resp = ui.add(
                    Label::new(
                        RichText::new(text.as_str())
                            .size(size)
                            .strong()
                            .color(if *level == 1 { accent(ui) } else { ink(ui) }),
                    )
                    .wrap()
                    .selectable(true),
                );
                if *level <= 2 {
                    ui.painter().hline(
                        resp.rect.left()..=(resp.rect.left() + width).min(ui.max_rect().right()),
                        resp.rect.bottom() + 3.,
                        Stroke::new(1.0_f32, line(ui).color.gamma_multiply(0.6)),
                    );
                    ui.add_space(4.);
                }
            }
            office::DocBlock::Paragraph { runs } => {
                let job = build_runs_job(ui, runs, width);
                ui.add(Label::new(job).selectable(true));
                ui.add_space(4.);
            }
            office::DocBlock::ListItem {
                depth,
                bullet,
                runs,
            } => {
                let indent = f32::from(*depth) * 16. + 6.;
                ui.horizontal_top(|ui| {
                    ui.add_space(indent);
                    ui.label(RichText::new(bullet.as_str()).strong().color(accent(ui)));
                    let avail = (width - indent - 22.).max(48.);
                    let job = build_runs_job(ui, runs, avail);
                    ui.add(Label::new(job).selectable(true));
                });
                ui.add_space(2.);
            }
            office::DocBlock::Quote(text) => {
                let start = ui.painter().add(Shape::Noop);
                let out = Frame::NONE
                    .inner_margin(Margin {
                        left: 14,
                        right: 8,
                        top: 5,
                        bottom: 5,
                    })
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(RichText::new(text.as_str()).italics().color(muted(ui)))
                                .wrap()
                                .selectable(true),
                        );
                    });
                ui.painter().set(
                    start,
                    Shape::line_segment(
                        [
                            pos2(out.response.rect.left() + 3., out.response.rect.top() + 2.),
                            pos2(
                                out.response.rect.left() + 3.,
                                out.response.rect.bottom() - 2.,
                            ),
                        ],
                        Stroke::new(3.0_f32, accent(ui)),
                    ),
                );
                ui.add_space(4.);
            }
            office::DocBlock::Code { lang, text } => {
                codex_link::snippet::show(
                    ui,
                    text,
                    codex_link::snippet::Kind::Code((!lang.is_empty()).then_some(lang.as_str())),
                    crate::i18n::english(),
                    false,
                );
                ui.add_space(4.);
            }
            office::DocBlock::Table { rows } => {
                ui.add_space(4.);
                paint_inline_doc_table(ui, rows, width, idx);
                ui.add_space(6.);
            }
            office::DocBlock::Image {
                caption,
                pixels,
                handle,
                size,
            } => {
                if handle.is_none()
                    && let Some(px) = pixels.take()
                {
                    *handle = Some(ui.ctx().load_texture(
                        format!("doc-img-{idx}"),
                        px,
                        TextureOptions::LINEAR,
                    ));
                }
                if let Some(tex) = handle.as_ref() {
                    let nat = tex.size_vec2();
                    let scale = (width / nat.x).min(360. / nat.y).min(1.);
                    let draw = nat * scale;
                    ui.add(Image::new(tex).fit_to_exact_size(draw).corner_radius(4));
                    ui.weak(format!("{caption} ({} × {})", size[0], size[1]));
                    ui.add_space(6.);
                }
            }
            office::DocBlock::Divider => {
                ui.add_space(4.);
                ui.separator();
                ui.add_space(4.);
            }
        }
    }
}

fn build_runs_job(ui: &Ui, runs: &[office::TextRun], max_width: f32) -> text::LayoutJob {
    let body = TextStyle::Body.resolve(ui.style());
    let mono = TextStyle::Monospace.resolve(ui.style());
    let mut job = text::LayoutJob::default();
    job.wrap.max_width = max_width.max(48.);
    for run in runs {
        let mut fmt = if run.code {
            let mut f = TextFormat::simple(mono.clone(), ink(ui).lerp_to_gamma(accent(ui), 0.35));
            f.background = surface(ui).lerp_to_gamma(accent(ui), 0.12);
            f
        } else {
            TextFormat::simple(body.clone(), ink(ui))
        };
        if run.italic {
            fmt.italics = true;
        }
        if run.bold {
            fmt.color = ui.visuals().strong_text_color();
            fmt.font_id.size = (fmt.font_id.size + 0.5).min(24.);
        }
        job.append(&run.text, 0., fmt);
    }
    job
}

fn paint_inline_doc_table(ui: &mut Ui, rows: &[Vec<String>], avail: f32, salt: usize) {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return;
    }
    let font = TextStyle::Body.resolve(ui.style());
    let pad = 8.0_f32;
    let mut widths = vec![56.0_f32; cols];
    for row in rows.iter().take(24) {
        for (c, val) in row.iter().enumerate() {
            let w = ui
                .painter()
                .layout_no_wrap(short(val, 36), font.clone(), ink(ui))
                .size()
                .x
                + pad * 2.
                + 4.;
            widths[c] = widths[c].max(w).min(240.);
        }
    }
    let sum: f32 = widths.iter().sum();
    if sum < avail && sum > 1. {
        let scale = (avail / sum).min(1.25);
        for w in &mut widths {
            *w *= scale;
        }
    }
    let total_w: f32 = widths.iter().sum();
    let bg = ui.visuals().panel_fill.lerp_to_gamma(surface(ui), 0.5);
    let border = line(ui).color;

    let draw = |ui: &mut Ui| {
        let origin = ui.available_rect_before_wrap().min;
        let p = ui.painter().clone();
        let base = p.add(Shape::Noop);
        let mut y = origin.y;
        let line_h = ui.text_style_height(&TextStyle::Body);
        for (r, row) in rows.iter().take(200).enumerate() {
            let header = r == 0;
            let stripe = p.add(Shape::Noop);
            let top = pos2(origin.x, y);
            let mut x = origin.x;
            let mut h = line_h;
            let py = 6.0_f32;
            for (c, &w) in widths.iter().enumerate() {
                let text = row.get(c).map(String::as_str).unwrap_or("");
                let bounds = Rect::from_min_max(
                    pos2(x + pad, y + py),
                    pos2((x + w - pad).max(x + pad + 8.), f32::INFINITY),
                );
                let mut cell = ui.new_child(
                    UiBuilder::new()
                        .max_rect(bounds)
                        .layout(Layout::top_down(Align::Min)),
                );
                let rt = if header {
                    RichText::new(text).strong()
                } else {
                    RichText::new(text)
                };
                cell.add(Label::new(rt).wrap().selectable(true));
                h = h.max(cell.min_rect().height());
                x += w;
            }
            y += h + py * 2.;
            let band = Rect::from_min_max(top, pos2(origin.x + total_w, y));
            if header {
                p.set(
                    stripe,
                    Shape::rect_filled(band, 0., bg.lerp_to_gamma(accent(ui), 0.11)),
                );
            } else if r % 2 == 0 {
                p.set(
                    stripe,
                    Shape::rect_filled(band, 0., bg.lerp_to_gamma(ink(ui), 0.03)),
                );
            }
            if r > 0 {
                p.hline(
                    band.x_range(),
                    band.top(),
                    Stroke::new(1_f32, border.gamma_multiply(0.6)),
                );
            }
        }
        let rect = Rect::from_min_max(origin, pos2(origin.x + total_w, y));
        p.set(base, pixel::panel_shape(&p, rect, bg, Stroke::NONE));
        pixel::panel(&p, rect, Color32::TRANSPARENT, Stroke::new(1_f32, border));
        ui.advance_cursor_after_rect(rect);
    };

    if total_w > avail + 1. {
        ScrollArea::horizontal()
            .id_salt(("doc-tbl", salt))
            .auto_shrink([false, true])
            .show(ui, draw);
    } else {
        draw(ui);
    }
}

// ---------------------------------------------------------------------------
// 4. Interactive JSON / JSONL Tree Viewer
// ---------------------------------------------------------------------------

pub(super) fn show_json(ui: &mut Ui, json: &mut JsonData, name: &str) {
    let mut expand_cmd: Option<bool> = None;
    ui.horizontal_wrapped(|ui| {
        ui.add(
            crate::widgets::TextEdit::singleline(&mut json.filter)
                .hint_text(tr("搜索键或值…", "Filter keys or values…"))
                .desired_width((ui.available_width() - 215.).clamp(96., 220.))
                .char_limit(128),
        );
        if !json.filter.is_empty() && tool(ui, Icon::X, tr("清除", "Clear")).clicked() {
            json.filter.clear();
        }
        if ui.pixel_small_button(tr("展开", "Expand")).clicked() {
            expand_cmd = Some(true);
        }
        if ui.pixel_small_button(tr("折叠", "Collapse")).clicked() {
            expand_cmd = Some(false);
        }
        ui.weak(format!(
            "{} {}",
            json.total_nodes,
            if json.jsonl {
                tr("条记录节点", "nodes (JSONL)")
            } else {
                tr("个节点", "nodes")
            }
        ));
    });

    if let Some(expand) = expand_cmd {
        json.expanded.clear();
        json.expanded.insert("$".to_owned());
        if expand {
            collect_json_paths(&json.root, "$", 0, &mut json.expanded, 1_500);
        }
        json.expand_gen = json.expand_gen.wrapping_add(1);
    }

    let filter = json.filter.trim().to_ascii_lowercase();
    let inspector_h = if json.selected_path.is_empty() {
        0.
    } else {
        64.
    };
    let tree_h = (ui.available_height() - inspector_h - 6.).max(80.);
    let dark = ui.visuals().dark_mode;
    let colors = JsonColors {
        key: if dark {
            Color32::from_rgb(122, 188, 255)
        } else {
            Color32::from_rgb(18, 92, 178)
        },
        str_val: if dark {
            Color32::from_rgb(138, 226, 155)
        } else {
            Color32::from_rgb(22, 122, 62)
        },
        num: if dark {
            Color32::from_rgb(255, 184, 108)
        } else {
            Color32::from_rgb(184, 86, 12)
        },
        kw: if dark {
            Color32::from_rgb(198, 152, 255)
        } else {
            Color32::from_rgb(124, 52, 184)
        },
    };

    let mut budget = 1_500usize;
    ScrollArea::both()
        .id_salt(("json-tree", name, json.expand_gen))
        .auto_shrink([false, false])
        .max_height(tree_h)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let root = json.root.clone();
            paint_json_node(ui, &root, None, "$", 0, &filter, &colors, json, &mut budget);
            if budget == 0 {
                ui.weak(tr(
                    "已达到树节点显示上限，请使用搜索筛选或切换源码视图。",
                    "Node render limit reached. Use filter or switch to Source view.",
                ));
            }
        });

    if !json.selected_path.is_empty() {
        ui.add_space(4.);
        crate::widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&json.selected_path)
                        .monospace()
                        .strong()
                        .color(accent(ui)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.pixel_small_button(tr("复制值", "Copy value")).clicked() {
                        ui.ctx().copy_text(json.selected_value.clone());
                    }
                    if ui.pixel_small_button(tr("复制路径", "Copy path")).clicked() {
                        ui.ctx().copy_text(json.selected_path.clone());
                    }
                });
            });
            ui.add(
                Label::new(RichText::new(short(&json.selected_value, 220)).monospace())
                    .wrap()
                    .selectable(true),
            );
        });
    }
}

struct JsonColors {
    key: Color32,
    str_val: Color32,
    num: Color32,
    kw: Color32,
}

fn collect_json_paths(
    val: &serde_json::Value,
    path: &str,
    depth: usize,
    out: &mut std::collections::HashSet<String>,
    cap: usize,
) {
    if depth >= 6 || out.len() >= cap {
        return;
    }
    match val {
        serde_json::Value::Object(map) => {
            out.insert(path.to_owned());
            for (k, v) in map {
                if out.len() >= cap {
                    break;
                }
                if v.is_object() || v.is_array() {
                    collect_json_paths(v, &format!("{path}.{k}"), depth + 1, out, cap);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            out.insert(path.to_owned());
            for (i, v) in arr.iter().enumerate() {
                if out.len() >= cap {
                    break;
                }
                if v.is_object() || v.is_array() {
                    collect_json_paths(v, &format!("{path}[{i}]"), depth + 1, out, cap);
                }
            }
        }
        _ => {}
    }
}

fn json_matches(val: &serde_json::Value, key: Option<&str>, needle: &str, depth: usize) -> bool {
    if needle.is_empty() || depth > 8 {
        return true;
    }
    if key.is_some_and(|k| k.to_ascii_lowercase().contains(needle)) {
        return true;
    }
    match val {
        serde_json::Value::Null => "null".contains(needle),
        serde_json::Value::Bool(b) => (if *b { "true" } else { "false" }).contains(needle),
        serde_json::Value::Number(n) => n.to_string().contains(needle),
        serde_json::Value::String(s) => s.to_ascii_lowercase().contains(needle),
        serde_json::Value::Array(arr) => arr
            .iter()
            .take(256)
            .any(|v| json_matches(v, None, needle, depth + 1)),
        serde_json::Value::Object(map) => map
            .iter()
            .take(256)
            .any(|(k, v)| json_matches(v, Some(k), needle, depth + 1)),
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_json_node(
    ui: &mut Ui,
    val: &serde_json::Value,
    key: Option<&str>,
    path: &str,
    depth: usize,
    filter: &str,
    colors: &JsonColors,
    state: &mut JsonData,
    budget: &mut usize,
) {
    if *budget == 0 || depth > 16 {
        return;
    }
    if !filter.is_empty() && !json_matches(val, key, filter, 0) {
        return;
    }
    *budget -= 1;

    let indent = depth as f32 * 16.;
    let is_container = matches!(
        val,
        serde_json::Value::Object(_) | serde_json::Value::Array(_)
    );
    let expanded = !filter.is_empty() || state.expanded.contains(path);
    let selected = state.selected_path == path;

    let row = ui.horizontal(|ui| {
        ui.add_space(indent);
        if is_container {
            let arrow = if expanded { "▾" } else { "▸" };
            if ui
                .add(
                    Label::new(RichText::new(arrow).monospace().color(muted(ui)))
                        .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                if state.expanded.contains(path) {
                    state.expanded.remove(path);
                } else {
                    state.expanded.insert(path.to_owned());
                }
            }
        } else {
            ui.add_space(12.);
        }

        if let Some(k) = key {
            let k_resp = ui
                .add(
                    Label::new(
                        RichText::new(format!("\"{k}\""))
                            .monospace()
                            .color(colors.key),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if k_resp.clicked() {
                state.selected_path = path.to_owned();
                state.selected_value = serde_json::to_string_pretty(val).unwrap_or_default();
            }
            ui.label(RichText::new(":").monospace().color(muted(ui)));
        }

        let summary_resp = match val {
            serde_json::Value::Object(map) => ui.add(
                Label::new(
                    RichText::new(format!("{{ {} }}", map.len()))
                        .monospace()
                        .color(muted(ui)),
                )
                .sense(Sense::click()),
            ),
            serde_json::Value::Array(arr) => ui.add(
                Label::new(
                    RichText::new(format!("[ {} ]", arr.len()))
                        .monospace()
                        .color(muted(ui)),
                )
                .sense(Sense::click()),
            ),
            serde_json::Value::String(s) => ui.add(
                Label::new(
                    RichText::new(format!("\"{}\"", short(s, 140)))
                        .monospace()
                        .color(colors.str_val),
                )
                .sense(Sense::click()),
            ),
            serde_json::Value::Number(n) => ui.add(
                Label::new(RichText::new(n.to_string()).monospace().color(colors.num))
                    .sense(Sense::click()),
            ),
            serde_json::Value::Bool(b) => ui.add(
                Label::new(
                    RichText::new(if *b { "true" } else { "false" })
                        .monospace()
                        .color(colors.kw),
                )
                .sense(Sense::click()),
            ),
            serde_json::Value::Null => ui.add(
                Label::new(RichText::new("null").monospace().color(colors.kw))
                    .sense(Sense::click()),
            ),
        };
        if summary_resp.clicked() {
            if is_container {
                if state.expanded.contains(path) {
                    state.expanded.remove(path);
                } else {
                    state.expanded.insert(path.to_owned());
                }
            }
            state.selected_path = path.to_owned();
            state.selected_value = match val {
                serde_json::Value::String(s) => s.clone(),
                other => serde_json::to_string_pretty(other).unwrap_or_default(),
            };
        }
    });
    if selected {
        ui.painter().rect_filled(
            row.response.rect.expand2(vec2(4., 1.)),
            2.,
            accent(ui).gamma_multiply(0.11),
        );
    }

    if is_container && expanded {
        match val {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    if *budget == 0 {
                        break;
                    }
                    let child = format!("{path}.{k}");
                    paint_json_node(
                        ui,
                        v,
                        Some(k),
                        &child,
                        depth + 1,
                        filter,
                        colors,
                        state,
                        budget,
                    );
                }
            }
            serde_json::Value::Array(arr) => {
                for (i, v) in arr.iter().enumerate() {
                    if *budget == 0 {
                        break;
                    }
                    let label = format!("[{i}]");
                    let child = format!("{path}[{i}]");
                    paint_json_node(
                        ui,
                        v,
                        Some(&label),
                        &child,
                        depth + 1,
                        filter,
                        colors,
                        state,
                        budget,
                    );
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Interactive Archive Browser (ZIP/JAR/APK/VSIX/TAR/TAR.GZ)
// ---------------------------------------------------------------------------

pub(super) fn show_archive(ui: &mut Ui, arch: &mut ArchiveData, name: &str) {
    // Summary strip
    let ratio = if arch.total_size > 0
        && arch.total_compressed > 0
        && arch.total_compressed <= arch.total_size
    {
        format!(
            " · -{:.0}%",
            (1.0 - arch.total_compressed as f64 / arch.total_size as f64) * 100.0
        )
    } else {
        String::new()
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&arch.format).strong().color(accent(ui)));
        ui.weak(format!(
            "{} {} · {} {} · {}{ratio}",
            arch.total_files,
            tr("个文件", "files"),
            arch.total_dirs,
            tr("个目录", "folders"),
            format_size(arch.total_size),
        ));
        if arch.limited {
            ui.colored_label(ui.visuals().warn_fg_color, tr("条目已截断", "Truncated"));
        }
    });

    ui.horizontal(|ui| {
        ui.add(
            crate::widgets::TextEdit::singleline(&mut arch.filter)
                .hint_text(tr("按路径筛选归档条目…", "Filter archive entries…"))
                .desired_width((ui.available_width() - 125.).clamp(96., 240.))
                .char_limit(128),
        );
        if !arch.filter.is_empty() && tool(ui, Icon::X, tr("清除", "Clear")).clicked() {
            arch.filter.clear();
        }
        if ui
            .pixel_selectable_label(arch.sort_by_size, tr("按大小", "By size"))
            .clicked()
        {
            arch.sort_by_size = !arch.sort_by_size;
        }
    });

    let filter_lower = arch.filter.trim().to_ascii_lowercase();
    let mut visible: Vec<usize> = arch
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            (filter_lower.is_empty() || e.name.to_ascii_lowercase().contains(&filter_lower))
                .then_some(i)
        })
        .collect();
    if arch.sort_by_size {
        visible.sort_by(|&a, &b| arch.entries[b].size.cmp(&arch.entries[a].size));
    }

    let has_inline = arch.inline.is_some();
    let avail_h = ui.available_height().max(90.);
    let list_h = if has_inline {
        (avail_h * 0.45).max(86.)
    } else {
        avail_h
    };
    let width = (ui.available_width() - 10.).max(80.);
    let row_h = 26.0_f32;
    let mut inspect_target: Option<String> = None;

    ScrollArea::vertical()
        .id_salt(("arch-list", name, &arch.filter, arch.sort_by_size))
        .auto_shrink([false, false])
        .max_height(list_h)
        .show_rows(ui, row_h, visible.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.;
            for i in range {
                let entry = &arch.entries[visible[i]];
                let selected = arch.selected.as_deref() == Some(entry.name.as_str());
                let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
                let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                if selected || resp.hovered() {
                    p.rect_filled(
                        rect,
                        0.,
                        accent(ui).gamma_multiply(if selected { 0.16 } else { 0.07 }),
                    );
                }
                let (tag, tint) = archive_badge(&entry.name, entry.is_dir, ui);
                p.text(
                    pos2(rect.left() + 6., rect.center().y),
                    Align2::LEFT_CENTER,
                    tag,
                    FontId::monospace(10.5),
                    tint,
                );
                let size_w = 78.0_f32;
                let name_x = rect.left() + 46.;
                let mut job = text::LayoutJob::simple_singleline(
                    entry.name.clone(),
                    TextStyle::Body.resolve(ui.style()),
                    if entry.is_dir { muted(ui) } else { ink(ui) },
                );
                job.wrap = text::TextWrapping::truncate_at_width(
                    (rect.right() - size_w - name_x).max(24.),
                );
                let galley = p.layout_job(job);
                p.galley(
                    pos2(name_x, rect.center().y - galley.size().y * 0.5),
                    galley,
                    ink(ui),
                );
                if !entry.is_dir {
                    p.text(
                        pos2(rect.right() - 8., rect.center().y),
                        Align2::RIGHT_CENTER,
                        format_size(entry.size),
                        FontId::monospace(11.5),
                        muted(ui),
                    );
                }
                let tip = if !entry.is_dir && entry.compressed > 0 && entry.compressed < entry.size
                {
                    format!(
                        "{}\n{} → {}",
                        entry.name,
                        format_size(entry.size),
                        format_size(entry.compressed)
                    )
                } else {
                    entry.name.clone()
                };
                let resp = resp.on_hover_text(tip);
                if arch.can_inspect && !entry.is_dir && resp.clicked() {
                    inspect_target = Some(entry.name.clone());
                }
            }
        });

    if let Some(target) = inspect_target {
        arch.selected = Some(target.clone());
        arch.inline = Some(read_zip_entry_inline(&arch.archive_path, &target));
    }

    // Inline preview panel for selected ZIP entry
    if let Some(inline) = &mut arch.inline {
        ui.add_space(6.);
        ui.separator();
        let mut close_inline = false;
        match inline {
            ArchiveInline::Text {
                name: entry_name,
                lang,
                lines,
                states,
                truncated,
            } => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(file_name(entry_name))
                            .strong()
                            .color(accent(ui)),
                    )
                    .on_hover_text(entry_name.as_str());
                    if *truncated {
                        ui.colored_label(ui.visuals().warn_fg_color, tr("已截断", "Truncated"));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::X, tr("关闭内联预览", "Close inline preview")).clicked()
                        {
                            close_inline = true;
                        }
                        if tool(ui, Icon::Copy, tr("复制内容", "Copy text")).clicked() {
                            ui.ctx().copy_text(lines.join("\n"));
                        }
                    });
                });
                let font = TextStyle::Monospace.resolve(ui.style());
                let palette = highlight::Palette::for_ui(ui);
                let line_h = ui.text_style_height(&TextStyle::Monospace).max(16.) + 3.;
                let room = ui.available_height().max(64.);
                ScrollArea::both()
                    .id_salt(("arch-inline-txt", entry_name.as_str()))
                    .auto_shrink([false, false])
                    .max_height(room)
                    .show_rows(ui, line_h, lines.len(), |ui, range| {
                        for r in range {
                            let st = states.get(r).copied().unwrap_or_default();
                            let job = highlight::build_job(
                                *lang,
                                st,
                                &lines[r],
                                0..lines[r].len(),
                                &font,
                                &palette,
                                ("", None),
                            );
                            let galley = ui.painter().layout_job(job);
                            let (rect, _) = ui.allocate_exact_size(
                                vec2((width - 12.).max(galley.size().x + 48.), line_h),
                                Sense::hover(),
                            );
                            ui.painter().text(
                                rect.left_center() + vec2(34., 0.),
                                Align2::RIGHT_CENTER,
                                (r + 1).to_string(),
                                FontId::monospace(11.),
                                muted(ui),
                            );
                            ui.painter()
                                .galley(rect.left_top() + vec2(44., 1.), galley, ink(ui));
                        }
                    });
            }
            ArchiveInline::Image {
                name: entry_name,
                pixels,
                handle,
                orig_size,
            } => {
                if handle.is_none()
                    && let Some(px) = pixels.take()
                {
                    *handle = Some(ui.ctx().load_texture(
                        format!("arch-img-{entry_name}"),
                        px,
                        TextureOptions::LINEAR,
                    ));
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(file_name(entry_name))
                            .strong()
                            .color(accent(ui)),
                    );
                    ui.weak(format!("{} × {}", orig_size[0], orig_size[1]));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::X, tr("关闭", "Close")).clicked() {
                            close_inline = true;
                        }
                    });
                });
                if let Some(tex) = handle.as_ref() {
                    let avail = vec2(
                        ui.available_width().max(48.),
                        ui.available_height().max(48.),
                    );
                    let nat = tex.size_vec2();
                    let scale = (avail.x / nat.x).min(avail.y / nat.y).min(1.);
                    ui.centered_and_justified(|ui| {
                        ui.add(Image::new(tex).fit_to_exact_size(nat * scale));
                    });
                }
            }
            ArchiveInline::Error(err) => {
                ui.horizontal(|ui| {
                    ui.colored_label(ui.visuals().warn_fg_color, err.as_str());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::X, tr("关闭", "Close")).clicked() {
                            close_inline = true;
                        }
                    });
                });
            }
        }
        if close_inline {
            arch.inline = None;
            arch.selected = None;
        }
    } else if arch.can_inspect {
        ui.add_space(4.);
        ui.weak(tr(
            "点击归档内的文本、代码或图片条目即可直接只读预览（不会解压到磁盘）。",
            "Click any text, code, or image entry to inspect read-only without extracting.",
        ));
    }
}

fn archive_badge(name: &str, is_dir: bool, ui: &Ui) -> (&'static str, Color32) {
    if is_dir {
        return ("DIR", Color32::from_rgb(245, 198, 92));
    }
    let dark = ui.visuals().dark_mode;
    let tint = |r, g, b| {
        let c = Color32::from_rgb(r, g, b);
        if dark {
            c
        } else {
            c.lerp_to_gamma(ink(ui), 0.42)
        }
    };
    match crate::media::ext(name).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" => {
            ("IMG", tint(186, 152, 255))
        }
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "cpp" | "h" | "go" | "java" | "kt"
        | "cs" | "sh" | "ps1" | "html" | "css" => ("CODE", tint(84, 207, 239)),
        "json" | "toml" | "yaml" | "yml" | "xml" | "csv" | "tsv" | "ini" => {
            ("DATA", tint(72, 213, 155))
        }
        "md" | "txt" | "pdf" | "docx" | "pptx" | "xlsx" => ("DOC", tint(112, 177, 255)),
        _ => ("FILE", muted(ui)),
    }
}

// ---------------------------------------------------------------------------
// 6. Audio Preview Card + Waveform + Built-in WAV Playback
// ---------------------------------------------------------------------------

pub(super) fn show_audio(ui: &mut Ui, audio: &mut AudioData, name: &str) {
    // Check if playback finished naturally
    if audio.playing
        && let (Some(start), Some(dur)) = (audio.started_at, audio.duration_secs)
    {
        if start.elapsed().as_secs_f64() >= dur + 0.15 {
            audio.playing = false;
            audio.started_at = None;
            audio.player_stop = None;
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }

    let progress = if audio.playing
        && let (Some(start), Some(dur)) = (audio.started_at, audio.duration_secs)
        && dur > 0.
    {
        (start.elapsed().as_secs_f64() / dur).clamp(0., 1.) as f32
    } else {
        0.0
    };

    ui.add_space(12.);
    crate::widgets::card(ui, |ui| {
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(vec2(38., 38.), Sense::hover());
            pixel::panel(
                ui.painter(),
                icon_rect,
                accent(ui).gamma_multiply(0.14),
                Stroke::new(1_f32, accent(ui).gamma_multiply(0.45)),
            );
            ui.painter().text(
                icon_rect.center(),
                Align2::CENTER_CENTER,
                char::from(Icon::Volume2),
                FontId::new(20., FontFamily::Name("icons".into())),
                accent(ui),
            );
            ui.vertical(|ui| {
                let heading = audio.title.as_deref().unwrap_or_else(|| file_name(name));
                ui.label(RichText::new(heading).strong().size(15.5));
                let mut sub = Vec::new();
                if let Some(artist) = &audio.artist {
                    sub.push(artist.clone());
                }
                if let Some(album) = &audio.album {
                    sub.push(album.clone());
                }
                if sub.is_empty() {
                    ui.weak(&audio.format);
                } else {
                    ui.weak(sub.join(" · "));
                }
            });
        });

        ui.add_space(10.);

        // Waveform visualization
        let wave_w = ui.available_width().max(120.);
        let wave_h = 72.0_f32;
        let (rect, _) = ui.allocate_exact_size(vec2(wave_w, wave_h), Sense::hover());
        let p = ui.painter();
        pixel::panel(
            p,
            rect,
            ui.visuals().panel_fill.lerp_to_gamma(ink(ui), 0.04),
            line(ui),
        );
        if !audio.waveform.is_empty() {
            let bars = audio.waveform.len();
            let inner = rect.shrink2(vec2(10., 10.));
            let step = inner.width() / bars as f32;
            let bar_w = (step * 0.62).clamp(2., 8.);
            for (i, &amp) in audio.waveform.iter().enumerate() {
                let frac = i as f32 / bars as f32;
                let bh = (inner.height() * amp).max(3.);
                let cx = inner.left() + (i as f32 + 0.5) * step;
                let col = if audio.playing && frac <= progress {
                    accent(ui)
                } else {
                    accent(ui).gamma_multiply(0.38)
                };
                p.rect_filled(
                    Rect::from_center_size(pos2(cx, inner.center().y), vec2(bar_w, bh)),
                    1.,
                    col,
                );
            }
        } else {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                format!(
                    "{} · {}",
                    audio.format,
                    audio
                        .duration_secs
                        .map_or_else(|| "--:--".into(), format_duration)
                ),
                FontId::monospace(14.),
                muted(ui),
            );
        }

        ui.add_space(10.);

        // Controls + metadata pills
        ui.horizontal_wrapped(|ui| {
            if audio.playable_wav {
                let label = if audio.playing {
                    tr("停止播放", "Stop")
                } else {
                    tr("试听音频", "Play WAV")
                };
                if primary(ui, label).clicked() {
                    if audio.playing {
                        if let Some(tx) = audio.player_stop.take() {
                            let _ = tx.send(());
                        }
                        audio.playing = false;
                        audio.started_at = None;
                    } else {
                        start_wav_playback(audio, ui.ctx());
                    }
                }
                if audio.playing
                    && let (Some(start), Some(dur)) = (audio.started_at, audio.duration_secs)
                {
                    ui.weak(format!(
                        "{} / {}",
                        format_duration(start.elapsed().as_secs_f64().min(dur)),
                        format_duration(dur)
                    ));
                }
            }
            if let Some(dur) = audio.duration_secs {
                meta_pill(ui, tr("时长", "Duration"), &format_duration(dur));
            }
            if let Some(sr) = audio.sample_rate {
                meta_pill(
                    ui,
                    tr("采样率", "Sample rate"),
                    &format!("{:.1} kHz", sr as f64 / 1000.),
                );
            }
            if let Some(ch) = audio.channels {
                let ch_label = match ch {
                    1 => tr("单声道", "Mono").into(),
                    2 => tr("立体声", "Stereo").into(),
                    n => format!("{n} ch"),
                };
                meta_pill(ui, tr("声道", "Channels"), &ch_label);
            }
            if let Some(bps) = audio.bits_per_sample {
                meta_pill(ui, tr("位深", "Depth"), &format!("{bps}-bit"));
            }
            if let Some(br) = audio.bitrate_kbps {
                meta_pill(ui, tr("码率", "Bitrate"), &format!("{br} kbps"));
            }
        });
        if !audio.playable_wav {
            ui.add_space(6.);
            ui.weak(tr(
                "仅 WAV 支持内置直接播放；其他格式可在顶部点击「在资源管理器中定位」后用系统播放器打开。",
                "Built-in playback supports PCM WAV; use Show in Explorer for compressed audio.",
            ));
        }
    });
}

fn meta_pill(ui: &mut Ui, label: &str, value: &str) {
    Frame::NONE
        .fill(surface(ui))
        .stroke(line(ui))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.weak(label);
                ui.label(RichText::new(value).monospace().strong());
            });
        });
}

fn start_wav_playback(audio: &mut AudioData, ctx: &Context) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    if let Some(tx) = audio.player_stop.take() {
        let _ = tx.send(());
    }
    let path = audio.path.clone();
    let duration = audio.duration_secs.unwrap_or(10.).min(300.);
    let (tx, rx) = mpsc::channel::<()>();
    let ctx = ctx.clone();
    audio.player_stop = Some(tx);
    audio.playing = true;
    audio.started_at = Some(Instant::now());
    std::thread::spawn(move || {
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        if bytes.len() > 16 * 1024 * 1024 || bytes.len() < 44 || &bytes[0..4] != b"RIFF" {
            return;
        }
        unsafe {
            if PlaySoundW(
                bytes.as_ptr().cast(),
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            ) == 0
            {
                return;
            }
            let _ = rx.recv_timeout(Duration::from_secs_f64(duration + 0.1));
            PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
        }
        ctx.request_repaint();
    });
}

// ---------------------------------------------------------------------------
// 7. Interactive Color-Coded Hex Inspector
// ---------------------------------------------------------------------------

pub(super) fn show_hex(ui: &mut Ui, hex: &mut HexData, name: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(hex.signature).strong().color(accent(ui)));
        ui.weak(format!(
            "{} / {}",
            format_size(hex.bytes.len() as u64),
            format_size(hex.total_size)
        ));
        if let Some(off) = hex.hovered_offset
            && let Some(&b) = hex.bytes.get(off)
        {
            ui.separator();
            let ch = if b.is_ascii_graphic() { b as char } else { '.' };
            ui.label(
                RichText::new(format!("0x{off:06X} ({off}) · 0x{b:02X} = {b} '{ch}'"))
                    .monospace()
                    .color(accent(ui)),
            );
        }
    });

    let font = TextStyle::Monospace.resolve(ui.style());
    let char_w = ui
        .painter()
        .layout_no_wrap("0".into(), font.clone(), ink(ui))
        .size()
        .x
        .max(6.5);
    let line_h = ui.text_style_height(&TextStyle::Monospace).max(17.) + 3.;
    let total_rows = hex.bytes.len().div_ceil(16);
    let dark = ui.visuals().dark_mode;
    let zero_col = muted(ui).gamma_multiply(0.55);
    let print_col = accent(ui);
    let high_col = if dark {
        Color32::from_rgb(255, 184, 108)
    } else {
        Color32::from_rgb(176, 86, 12)
    };

    let off_w = char_w * 9.5;
    let byte_w = char_w * 2.75;
    let mid_gap = char_w * 1.0;
    let ascii_x_rel = off_w + byte_w * 16. + mid_gap + char_w * 1.8;
    let row_w = (ascii_x_rel + char_w * 17.5).max(ui.available_width() - 12.);
    let room = ui.available_height().max(64.);
    let mut next_hover = None;

    ScrollArea::both()
        .id_salt(("hex-view", name))
        .auto_shrink([false, false])
        .max_height(room)
        .show_rows(ui, line_h, total_rows, |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.;
            for row in range {
                let base = row * 16;
                let end = (base + 16).min(hex.bytes.len());
                let slice = &hex.bytes[base..end];
                let (rect, resp) = ui.allocate_exact_size(vec2(row_w, line_h), Sense::hover());
                let p = ui.painter();
                if row % 2 == 1 {
                    p.rect_filled(rect, 0., ink(ui).gamma_multiply(0.025));
                }
                if let Some(pos) = resp.hover_pos() {
                    let rx = pos.x - rect.left();
                    if rx >= off_w && rx < ascii_x_rel - char_w {
                        let adj = if rx >= off_w + byte_w * 8. + mid_gap {
                            rx - off_w - mid_gap
                        } else {
                            rx - off_w
                        };
                        let col = (adj / byte_w).floor() as isize;
                        if (0..slice.len() as isize).contains(&col) {
                            next_hover = Some(base + col as usize);
                        }
                    } else if rx >= ascii_x_rel {
                        let col = ((rx - ascii_x_rel) / char_w).floor() as isize;
                        if (0..slice.len() as isize).contains(&col) {
                            next_hover = Some(base + col as usize);
                        }
                    }
                }

                // Offset column
                p.text(
                    pos2(rect.left() + 4., rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{base:08X}"),
                    font.clone(),
                    muted(ui),
                );
                p.vline(rect.left() + off_w - char_w * 0.6, rect.y_range(), line(ui));

                // Hex bytes + synchronized ASCII
                for (i, &b) in slice.iter().enumerate() {
                    let bx =
                        rect.left() + off_w + i as f32 * byte_w + if i >= 8 { mid_gap } else { 0. };
                    let ax = rect.left() + ascii_x_rel + i as f32 * char_w;
                    let is_hot = hex.hovered_offset == Some(base + i);
                    let col = if b == 0 {
                        zero_col
                    } else if b.is_ascii_graphic() || b == b' ' {
                        print_col
                    } else if b >= 0x80 {
                        high_col
                    } else {
                        ink(ui)
                    };
                    if is_hot {
                        p.rect_filled(
                            Rect::from_min_size(
                                pos2(bx - 1.5, rect.top() + 1.),
                                vec2(char_w * 2.3, line_h - 2.),
                            ),
                            2.,
                            accent(ui).gamma_multiply(0.28),
                        );
                        p.rect_filled(
                            Rect::from_min_size(
                                pos2(ax - 0.5, rect.top() + 1.),
                                vec2(char_w + 1., line_h - 2.),
                            ),
                            2.,
                            accent(ui).gamma_multiply(0.28),
                        );
                    }
                    p.text(
                        pos2(bx, rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("{b:02X}"),
                        font.clone(),
                        col,
                    );
                    let ch = if b.is_ascii_graphic() { b as char } else { '.' };
                    p.text(
                        pos2(ax, rect.center().y),
                        Align2::LEFT_CENTER,
                        ch.to_string(),
                        font.clone(),
                        if b.is_ascii_graphic() {
                            ink(ui)
                        } else {
                            zero_col
                        },
                    );
                }
                p.vline(
                    rect.left() + ascii_x_rel - char_w * 0.9,
                    rect.y_range(),
                    line(ui),
                );
            }
        });
    hex.hovered_offset = next_hover;
}
