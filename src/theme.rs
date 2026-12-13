use eframe::egui::*;
use lucide_icons::Icon;
use std::{fs, path::PathBuf};

pub fn logo() -> IconData {
    let mut rgba = Vec::new();
    for row in 0i32..64 {
        for column in 0i32..64 {
            let outside = ((column - 32).abs() - 16).max(0).pow(2)
                + ((row - 32).abs() - 16).max(0).pow(2)
                > 245;
            let arrow = ((column - 29) + (row - 32).abs()).abs() <= 4 && (row - 32).abs() <= 13;
            let dash = (35..=51).contains(&column) && (41..=46).contains(&row);
            rgba.extend_from_slice(&if outside {
                [0, 0, 0, 0]
            } else if arrow || dash {
                [246, 250, 255, 255]
            } else {
                [26, 33, 38, 255]
            });
        }
    }
    IconData {
        rgba,
        width: 64,
        height: 64,
    }
}

pub fn fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let root =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("Fonts");
    if let Some((name, data)) = ["msyh.ttc", "msyh.ttf", "Deng.ttf", "simhei.ttf"]
        .into_iter()
        .find_map(|name| fs::read(root.join(name)).ok().map(|data| (name, data)))
    {
        fonts
            .font_data
            .insert(name.into(), FontData::from_owned(data).into());
        // Keep Latin code glyphs in egui's bundled monospace font. A CJK
        // font in slot zero also takes over ASCII and misaligns the columns.
        fonts
            .families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, name.into());
        let mono = fonts.families.get_mut(&FontFamily::Monospace).unwrap();
        mono.insert(1.min(mono.len()), name.into());
    }
    fonts.font_data.insert(
        "lucide".into(),
        FontData::from_static(include_bytes!("../assets/pixel-controls.ttf")).into(),
    );
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .push("lucide".into());
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), vec!["lucide".into()]);
    ctx.set_fonts(fonts);
}

use crate::config::{Settings, Typography};
use codex_theme::{Palette, Rgb, ThemePack};
use std::time::Instant;

pub trait UiColor {
    fn color(self) -> Color32;
}
impl UiColor for Rgb {
    fn color(self) -> Color32 {
        let [red, green, blue] = self.0;
        Color32::from_rgb(red, green, blue)
    }
}

pub fn current(ctx: &Context) -> Palette {
    ctx.data(|data| data.get_temp::<Palette>(Id::new("active-palette")))
        .unwrap_or_else(|| ThemePack::default().palette(ctx.style().visuals.dark_mode))
}

fn selected(settings: &Settings) -> Palette {
    static CLASSIC: std::sync::LazyLock<ThemePack> = std::sync::LazyLock::new(ThemePack::default);
    if settings.custom_theme {
        settings.theme.palette(settings.dark)
    } else {
        CLASSIC.palette(settings.dark)
    }
}

pub struct Transition {
    from: Palette,
    target: Palette,
    dark: bool,
    start: Option<Instant>,
    typography: Typography,
}

impl Transition {
    pub fn new(ctx: &Context, settings: &Settings) -> Self {
        let colors = selected(settings);
        apply(ctx, settings.dark, colors, settings.typography);
        Self {
            from: colors,
            target: colors,
            dark: settings.dark,
            start: None,
            typography: settings.typography,
        }
    }

    pub fn update(&mut self, ctx: &Context, settings: &Settings) {
        if self.typography != settings.typography {
            self.typography = settings.typography;
            apply_type(ctx, self.typography);
            ctx.request_repaint();
        }
        let next = selected(settings);
        if next != self.target || self.dark != settings.dark {
            if settings.custom_theme && next.validate().is_err() {
                return;
            }
            self.from = current(ctx);
            self.target = next;
            self.start = Some(Instant::now());
            self.dark = settings.dark;
        }
        let Some(start) = self.start else {
            return;
        };
        let amount = if settings.reduced_motion {
            1.0
        } else {
            ease(start.elapsed().as_secs_f32() / 0.19)
        };
        if amount == 1.0 {
            self.start = None;
            apply(ctx, self.dark, self.target, self.typography);
            return;
        }
        apply(
            ctx,
            self.dark,
            blend(self.from, self.target, amount),
            self.typography,
        );
        ctx.request_repaint();
    }
}

fn blend(from: Palette, to: Palette, amount: f32) -> Palette {
    let mix = |left: Rgb, right: Rgb| {
        Rgb(std::array::from_fn(|index| {
            lerp(left.0[index] as f32..=right.0[index] as f32, amount).round() as u8
        }))
    };
    let background = mix(from.background, to.background);
    let readable = |old: Rgb, new: Rgb, base: Rgb| {
        let color = mix(old, new);
        if color.contrast(base) >= 2.8 {
            color
        } else if old.contrast(base) > new.contrast(base) {
            old
        } else {
            new
        }
    };
    let terminal = mix(from.terminal, to.terminal);
    Palette {
        background,
        sidebar: mix(from.sidebar, to.sidebar),
        surface: mix(from.surface, to.surface),
        bubble: mix(from.bubble, to.bubble),
        text: readable(from.text, to.text, background),
        muted: readable(from.muted, to.muted, background),
        accent: mix(from.accent, to.accent),
        border: mix(from.border, to.border),
        selection: mix(from.selection, to.selection),
        danger: mix(from.danger, to.danger),
        terminal,
        terminal_text: readable(from.terminal_text, to.terminal_text, terminal),
    }
}

pub fn apply(ctx: &Context, dark: bool, colors: Palette, typography: Typography) {
    ctx.data_mut(|data| data.insert_temp(Id::new("active-palette"), colors));
    ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.panel_fill = colors.background.color();
    visuals.window_fill = colors.surface.color();
    visuals.code_bg_color = colors.surface.color();
    visuals.extreme_bg_color = visuals.panel_fill;
    visuals.faint_bg_color = colors.sidebar.color();
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(colors.muted.color());
    visuals.hyperlink_color = colors.accent.color();
    visuals.error_fg_color = colors.danger.color();
    visuals.text_cursor.stroke.color = colors.accent.color();
    let border = colors.border.color();
    visuals.window_stroke = Stroke::new(1.0_f32, border);
    visuals.widgets.noninteractive.bg_stroke = visuals.window_stroke;
    visuals.widgets.inactive.bg_fill = visuals.faint_bg_color;
    visuals.widgets.inactive.weak_bg_fill = visuals.faint_bg_color;
    visuals.widgets.hovered.bg_fill = border;
    visuals.widgets.hovered.weak_bg_fill = border;
    visuals.selection.bg_fill = colors.selection.color();
    visuals.selection.stroke.color = colors.text.color();
    visuals.widgets.active.bg_fill = colors.selection.color();
    visuals.widgets.active.weak_bg_fill = colors.selection.color();
    visuals.widgets.noninteractive.fg_stroke.color = colors.text.color();
    visuals.widgets.noninteractive.corner_radius = CornerRadius::ZERO;
    visuals.window_corner_radius = CornerRadius::same(5);
    visuals.menu_corner_radius = CornerRadius::same(4);
    visuals.window_stroke = Stroke::new(1.0_f32, border.lerp_to_gamma(colors.accent.color(), 0.22));
    for state in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        state.corner_radius = CornerRadius::ZERO;
        state.fg_stroke = Stroke::new(1.0_f32, colors.text.color());
        state.bg_stroke = Stroke::NONE;
        state.expansion = 0.0;
    }
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.button_padding = vec2(8.0, 5.0);
        style.spacing.item_spacing = vec2(6.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.scroll.bar_width = 7.0;
        style.spacing.scroll.floating_width = 3.0;
        style.spacing.scroll.handle_min_length = 32.0;
        style.spacing.scroll.dormant_handle_opacity = 0.32;
        style.url_in_tooltip = true;
    });
    apply_type(ctx, typography);
}

fn apply_type(ctx: &Context, typography: Typography) {
    let base = f32::from(typography.interface);
    ctx.style_mut(|style| {
        for (kind, size) in [
            (TextStyle::Button, (base - 1.0).max(12.0)),
            (TextStyle::Small, (base - 2.0).max(11.0)),
            (TextStyle::Body, base),
            (TextStyle::Heading, base + 6.0),
        ] {
            style.text_styles.insert(kind, FontId::proportional(size));
        }
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::monospace(f32::from(typography.code)),
        );
        style.text_styles.insert(
            TextStyle::Name("terminal".into()),
            FontId::monospace(f32::from(typography.terminal)),
        );
    });
}

pub fn ink(ui: &Ui) -> Color32 {
    ui.visuals().text_color()
}
pub fn muted(ui: &Ui) -> Color32 {
    ui.visuals().weak_text_color()
}
pub fn line(ui: &Ui) -> Stroke {
    ui.visuals().widgets.noninteractive.bg_stroke
}
pub fn accent(ui: &Ui) -> Color32 {
    ui.visuals().hyperlink_color
}
pub fn icon(symbol: Icon, size: f32) -> RichText {
    RichText::new(char::from(symbol)).font(FontId::new(size, FontFamily::Name("icons".into())))
}
pub fn tool(ui: &mut Ui, symbol: Icon, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let hover = ui
        .ctx()
        .animate_bool(response.id.with("hover"), response.hovered());
    let press = ui.ctx().animate_bool_with_time(
        response.id.with("press"),
        response.is_pointer_button_down_on(),
        ui.style().animation_time * 0.38,
    );
    let tint = if matches!(symbol, Icon::X) && response.hovered() {
        Color32::from_rgb(235, 72, 84)
    } else {
        ink(ui)
    };
    crate::widgets::panel(
        ui.painter(),
        rect.shrink(press.round()),
        tint.gamma_multiply(hover * 0.10),
        Stroke::new(1.0_f32, tint.gamma_multiply(hover * 0.25)),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        char::from(symbol),
        FontId::new(16.0, FontFamily::Name("icons".into())),
        tint,
    );
    response
        .on_hover_text(label)
        .on_hover_cursor(CursorIcon::PointingHand)
}

pub fn ease(progress: f32) -> f32 {
    let value = progress.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

pub fn reveal(ctx: &Context, start: std::time::Instant) -> f32 {
    if ctx.style().animation_time == 0.0 {
        return 1.0;
    }
    let progress = (start.elapsed().as_secs_f32() / 0.26).min(1.0);
    if progress < 1.0 {
        ctx.request_repaint();
    }
    1.0 - (1.0 - progress).powi(3)
}
pub fn primary(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        crate::widgets::Button::new(RichText::new(label).color(ui.visuals().panel_fill))
            .fill(ink(ui))
            .min_size(vec2(80.0, 32.0)),
    )
}
pub fn short(value: &str, count: usize) -> String {
    match value.char_indices().nth(count) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_owned(),
    }
}
pub fn file_name(path: &str) -> &str {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

pub fn surface(ui: &Ui) -> Color32 {
    ui.visuals().code_bg_color
}

#[test]
fn reduced_motion_switch_is_immediate() {
    let ctx = Context::default();
    let mut settings = Settings {
        dark: true,
        reduced_motion: true,
        ..Default::default()
    };
    let mut transition = Transition::new(&ctx, &settings);
    assert_eq!(current(&ctx), settings.theme.dark);
    settings.dark = false;
    transition.update(&ctx, &settings);
    assert_eq!(current(&ctx), settings.theme.light);
    assert!(transition.start.is_none());
    settings.custom_theme = true;
    settings.theme.light.accent = Rgb::new(0x125faa);
    transition.update(&ctx, &settings);
    assert_eq!(
        ctx.style().visuals.hyperlink_color,
        Color32::from_rgb(0x12, 0x5f, 0xaa)
    );
}
