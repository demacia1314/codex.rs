//! Read-only, bounded pure-Rust SVG parser and vector canvas renderer.
//! Supports common geometric primitives, cubic/quadratic/arc paths, transforms,
//! inherited styles, basic `<defs>`/`<use>`, and `<text>` with zero script execution.
use super::*;
use quick_xml::{Reader as XmlReader, events::Event};
use std::collections::HashMap;

const MAX_SHAPES: usize = 4_000;
const MAX_POINTS_PER_SHAPE: usize = 4_096;

#[derive(Clone, Copy, Debug)]
struct Mat2D {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Default for Mat2D {
    fn default() -> Self {
        Self {
            a: 1.,
            b: 0.,
            c: 0.,
            d: 1.,
            e: 0.,
            f: 0.,
        }
    }
}

impl Mat2D {
    fn mul(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }
    fn point(self, x: f32, y: f32) -> Pos2 {
        pos2(
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
    fn scale_est(self) -> f32 {
        let sx = (self.a * self.a + self.b * self.b).sqrt();
        let sy = (self.c * self.c + self.d * self.d).sqrt();
        ((sx + sy) * 0.5).max(0.01)
    }
}

#[derive(Clone, Copy, Debug)]
struct StyleState {
    fill: Option<Color32>,
    stroke: Option<Color32>,
    stroke_width: f32,
    opacity: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    font_size: f32,
    transform: Mat2D,
}

impl Default for StyleState {
    fn default() -> Self {
        Self {
            fill: Some(Color32::BLACK),
            stroke: None,
            stroke_width: 1.,
            opacity: 1.,
            fill_opacity: 1.,
            stroke_opacity: 1.,
            font_size: 14.,
            transform: Mat2D::default(),
        }
    }
}

impl StyleState {
    fn effective_fill(self, current_color: Color32) -> Option<Color32> {
        let c = self.fill?;
        let c = if c == CURRENT_COLOR_SENTINEL {
            current_color
        } else {
            c
        };
        let alpha = (c.a() as f32 / 255. * self.opacity * self.fill_opacity).clamp(0., 1.);
        if alpha <= 0.004 {
            None
        } else {
            Some(Color32::from_rgba_unmultiplied(
                c.r(),
                c.g(),
                c.b(),
                (alpha * 255.).round() as u8,
            ))
        }
    }

    fn effective_stroke(self, current_color: Color32) -> Option<(Color32, f32)> {
        let c = self.stroke?;
        let c = if c == CURRENT_COLOR_SENTINEL {
            current_color
        } else {
            c
        };
        let alpha = (c.a() as f32 / 255. * self.opacity * self.stroke_opacity).clamp(0., 1.);
        if alpha <= 0.004 || self.stroke_width <= 0.01 {
            None
        } else {
            Some((
                Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.).round() as u8),
                self.stroke_width * self.transform.scale_est(),
            ))
        }
    }
}

const CURRENT_COLOR_SENTINEL: Color32 = Color32::from_rgba_premultiplied(1, 2, 3, 4);

#[derive(Clone, Debug)]
enum DrawItem {
    Subpaths {
        paths: Vec<(Vec<Pos2>, bool)>,
        fill: Option<Color32>,
        stroke: Option<(Color32, f32)>,
        uses_current_fill: bool,
        uses_current_stroke: bool,
    },
    Text {
        pos: Pos2,
        text: String,
        size: f32,
        color: Color32,
        uses_current: bool,
        anchor: Align2,
    },
}

pub(super) struct SvgDoc {
    pub view_box: Rect,
    items: Vec<DrawItem>,
    pub zoom: f32,
    pub fit_mode: super::views::FitMode,
    pub checkerboard: bool,
    pub shape_count: usize,
    pub truncated: bool,
}

impl SvgDoc {
    pub(super) fn parse(src: &str) -> Option<Self> {
        let mut reader = XmlReader::from_str(src);
        let mut view_box: Option<Rect> = None;
        let mut root_w: Option<f32> = None;
        let mut root_h: Option<f32> = None;
        let mut stack = vec![StyleState::default()];
        let mut defs_depth = 0usize;
        let mut skip_depth = 0usize;
        let mut items = Vec::new();
        let mut truncated = false;
        let mut pending_text: Option<(Pos2, f32, Color32, bool, Align2, String)> = None;
        let mut def_shapes: HashMap<String, Vec<DrawItem>> = HashMap::new();
        let mut active_def: Option<(String, usize, Vec<DrawItem>)> = None;
        let mut depth = 0usize;
        let mut saw_svg = false;

        loop {
            match reader.read_event() {
                Ok(Event::Eof) => break,
                Ok(Event::Start(tag)) => {
                    depth += 1;
                    if depth > 128 {
                        truncated = true;
                        break;
                    }
                    let name = local_str(tag.local_name().as_ref());
                    if skip_depth > 0 {
                        skip_depth += 1;
                        continue;
                    }
                    if matches!(
                        name.as_str(),
                        "script"
                            | "style"
                            | "title"
                            | "desc"
                            | "metadata"
                            | "filter"
                            | "clipPath"
                            | "mask"
                    ) {
                        skip_depth = 1;
                        continue;
                    }
                    if name == "defs" || name == "symbol" {
                        defs_depth += 1;
                    }
                    let attrs = read_attrs(&tag);
                    if name == "svg" && !saw_svg {
                        saw_svg = true;
                        if let Some(vb) = attrs.get("viewBox").and_then(|s| parse_viewbox(s)) {
                            view_box = Some(vb);
                        }
                        root_w = attrs.get("width").and_then(|s| parse_len(s));
                        root_h = attrs.get("height").and_then(|s| parse_len(s));
                    }
                    let mut style = *stack.last().unwrap();
                    apply_attrs(&mut style, &attrs);
                    stack.push(style);

                    if defs_depth > 0
                        && active_def.is_none()
                        && let Some(id) = attrs.get("id")
                    {
                        active_def = Some((id.clone(), depth, Vec::new()));
                    }

                    if name == "text" {
                        let x = attrs.get("x").and_then(|s| parse_len(s)).unwrap_or(0.);
                        let y = attrs.get("y").and_then(|s| parse_len(s)).unwrap_or(0.);
                        let anchor = match attrs.get("text-anchor").map(String::as_str) {
                            Some("middle") => Align2::CENTER_BOTTOM,
                            Some("end") => Align2::RIGHT_BOTTOM,
                            _ => Align2::LEFT_BOTTOM,
                        };
                        let uses_current = style.fill == Some(CURRENT_COLOR_SENTINEL);
                        let color = style
                            .effective_fill(Color32::WHITE)
                            .unwrap_or(Color32::WHITE);
                        pending_text = Some((
                            style.transform.point(x, y),
                            (style.font_size * style.transform.scale_est()).clamp(4., 160.),
                            color,
                            uses_current,
                            anchor,
                            String::new(),
                        ));
                    } else if name == "use" {
                        emit_use(&attrs, style, &def_shapes, &mut items, &mut truncated);
                    } else if let Some(item) = build_shape(&name, &attrs, style) {
                        if let Some((_, _, list)) = &mut active_def {
                            if list.len() < 64 {
                                list.push(item);
                            }
                        } else if defs_depth == 0 {
                            if items.len() < MAX_SHAPES {
                                items.push(item);
                            } else {
                                truncated = true;
                            }
                        }
                    }
                }
                Ok(Event::Empty(tag)) => {
                    if skip_depth > 0 {
                        continue;
                    }
                    let name = local_str(tag.local_name().as_ref());
                    let attrs = read_attrs(&tag);
                    let mut style = *stack.last().unwrap();
                    apply_attrs(&mut style, &attrs);
                    if defs_depth > 0
                        && let Some(id) = attrs.get("id")
                        && let Some(item) = build_shape(&name, &attrs, style)
                    {
                        def_shapes.insert(id.clone(), vec![item]);
                        continue;
                    }
                    if name == "use" {
                        emit_use(&attrs, style, &def_shapes, &mut items, &mut truncated);
                    } else if let Some(item) = build_shape(&name, &attrs, style) {
                        if let Some((_, _, list)) = &mut active_def {
                            if list.len() < 64 {
                                list.push(item);
                            }
                        } else if defs_depth == 0 {
                            if items.len() < MAX_SHAPES {
                                items.push(item);
                            } else {
                                truncated = true;
                            }
                        }
                    }
                }
                Ok(Event::Text(t)) => {
                    if skip_depth == 0
                        && defs_depth == 0
                        && let Some((_, _, _, _, _, buf)) = &mut pending_text
                        && let Ok(s) = t.decode()
                    {
                        buf.push_str(&s);
                    }
                }
                Ok(Event::End(tag)) => {
                    let name = local_str(tag.local_name().as_ref());
                    if skip_depth > 0 {
                        skip_depth -= 1;
                        depth = depth.saturating_sub(1);
                        continue;
                    }
                    if name == "text"
                        && let Some((pos, size, color, uses_current, anchor, text)) =
                            pending_text.take()
                    {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() && items.len() < MAX_SHAPES {
                            items.push(DrawItem::Text {
                                pos,
                                text: trimmed.to_owned(),
                                size,
                                color,
                                uses_current,
                                anchor,
                            });
                        }
                    }
                    if let Some((_, def_d, _)) = &active_def
                        && *def_d == depth
                    {
                        let (id, _, list) = active_def.take().unwrap();
                        if !list.is_empty() {
                            def_shapes.insert(id, list);
                        }
                    }
                    if (name == "defs" || name == "symbol") && defs_depth > 0 {
                        defs_depth -= 1;
                    }
                    if stack.len() > 1 {
                        stack.pop();
                    }
                    depth = depth.saturating_sub(1);
                }
                Err(_) => break,
                _ => {}
            }
        }
        if !saw_svg {
            return None;
        }
        let view_box = view_box
            .or_else(|| Some(Rect::from_min_size(Pos2::ZERO, vec2(root_w?, root_h?))))
            .or_else(|| compute_bounds(&items))
            .filter(|r| r.width() > 0. && r.height() > 0.)
            .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, vec2(256., 256.)));
        let shape_count = items.len();
        Some(Self {
            view_box,
            items,
            zoom: 1.,
            fit_mode: super::views::FitMode::Contain,
            checkerboard: true,
            shape_count,
            truncated,
        })
    }

    pub(super) fn show(&mut self, ui: &mut Ui, name: &str) {
        let mut reset_scroll = false;
        ui.horizontal_wrapped(|ui| {
            if ui.pixel_small_button("−").clicked() {
                self.zoom = (self.zoom / 1.25).max(0.2);
            }
            if ui
                .pixel_selectable_label(
                    self.fit_mode == super::views::FitMode::Contain
                        && (self.zoom - 1.).abs() < 0.01,
                    tr("适应", "Fit"),
                )
                .clicked()
            {
                self.fit_mode = super::views::FitMode::Contain;
                self.zoom = 1.;
                reset_scroll = true;
            }
            if ui
                .pixel_selectable_label(
                    self.fit_mode == super::views::FitMode::Width && (self.zoom - 1.).abs() < 0.01,
                    tr("适宽", "Fit width"),
                )
                .clicked()
            {
                self.fit_mode = super::views::FitMode::Width;
                self.zoom = 1.;
                reset_scroll = true;
            }
            if ui.pixel_small_button("+").clicked() {
                self.zoom = (self.zoom * 1.25).min(12.);
            }
            ui.weak(format!("{:.0}%", self.zoom * 100.));
            ui.separator();
            if ui
                .pixel_selectable_label(self.checkerboard, tr("棋盘底", "Grid"))
                .clicked()
            {
                self.checkerboard = !self.checkerboard;
            }
            ui.weak(format!(
                "{:.0} × {:.0}  ·  {} {}",
                self.view_box.width(),
                self.view_box.height(),
                self.shape_count,
                tr("图元", "shapes")
            ));
            if self.truncated {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr("部分图元已省略", "Truncated"),
                );
            }
        });

        let available = vec2(
            (ui.available_width() - 10.).max(48.),
            ui.available_height().max(48.),
        );
        let vw = self.view_box.width().max(1.);
        let vh = self.view_box.height().max(1.);
        let base_scale = match self.fit_mode {
            super::views::FitMode::Contain => {
                ((available.x - 24.).max(32.) / vw).min((available.y - 24.).max(32.) / vh)
            }
            super::views::FitMode::Width => (available.x - 24.).max(32.) / vw,
            super::views::FitMode::Actual => 1.,
        };
        let scale = (base_scale * self.zoom).clamp(0.05, 64.);
        let draw_size = vec2(vw * scale, vh * scale);

        let mut area = ScrollArea::both()
            .id_salt(("svg-canvas", name))
            .auto_shrink([false, false])
            .max_height(available.y);
        if reset_scroll {
            area = area.scroll_offset(Vec2::ZERO);
        }
        area.show(ui, |ui| {
            let canvas_size = draw_size.max(available);
            let (slot, response) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());
            // Ctrl + Scroll wheel zoom
            if response.hovered() {
                let zoom_delta = ui.input(|i| {
                    if i.modifiers.ctrl || i.modifiers.command {
                        i.smooth_scroll_delta.y
                    } else {
                        0.
                    }
                });
                if zoom_delta.abs() > 0.1 {
                    let factor = (1.0 + zoom_delta * 0.0025).clamp(0.75, 1.35);
                    self.zoom = (self.zoom * factor).clamp(0.2, 12.);
                }
            }
            if response.double_clicked() {
                self.zoom = if (self.zoom - 1.).abs() < 0.05 {
                    2.
                } else {
                    1.
                };
            }
            if response.dragged() {
                ui.scroll_with_delta(response.drag_delta());
            }
            if response.hovered() && (draw_size.x > available.x || draw_size.y > available.y) {
                ui.ctx().set_cursor_icon(if response.dragged() {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::Grab
                });
            }

            let target = Rect::from_center_size(slot.center(), draw_size);
            let p = ui.painter().with_clip_rect(slot.intersect(ui.clip_rect()));
            p.rect_filled(slot, 2., muted(ui).gamma_multiply(0.05));
            if self.checkerboard {
                super::views::paint_checkerboard(&p, target, ui.visuals().dark_mode);
            } else {
                p.rect_filled(target, 2., surface(ui));
            }
            p.rect_stroke(target, 0., line(ui), StrokeKind::Outside);

            let clip = p.with_clip_rect(target.intersect(ui.clip_rect()));
            let current = ink(ui);
            let map = |pt: Pos2| -> Pos2 {
                pos2(
                    target.left() + (pt.x - self.view_box.left()) * scale,
                    target.top() + (pt.y - self.view_box.top()) * scale,
                )
            };

            for item in &self.items {
                match item {
                    DrawItem::Subpaths {
                        paths,
                        fill,
                        stroke,
                        uses_current_fill,
                        uses_current_stroke,
                    } => {
                        let fill_color = fill.map(|c| {
                            if *uses_current_fill {
                                Color32::from_rgba_unmultiplied(
                                    current.r(),
                                    current.g(),
                                    current.b(),
                                    c.a(),
                                )
                            } else {
                                c
                            }
                        });
                        let stroke_val = stroke.map(|(c, w)| {
                            let col = if *uses_current_stroke {
                                Color32::from_rgba_unmultiplied(
                                    current.r(),
                                    current.g(),
                                    current.b(),
                                    c.a(),
                                )
                            } else {
                                c
                            };
                            Stroke::new((w * scale).clamp(0.5, 48.), col)
                        });
                        for (pts, closed) in paths {
                            if pts.len() < 2 {
                                continue;
                            }
                            let mapped: Vec<Pos2> = pts.iter().map(|&pt| map(pt)).collect();
                            if let Some(fc) = fill_color
                                && mapped.len() >= 3
                            {
                                paint_polygon(&clip, &mapped, fc);
                            }
                            if let Some(st) = stroke_val {
                                if *closed {
                                    clip.add(Shape::closed_line(mapped, st));
                                } else {
                                    clip.add(Shape::line(mapped, st));
                                }
                            }
                        }
                    }
                    DrawItem::Text {
                        pos,
                        text,
                        size,
                        color,
                        uses_current,
                        anchor,
                    } => {
                        let col = if *uses_current {
                            Color32::from_rgba_unmultiplied(
                                current.r(),
                                current.g(),
                                current.b(),
                                color.a(),
                            )
                        } else {
                            *color
                        };
                        clip.text(
                            map(*pos),
                            *anchor,
                            text,
                            FontId::proportional((*size * scale).clamp(6., 120.)),
                            col,
                        );
                    }
                }
            }
        });
    }
}

// Ear-clipping triangulation so concave SVG polygons & paths render accurately in egui.
fn paint_polygon(p: &Painter, pts: &[Pos2], color: Color32) {
    let mut clean: Vec<Pos2> = Vec::with_capacity(pts.len());
    for &pt in pts {
        if clean.last().is_none_or(|prev| prev.distance_sq(pt) > 0.04) {
            clean.push(pt);
        }
    }
    if clean.len() >= 2 && clean.first().unwrap().distance_sq(*clean.last().unwrap()) <= 0.04 {
        clean.pop();
    }
    if clean.len() < 3 {
        return;
    }
    if clean.len() == 3 {
        let mut mesh = Mesh::default();
        for &pt in &clean {
            mesh.colored_vertex(pt, color);
        }
        mesh.add_triangle(0, 1, 2);
        p.add(Shape::mesh(mesh));
        return;
    }
    // Check signed area to normalize winding to CCW (in screen coordinates, negative area is CCW).
    let area: f32 = (0..clean.len())
        .map(|i| {
            let a = clean[i];
            let b = clean[(i + 1) % clean.len()];
            (b.x - a.x) * (b.y + a.y)
        })
        .sum();
    if area > 0. {
        clean.reverse();
    }
    let mut indices: Vec<usize> = (0..clean.len()).collect();
    let mut mesh = Mesh::default();
    for &pt in &clean {
        mesh.colored_vertex(pt, color);
    }
    let mut guard = clean.len() * 4;
    while indices.len() > 3 && guard > 0 {
        guard -= 1;
        let m = indices.len();
        let mut cut = false;
        for i in 0..m {
            let ia = indices[(i + m - 1) % m];
            let ib = indices[i];
            let ic = indices[(i + 1) % m];
            let (a, b, c) = (clean[ia], clean[ib], clean[ic]);
            if cross(a, b, c) <= 0. {
                continue;
            }
            let any_inside = indices
                .iter()
                .any(|&id| id != ia && id != ib && id != ic && point_in_tri(clean[id], a, b, c));
            if !any_inside {
                mesh.add_triangle(ia as u32, ib as u32, ic as u32);
                indices.remove(i);
                cut = true;
                break;
            }
        }
        if !cut {
            // Degenerate / self-intersecting fallback: fan from first remaining vertex.
            for k in 1..indices.len() - 1 {
                mesh.add_triangle(indices[0] as u32, indices[k] as u32, indices[k + 1] as u32);
            }
            indices.clear();
            break;
        }
    }
    if indices.len() == 3 {
        mesh.add_triangle(indices[0] as u32, indices[1] as u32, indices[2] as u32);
    }
    if !mesh.indices.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

fn cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn point_in_tri(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    cross(a, b, p) >= 0. && cross(b, c, p) >= 0. && cross(c, a, p) >= 0.
}

fn emit_use(
    attrs: &HashMap<String, String>,
    style: StyleState,
    defs: &HashMap<String, Vec<DrawItem>>,
    items: &mut Vec<DrawItem>,
    truncated: &mut bool,
) {
    let href = attrs
        .get("href")
        .or_else(|| attrs.get("xlink:href"))
        .and_then(|s| s.strip_prefix('#'));
    let Some(id) = href else { return };
    let Some(proto) = defs.get(id) else { return };
    let dx = attrs.get("x").and_then(|s| parse_len(s)).unwrap_or(0.);
    let dy = attrs.get("y").and_then(|s| parse_len(s)).unwrap_or(0.);
    let mat = style.transform.mul(Mat2D {
        e: dx,
        f: dy,
        ..Default::default()
    });
    for item in proto {
        if items.len() >= MAX_SHAPES {
            *truncated = true;
            return;
        }
        let cloned = match item {
            DrawItem::Subpaths {
                paths,
                fill,
                stroke,
                uses_current_fill,
                uses_current_stroke,
            } => DrawItem::Subpaths {
                paths: paths
                    .iter()
                    .map(|(pts, closed)| {
                        (
                            pts.iter().map(|pt| mat.point(pt.x, pt.y)).collect(),
                            *closed,
                        )
                    })
                    .collect(),
                fill: *fill,
                stroke: stroke.map(|(c, w)| (c, w * mat.scale_est())),
                uses_current_fill: *uses_current_fill,
                uses_current_stroke: *uses_current_stroke,
            },
            DrawItem::Text {
                pos,
                text,
                size,
                color,
                uses_current,
                anchor,
            } => DrawItem::Text {
                pos: mat.point(pos.x, pos.y),
                text: text.clone(),
                size: *size * mat.scale_est(),
                color: *color,
                uses_current: *uses_current,
                anchor: *anchor,
            },
        };
        items.push(cloned);
    }
}

fn build_shape(name: &str, attrs: &HashMap<String, String>, style: StyleState) -> Option<DrawItem> {
    let paths: Vec<(Vec<Pos2>, bool)> = match name {
        "rect" => {
            let x = attrs.get("x").and_then(|s| parse_len(s)).unwrap_or(0.);
            let y = attrs.get("y").and_then(|s| parse_len(s)).unwrap_or(0.);
            let w = attrs.get("width").and_then(|s| parse_len(s))?;
            let h = attrs.get("height").and_then(|s| parse_len(s))?;
            if w <= 0. || h <= 0. {
                return None;
            }
            let rx = attrs
                .get("rx")
                .or_else(|| attrs.get("ry"))
                .and_then(|s| parse_len(s))
                .unwrap_or(0.)
                .min(w * 0.5);
            let ry = attrs
                .get("ry")
                .or_else(|| attrs.get("rx"))
                .and_then(|s| parse_len(s))
                .unwrap_or(rx)
                .min(h * 0.5);
            let pts = if rx > 0.1 || ry > 0.1 {
                rounded_rect_pts(x, y, w, h, rx, ry)
            } else {
                vec![
                    pos2(x, y),
                    pos2(x + w, y),
                    pos2(x + w, y + h),
                    pos2(x, y + h),
                ]
            };
            vec![(
                pts.into_iter()
                    .map(|p| style.transform.point(p.x, p.y))
                    .collect(),
                true,
            )]
        }
        "circle" => {
            let cx = attrs.get("cx").and_then(|s| parse_len(s)).unwrap_or(0.);
            let cy = attrs.get("cy").and_then(|s| parse_len(s)).unwrap_or(0.);
            let r = attrs.get("r").and_then(|s| parse_len(s))?;
            if r <= 0. {
                return None;
            }
            vec![(
                ellipse_pts(cx, cy, r, r, 36)
                    .into_iter()
                    .map(|p| style.transform.point(p.x, p.y))
                    .collect(),
                true,
            )]
        }
        "ellipse" => {
            let cx = attrs.get("cx").and_then(|s| parse_len(s)).unwrap_or(0.);
            let cy = attrs.get("cy").and_then(|s| parse_len(s)).unwrap_or(0.);
            let rx = attrs.get("rx").and_then(|s| parse_len(s))?;
            let ry = attrs.get("ry").and_then(|s| parse_len(s))?;
            if rx <= 0. || ry <= 0. {
                return None;
            }
            vec![(
                ellipse_pts(cx, cy, rx, ry, 36)
                    .into_iter()
                    .map(|p| style.transform.point(p.x, p.y))
                    .collect(),
                true,
            )]
        }
        "line" => {
            let x1 = attrs.get("x1").and_then(|s| parse_len(s)).unwrap_or(0.);
            let y1 = attrs.get("y1").and_then(|s| parse_len(s)).unwrap_or(0.);
            let x2 = attrs.get("x2").and_then(|s| parse_len(s)).unwrap_or(0.);
            let y2 = attrs.get("y2").and_then(|s| parse_len(s)).unwrap_or(0.);
            vec![(
                vec![style.transform.point(x1, y1), style.transform.point(x2, y2)],
                false,
            )]
        }
        "polyline" | "polygon" => {
            let nums = parse_numbers(attrs.get("points")?);
            let pts: Vec<Pos2> = nums
                .as_chunks::<2>()
                .0
                .iter()
                .take(MAX_POINTS_PER_SHAPE)
                .map(|c| style.transform.point(c[0], c[1]))
                .collect();
            if pts.len() < 2 {
                return None;
            }
            vec![(pts, name == "polygon")]
        }
        "path" => {
            let d = attrs.get("d")?;
            let raw = parse_path_d(d);
            raw.into_iter()
                .filter(|(pts, _)| pts.len() >= 2)
                .map(|(pts, closed)| {
                    (
                        pts.into_iter()
                            .map(|p| style.transform.point(p.x, p.y))
                            .collect(),
                        closed,
                    )
                })
                .collect()
        }
        _ => return None,
    };
    if paths.is_empty() {
        return None;
    }
    let uses_current_fill = style.fill == Some(CURRENT_COLOR_SENTINEL);
    let uses_current_stroke = style.stroke == Some(CURRENT_COLOR_SENTINEL);
    let fill = style.effective_fill(Color32::WHITE);
    let stroke = style.effective_stroke(Color32::WHITE);
    if fill.is_none() && stroke.is_none() {
        return None;
    }
    Some(DrawItem::Subpaths {
        paths,
        fill,
        stroke,
        uses_current_fill,
        uses_current_stroke,
    })
}

fn ellipse_pts(cx: f32, cy: f32, rx: f32, ry: f32, segs: usize) -> Vec<Pos2> {
    (0..segs)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / segs as f32;
            pos2(cx + rx * a.cos(), cy + ry * a.sin())
        })
        .collect()
}

fn rounded_rect_pts(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(32);
    let corners = [
        (x + w - rx, y + ry, -std::f32::consts::FRAC_PI_2, 0.),
        (x + w - rx, y + h - ry, 0., std::f32::consts::FRAC_PI_2),
        (
            x + rx,
            y + h - ry,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            x + rx,
            y + ry,
            std::f32::consts::PI,
            std::f32::consts::TAU * 0.75,
        ),
    ];
    for (cx, cy, a0, a1) in corners {
        for s in 0..=6 {
            let a = a0 + (a1 - a0) * (s as f32 / 6.);
            pts.push(pos2(cx + rx * a.cos(), cy + ry * a.sin()));
        }
    }
    pts
}

fn compute_bounds(items: &[DrawItem]) -> Option<Rect> {
    let mut min = pos2(f32::INFINITY, f32::INFINITY);
    let mut max = pos2(f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut any = false;
    for item in items {
        match item {
            DrawItem::Subpaths { paths, .. } => {
                for (pts, _) in paths {
                    for &pt in pts {
                        min.x = min.x.min(pt.x);
                        min.y = min.y.min(pt.y);
                        max.x = max.x.max(pt.x);
                        max.y = max.y.max(pt.y);
                        any = true;
                    }
                }
            }
            DrawItem::Text { pos, size, .. } => {
                min.x = min.x.min(pos.x);
                min.y = min.y.min(pos.y - *size);
                max.x = max.x.max(pos.x + *size * 4.);
                max.y = max.y.max(pos.y);
                any = true;
            }
        }
    }
    any.then(|| Rect::from_min_max(min, max).expand(4.))
}

fn local_str(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn read_attrs(tag: &quick_xml::events::BytesStart<'_>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for attr in tag.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        if let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
            map.insert(key, val.into_owned());
        }
    }
    map
}

fn apply_attrs(style: &mut StyleState, attrs: &HashMap<String, String>) {
    if let Some(inline) = attrs.get("style") {
        for decl in inline.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                apply_prop(style, k.trim(), v.trim());
            }
        }
    }
    for (k, v) in attrs {
        if k != "style" {
            apply_prop(style, k, v.trim());
        }
    }
}

fn apply_prop(style: &mut StyleState, key: &str, val: &str) {
    match key {
        "fill" => {
            if val.eq_ignore_ascii_case("none") {
                style.fill = None;
            } else if let Some(c) = parse_color(val) {
                style.fill = Some(c);
            }
        }
        "stroke" => {
            if val.eq_ignore_ascii_case("none") {
                style.stroke = None;
            } else if let Some(c) = parse_color(val) {
                style.stroke = Some(c);
            }
        }
        "stroke-width" => {
            if let Some(w) = parse_len(val) {
                style.stroke_width = w.max(0.);
            }
        }
        "opacity" => {
            if let Ok(v) = val.parse::<f32>() {
                style.opacity *= v.clamp(0., 1.);
            }
        }
        "fill-opacity" => {
            if let Ok(v) = val.parse::<f32>() {
                style.fill_opacity = v.clamp(0., 1.);
            }
        }
        "stroke-opacity" => {
            if let Ok(v) = val.parse::<f32>() {
                style.stroke_opacity = v.clamp(0., 1.);
            }
        }
        "font-size" => {
            if let Some(sz) = parse_len(val) {
                style.font_size = sz.clamp(4., 200.);
            }
        }
        "transform" => {
            style.transform = style.transform.mul(parse_transform(val));
        }
        _ => {}
    }
}

fn parse_len(s: &str) -> Option<f32> {
    let trimmed = s.trim();
    let num = trimmed
        .trim_end_matches("px")
        .trim_end_matches("pt")
        .trim_end_matches("em")
        .trim_end_matches('%');
    let v = num.parse::<f32>().ok()?;
    v.is_finite().then_some(v)
}

fn parse_viewbox(s: &str) -> Option<Rect> {
    let nums = parse_numbers(s);
    if nums.len() >= 4 && nums[2] > 0. && nums[3] > 0. {
        Some(Rect::from_min_size(
            pos2(nums[0], nums[1]),
            vec2(nums[2], nums[3]),
        ))
    } else {
        None
    }
}

fn parse_transform(s: &str) -> Mat2D {
    let mut mat = Mat2D::default();
    let mut rest = s.trim();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().rsplit([',', ' ']).next().unwrap_or("");
        let Some(close) = rest[open + 1..].find(')') else {
            break;
        };
        let args = parse_numbers(&rest[open + 1..open + 1 + close]);
        let next = match name {
            "translate" if !args.is_empty() => Mat2D {
                e: args[0],
                f: *args.get(1).unwrap_or(&0.),
                ..Default::default()
            },
            "scale" if !args.is_empty() => Mat2D {
                a: args[0],
                d: *args.get(1).unwrap_or(&args[0]),
                ..Default::default()
            },
            "rotate" if !args.is_empty() => {
                let rad = args[0].to_radians();
                let (sin, cos) = rad.sin_cos();
                let rot = Mat2D {
                    a: cos,
                    b: sin,
                    c: -sin,
                    d: cos,
                    e: 0.,
                    f: 0.,
                };
                if args.len() >= 3 {
                    let (cx, cy) = (args[1], args[2]);
                    Mat2D {
                        e: cx,
                        f: cy,
                        ..Default::default()
                    }
                    .mul(rot)
                    .mul(Mat2D {
                        e: -cx,
                        f: -cy,
                        ..Default::default()
                    })
                } else {
                    rot
                }
            }
            "matrix" if args.len() >= 6 => Mat2D {
                a: args[0],
                b: args[1],
                c: args[2],
                d: args[3],
                e: args[4],
                f: args[5],
            },
            _ => Mat2D::default(),
        };
        mat = mat.mul(next);
        rest = &rest[open + 1 + close + 1..];
    }
    mat
}

fn parse_color(raw: &str) -> Option<Color32> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(CURRENT_COLOR_SENTINEL);
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Some(Color32::TRANSPARENT);
    }
    if let Some(hex) = s.strip_prefix('#') {
        let bytes = hex.as_bytes();
        let hex_digit = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        };
        return match bytes.len() {
            3 | 4 => {
                let r = hex_digit(bytes[0])? * 17;
                let g = hex_digit(bytes[1])? * 17;
                let b = hex_digit(bytes[2])? * 17;
                let a = if bytes.len() == 4 {
                    hex_digit(bytes[3])? * 17
                } else {
                    255
                };
                Some(Color32::from_rgba_unmultiplied(r, g, b, a))
            }
            6 | 8 => {
                let pair = |i| Some(hex_digit(bytes[i])? * 16 + hex_digit(bytes[i + 1])?);
                let (r, g, b) = (pair(0)?, pair(2)?, pair(4)?);
                let a = if bytes.len() == 8 { pair(6)? } else { 255 };
                Some(Color32::from_rgba_unmultiplied(r, g, b, a))
            }
            _ => None,
        };
    }
    if let Some(inner) = s
        .strip_prefix("rgb(")
        .or_else(|| s.strip_prefix("rgba("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let nums = parse_numbers(inner);
        if nums.len() >= 3 {
            let a = nums.get(3).map_or(255, |&v| {
                if v <= 1. {
                    (v * 255.).round() as u8
                } else {
                    v.clamp(0., 255.) as u8
                }
            });
            return Some(Color32::from_rgba_unmultiplied(
                nums[0].clamp(0., 255.) as u8,
                nums[1].clamp(0., 255.) as u8,
                nums[2].clamp(0., 255.) as u8,
                a,
            ));
        }
    }
    // Common named CSS colors
    Some(match s.to_ascii_lowercase().as_str() {
        "black" => Color32::BLACK,
        "white" => Color32::WHITE,
        "red" => Color32::from_rgb(255, 0, 0),
        "green" => Color32::from_rgb(0, 128, 0),
        "lime" => Color32::from_rgb(0, 255, 0),
        "blue" => Color32::from_rgb(0, 0, 255),
        "yellow" => Color32::from_rgb(255, 255, 0),
        "cyan" | "aqua" => Color32::from_rgb(0, 255, 255),
        "magenta" | "fuchsia" => Color32::from_rgb(255, 0, 255),
        "orange" => Color32::from_rgb(255, 165, 0),
        "purple" => Color32::from_rgb(128, 0, 128),
        "pink" => Color32::from_rgb(255, 192, 203),
        "gray" | "grey" => Color32::from_rgb(128, 128, 128),
        "silver" => Color32::from_rgb(192, 192, 192),
        "navy" => Color32::from_rgb(0, 0, 128),
        "teal" => Color32::from_rgb(0, 128, 128),
        "gold" => Color32::from_rgb(255, 215, 0),
        _ => return None,
    })
}

fn parse_numbers(s: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len()
            && !(bytes[i].is_ascii_digit() || matches!(bytes[i], b'-' | b'+' | b'.'))
        {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        if matches!(bytes[i], b'-' | b'+') {
            i += 1;
        }
        let mut saw_dot = false;
        while i < bytes.len() {
            if bytes[i].is_ascii_digit() {
                i += 1;
            } else if bytes[i] == b'.' && !saw_dot {
                saw_dot = true;
                i += 1;
            } else if matches!(bytes[i], b'e' | b'E') {
                i += 1;
                if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if let Ok(v) = s[start..i].parse::<f32>()
            && v.is_finite()
        {
            out.push(v);
        }
    }
    out
}

fn parse_path_d(d: &str) -> Vec<(Vec<Pos2>, bool)> {
    let mut paths: Vec<(Vec<Pos2>, bool)> = Vec::new();
    let mut cur: Vec<Pos2> = Vec::new();
    let mut pos = Pos2::ZERO;
    let mut start_pt = Pos2::ZERO;
    let mut last_ctrl: Option<Pos2> = None;
    let mut last_cmd = b' ';

    let bytes = d.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < bytes.len() && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b',') {
            *i += 1;
        }
    };
    let next_num = |i: &mut usize| -> Option<f32> {
        skip_ws(i);
        if *i >= bytes.len() {
            return None;
        }
        let s = *i;
        if matches!(bytes[*i], b'-' | b'+') {
            *i += 1;
        }
        let mut dot = false;
        let mut digits = false;
        while *i < bytes.len() {
            if bytes[*i].is_ascii_digit() {
                digits = true;
                *i += 1;
            } else if bytes[*i] == b'.' && !dot {
                dot = true;
                *i += 1;
            } else if matches!(bytes[*i], b'e' | b'E') && digits {
                *i += 1;
                if *i < bytes.len() && matches!(bytes[*i], b'+' | b'-') {
                    *i += 1;
                }
            } else {
                break;
            }
        }
        if !digits {
            *i = s;
            return None;
        }
        d[s..*i].parse::<f32>().ok().filter(|v| v.is_finite())
    };
    let next_flag = |i: &mut usize| -> Option<bool> {
        skip_ws(i);
        if *i < bytes.len() && matches!(bytes[*i], b'0' | b'1') {
            let v = bytes[*i] == b'1';
            *i += 1;
            Some(v)
        } else {
            None
        }
    };

    let mut cmd = b' ';
    while i < bytes.len() && paths.len() < 256 {
        skip_ws(&mut i);
        if i >= bytes.len() {
            break;
        }
        if bytes[i].is_ascii_alphabetic() {
            cmd = bytes[i];
            i += 1;
        } else if cmd == b' ' {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        let up = cmd.to_ascii_uppercase();
        match up {
            b'M' => {
                let (Some(x), Some(y)) = (next_num(&mut i), next_num(&mut i)) else {
                    break;
                };
                if cur.len() >= 2 {
                    paths.push((std::mem::take(&mut cur), false));
                } else {
                    cur.clear();
                }
                pos = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                start_pt = pos;
                cur.push(pos);
                last_ctrl = None;
                last_cmd = up;
                // Subsequent coordinate pairs after M/m are treated as L/l.
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let (Some(x), Some(y)) = (next_num(&mut i), next_num(&mut i)) else {
                    break;
                };
                pos = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                if cur.len() < MAX_POINTS_PER_SHAPE {
                    cur.push(pos);
                }
                last_ctrl = None;
                last_cmd = up;
            }
            b'H' => {
                let Some(x) = next_num(&mut i) else { break };
                pos.x = if rel { pos.x + x } else { x };
                if cur.len() < MAX_POINTS_PER_SHAPE {
                    cur.push(pos);
                }
                last_ctrl = None;
                last_cmd = up;
            }
            b'V' => {
                let Some(y) = next_num(&mut i) else { break };
                pos.y = if rel { pos.y + y } else { y };
                if cur.len() < MAX_POINTS_PER_SHAPE {
                    cur.push(pos);
                }
                last_ctrl = None;
                last_cmd = up;
            }
            b'C' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                ) else {
                    break;
                };
                let c1 = if rel {
                    pos + vec2(x1, y1)
                } else {
                    pos2(x1, y1)
                };
                let c2 = if rel {
                    pos + vec2(x2, y2)
                } else {
                    pos2(x2, y2)
                };
                let end = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                flatten_cubic(pos, c1, c2, end, &mut cur);
                pos = end;
                last_ctrl = Some(c2);
                last_cmd = up;
            }
            b'S' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                ) else {
                    break;
                };
                let c1 = if matches!(last_cmd, b'C' | b'S')
                    && let Some(prev) = last_ctrl
                {
                    pos2(2. * pos.x - prev.x, 2. * pos.y - prev.y)
                } else {
                    pos
                };
                let c2 = if rel {
                    pos + vec2(x2, y2)
                } else {
                    pos2(x2, y2)
                };
                let end = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                flatten_cubic(pos, c1, c2, end, &mut cur);
                pos = end;
                last_ctrl = Some(c2);
                last_cmd = up;
            }
            b'Q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                ) else {
                    break;
                };
                let c = if rel {
                    pos + vec2(x1, y1)
                } else {
                    pos2(x1, y1)
                };
                let end = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                flatten_quad(pos, c, end, &mut cur);
                pos = end;
                last_ctrl = Some(c);
                last_cmd = up;
            }
            b'T' => {
                let (Some(x), Some(y)) = (next_num(&mut i), next_num(&mut i)) else {
                    break;
                };
                let c = if matches!(last_cmd, b'Q' | b'T')
                    && let Some(prev) = last_ctrl
                {
                    pos2(2. * pos.x - prev.x, 2. * pos.y - prev.y)
                } else {
                    pos
                };
                let end = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                flatten_quad(pos, c, end, &mut cur);
                pos = end;
                last_ctrl = Some(c);
                last_cmd = up;
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) = (
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_flag(&mut i),
                    next_flag(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                ) else {
                    break;
                };
                let end = if rel { pos + vec2(x, y) } else { pos2(x, y) };
                flatten_arc(pos, rx.abs(), ry.abs(), rot, large, sweep, end, &mut cur);
                pos = end;
                last_ctrl = None;
                last_cmd = up;
            }
            b'Z' => {
                if cur.len() >= 2 {
                    paths.push((std::mem::take(&mut cur), true));
                } else {
                    cur.clear();
                }
                pos = start_pt;
                last_ctrl = None;
                last_cmd = up;
                cmd = b' ';
            }
            _ => break,
        }
    }
    if cur.len() >= 2 {
        paths.push((cur, false));
    }
    paths
}

fn flatten_cubic(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, out: &mut Vec<Pos2>) {
    let steps = 12usize;
    for s in 1..=steps {
        if out.len() >= MAX_POINTS_PER_SHAPE {
            break;
        }
        let t = s as f32 / steps as f32;
        let u = 1. - t;
        let x = u * u * u * p0.x + 3. * u * u * t * p1.x + 3. * u * t * t * p2.x + t * t * t * p3.x;
        let y = u * u * u * p0.y + 3. * u * u * t * p1.y + 3. * u * t * t * p2.y + t * t * t * p3.y;
        out.push(pos2(x, y));
    }
}

fn flatten_quad(p0: Pos2, p1: Pos2, p2: Pos2, out: &mut Vec<Pos2>) {
    let steps = 10usize;
    for s in 1..=steps {
        if out.len() >= MAX_POINTS_PER_SHAPE {
            break;
        }
        let t = s as f32 / steps as f32;
        let u = 1. - t;
        let x = u * u * p0.x + 2. * u * t * p1.x + t * t * p2.x;
        let y = u * u * p0.y + 2. * u * t * p1.y + t * t * p2.y;
        out.push(pos2(x, y));
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    p0: Pos2,
    mut rx: f32,
    mut ry: f32,
    rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    p1: Pos2,
    out: &mut Vec<Pos2>,
) {
    if rx < 1e-4 || ry < 1e-4 || (p0 - p1).length_sq() < 1e-6 {
        if out.len() < MAX_POINTS_PER_SHAPE {
            out.push(p1);
        }
        return;
    }
    let phi = rot_deg.to_radians();
    let (sin_p, cos_p) = phi.sin_cos();
    let dx = (p0.x - p1.x) * 0.5;
    let dy = (p0.y - p1.y) * 0.5;
    let x1p = cos_p * dx + sin_p * dy;
    let y1p = -sin_p * dx + cos_p * dy;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1. {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.);
    let den = (rx * rx * y1p * y1p + ry * ry * x1p * x1p).max(1e-9);
    let factor = (num / den).sqrt() * if large_arc == sweep { -1. } else { 1. };
    let cxp = factor * (rx * y1p / ry);
    let cyp = factor * (-ry * x1p / rx);
    let cx = cos_p * cxp - sin_p * cyp + (p0.x + p1.x) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (p0.y + p1.y) * 0.5;
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let det = ux * vy - uy * vx;
        det.atan2(dot)
    };
    let vx1 = (x1p - cxp) / rx;
    let vy1 = (y1p - cyp) / ry;
    let vx2 = (-x1p - cxp) / rx;
    let vy2 = (-y1p - cyp) / ry;
    let theta1 = angle(1., 0., vx1, vy1);
    let mut dtheta = angle(vx1, vy1, vx2, vy2);
    if !sweep && dtheta > 0. {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0. {
        dtheta += std::f32::consts::TAU;
    }
    let steps = ((dtheta.abs() / (std::f32::consts::PI / 12.)).ceil() as usize).clamp(4, 36);
    for s in 1..=steps {
        if out.len() >= MAX_POINTS_PER_SHAPE {
            break;
        }
        let a = theta1 + dtheta * (s as f32 / steps as f32);
        let (sa, ca) = a.sin_cos();
        let x = cos_p * rx * ca - sin_p * ry * sa + cx;
        let y = sin_p * rx * ca + cos_p * ry * sa + cy;
        out.push(pos2(x, y));
    }
}
