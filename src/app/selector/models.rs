//! The provider rail is always on the left. Only the popup origin moves when
//! the trigger approaches a screen edge. Both lists share the same baseline.
use super::*;

const EDGE: f32 = 8.;
const FRAME: f32 = 11.; // 10 pt padding and the 1 pt popup border

pub(super) struct Columns {
    screen: Rect,
    pub width: f32,
    rail: f32,
    gutter: f32,
}

impl Columns {
    pub fn new(screen: Rect) -> Self {
        let width = (screen.width() - (FRAME + EDGE) * 2.).clamp(1., 534.);
        let gutter = (width * 0.04).min(22.);
        let rail = (width * 0.365).round().max(126.).min(width * 0.425);
        Self {
            screen,
            width,
            rail,
            gutter,
        }
    }

    pub fn anchor(&self, center: f32) -> f32 {
        let min = self.screen.left() + EDGE;
        let max = (self.screen.right() - self.width - FRAME * 2. - EDGE).max(min);
        (center - FRAME - self.rail * 0.5).clamp(min, max)
    }

    fn stacked(&self, ui: &Ui) -> bool {
        self.width - self.rail - self.gutter < 126. + ui.text_style_height(&TextStyle::Body) * 4.
    }

    pub fn header_height(&self, ui: &Ui) -> f32 {
        let line = ui.text_style_height(&TextStyle::Body).ceil();
        let title = if self.stacked(ui) { line + 5. } else { 0. };
        title + line + 12. + 9.
    }

    pub fn draw_headers(&self, ui: &Ui, rect: Rect) -> (Rect, Rect, Rect) {
        let baseline = rect.top() + self.header_height(ui);
        let left = rect.with_max_x(rect.left() + self.rail);
        let right = rect.with_min_x(left.right() + self.gutter);
        let divider = (left.right() + right.left()) * 0.5;
        ui.painter().vline(divider, rect.y_range(), line(ui));
        let stacked = self.stacked(ui);
        let line = ui.text_style_height(&TextStyle::Body).ceil();
        let y = rect.top() + line * 0.5 + if stacked { 0. } else { 6. };
        let title = |column: Rect, name: &str, tone: Color32| {
            let p = ui.painter().with_clip_rect(column);
            let x = column.left();
            p.rect_filled(
                Rect::from_center_size(pos2(x + 2., y), vec2(4., 14.)),
                0,
                tone,
            );
            let text = label(ui, name, column.width() - 10.);
            let end = x + 10. + text.size().x;
            p.galley(pos2(x + 10., y - text.size().y * 0.5), text, tone);
            end
        };
        title(left, tr("供应商", "Providers"), accent(ui));
        let end = title(right, tr("模型", "Models"), color(ui, 1));
        let filter = if stacked {
            right.with_min_y(rect.top() + line + 5.)
        } else {
            right.with_min_x(end + 10.)
        }
        .with_max_y(baseline - 9.);
        (
            left.with_min_y(baseline),
            right.with_min_y(baseline),
            filter,
        )
    }
}

pub(super) fn filter(ui: &mut Ui, rect: Rect, value: &mut String) -> Response {
    let mut area = ui.new_child(UiBuilder::new().id_salt("model-filter").max_rect(rect));
    area.shrink_clip_rect(rect.expand(1.));
    let edit = crate::widgets::TextEdit::singleline(value)
        .hint_text(if rect.width() < 146. {
            tr("筛选", "Filter")
        } else {
            tr("搜索模型", "Filter models")
        })
        .desired_width((rect.width() - 20.).max(1.))
        .submit_on_enter(ui.ctx());
    area.add(edit)
}

#[test]
fn providers_stay_left_and_align_with_the_trigger_until_an_edge_clamps_the_panel() {
    for w in [300., 410., 470., 790., 1240.] {
        let screen = Rect::from_min_size(pos2(47., 28.), vec2(w, 520.));
        let columns = Columns::new(screen);
        let min = screen.left() + EDGE;
        let max = screen.right() - EDGE - columns.width - FRAME * 2.;
        for trigger in [
            screen.left(),
            screen.center().x,
            screen.left() + w * 0.76,
            screen.right(),
        ] {
            let start = columns.anchor(trigger);
            assert!(start >= min && start <= max + 0.01);
            let desired = trigger - FRAME - columns.rail * 0.5;
            assert!((start - desired.clamp(min, max)).abs() < 0.01);
        }
        assert!(columns.rail > 100.);
        assert!(columns.width - columns.rail - columns.gutter > columns.rail);
    }
}

#[tokio::test]
async fn right_edge_hover_filter_and_short_lists_leave_both_columns_and_footer_in_place() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut provider = crate::config::Provider {
        name: "A particularly long provider name".into(),
        ..Default::default()
    };
    provider.sync_models(&["only-model".into()]);
    let id = provider.id.clone();
    app.settings.providers = vec![provider];
    app.edit.providers.clone_from(&app.settings.providers);
    app.cache_models.clear();
    app.chat.pool = false;
    app.chat.models = (0..33).map(|n| format!("model-{n}")).collect();
    for width in [342., 470., 1150.] {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, 510.));
        let frame = |app: &mut App, events| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                            app.model_picker(ui, false)
                        });
                    });
                },
            );
        };
        let click = |app: &mut App, pos| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            pressed,
                            button: PointerButton::Primary,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        let geometry = || {
            ctx.data(|d| {
                let (left, right, filter) = d
                    .get_temp::<(Rect, Rect, Rect)>(Id::new("model-panes"))
                    .unwrap();
                let footer = d.get_temp::<Rect>(Id::new("model-footer")).unwrap();
                (left, right, filter, footer)
            })
        };
        for _ in 0..3 {
            frame(&mut app, vec![])
        }
        let (pos, popup) = ctx.data(|d| d.get_temp::<(Pos2, Id)>(Id::new("model-picker")).unwrap());
        click(&mut app, pos);
        for _ in 0..4 {
            frame(&mut app, vec![]);
        }
        assert!(Popup::is_id_open(&ctx, popup));
        let original = geometry();
        let (left, right, filter, footer) = original;
        assert!(left.right() < right.left() && left.y_range() == right.y_range());
        assert!(screen.contains_rect(left) && screen.contains_rect(right));
        assert!(
            filter.left() >= right.left() - 1.
                && filter.right() <= right.right() + 1.
                && filter.bottom() < right.top(),
            "{filter:?} / {right:?}"
        );
        assert!(footer.top() > right.bottom() && footer.bottom() < pos.y);
        let custom = ctx.data(|d| {
            d.get_temp::<Rect>(Id::new(("provider-row", &id)))
                .unwrap()
                .center()
        });
        assert!(left.contains(custom));
        // Simulate a deliberate hover without any sleeps, then cross the
        // divider and verify that it does not fall back to the other provider.
        frame(&mut app, vec![Event::PointerMoved(custom)]);
        let pending = app.picker.hovering.as_mut().unwrap();
        pending.1 -= std::time::Duration::from_millis(150);
        frame(&mut app, vec![]);
        assert_eq!(app.picker.provider, id);
        for at in [
            left.right_center().lerp(right.left_center(), 0.5),
            right.center(),
        ] {
            frame(&mut app, vec![Event::PointerMoved(at)]);
            assert_eq!(app.picker.provider, id);
            assert_eq!(geometry(), original);
        }
        click(&mut app, filter.center());
        frame(&mut app, vec![Event::Text("no matches".into())]);
        assert_eq!(app.picker.search, "no matches");
        assert_eq!(geometry(), original);
        click(&mut app, pos2(2., 2.));
        assert!(!Popup::is_id_open(&ctx, popup));
    }
}
