//! Independent sidebar sections. Heights are in logical pixels. A window
//! resize only clamps the rendered height, preserving each preferred height.
use super::*;

const HEADER: f32 = 28.;
const HANDLE: f32 = 7.;
const FOOTER: f32 = 61.;
const ROW: f32 = 33.;

pub(super) struct Sections {
    pub sizes: [u16; 4],
    pub folded: [bool; 4],
    pub save: bool,
    pub drag: bool,
}

impl Sections {
    pub fn new(settings: &Settings) -> Self {
        Self {
            sizes: settings.sidebar_sizes,
            folded: settings.sidebar_folded,
            save: false,
            drag: false,
        }
    }

    pub fn space(&self, ui: &Ui, i: usize, after: usize, reserve: f32) -> f32 {
        let extra = ui.spacing().item_spacing.y * 3.;
        let rows = (i + 1..4)
            .filter(|&next| !(i == 0 && after == 2 && next == 2))
            .take(after)
            .filter(|&next| !self.folded[next])
            .count();
        (ui.available_height()
            - FOOTER
            - reserve
            - (HEADER + HANDLE + extra) * (after + 1) as f32
            - rows as f32 * ROW)
            .max(ROW)
    }

    pub fn panel(
        &mut self,
        ui: &mut Ui,
        i: usize,
        geometry: (f32, f32),
        count: usize,
        tools: impl FnOnce(&mut Ui),
        content: impl FnOnce(&mut Ui),
    ) {
        let (max, default) = geometry;
        let key = ui.id().with(("nav-section", i));
        let name = [
            tr("快捷操作", "Shortcuts"),
            tr("任务", "Tasks"),
            tr("已置顶", "Pinned"),
            tr("项目", "Projects"),
        ][i];
        let tint = if i == 1 && count > 0 {
            status_badge(ui, crate::chat::Outcome::Running).1
        } else {
            accent(ui)
        };
        let expanded = !self.folded[i];
        let progress = ease(ui.ctx().animate_bool(key, expanded));
        ui.horizontal_centered_height(HEADER, |ui| {
            let width = (ui.available_width() - if i == 3 { 65. } else { 0. }).max(25.);
            let (rect, response) = ui.allocate_exact_size(vec2(width, HEADER), Sense::click());
            let p = ui.painter();
            if response.hovered() {
                p.rect_filled(rect, 3, tint.gamma_multiply(0.07));
            }
            let center = rect.left_center() + vec2(10., 0.);
            let rot = emath::Rot2::from_angle(progress * std::f32::consts::FRAC_PI_2);
            p.add(Shape::line(
                [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)]
                    .map(|v| center + rot * v)
                    .to_vec(),
                Stroke::new(1.8_f32, tint),
            ));
            let text = p.text(
                center + vec2(13., 0.),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(14.),
                if expanded { ink(ui) } else { muted(ui) },
            );
            if count > 0 && text.right() + 34. < rect.right() {
                let badge = p.text(
                    text.right_center() + vec2(14., 0.),
                    Align2::LEFT_CENTER,
                    count.to_string(),
                    FontId::monospace(12.),
                    tint,
                );
                p.rect_filled(badge.expand2(vec2(5., 1.)), 3, tint.gamma_multiply(0.095));
            }
            response.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::CollapsingHeader,
                    ui.is_enabled(),
                    expanded,
                    name,
                )
            });
            if response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if expanded {
                    tr("收起", "Collapse")
                } else {
                    tr("展开", "Expand")
                })
                .clicked()
            {
                self.folded[i] = expanded;
                self.save = true;
            }
            if i == 3 {
                ui.with_layout(Layout::right_to_left(Align::Center), tools);
            }
        });

        let height = if self.sizes[i] == 0 {
            default
        } else {
            f32::from(self.sizes[i])
        }
        .clamp(ROW, max);
        if progress > 0. {
            let (rect, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), height * progress),
                Sense::hover(),
            );
            let mut pane = ui.new_child(UiBuilder::new().id_salt(key).max_rect(rect));
            pane.set_clip_rect(rect.intersect(ui.clip_rect()));
            pane.multiply_opacity(progress);
            ScrollArea::vertical()
                .id_salt(key.with("scroll"))
                .min_scrolled_height(0.)
                .max_height(rect.height())
                .auto_shrink([false, false])
                .show(&mut pane, |ui| {
                    ui.set_width(ui.available_width());
                    content(ui);
                });
        }
        let (rect, r) = ui.allocate_exact_size(
            vec2(ui.available_width(), HANDLE),
            if expanded {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            },
        );
        let k = ease(
            ui.ctx()
                .animate_bool(key.with("grip"), expanded && (r.hovered() || r.dragged())),
        );
        let border = line(ui).color.lerp_to_gamma(accent(ui), k * 0.8);
        ui.painter().hline(
            rect.x_range(),
            rect.center().y,
            Stroke::new(1.0_f32, border),
        );
        if expanded {
            ui.painter().rect_filled(
                Rect::from_center_size(rect.center(), vec2(27. + k * 12., 3.)),
                1,
                muted(ui).lerp_to_gamma(accent(ui), k),
            );
            if r.dragged() {
                self.sizes[i] = (height + r.drag_delta().y).clamp(ROW, max).round() as u16;
                self.drag = true;
                ui.ctx().request_repaint();
            }
            if r.drag_stopped() {
                self.save = true;
            }
            if r.double_clicked() {
                self.sizes[i] = 0;
                self.save = true;
            }
            r.on_hover_cursor(CursorIcon::ResizeVertical)
                .on_hover_text(tr(
                    "拖动调整高度 · 双击恢复",
                    "Drag to resize · Double-click to reset",
                ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resizing_and_collapsing_sections_keeps_the_footer_reachable() {
        let ctx = Context::default();
        fonts(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.);
        let mut settings = Settings::default();
        let mut frame = |events: Vec<Event>, h: f32| {
            let mut handle = 0.;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(250., h))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        ui.spacing_mut().item_spacing = vec2(4., 2.);
                        ui.add_space(44.);
                        let mut layout = Sections::new(&settings);
                        for i in 0..4 {
                            let max = layout.space(ui, i, 3 - i, 0.);
                            layout.panel(
                                ui,
                                i,
                                (max, [110., 66., 66., max][i]),
                                2,
                                |_| {},
                                |ui| {
                                    ui.allocate_space(vec2(50., 1200.));
                                },
                            );
                            if i == 1 {
                                handle = ui.next_widget_position().y - 5.;
                            }
                        }
                        settings.sidebar_sizes = layout.sizes;
                        settings.sidebar_folded = layout.folded;
                        assert!(
                            ui.available_height() >= 55.,
                            "remaining {}",
                            ui.available_height()
                        );
                    });
                },
            );
            (
                handle,
                settings.sidebar_sizes[1],
                settings.sidebar_folded[0],
            )
        };
        let (y, _, _) = frame(vec![], 780.);
        let pointer = |y, pressed| Event::PointerButton {
            pos: pos2(86., y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            vec![Event::PointerMoved(pos2(86., y)), pointer(y, true)],
            780.,
        );
        frame(vec![Event::PointerMoved(pos2(86., y + 100.))], 780.);
        let (_, saved, _) = frame(vec![pointer(y + 100., false)], 780.);
        assert!(saved > 66);
        assert_eq!(frame(vec![], 550.).1, saved);
        frame(
            vec![Event::PointerMoved(pos2(86., 60.)), pointer(60., true)],
            550.,
        );
        assert!(frame(vec![pointer(60., false)], 550.).2);
        assert_eq!(frame(vec![], 780.).1, saved);
    }
}
