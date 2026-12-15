//! Replies belong to one exact item. They never borrow the composer or bind
//! a free-form list, a permission request or a different turn to a send.
use super::*;

#[derive(Clone, Default)]
struct State {
    multi: bool,
    folded: bool,
    filtering: bool,
    query: String,
    selected: u32,
    groups: Vec<Option<usize>>,
}

pub(super) fn single_only(q: &V) -> bool {
    if let Some(flag) = q["multiple"]
        .as_bool()
        .or_else(|| q["multiSelect"].as_bool())
    {
        return !flag;
    }
    let s = txt(&q["title"]).to_ascii_lowercase();
    [
        "单选",
        "只选一",
        "选一项",
        "选择一个",
        "only one",
        "choose one",
        "pick one",
        "select one",
    ]
    .iter()
    .any(|p| s.contains(p))
}

fn many(q: &V) -> bool {
    q["multiple"]
        .as_bool()
        .or_else(|| q["multiSelect"].as_bool())
        .unwrap_or_else(|| {
            let s = txt(&q["title"]).to_ascii_lowercase();
            [
                "多选",
                "哪些",
                "哪几",
                "select all that apply",
                "choose multiple",
                "select multiple",
                "choose any",
                "pick any",
            ]
            .iter()
            .any(|v| s.contains(v))
        })
}

fn symbol(caption: &str, index: usize) -> Art {
    let lower = caption[..caption.floor_char_boundary(160)].to_ascii_lowercase();
    for (icon, words) in [
        (
            Art::Bug,
            &["错误", "报错", "故障", "bug", "error", "failure"][..],
        ),
        (
            Art::Graph,
            &[
                "性能",
                "速度",
                "耗时",
                "指标",
                "统计",
                "performance",
                "benchmark",
                "metrics",
            ],
        ),
        (
            Art::Diff,
            &["对比", "改动", "差异", "变更", "diff", "change", "compare"],
        ),
        (Art::Flask, &["测试", "实验", "test", "trial"]),
        (
            Art::Clipboard,
            &[
                "检查", "记录", "报告", "清单", "日志", "check", "report", "log",
            ],
        ),
        (
            Art::Folder,
            &["文件", "目录", "项目", "folder", "file", "project"],
        ),
        (
            Art::Idea,
            &[
                "建议",
                "方案",
                "后续",
                "下一步",
                "idea",
                "suggest",
                "next step",
                "recommend",
            ],
        ),
        (
            Art::Terminal,
            &[
                "结果", "运行", "命令", "终端", "输出", "command", "result", "output", "run",
            ],
        ),
        (
            Art::Shield,
            &[
                "安全", "权限", "允许", "授权", "security", "allow", "access",
            ],
        ),
        (
            Art::Globe,
            &["网络", "网页", "联网", "浏览", "website", "network"],
        ),
        (
            Art::Phone,
            &["手机", "移动", "安卓", "mobile", "android", "iphone"],
        ),
        (Art::Monitor, &["电脑", "桌面", "desktop", "windows"]),
        (Art::Write, &["编辑", "修改", "文字", "edit", "text"]),
        (
            Art::Clock,
            &["稍后", "时间", "暂时", "现在不", "later", "time"],
        ),
    ] {
        if words.iter().any(|p| lower.contains(p)) {
            return icon;
        }
    }
    [
        Art::Chat,
        Art::Star,
        Art::Plugin,
        Art::Idea,
        Art::Chip,
        Art::Write,
    ][index % 6]
}

#[derive(Clone, Copy)]
struct Palette {
    face: Color32,
    ink: Color32,
    sub: Color32,
    edge: Color32,
    rule: Color32,
    mint: Color32,
    button: Color32,
    on: Color32,
}
impl Palette {
    fn new(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            Self {
                face: rgb(16, 18, 19),
                ink: rgb(242, 245, 245),
                sub: rgb(181, 189, 190),
                edge: rgb(91, 102, 105),
                rule: rgb(54, 60, 63),
                mint: rgb(87, 248, 176),
                button: rgb(79, 249, 175),
                on: rgb(4, 30, 22),
            }
        } else {
            Self {
                face: rgb(250, 252, 253),
                ink: rgb(24, 33, 40),
                sub: rgb(75, 90, 103),
                edge: rgb(146, 163, 173),
                rule: rgb(204, 217, 223),
                mint: rgb(0, 111, 81),
                button: rgb(0, 111, 81),
                on: Color32::WHITE,
            }
        }
    }
}

fn hit(ui: &Ui, r: Rect, id: Id, name: &str, selected: Option<bool>) -> Response {
    let res = ui
        .interact(r, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| {
        if let Some(checked) = selected {
            WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), checked, name)
        } else {
            WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name)
        }
    });
    res
}

fn button(ui: &Ui, r: Rect, id: Id, name: &str, c: Palette, primary: bool, enabled: bool) -> bool {
    let res = enabled.then(|| hit(ui, r, id, name, None));
    let hot = res.as_ref().is_some_and(|r| r.hovered() || r.has_focus());
    if ui.is_rect_visible(r) {
        let p = ui.painter();
        let down = res.as_ref().is_some_and(|a| a.is_pointer_button_down_on());
        if primary || hot {
            let fill = if !enabled {
                c.rule
            } else if primary {
                c.button.lerp_to_gamma(
                    c.ink,
                    if down {
                        0.32
                    } else if hot {
                        0.18
                    } else {
                        0.
                    },
                )
            } else {
                c.face.lerp_to_gamma(c.mint, if down { 0.18 } else { 0.09 })
            };
            panel(p, r.shrink2(vec2(1., 5.)), fill, Stroke::NONE);
        }
        let ink = if !enabled {
            c.sub
        } else if primary {
            c.on
        } else if hot {
            c.mint
        } else {
            c.ink
        };
        let center = r.center() - vec2(if primary && r.width() >= 76. { 8. } else { 0. }, 0.);
        p.text(
            center,
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(15.),
            ink,
        );
        if primary && r.width() >= 76. {
            let end = r.right_center() - vec2(15., 3.);
            p.add(Shape::line(
                vec![end, end + vec2(0., 6.), end + vec2(-10., 6.)],
                Stroke::new(1.6_f32, ink),
            ));
            p.add(Shape::line(
                vec![
                    end + vec2(-6., 2.),
                    end + vec2(-10., 6.),
                    end + vec2(-6., 10.),
                ],
                Stroke::new(1.6_f32, ink),
            ));
        }
    }
    enabled && res.is_some_and(|r| r.clicked())
}

fn chevron(ui: &Ui, r: Rect, id: Id, text: &str, folded: bool, c: Palette) -> bool {
    let res = hit(ui, r, id, text, None);
    let ink = if res.hovered() || res.has_focus() {
        c.mint
    } else {
        c.ink
    };
    let show = r.width() >= 55.;
    let t = r.left_center() + vec2(if show { 13. } else { r.width() / 2. }, 0.);
    let y = if folded { -2.5 } else { 2.5 };
    ui.painter().add(Shape::line(
        vec![t + vec2(-5., y), t - vec2(0., y), t + vec2(5., y)],
        Stroke::new(1.8_f32, ink),
    ));
    if show {
        ui.painter().text(
            t + vec2(14., 0.),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(15.),
            ink,
        );
    }
    res.on_hover_text(text).clicked()
}

fn separator(p: &Painter, rect: Rect, c: Palette) {
    p.hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, c.rule));
}

fn checkmark(p: &Painter, center: Pos2, chosen: bool, hot: bool, c: Palette) {
    let r = Rect::from_center_size(center, Vec2::splat(17.));
    if chosen {
        p.rect_filled(r, 2, c.button);
        p.add(Shape::line(
            vec![
                center + vec2(-4.5, 0.),
                center + vec2(-1., 3.5),
                center + vec2(5., -3.),
            ],
            Stroke::new(2.3_f32, c.on),
        ));
    } else {
        p.rect_stroke(
            r,
            2,
            Stroke::new(1.6_f32, if hot { c.mint } else { c.sub }),
            StrokeKind::Inside,
        );
    }
}

pub struct Choices {
    pub touch: bool,
    pub en: bool,
    pub height: f32,
    pub allow_multi: bool,
    pub search: Option<(Id, String)>,
}
impl Choices {
    pub fn new(touch: bool, en: bool, height: f32, allow_multi: bool) -> Self {
        Self {
            touch,
            en,
            height,
            allow_multi,
            search: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, scope: impl Hash, questions: &V) -> Option<Vec<usize>> {
        let groups = array(questions);
        if !valid(groups) || groups.iter().any(|q| array(&q["options"]).is_empty()) {
            return None;
        }
        let source = Id::new(("choice-panel", scope, questions, self.allow_multi));
        let first = &groups[0];
        let single = groups.len() == 1;
        let total = array(&first["options"]).len();
        let allow = single && self.allow_multi && total > 1 && !single_only(first);
        let mut state = ui
            .data(|d| d.get_temp::<State>(source))
            .unwrap_or_else(|| State {
                multi: allow && many(first),
                groups: vec![None; groups.len()],
                ..Default::default()
            });
        if let Some(query) = ui.data_mut(|d| d.remove_temp::<String>(source.with("search-result")))
        {
            state.query = query;
        }
        let c = Palette::new(ui.visuals().dark_mode);
        let mut answer = None;
        let l = |zh, en| tr(self.en, zh, en);
        let filter = single && total > 3;
        let scroll = source.with("list");
        let width = ui.available_width().floor();
        let compact = width < 520.;
        let font = if self.touch || compact { 15. } else { 17. };
        let gap = if compact { 7. } else { 13. };
        let frame = ui.painter().add(Shape::Noop);
        let mut clear_scroll = false;
        let response = ui
            .push_id(source, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.set_width(width);
                // Measure against the host cap, not last frame's collapsed height.
                // Otherwise a folded panel can never grow back to fit its rows.
                ui.set_max_height(self.height);
                let locked = state.multi;
                let right = if state.folded {
                    42.
                } else if locked {
                    if self.en { 83. } else { 57. }
                } else if allow {
                    if self.en { 109. } else { 54. }
                } else {
                    0.
                };
                let search_w = if !filter || state.folded {
                    0.
                } else if self.touch || compact {
                    43.
                } else {
                    (width * 0.31).clamp(145., 238.)
                };
                let hide_text = compact && width < 315.;
                let space = if state.folded || locked { 0. } else { 36. };
                let command = if hide_text && !locked && !state.folded {
                    0.
                } else {
                    right
                };
                let caption = if single {
                    txt(&first["title"])
                } else {
                    l("回答问题", "Questions")
                };
                let name = ui.painter().layout(
                    caption.into(),
                    FontId::proportional(if compact { 16. } else { 19. }),
                    c.ink,
                    (width
                        - gap * 2.
                        - command
                        - search_w
                        - space
                        - if compact { 34. } else { 47. })
                    .max(45.),
                );
                let header_h = (name.size().y + 16.).max(if compact { 46. } else { 51. });
                let (header, _) = ui.allocate_exact_size(vec2(width, header_h), Sense::hover());
                let inner = header.shrink2(vec2(gap, 0.));
                let icon = if compact { 25. } else { 31. };
                paint(
                    ui,
                    Art::Guide,
                    inner.left_center() + vec2(icon * 0.5, 0.),
                    icon,
                    0.,
                );
                ui.painter().galley(
                    inner.left_center()
                        + vec2(icon + if compact { 7. } else { 12. }, -name.size().y * 0.5),
                    name,
                    c.ink,
                );
                let end = inner.right();
                let control = |x: f32, w: f32| {
                    Rect::from_center_size(
                        pos2(end - x - w / 2., header.center().y),
                        vec2(w, header.height().min(46.)),
                    )
                };
                if state.folded || !locked {
                    let r = control(0., if state.folded { 42. } else { space });
                    if chevron(
                        ui,
                        r,
                        source.with("fold"),
                        if state.folded {
                            l("展开", "Expand")
                        } else {
                            l("收起", "Collapse")
                        },
                        state.folded,
                        c,
                    ) {
                        state.folded = !state.folded;
                        ui.ctx().request_repaint();
                    }
                }
                if state.folded {
                    return;
                }
                let mut all = false;
                if command > 0. {
                    if locked {
                        all = button(
                            ui,
                            control(0., command),
                            source.with("all"),
                            l("全选", "Select all"),
                            c,
                            false,
                            true,
                        );
                    } else if button(
                        ui,
                        control(space, command),
                        source.with("multi"),
                        l("多选", "Multi-select"),
                        c,
                        false,
                        true,
                    ) {
                        state.multi = true;
                    }
                }
                if filter {
                    let r = control(space + command, search_w);
                    let hint = l("筛选选项", "Filter options");
                    if self.touch || compact {
                        let res = hit(ui, r, source.with("filter"), hint, None);
                        paint(ui, Art::Search, r.center(), 20., 0.);
                        if !state.query.is_empty() {
                            ui.painter()
                                .circle_filled(r.center() + vec2(9., -9.), 3., c.mint);
                        }
                        if res.clicked() {
                            if self.touch {
                                self.search =
                                    Some((source.with("search-result"), state.query.clone()));
                            } else {
                                state.filtering = !state.filtering;
                            }
                        }
                        res.on_hover_text(hint);
                    } else {
                        let r = r.shrink2(vec2(7., 7.));
                        panel(ui.painter(), r, c.face, Stroke::new(1_f32, c.edge));
                        paint(ui, Art::Search, r.left_center() + vec2(16., 0.), 18., 0.);
                        let text = TextEdit::singleline(&mut state.query)
                            .frame(false)
                            .char_limit(64)
                            .hint_text(hint)
                            .id(source.with("search"));
                        clear_scroll = ui
                            .put(r.shrink2(vec2(4., 3.)).with_min_x(r.left() + 31.), text)
                            .changed();
                    }
                }
                separator(ui.painter(), header.shrink2(vec2(1., 0.)), c);
                let mut controls = header.height();
                if filter && compact && (state.filtering || !state.query.is_empty()) {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 40.), Sense::hover());
                    let bar = r.shrink2(vec2(8., 1.));
                    if self.touch {
                        let res = hit(
                            ui,
                            bar.with_max_x(bar.right() - 50.),
                            source.with("term"),
                            &state.query,
                            None,
                        );
                        ui.painter().text(
                            bar.left_center(),
                            Align2::LEFT_CENTER,
                            format!("{}…", state.query.chars().take(12).collect::<String>()),
                            FontId::proportional(14.),
                            c.sub,
                        );
                        if res.clicked() {
                            self.search = Some((source.with("search-result"), state.query.clone()));
                        }
                    } else {
                        clear_scroll = ui
                            .put(
                                bar.with_max_x(bar.right() - 50.),
                                TextEdit::singleline(&mut state.query)
                                    .char_limit(64)
                                    .hint_text(l("筛选选项", "Filter options")),
                            )
                            .changed();
                    }
                    if button(
                        ui,
                        bar.with_min_x(bar.right() - 49.),
                        source.with("clear-search"),
                        l("清空", "Clear"),
                        c,
                        false,
                        true,
                    ) {
                        state.query.clear();
                        state.filtering = false;
                        clear_scroll = true;
                    }
                    controls += r.height();
                }
                if state.multi {
                    controls += if compact { 46. } else { 51. };
                }
                let room = (self.height - controls - 2.).max(48.);
                let mut list = ScrollArea::vertical()
                    .id_salt(scroll)
                    .max_height(room)
                    .min_scrolled_height(42.)
                    .auto_shrink([false, true]);
                if clear_scroll {
                    list = list.vertical_scroll_offset(0.);
                }
                list.show(ui, |ui| {
                    ui.add_space(if compact { 4. } else { 8. });
                    let query = state.query.trim().to_lowercase();
                    for (i, q) in groups.iter().enumerate() {
                        let options = array(&q["options"]);
                        let inset = if compact { 5. } else { 14. };
                        if !single {
                            let title = ui.painter().layout(
                                format!("{}. {}", i + 1, txt(&q["title"])),
                                FontId::proportional(15.),
                                c.sub,
                                (ui.available_width() - inset * 2.).max(20.),
                            );
                            let (r, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), title.size().y + 13.),
                                Sense::hover(),
                            );
                            ui.painter().galley(r.min + vec2(inset, 7.), title, c.sub);
                        }
                        let shown: Vec<usize> = options
                            .iter()
                            .enumerate()
                            .filter_map(|(j, value)| {
                                (query.is_empty() || txt(value).to_lowercase().contains(&query))
                                    .then_some(j)
                            })
                            .collect();
                        if all {
                            for &j in &shown {
                                state.selected |= 1 << j;
                            }
                        }
                        if shown.is_empty() {
                            let (r, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 44.),
                                Sense::hover(),
                            );
                            ui.painter().text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                l("没有匹配项", "No matches"),
                                FontId::proportional(14.),
                                c.sub,
                            );
                            continue;
                        }
                        let cols = if ui.available_width() >= 520. && shown.len() >= 2 {
                            2
                        } else {
                            1
                        };
                        let rows = shown.len().div_ceil(cols);
                        let w = ui.available_width() / cols as f32;
                        let label_w = (w - 2. * inset - if compact { 65. } else { 85. }).max(24.);
                        for row in 0..rows {
                            let labels = [row, row + rows].map(|k| {
                                shown.get(k).map(|&j| {
                                    let caption = txt(&options[j]);
                                    (
                                        j,
                                        ui.painter().layout(
                                            caption.into(),
                                            FontId::proportional(font),
                                            c.ink,
                                            label_w,
                                        ),
                                    )
                                })
                            });
                            let min = if self.touch {
                                45.
                            } else if compact {
                                35.
                            } else {
                                40.
                            };
                            let h = labels
                                .iter()
                                .flatten()
                                .map(|(_, g)| g.size().y + 13.)
                                .fold(min, f32::max)
                                .ceil();
                            let (r, _) = ui
                                .allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                            if !ui.is_rect_visible(r) {
                                continue;
                            }
                            if cols == 2 {
                                ui.painter().vline(
                                    r.center().x,
                                    r.y_range(),
                                    Stroke::new(1_f32, c.rule),
                                );
                            }
                            for (col, (j, label)) in labels.into_iter().flatten().enumerate() {
                                let slot = Rect::from_min_size(
                                    r.min + vec2(col as f32 * w, 0.),
                                    vec2(w, h),
                                )
                                .shrink2(vec2(inset, 0.));
                                let chosen = if state.multi {
                                    state.selected & (1 << j) != 0
                                } else {
                                    state.groups[i] == Some(j)
                                };
                                let res = hit(
                                    ui,
                                    slot,
                                    source.with((i, j)),
                                    label.text(),
                                    (state.multi || !single).then_some(chosen),
                                );
                                let hot = res.hovered() || res.has_focus();
                                let t = ui.ctx().animate_bool_with_time(
                                    res.id.with("hover"),
                                    hot,
                                    0.10,
                                );
                                let p = ui.painter();
                                if chosen || t > 0. {
                                    let mix = if res.is_pointer_button_down_on() {
                                        0.21
                                    } else if chosen {
                                        0.105 + 0.055 * t
                                    } else {
                                        0.07 * t
                                    };
                                    panel(
                                        p,
                                        slot.shrink2(vec2(0., 1.)),
                                        c.face.lerp_to_gamma(c.mint, mix),
                                        Stroke::NONE,
                                    );
                                }
                                let start = slot.left_center();
                                checkmark(
                                    p,
                                    start + vec2(if compact { 15. } else { 21. }, 0.),
                                    chosen,
                                    hot,
                                    c,
                                );
                                paint(
                                    ui,
                                    symbol(label.text(), j),
                                    start + vec2(if compact { 43. } else { 58. }, 0.),
                                    if compact { 21. } else { 25. },
                                    0.,
                                );
                                p.galley(
                                    start
                                        + vec2(
                                            if compact { 61. } else { 81. },
                                            -label.size().y * 0.5,
                                        ),
                                    label,
                                    c.ink,
                                );
                                if res.clicked() && answer.is_none() {
                                    if state.multi {
                                        state.selected ^= 1 << j;
                                    } else {
                                        state.groups[i] = Some(j);
                                        answer = state
                                            .groups
                                            .iter()
                                            .copied()
                                            .collect::<Option<Vec<_>>>();
                                    }
                                    ui.ctx().request_repaint();
                                }
                            }
                        }
                    }
                    ui.add_space(if compact { 4. } else { 8. });
                });
                if state.multi {
                    let h = if compact { 46. } else { 51. };
                    let (r, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
                    ui.painter()
                        .hline(r.shrink(1.).x_range(), r.top(), Stroke::new(1_f32, c.rule));
                    let bar = r.shrink2(vec2(gap, 1.));
                    let count = state.selected.count_ones();
                    let fold = bar.with_max_x(
                        bar.left()
                            + if width < 370. {
                                36.
                            } else if self.en {
                                94.
                            } else {
                                74.
                            },
                    );
                    if chevron(
                        ui,
                        fold,
                        source.with("collapse"),
                        l("收起", "Collapse"),
                        false,
                        c,
                    ) {
                        state.folded = true;
                        ui.ctx().request_repaint();
                    }
                    ui.painter().vline(
                        fold.right() + 2.,
                        bar.shrink(12.).y_range(),
                        Stroke::new(1_f32, c.edge),
                    );
                    let label = if width < 360. {
                        format!("{count} / {total}")
                    } else if self.en {
                        format!("{count} / {total} selected")
                    } else {
                        format!("已选 {count} / {total}")
                    };
                    ui.painter().text(
                        fold.right_center() + vec2(if compact { 10. } else { 18. }, 0.),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(if compact { 14. } else { 16. }),
                        c.mint,
                    );
                    let send = bar.with_min_x(bar.right() - if compact { 71. } else { 94. });
                    let clear = send
                        .translate(vec2(-send.width() - 4., 0.))
                        .with_min_x(send.left() - if compact { 55. } else { 69. });
                    if button(
                        ui,
                        clear,
                        source.with("clear"),
                        l("清空", "Clear"),
                        c,
                        false,
                        count > 0,
                    ) {
                        state.selected = 0;
                        ui.ctx().request_repaint();
                    }
                    if button(
                        ui,
                        send,
                        source.with("submit"),
                        l("发送", "Send"),
                        c,
                        true,
                        count > 0,
                    ) {
                        answer = Some(
                            (0..total)
                                .filter(|j| state.selected & (1 << j) != 0)
                                .collect(),
                        );
                    }
                }
            })
            .response;
        ui.painter().set(
            frame,
            crate::pixel::panel_shape(
                ui.painter(),
                response.rect,
                c.face,
                Stroke::new(1_f32, c.edge),
            ),
        );
        ui.data_mut(|d| d.insert_temp(source, state));
        answer.filter(|indices| assemble(questions, indices).is_some())
    }
}
