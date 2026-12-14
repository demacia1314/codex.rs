//! Filter once per catalog revision, lay out only the visible card summaries.
//! A detail body has variable height and splits the list into two uniform runs.
use super::*;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Index {
    key: Option<(&'static str, u64, bool, usize, usize)>,
    term: String,
    pub rows: Vec<usize>,
    pub disabled: Vec<usize>,
    pub servers: Vec<Server>,
    pub expanded: Option<(bool, usize)>,
}

pub(super) struct Server {
    pub index: usize,
    pub tools: Vec<String>,
    pub resources: Vec<usize>,
    pub templates: Vec<usize>,
}

fn matches(value: &str, query: &str) -> bool {
    query.is_empty() || value.contains(query) || value.to_lowercase().contains(query)
}

fn items(values: &Value, query: &str, key: &str) -> Vec<usize> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, item)| {
            matches(label(&item["name"]), query) || matches(label(&item[key]), query)
        })
        .map(|(i, _)| i)
        .collect()
}

impl Server {
    fn filtered(index: usize, server: &Value, query: &str) -> Option<Self> {
        let all = matches(label(&server["name"]), query);
        let query = if all { "" } else { query };
        let tools = server["tools"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, tool)| {
                matches(name, query) || matches(label(&tool["description"]), query)
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        let resources = items(&server["resources"], query, "uri");
        let templates = items(&server["resourceTemplates"], query, "uriTemplate");
        (all || !tools.is_empty() || !resources.is_empty() || !templates.is_empty()).then_some(
            Self {
                index,
                tools,
                resources,
                templates,
            },
        )
    }
}

impl Index {
    pub fn new_filter(&self, term: &str) -> bool {
        self.term != term
    }

    pub fn update(&mut self, chat: &Chat, tab: &'static str, term: &str, remote: bool) -> bool {
        let catalog = &chat.catalog;
        let (len, secondary) = match tab {
            "skills" => (chat.skills.len(), catalog.disabled.len()),
            "mcp" => (catalog.servers.len(), 0),
            "apps" => (catalog.apps.len(), 0),
            "hooks" => (catalog.hooks.len(), 0),
            _ => (catalog.plugins.len(), catalog.matches.len()),
        };
        let key = (tab, catalog.revision, remote, len, secondary);
        if self.key == Some(key) && self.term == term {
            return false;
        }
        self.key = Some(key);
        self.term.clear();
        self.term.push_str(term);
        self.expanded = None;
        self.rows.clear();
        self.disabled.clear();
        self.servers.clear();
        let query = term.to_lowercase();
        let has = |value: &str| matches(value, &query);
        match tab {
            "skills" => {
                for (out, skills) in [
                    (&mut self.rows, &chat.skills),
                    (&mut self.disabled, &catalog.disabled),
                ] {
                    out.extend(
                        skills
                            .iter()
                            .enumerate()
                            .filter(|(_, (name, desc, path))| has(name) || has(desc) || has(path))
                            .map(|(i, _)| i),
                    );
                }
            }
            "mcp" => {
                self.servers.extend(
                    catalog
                        .servers
                        .iter()
                        .enumerate()
                        .filter_map(|(i, server)| Server::filtered(i, server, &query)),
                );
            }
            "apps" => self.rows.extend(
                catalog
                    .apps
                    .iter()
                    .enumerate()
                    .filter(|(_, app)| has(label(&app["name"])) || has(label(&app["description"])))
                    .map(|(i, _)| i),
            ),
            "hooks" => self.rows.extend(
                catalog
                    .hooks
                    .iter()
                    .enumerate()
                    .filter(|(_, hook)| {
                        has(label(&hook["eventName"])) || has(label(&hook["sourcePath"]))
                    })
                    .map(|(i, _)| i),
            ),
            _ if remote => self.rows.extend(0..catalog.matches.len()),
            _ => self.rows.extend(
                catalog
                    .plugins
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| {
                        (tab != "plugins" || p.installed)
                            && (has(&p.name) || has(&p.market) || has(&p.description))
                    })
                    .map(|(i, _)| i),
            ),
        }
        if tab == "mcp" && !query.is_empty() && !self.servers.is_empty() {
            self.expanded = Some((true, 0));
        }
        true
    }
}

fn visible(origin: f32, stride: f32, len: usize, clip: Rect) -> Range<usize> {
    // One extra card at each edge covers wheel motion and fractional DPI rounding.
    let first = (((clip.top() - origin) / stride).floor() as usize)
        .saturating_sub(1)
        .min(len);
    let end = (((clip.bottom() - origin) / stride).ceil() as usize)
        .saturating_add(1)
        .min(len);
    first..end.max(first)
}

fn skip(ui: &mut Ui, n: usize, stride: f32) {
    if n > 0 {
        ui.allocate_space(vec2(
            ui.available_width(),
            stride * n as f32 - ui.spacing().item_spacing.y,
        ));
    }
}

pub(super) fn rows(
    ui: &mut Ui,
    group: &'static str,
    len: usize,
    open: Option<usize>,
    mut show: impl FnMut(&mut Ui, &LayoutSpec, usize, bool),
) {
    if len == 0 {
        return;
    }
    let layout = LayoutSpec::new(ui);
    let stride = layout.height + ui.spacing().item_spacing.y;
    let split = open.filter(|&i| i < len).unwrap_or(len);
    for run in [0..split, split.saturating_add(1).min(len)..len] {
        let range = visible(
            ui.next_widget_position().y,
            stride,
            run.len(),
            ui.clip_rect(),
        );
        skip(ui, range.start, stride);
        for offset in range.clone() {
            let i = run.start + offset;
            ui.push_id((group, i), |ui| show(ui, &layout, i, false));
        }
        skip(ui, run.len() - range.end, stride);
        if run.start == 0 && split < len {
            ui.push_id((group, split), |ui| show(ui, &layout, split, true));
        }
    }
}

pub(super) struct LayoutSpec {
    height: f32,
    line: f32,
    buttons: f32,
    stack: bool,
    actions: f32,
}

impl LayoutSpec {
    fn new(ui: &Ui) -> Self {
        let line = (ui.text_style_height(&TextStyle::Body) + 4.)
            .max(22.)
            .ceil();
        let buttons =
            (ui.text_style_height(&TextStyle::Button) + 2. * ui.spacing().button_padding.y + 6.)
                .max(ui.spacing().interact_size.y)
                .max(30.)
                .ceil();
        let actions = (ui.text_style_height(&TextStyle::Button) * 12. + 30.).max(235.);
        let stack = ui.available_width() < actions + 320.;
        let height = line * 3. + 26. + if stack { buttons + 7. } else { 0. };
        Self {
            height,
            line,
            buttons,
            stack,
            actions,
        }
    }
}

pub(super) struct Card<'a> {
    pub art: Art,
    pub title: &'a str,
    pub status: &'a str,
    pub tint: Color32,
    pub source: &'a str,
    pub description: &'a str,
}

impl Card<'_> {
    pub fn show(self, ui: &mut Ui, layout: &LayoutSpec, actions: impl FnOnce(&mut Ui)) {
        let width = ui.available_width();
        let (r, res) = ui.allocate_exact_size(vec2(width, layout.height), Sense::hover());
        if !ui.is_rect_visible(r) {
            return;
        }
        let phase = ui
            .ctx()
            .animate_bool(res.id.with("card-hover"), ui.rect_contains_pointer(r));
        let surface = ui
            .visuals()
            .panel_fill
            .lerp_to_gamma(ink(ui), if ui.visuals().dark_mode { 0.055 } else { 0.024 });
        pixel::panel(
            ui.painter(),
            r,
            surface.lerp_to_gamma(accent(ui), 0.038 * phase),
            Stroke::new(
                1_f32,
                line(ui).color.lerp_to_gamma(accent(ui), 0.42 * phase),
            ),
        );
        let inner = r.shrink2(vec2(12., 11.));
        let tile = Rect::from_min_size(inner.min + vec2(0., 2.), Vec2::splat(39.));
        if width >= 245. {
            pixel::panel(
                ui.painter(),
                tile,
                self.tint.gamma_multiply(0.092),
                Stroke::NONE,
            );
            pixel::paint(ui, self.art, tile.center(), 28., 0.);
        }
        let left = if width >= 245. {
            tile.right() + 12.
        } else {
            inner.left()
        };
        let button_left = if layout.stack {
            inner.left()
        } else {
            inner.right() - layout.actions
        };
        let top = if layout.stack {
            inner.bottom() - layout.buttons
        } else {
            inner.top() + 3.
        };
        let rect = Rect::from_min_max(
            pos2(button_left, top),
            pos2(inner.right(), top + layout.buttons),
        );
        let mut bar = ui.new_child(
            UiBuilder::new()
                .id_salt("actions")
                .max_rect(rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 6.;
        actions(&mut bar);
        let right = if layout.stack {
            inner.right()
        } else {
            bar.min_rect().left() - 9.
        };
        let head = Rect::from_min_max(
            pos2(left, inner.top()),
            pos2(right, inner.top() + layout.line),
        );
        let mut title = ui.new_child(UiBuilder::new().id_salt("title").max_rect(head));
        title.add(Label::new(RichText::new(short(self.title, 150)).strong()).truncate());
        let meta = head.translate(vec2(0., layout.line + 1.));
        let mut tags = ui.new_child(
            UiBuilder::new()
                .id_salt("meta")
                .max_rect(meta)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let badge = tags.painter().layout_no_wrap(
            short(self.status, 22),
            TextStyle::Small.resolve(ui.style()),
            self.tint,
        );
        let size = badge.size() + vec2(14., 4.);
        if size.x <= tags.available_width() {
            let (rect, _) = tags.allocate_exact_size(size, Sense::hover());
            pixel::panel(
                ui.painter(),
                rect,
                self.tint.gamma_multiply(0.11),
                Stroke::NONE,
            );
            ui.painter()
                .galley(rect.center() - badge.size() * 0.5, badge, self.tint);
        }
        if tags.available_width() > 15. && !self.source.is_empty() {
            tags.add(
                Label::new(RichText::new(short(self.source, 180)).small().weak())
                    .truncate()
                    .show_tooltip_when_elided(false),
            )
            .on_hover_ui(|ui| {
                ui.add(Label::new(short(self.source, 1800)).wrap());
            });
        }
        if !self.description.is_empty() {
            let bottom = Rect::from_min_size(
                pos2(left, inner.top() + 2. * layout.line + 4.),
                vec2(inner.right() - left, layout.line),
            );
            let mut desc = ui.new_child(UiBuilder::new().id_salt("summary").max_rect(bottom));
            desc.add(
                Label::new(short(self.description, 300))
                    .truncate()
                    .show_tooltip_when_elided(false),
            )
            .on_hover_ui(|ui| {
                ui.add(Label::new(short(self.description, 1800)).wrap());
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_filter_keeps_matching_children_and_their_original_indices() {
        let server = json!({
            "name": "Tracker",
            "tools": {"list": {}, "open": {"description": "Issue details"}},
            "resources": [{"uri": "file:/test"}, {"uri": "file:/issues"}],
            "resourceTemplates": [{"name": "文档", "uriTemplate":"file:/{id}"}]
        });
        let hit = Server::filtered(5, &server, "issue").unwrap();
        assert_eq!(hit.index, 5);
        assert_eq!(hit.tools, ["open"]);
        assert_eq!(hit.resources, [1]);
        assert!(hit.templates.is_empty());
        let all = Server::filtered(5, &server, "tracker").unwrap();
        assert_eq!(all.tools.len(), 2);
        assert_eq!(all.resources, [0, 1]);
        assert_eq!(Server::filtered(5, &server, "文档").unwrap().templates, [0]);
        assert!(Server::filtered(5, &server, "absent").is_none());
    }

    #[test]
    fn tall_catalog_renders_a_bounded_range_even_with_an_expanded_card() {
        let ctx = Context::default();
        for width in [270., 440., 820., 1250.] {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 570.))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    ScrollArea::vertical()
                        .vertical_scroll_offset(18000.)
                        .show(ui, |ui| {
                            let start = ui.next_widget_position().y;
                            let stride = LayoutSpec::new(ui).height + ui.spacing().item_spacing.y;
                            let mut rendered = 0;
                            let mut expanded = 0;
                            let mut visible = 0;
                            rows(ui, "case", 10000, Some(7), |ui, layout, i, open| {
                                rendered += 1;
                                let bounds = ui.available_rect_before_wrap();
                                Card {
                                    art: Art::Plugin,
                                    title: "openai-templates",
                                    status: "Enabled",
                                    source: "openai-curated-remote",
                                    description: "Example description".repeat(15).as_str(),
                                    tint: accent(ui),
                                }
                                .show(ui, layout, |ui| {
                                    visible += 1;
                                    for action in ["View details", "Use in chat"] {
                                        let response = ui.pixel_button(action);
                                        assert!(response.rect.left() >= bounds.left() - 1.);
                                        assert!(response.rect.right() <= bounds.right() + 1.);
                                    }
                                });
                                if open {
                                    assert_eq!(i, 7);
                                    expanded += 1;
                                    ui.add_space(140.);
                                }
                            });
                            let distance = ui.next_widget_position().y - start;
                            assert!((distance - stride * 10000. - 140.).abs() < 8.);
                            assert_eq!(expanded, 1);
                            assert!(rendered < 16);
                            assert!(visible > 0);
                        });
                });
            });
        }
    }
}
