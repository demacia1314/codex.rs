use super::*;

// Keep layout fixed while the active segment moves, including on high-DPI screens.
pub(in crate::app) fn segments(
    ui: &mut Ui,
    id: &str,
    value: &mut bool,
    labels: [&str; 2],
    underline: bool,
) {
    let size = TextStyle::Button.resolve(ui.style()).size.clamp(13., 18.);
    let font = FontId::proportional(size);
    let captions = labels.map(|s| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::PLACEHOLDER)
    });
    let widths = captions.each_ref().map(|caption| caption.size().x + 31.);
    let w = widths[0] + widths[1];
    let (rect, _) =
        ui.allocate_exact_size(vec2(w, if underline { 38. } else { 34. }), Sense::hover());
    let hit = [
        Rect::from_min_size(rect.min, vec2(widths[0], rect.height())),
        Rect::from_min_max(rect.min + vec2(widths[0], 0.), rect.max),
    ];
    let id = ui.id().with(id);
    let mut hover = [false; 2];
    for (i, r) in hit.into_iter().enumerate() {
        let res = ui
            .interact(r, id.with(i), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        res.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::SelectableLabel,
                ui.is_enabled(),
                *value == (i == 1),
                labels[i],
            )
        });
        if res.clicked() {
            *value = i == 1;
        }
        hover[i] = res.hovered() || res.has_focus();
    }
    if !ui.is_rect_visible(rect) {
        return;
    }
    let phase = ease(ui.ctx().animate_bool(id, *value));
    let track = Rect::from_min_size(
        rect.min + vec2(widths[0] * phase, 0.),
        vec2(
            eframe::egui::lerp(widths[0]..=widths[1], phase),
            rect.height(),
        ),
    );
    if underline {
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - 1., line(ui));
        ui.painter().rect_filled(
            Rect::from_min_size(track.left_bottom() - vec2(0., 3.), vec2(track.width(), 3.)),
            1,
            accent(ui),
        );
    } else {
        crate::widgets::panel(
            ui.painter(),
            rect,
            ui.visuals().panel_fill,
            Stroke::new(1_f32, ink(ui).gamma_multiply(0.28)),
        );
        crate::widgets::panel(
            ui.painter(),
            track,
            accent(ui).gamma_multiply(0.14),
            Stroke::new(1.5_f32, accent(ui).gamma_multiply(0.90)),
        );
    }
    for (i, r) in hit.into_iter().enumerate() {
        if hover[i] {
            ui.painter()
                .rect_filled(r.shrink(2.), 4, ink(ui).gamma_multiply(0.05));
        }
        let color = if *value == (i == 1) {
            if underline { ink(ui) } else { accent(ui) }
        } else {
            muted(ui)
        };
        ui.painter().galley(
            r.center() - captions[i].size() * 0.5 - vec2(0., if underline { 2. } else { 0. }),
            captions[i].clone(),
            color,
        );
    }
}

pub(super) fn switch(ui: &mut Ui, on: &mut bool) {
    let label = tr("启用", "Enabled");
    let font = TextStyle::Button.resolve(ui.style());
    let w = ui
        .painter()
        .layout_no_wrap(label.into(), font.clone(), ink(ui))
        .size()
        .x;
    let (r, mut res) = ui.allocate_exact_size(vec2(48. + w, 32.), Sense::click());
    if res.clicked() {
        *on = !*on;
        res.mark_changed();
    }
    res.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, label));
    let phase = ease(ui.ctx().animate_bool(res.id, *on));
    let track = Rect::from_center_size(r.left_center() + vec2(18., 0.), vec2(36., 20.));
    let tone = if *on { accent(ui) } else { muted(ui) };
    ui.painter().rect(
        track,
        10,
        tone.gamma_multiply(0.12 + phase * 0.16),
        Stroke::new(1.25_f32, tone),
        StrokeKind::Inside,
    );
    ui.painter().circle_filled(
        track.left_center() + vec2(10. + 16. * phase, 0.),
        if res.hovered() { 7.5 } else { 6.5 },
        ink(ui),
    );
    ui.painter()
        .text(r.right_center(), Align2::RIGHT_CENTER, label, font, ink(ui));
    res.on_hover_cursor(CursorIcon::PointingHand);
}

pub(super) fn folders(ui: &mut Ui, providers: &mut Vec<Provider>, editor: &mut Editor) {
    let space = ui.available_width();
    let add_text = tr("+ 添加供应商", "+ Add provider");
    let full = space > 580. || providers.is_empty();
    let add_width = if full {
        if crate::i18n::english() { 144. } else { 126. }
    } else {
        36.
    };
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        let available = (space - add_width - 8.).max(90.);
        ui.allocate_ui_with_layout(
            vec2(available, 46.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ScrollArea::horizontal()
                    .auto_shrink([false, true])
                    .id_salt("provider-strip")
                    .max_width(available)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(46.);
                            for (n, p) in providers.iter().enumerate() {
                                let active = n == editor.index;
                                let full_name = label(p);
                                let name = short(&full_name, 18);
                                let count = if p.enabled {
                                    p.mappings().count().to_string()
                                } else {
                                    tr("关", "Off").into()
                                };
                                let title = format!("{name}  ·  {count}");
                                let font = FontId::proportional(14.5);
                                let caption =
                                    ui.painter()
                                        .layout_no_wrap(title, font, Color32::PLACEHOLDER);
                                let w = caption.size().x + 50.;
                                let (outer, res) =
                                    ui.allocate_exact_size(vec2(w, 45.), Sense::click());
                                if active && editor.reveal_tab {
                                    res.scroll_to_me(Some(Align::Center));
                                    editor.reveal_tab = false;
                                }
                                if !ui.is_rect_visible(outer) {
                                    continue;
                                }
                                let key = ui.id().with(&p.id);
                                let phase = ease(ui.ctx().animate_bool(key, active));
                                let hover = ui.ctx().animate_bool(key.with("hover"), res.hovered());
                                let mut r = outer;
                                r.min.y += 5. - 4. * phase;
                                let frame = if active {
                                    accent(ui)
                                } else {
                                    ink(ui).gamma_multiply(0.22 + 0.24 * hover)
                                };
                                let fill = if active {
                                    accent(ui).gamma_multiply(0.105)
                                } else {
                                    ink(ui).gamma_multiply(0.045 + 0.05 * hover)
                                };
                                ui.painter().rect(
                                    r,
                                    CornerRadius {
                                        nw: 8,
                                        ne: 8,
                                        sw: 0,
                                        se: 0,
                                    },
                                    fill,
                                    Stroke::new(1. + phase, frame),
                                    StrokeKind::Inside,
                                );
                                if active {
                                    ui.painter().hline(
                                        r.x_range().shrink(6.),
                                        r.top() + 2.,
                                        Stroke::new(2_f32, accent(ui)),
                                    );
                                }
                                pixel::paint(
                                    ui,
                                    if active { Art::MintFolder } else { Art::Folder },
                                    r.left_center() + vec2(19., 1.),
                                    22.,
                                    hover,
                                );
                                ui.painter().galley(
                                    r.left_center() + vec2(35., 1. - caption.size().y * 0.5),
                                    caption,
                                    if active {
                                        accent(ui)
                                    } else if p.enabled {
                                        ink(ui)
                                    } else {
                                        muted(ui)
                                    },
                                );
                                if res
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(full_name)
                                    .clicked()
                                {
                                    clicked = Some(n);
                                }
                            }
                        });
                    });
            },
        );
        if ui
            .add(
                crate::widgets::Button::new(if full { add_text } else { "+" })
                    .min_size(vec2(add_width - 4., 32.)),
            )
            .on_hover_text(add_text)
            .clicked()
        {
            clicked = Some(providers.len());
            providers.push(Default::default());
            editor.mappings = false;
        }
    });
    if let Some(i) = clicked {
        editor.index = i;
        editor.reveal_tab = true;
        editor.search.clear();
        editor.reset_scroll = true;
    }
}
