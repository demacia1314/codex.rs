//! Pixel art and cut-corner panels shared by desktop and mobile.
use egui::emath::GuiRounding;
use egui::*;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Art {
    Guide,
    Graph,
    Diff,
    Clipboard,
    Bug,
    Idea,
    Fork,
    Write,
    Search,
    Plugin,
    Bot,
    Agent(u8),
    Folder,
    MintFolder,
    Star,
    Monitor,
    Terminal,
    Chip,
    Shield,
    Clock,
    Flask,
    Files,
    Avatar,
    Prompt,
    Phone,
    Keyboard,
    Chat,
    Globe,
    Car,
    Network,
}

impl Art {
    pub fn agent(name: &str) -> Self {
        Self::Agent(
            (name
                .bytes()
                .fold(0u32, |a, n| a.wrapping_mul(31).wrapping_add(n.into()))
                % 6) as u8,
        )
    }
    fn sprite(self) -> (&'static str, [u32; 4]) {
        use Art::*;
        let gold = [0x89501c, 0xe09228, 0xffc34b, 0xffeaaa];
        let blue = [0x183c76, 0x2b6baf, 0x45b7f4, 0x9bdfff];
        let purple = [0x412572, 0x7249bd, 0xb08afa, 0xe3ccff];
        let green = [0x09633a, 0x16a845, 0x49de60, 0xb5ff97];
        match self {
            Guide => (
                ".......44.......\n.......33.......\n.......22.......\n...444ww44444...\n..433333333332..\n.43311111111332.\n.43111111111132.\n4321133111331122\n4321133111331122\n4321111111111122\n.43211111111122.\n.23322222222232.\n..233333333332..\n...1222222221...",
                [0x08282a, 0x119285, 0x4df8c4, 0xbdfff2],
            ),
            Graph => (
                "............44..\n...........4332.\n...........4332.\n...........4332.\n.......44..4332.\n......4332.4332.\n......4332.4332.\n......4332.4332.\n..44..4332.4332.\n.4332.4332.4332.\n.4332.4332.4332.\n.4332.4332.4332.\n.2221.2221.2221.",
                gold,
            ),
            Diff => (
                "....uuuuuuu.....\n...uwwwwwwwu....\n...uwgggggwau...\n...uwgggggwwu...\n...uwgggggggu...\n.4444444ggggu...\n433333332pppppp.\n4333ww332rrrrrrp\n4333ww332rrrrrrp\n43wwwwww2rwwwwrp\n43wwwwww2rwwwwrp\n4333ww332rrrrrrp\n4333ww332rrrrrrp\n.22222221pppppp.",
                blue,
            ),
            Clipboard => (
                "......gggg......\n.....gwwwdg.....\n..333gddddd333..\n.3444ddgggd4442.\n.34wwwwwwwwwww2.\n.34w2w333333ww2.\n.34wwwwwwwwwww2.\n.34w2w333333ww2.\n.34wwwwwwwwwww2.\n.34w2w333333ww2.\n.34wwwwwwwwwww2.\n.34w2w3333wwww2.\n.34wwwwwwwwwww2.\n.34444444444442.\n..222222222222..",
                blue,
            ),
            Bug => (
                "...33......33...\n....3......3....\n.....344443.....\n....43333332....\n.3...222222...3.\n.33.44441444.33.\n..343333133332..\n...43333133332..\n3334333313333223\n...43333133332..\n..343333133332..\n.33.333313332.3.\n.3...3331332..3.\n......22222.....",
                [0x821641, 0xb41549, 0xff4366, 0xff9ca3],
            ),
            Idea => (
                ".......44.......\n...4...33...4...\n..43........34..\n......4444......\n.....4ww443.....\n....4w433332....\n.33.44333332.33.\n....43333332....\n....43333332....\n...3.332232..3..\n..43..3222...34.\n......gggg......\n......dddd......\n......gggg......\n.......dd.......",
                gold,
            ),
            Terminal => (
                "................\n.wwwwwwwwwwwwww.\n.wddddddddddddg.\n.wd1111111111dg.\n.wd1311111111dg.\n.wd1131111111dg.\n.wd1114111111dg.\n.wd1131111111dg.\n.wd1311333311dg.\n.wd1111111111dg.\n.wddddddddddddg.\n.gggggggggggggd.\n......ddd.......\n.....ggggg......\n....ggggggg.....",
                [0x121a18, 0x127d3f, 0x49de60, 0xb5ff97],
            ),
            MintFolder => (Folder.sprite().0, [0x085644, 0x14ac78, 0x44f7ac, 0xc2ffdd]),
            Folder => (
                ".44444..........\n4333334.........\n43333334444444..\n432222233333332.\n42wwwwwwwwwwww2.\n4444444444444444\n4333333333333332\n4333333333333332\n4333333333333332\n4333333333333332\n4333333333333332\n4333333333333332\n.22222222222221.",
                gold,
            ),
            Fork => (
                "..4444....4444..\n.433332..433332.\n.431132..431132.\n.431132..431132.\n.233332..233332.\n..2332....2332..\n...32......32...\n...32.....332...\n...333333332....\n...32222222.....\n..4444..........\n.433332.........\n.431132.........\n.431132.........\n.233332.........\n..2222..........",
                [0x085644, 0x14ac78, 0x44f7ac, 0xc2ffdd],
            ),
            Write => (
                "..wwwwwwww...pp.\n.wgggggggg..prrp\n.wggggggg..wwrrp\n.wgddddd..4ggwr.\n.wggggg..4334g..\n.wgggg..43332...\n.wgdd..43332....\n.wgg..43332..g..\n.wg..43332..wg..\n.wg..ww32..wwg..\n.wg..kww..wwwg..\n.wg..kk..wwwwg..\n.wggggggggggwg..\n.wwwwwwwwwwwwg..\n..ggggggggggg...",
                gold,
            ),
            Search => (
                "....4444........\n..44wwww44......\n.4w43333334.....\n.443ww33334.....\n4w3w33333334....\n4w3w33333324....\n443333333224....\n443333332224....\n.4333332224.....\n.4322222243.....\n..44222243gg....\n....3333..goo...\n...........goo..\n............boo.\n.............bo2\n..............2.",
                blue,
            ),
            Plugin => (
                "......44w.......\n.....43334......\n.....43334......\n..44443334444...\n..43333333332...\n..43333333332...\n.44333333..22...\n43333333....2...\n43333333....2...\n.22333333..32...\n..43333333332...\n..42223332222...\n......3332......\n......3322......\n.......11.......",
                purple,
            ),
            Agent(n) => (
                ".......44.......\n.......33.......\n...4444444444...\n..433333333332..\n.43311111111332.\n.4311ww11ww1132.\n.4311ww11ww1132.\n.43111111111132.\n..322222222222..\n...1111111111...\n.....444444.....\n...4323ww2324...\n...2323332322...\n...1122222211...\n.....11..11.....",
                match n {
                    0 => purple,
                    1 => green,
                    2 => gold,
                    3 => [0x733453, 0xb94171, 0xf477ae, 0xffced8],
                    4 => [0x105f69, 0x14aba7, 0x49f4e7, 0xccfffa],
                    _ => blue,
                },
            ),
            Bot => (
                ".......44.......\n.......33.......\n.......22.......\n...4wwwwwwww4...\n..4wwwwwwwwww4..\n.4w3111111113w4.\n.4w1111111111w4.\no4w11cc11cc11w4o\no4w11cc11cc11w4o\no4w1111111111w4o\n.3w3111111113w3.\n.23wwwwwwwwww32.\n..233333333332..\n....22222222....\n......3443......",
                blue,
            ),
            Star => (
                ".......44.......\n.......43.......\n......4332......\n......4332......\n.....433332.....\n4444433333344444\n.43333333333332.\n..233333333332..\n...2333333332...\n....33333332....\n...4333333322...\n...4333223332...\n...4322..2332...\n...22......22...",
                gold,
            ),
            Monitor => (
                ".wwwwwwwwwwwwww.\nwggggggggggggggg\nwg111111111111dg\nwg144444433331dg\nwg144444333331dg\nwg144443333321dg\nwg144433333221dg\nwg143333332221dg\nwg133333322221dg\nwg111111111111dg\nwgggggggggggvggg\n.dddddddddddddd.\n......gggg......\n......gddd......\n....wggggggg....",
                blue,
            ),
            Chip => (
                "....4..4..4.....\n....4..4..4.....\n..44444444444...\n..4.........3...\n444.3333333.344.\n..4.3222223.3...\n..4.3222223.3...\n444.3222223.344.\n..4.3222223.3...\n..4.3222223.3...\n444.3333333.344.\n..4.........3...\n..33333333333...\n....3..3..3.....\n....3..3..3.....",
                purple,
            ),
            Shield => (
                ".......4........\n.....44344......\n...443222344....\n.4432222222344..\n.4321111111234..\n.4211111111123..\n.421111111w123..\n.4211w111w1123..\n..3211w1w1123...\n..32111w11123...\n...321111123....\n....3211123.....\n.....32123......\n......333.......\n.......3........",
                green,
            ),
            Clock => (
                "..444......444..\n.43322....22334.\n.432..4444..234.\n..2.43333334.2..\n...43wwwwww34...\n..43wwwdwwww32..\n..43wwwdwwww32..\n..43wwwdddww32..\n..43wwwwwwww32..\n..43wwwwwwww32..\n...23wwwwww32...\n....23333332....\n....d222222d....\n...dd......dd...",
                gold,
            ),
            Flask => (
                "......3..4......\n....4...........\n.....wwwwww.....\n......g..g......\n......g..g......\n......g..g......\n.....w....g.....\n.....w3333g.....\n....w344333g....\n...w34333332g...\n...w33333232g...\n..w3332333322g..\n..w2222222222g..\n...gggggggggg...",
                green,
            ),
            Files => (
                "..wwwwww........\n.w444444w.......\n.w3333333w......\n.w3wwwwwww......\n.w3333.wwwww....\n.w3ww.w44444w...\n.w333.w333334w..\n.w3ww.w3wwww3g..\n.w333.w333333g..\n.gggg.w3wwww3g..\n......w333333g..\n......w3wwww3g..\n......w333333g..\n......gggggggg..",
                purple,
            ),
            Chat => (
                "..4444444444....\n.433333333332...\n.433333333332...\n.433333333332...\n.43k33k33k332...\n.433333333332...\n.433333333332.4.\n..2223222222.332\n.....32.....3332\n......2..4333332\n.........4333332\n..........222322\n.............32.\n..............2.",
                purple,
            ),
            Globe => (
                ".....44444......\n...44vvv3344....\n..4vvvvv33334...\n.4vvv333333vv4..\n.433v33333vvvv..\n433333333vvvvv2.\n4333vvv333vvv32.\n433vvvvvv33v332.\n4333vvvvv333332.\n.2333vvv333332..\n.2233vvv333322..\n..222vv333322...\n...222v22222....\n.....11111......",
                blue,
            ),
            Car => (
                "................\n................\n.....4444444....\n....432332234...\n...43cc3cc223...\n..43ccc3ccc223..\n.43333333333334.\n4333333333333332\n4ww3333333333rr2\n332..233333..232\n22.gg.2222.gg.22\n...dd......dd...",
                green,
            ),
            Network => (
                "......4444......\n.....433332.....\n.....433332.....\n.....433332.....\n......2222......\n.......33.......\n.......33.......\n...3333333333...\n...3........3...\n...3........3...\n.4444.....4444..\n433332...433332.\n433332...433332.\n433332...433332.\n.2222.....2222..",
                purple,
            ),
            Keyboard => (
                "..444444444444..\n.43333333333332.\n4311111111111132\n4314414414414412\n4311111111111132\n4311441441441132\n4311111111111132\n4314414444414412\n4311111111111132\n.22222222222222.",
                [0x362652, 0x7148aa, 0xac86ee, 0xf2e3ff],
            ),
            Prompt => (
                "..222222222222..\n.22111111111122.\n2211111111111122\n2211111111111122\n221ww11111111122\n2211ww1111111122\n22111ww111111122\n2211ww1111111122\n221ww11144444122\n2211111144444122\n2211111111111122\n.22111111111122.\n..222222222222..",
                [0x111617, 0xff8855, 0xffc49b, 0x4ceca7],
            ),
            Phone => (
                "....44444444....\n...4333333322...\n...4311111122...\n...4311111122...\n...4311111122...\n...4311111122...\n...431111v122...\n...431v1v1122...\n...4311v11122...\n...4311111122...\n...4311111122...\n...4311111122...\n...4311111122...\n...4333443322...\n...2333333322...\n....22222222....",
                [0x152534, 0x97551e, 0xff9651, 0xffddb0],
            ),
            Avatar => (
                ".....222222.....\n...2233333322...\n..234433344332..\n..244333333332..\n.23333233233322.\n.23332232o22332.\n.232oo22ooo2322.\n.22o11oooo11o22.\n.2oo1woooo1woo2.\n..2oppooooppo2..\n...2oooooooo2...\n.....22oo22.....\n....34w33w43....\n...34w2cc2w43...\n...3222332223...\n...1222222221...",
                [0x20223e, 0x313465, 0x5356a7, 0x9299ff],
            ),
        }
    }
}

const GRID: usize = 18;

fn raster(art: Art, dark: bool) -> ColorImage {
    let (pattern, palette) = art.sprite();
    let mut pixels = ColorImage::filled([GRID, GRID], Color32::TRANSPARENT);
    let rows = pattern.lines().count();
    let mut bounds = [GRID, 0, GRID, 0];
    for (y, line) in pattern.lines().enumerate() {
        for (x, cell) in line.bytes().enumerate() {
            if cell != b'.' {
                bounds = [
                    bounds[0].min(x),
                    bounds[1].max(x),
                    bounds[2].min(y),
                    bounds[3].max(y),
                ];
            }
        }
    }
    let [left, right, top, bottom] = bounds;
    debug_assert!(rows <= 16 && right < 16);
    let ox = (GRID - (right - left + 1)) / 2;
    let oy = (GRID - (bottom - top + 1)) / 2;
    for (y, line) in pattern.lines().enumerate() {
        for (x, cell) in line.bytes().enumerate() {
            let rgb = match cell {
                b'1'..=b'4' => palette[(cell - b'1') as usize],
                b'w' => 0xfffcf5,
                b'g' => 0xbec7dd,
                b'd' => 0x575d77,
                b'k' => 0x292040,
                b'r' => 0xfc535c,
                b'p' => 0xff999c,
                b'b' => 0x99552f,
                b'o' => 0xffd09a,
                b'v' => 0x54d779,
                b'c' => 0x5efaff,
                b'u' => 0xb187ff,
                b'a' => 0x7146b8,
                _ => continue,
            };
            pixels[(x - left + ox, y - top + oy)] =
                Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        }
    }
    // Ink only the four-connected rim. Interior holes stay readable on white.
    let rim = if dark {
        Color32::from_rgb(24, 22, 42)
    } else {
        Color32::from_rgb(58, 54, 85)
    };
    for y in 1..GRID - 1 {
        for x in 1..GRID - 1 {
            let pixel = pixels[(x, y)];
            if pixel == Color32::TRANSPARENT || pixel == rim {
                continue;
            }
            for pos in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if pixels[pos] == Color32::TRANSPARENT {
                    pixels[pos] = rim;
                }
            }
        }
    }
    pixels
}

fn texture(ctx: &Context, art: Art, dark: bool) -> TextureHandle {
    let id = Id::new(("pixel", art, dark));
    if let Some(handle) = ctx.data(|data| data.get_temp::<TextureHandle>(id)) {
        return handle;
    }
    let handle = ctx.load_texture("pixel", raster(art, dark), TextureOptions::NEAREST);
    ctx.data_mut(|data| data.insert_temp(id, handle.clone()));
    handle
}

fn pixel_rect(center: Pos2, size: f32, energy: f32, ppp: f32) -> Rect {
    let physical = size * ppp;
    let integer = (physical / GRID as f32).round().max(1.) * GRID as f32;
    let side = if (integer - physical).abs() <= physical * 0.14 {
        integer
    } else {
        physical.round().max(GRID as f32)
    };
    let xy = center.to_vec2() * ppp - vec2(side / 2., side / 2. + energy * 1.8 * ppp);
    Rect::from_min_size(
        pos2(xy.x.round() / ppp, xy.y.round() / ppp),
        Vec2::splat(side / ppp),
    )
}

pub fn paint(ui: &Ui, art: Art, center: Pos2, size: f32, energy: f32) {
    let texture = texture(ui.ctx(), art, ui.visuals().dark_mode);
    let rect = pixel_rect(center, size, energy, ui.painter().pixels_per_point());
    ui.painter().image(
        texture.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}

#[cfg(test)]
#[test]
fn sprites_have_theme_ink_and_never_rescale_during_hover() {
    use Art::*;
    for art in [
        Fork,
        Write,
        Search,
        Plugin,
        Bot,
        Agent(0),
        Folder,
        MintFolder,
        Star,
        Monitor,
        Terminal,
        Chip,
        Shield,
        Clock,
        Flask,
        Files,
        Avatar,
        Prompt,
        Phone,
        Keyboard,
        Chat,
        Globe,
        Car,
        Network,
    ] {
        let dark = raster(art, true);
        let light = raster(art, false);
        assert_ne!(dark.pixels, light.pixels);
        assert!(dark.pixels.iter().all(|c| matches!(c.a(), 0 | 255)));
    }
    for ppp in [1., 1.25, 1.5, 1.75, 2.] {
        let rect = |k| pixel_rect(pos2(21.3, 73.7), 23., k, ppp);
        for k in [0., 0.4, 1.] {
            let r = rect(k);
            assert!((r.width() - rect(0.).width()).abs() < 0.001);
            for p in [r.left(), r.right(), r.top(), r.bottom()] {
                assert!((p * ppp - (p * ppp).round()).abs() < 0.001);
            }
        }
    }
}

pub fn button(ui: &mut Ui, art: Art, label: &str) -> Response {
    icon_button(ui, art).on_hover_text(label)
}
pub fn icon_button(ui: &mut Ui, art: Art) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let energy = ui.ctx().animate_bool(response.id, response.hovered());
    paint(ui, art, rect.center(), 23.0, energy);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn logo() -> IconData {
    let image = raster(Art::Prompt, true);
    let mut rgba = Vec::with_capacity(72 * 72 * 4);
    for y in 0..72 {
        for x in 0..72 {
            rgba.extend_from_slice(&image[(x / 4, y / 4)].to_array());
        }
    }
    IconData {
        rgba,
        width: 72,
        height: 72,
    }
}
pub fn panel(painter: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    let shape = panel_shape(painter, rect, fill, stroke);
    if !matches!(shape, Shape::Noop) {
        painter.add(shape);
    }
}
pub fn panel_shape(painter: &Painter, rect: Rect, fill: Color32, stroke: Stroke) -> Shape {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    if !painter.is_visible() || !painter.clip_rect().intersects(rect) || !rect.is_positive() {
        return Shape::Noop;
    }
    // A single mesh with non-overlapping strips keeps translucent corners crisp.
    let ppp = painter.pixels_per_point();
    let unit = (2. * ppp).round() / ppp;
    let edge = (stroke.width * ppp).round() / ppp;
    if rect.width() < 8. * unit || rect.height() < 6. * unit || edge > unit {
        return epaint::RectShape::new(rect, 1, fill, stroke, StrokeKind::Inside).into();
    }
    let mut mesh = Mesh::default();
    let mut strip = |x: f32, y: f32, w: f32, h: f32, color: Color32| {
        if w > 0. && h > 0. && color != Color32::TRANSPARENT {
            mesh.add_colored_rect(
                Rect::from_min_size(rect.min + vec2(x, y), vec2(w, h)),
                color,
            );
        }
    };
    let (w, h) = (rect.width(), rect.height());
    for bottom in [false, true] {
        let line = |y: f32, dy: f32| if bottom { h - y - dy } else { y };
        strip(unit * 2., line(0., edge), w - 4. * unit, edge, stroke.color);
        strip(
            unit * 2. + edge,
            line(edge, unit - edge),
            w - 4. * unit - 2. * edge,
            unit - edge,
            fill,
        );
        strip(
            unit + edge,
            line(unit, unit),
            w - 2. * (unit + edge),
            unit,
            fill,
        );
        for right in [false, true] {
            let x = if right { w - unit - edge } else { unit };
            strip(x, line(unit, unit), edge, unit, stroke.color);
            let x = if right {
                w - 2. * unit - edge
            } else {
                2. * unit
            };
            strip(x, line(edge, unit - edge), edge, unit - edge, stroke.color);
        }
    }
    for x in [0., w - edge] {
        strip(x, 2. * unit, edge, h - 4. * unit, stroke.color);
    }
    strip(edge, 2. * unit, w - 2. * edge, h - 4. * unit, fill);
    mesh.into()
}

#[cfg(test)]
#[test]
fn ios_atlas_matches_native_pixel_art() {
    // Keep the public web assets independent of the APK while sharing this
    // exact 18x18 raster. CSS offsets correspond to this row, in order.
    use Art::*;
    use std::fmt::Write;
    let arts = [
        Prompt, Write, Fork, Chip, Keyboard, Monitor, Avatar, Shield, Star, Phone, Chat, Files,
        Terminal, Network, Clock, Folder, Plugin, Search, Guide, Graph, Diff, Clipboard, Bug, Idea,
        Flask,
    ];
    let w = GRID * arts.len();
    let h = 2 * GRID;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" shape-rendering="crispEdges">"#
    );
    for (row, dark) in [true, false].into_iter().enumerate() {
        for (col, art) in arts.iter().enumerate() {
            let image = raster(*art, dark);
            let mut paths = std::collections::BTreeMap::<u32, String>::new();
            for y in 0..GRID {
                let mut x = 0;
                while x < GRID {
                    let c = image[(x, y)];
                    let a = x;
                    x += 1;
                    while x < GRID && image[(x, y)] == c {
                        x += 1;
                    }
                    if c == Color32::TRANSPARENT {
                        continue;
                    }
                    let key = u32::from_be_bytes([0, c.r(), c.g(), c.b()]);
                    let n = x - a;
                    write!(paths.entry(key).or_default(), "M{a} {y}h{n}v1h-{n}z").unwrap();
                }
            }
            write!(
                svg,
                "\n<g id=\"{art:?}-{row}\" transform=\"translate({} {})\">",
                col * GRID,
                row * GRID
            )
            .unwrap();
            for (color, path) in paths {
                write!(svg, "<path fill=\"#{color:06x}\" d=\"{path}\"/>").unwrap();
            }
            svg.push_str("</g>");
        }
    }
    svg.push_str("\n</svg>\n");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pocket/pixels.svg");
    if std::env::var("CODEX_REBUILD_IOS_ICONS").as_deref() == Ok("1") {
        std::fs::write(&path, &svg).unwrap();
    }
    assert!(
        std::fs::read_to_string(&path)
            .as_deref()
            .is_ok_and(|s| s.replace("\r\n", "\n") == svg),
        "Refresh pixels.svg using CODEX_REBUILD_IOS_ICONS=1 and this test"
    );
}
