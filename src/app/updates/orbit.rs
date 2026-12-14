//! The backdrop is built on a 2 pt grid. Only the foreground moves, so
//! the title and controls keep their position during every update phase.
use super::*;
use eframe::egui::emath::GuiRounding;

#[derive(Default, Clone)]
struct Flight {
    frame: u64,
    time: f32,
    coast: f32,
}

fn flight(ui: &Ui, response: &Response, boost: bool) -> f32 {
    if ui.style().animation_time <= 0. {
        return 0.;
    }
    let dt = ui.input(|i| i.stable_dt.min(0.05));
    let frame = ui.ctx().cumulative_frame_nr();
    let running = boost || response.hovered();
    let (time, moving) = ui.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<Flight>(response.id.with("orbit"));
        if running || frame > state.frame + 1 || state.frame == 0 {
            state.coast = 1.;
        }
        if state.frame != frame {
            state.frame = frame;
            state.time += dt * state.coast * if boost { 1.7 } else { 1. };
            state.coast = (state.coast - dt * 0.68).max(0.);
        }
        (state.time, state.coast > 0.)
    });
    if moving {
        ui.ctx().request_repaint();
    }
    time
}

const SKY: Color32 = Color32::from_rgb(10, 15, 36);
const MINT: Color32 = Color32::from_rgb(93, 247, 187);
const LILAC: Color32 = Color32::from_rgb(174, 155, 255);

fn planet(mesh: &mut Mesh, center: Pos2, unit: f32) {
    // Elliptical rings pass behind the lit hemisphere and across the
    // shaded foreground. Merge each run of equal colors into one quad.
    let bands = [
        Color32::from_rgb(122, 255, 235),
        Color32::from_rgb(72, 220, 216),
        Color32::from_rgb(42, 176, 201),
        Color32::from_rgb(48, 114, 182),
        Color32::from_rgb(54, 73, 152),
        Color32::from_rgb(53, 43, 107),
    ];
    for y in -16..=16 {
        let mut start = -30;
        let mut previous = None;
        for x in -30..=31 {
            let v = y * 4 + x;
            let ring = x * x + v * v;
            let radius = x * x + y * y;
            let color = if (v >= 0 || radius > 241) && (480..=850).contains(&ring) {
                match ring {
                    480..=525 => Some(Color32::from_rgb(113, 114, 213)),
                    585..=744 => Some(if v >= 0 {
                        Color32::from_rgb(255, 207, 144)
                    } else {
                        LILAC
                    }),
                    745..=797 => Some(Color32::from_rgb(186, 103, 157)),
                    _ => None,
                }
            } else if radius <= 241 {
                let d = (x + 9) * (x + 9) + (y + 10) * (y + 10);
                let stripe = match v {
                    -36..=-32 | -7..=2 | 14..=18 => 1,
                    _ => 0,
                };
                let index = (d as usize / 128 + stripe).min(5);
                Some(if radius > 215 && v < 0 {
                    MINT
                } else {
                    bands[index]
                })
            } else {
                None
            };
            if color != previous {
                if let Some(tint) = previous {
                    let at = center + vec2(start as f32, y as f32) * unit;
                    mesh.add_colored_rect(
                        Rect::from_min_size(at, vec2((x - start) as f32, 1.) * unit),
                        tint,
                    );
                }
                previous = color;
                start = x;
            }
        }
    }
}

pub(super) fn show(ui: &mut Ui, busy: bool) {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 152.), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    let time = flight(ui, &response, busy);
    let p = ui.painter_at(r);
    let ppp = p.pixels_per_point();
    let unit = (2. * ppp).round().max(1.) / ppp;
    let mut mesh = Mesh::default();
    let compact = r.width() < 500.;
    let has_planet = r.width() >= 440.;
    let inset = if compact { 16. } else { 26. };
    let word = r.left_center() + vec2(inset, -15.);
    // A stepped twilight horizon with two layers of silhouetted terrain.
    for i in 0..19 {
        let y = i as f32 * 8.;
        let color = SKY.lerp_to_gamma(Color32::from_rgb(71, 48, 128), (y / r.height()).powi(2));
        mesh.add_colored_rect(
            Rect::from_min_size(r.min + vec2(0., y), vec2(r.width(), 8.)),
            color,
        );
    }
    let field = (r.width() - 177.).max(1.);
    for i in 0..(field / 6.) as usize {
        let f = i as f32;
        let layer = (i % 3 + 1) as f32;
        let x = (f * 129.43 - time * layer * 9.).rem_euclid(field);
        let y = (f * 79.4 + 21.).rem_euclid(129.);
        let at = (r.min + vec2(177. + x, y)).round_to_pixels(ppp);
        let tone = if i % 3 == 0 { LILAC } else { Color32::WHITE };
        let color = SKY.lerp_to_gamma(
            tone,
            (x / 75.).min(1.) * (0.26 * layer + 0.13 * (f + time * 4.).sin()),
        );
        let ray = if i % 11 == 0 {
            8.
        } else if busy {
            layer * 3.
        } else {
            2.
        };
        mesh.add_colored_rect(Rect::from_center_size(at, vec2(ray, 2.)), color);
        if i % 11 == 0 {
            mesh.add_colored_rect(Rect::from_center_size(at, vec2(2., 8.)), color);
        }
    }
    if has_planet {
        planet(
            &mut mesh,
            (r.right_center() - vec2(88., 15.)).round_to_pixels(ppp),
            unit,
        );
    }
    for (height, color) in [(18., Color32::from_rgb(37, 35, 85)), (10., SKY)] {
        for i in 0..(r.width() / 6.).ceil() as usize {
            let x = i as f32 * 6.;
            let h = (height * (1. + (x * 0.03 + height).sin() * 0.46 + (x * 0.13).sin() * 0.16)
                / 3.)
                .round()
                * 3.;
            mesh.add_colored_rect(
                Rect::from_min_size(r.left_bottom() + vec2(x, -h), vec2(6., h)),
                color,
            );
        }
    }
    p.add(Shape::mesh(mesh));
    if r.width() >= 288. {
        let scale = if compact { unit } else { 2. * unit };
        // Clear the planet's full ring, nose and hover excursion even at
        // fractional DPI where rounding the grid increases its size.
        let offset = if has_planet {
            (r.width() * 0.34).clamp(88. + 30. * unit + 8. * scale + 23., 296.)
        } else {
            56.
        };
        let at = r.right_center()
            + vec2(
                -offset + 7. * (time * 2.).sin(),
                10. + 5. * (time * 3.).sin(),
            );
        for i in 0..16 {
            let age = (i as f32 / 16. + time * 1.35).fract();
            let tail = at
                + vec2(
                    -scale * 8. - age * 110.,
                    (6. + 10. * age) * (i as f32 * 14.).sin(),
                );
            if tail.x - r.left() > 197. {
                let color = Color32::from_rgb(255, 182, 77).lerp_to_gamma(LILAC, age);
                p.rect_filled(
                    Rect::from_center_size(tail, vec2(10. - age * 7., 2.)),
                    0,
                    color.gamma_multiply(1. - age),
                );
            }
        }
        ship(&p, at.round_to_pixels(ppp), scale, time);
    }
    let font = FontId::monospace(if compact { 28. } else { 34. });
    let title = p.text(
        word,
        Align2::LEFT_CENTER,
        "codex",
        font.clone(),
        Color32::WHITE,
    );
    p.text(
        title.right_center(),
        Align2::LEFT_CENTER,
        ".rs",
        font,
        Color32::from_rgb(255, 143, 94),
    );
    let tag = p.text(
        word + vec2(1., 36.),
        Align2::LEFT_CENTER,
        format!("v{VERSION}"),
        FontId::monospace(15.),
        MINT,
    );
    if r.width() > 260. {
        p.text(
            tag.right_center() + vec2(15., 0.),
            Align2::LEFT_CENTER,
            "Windows x64",
            FontId::proportional(14.),
            Color32::from_rgb(200, 210, 239),
        );
    }
    pixel::panel(
        &p,
        r,
        Color32::TRANSPARENT,
        Stroke::new(1_f32, Color32::from_rgb(65, 65, 113)),
    );
}
