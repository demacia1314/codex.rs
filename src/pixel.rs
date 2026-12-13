use eframe::egui::*;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Art {
    Write,
    Search,
    Plugin,
    Bot,
    Folder,
    Star,
    Monitor,
    Terminal,
    Chip,
    Shield,
    Clock,
    Flask,
    Files,
    Avatar,
    Chat,
    Globe,
    Car,
    Network,
}

impl Art {
    fn sprite(self) -> (&'static str, [u32; 4]) {
        use Art::*;
        let gold = [0x8d5307, 0xd48b12, 0xffc538, 0xffed93];
        let blue = [0x183c76, 0x2b6baf, 0x45b7f4, 0x9bdfff];
        let purple = [0x4c3188, 0x8350be, 0xb083f3, 0xdcc0ff];
        let green = [0x09633a, 0x16a845, 0x49de60, 0xb5ff97];
        match self {
            Terminal => (
                "................\n.wwwwwwwwwwwwww.\n.wddddddddddddg.\n.wd1111111111dg.\n.wd1311111111dg.\n.wd1131111111dg.\n.wd1114111111dg.\n.wd1131111111dg.\n.wd1311333311dg.\n.wd1111111111dg.\n.wddddddddddddg.\n.gggggggggggggd.\n......ddd.......\n.....ggggg......\n....ggggggg.....",
                [0x121a18, 0x127d3f, 0x49de60, 0xb5ff97],
            ),
            Folder => (
                "................\n................\n..wwww..........\n.w4444w.........\n.w33334wwwwwww..\n.4333334444444w.\n.42wwwwwwwwwww4.\n.42333333333332.\n.42333333333332.\n.42333333333332.\n.42333333333332.\n.42333333333332.\n.42222222222221.\n..111111111111..",
                gold,
            ),
            Write => (
                ".............rr.\n.wwwwwwwwww.rwwr\n.wgggggggg.grrwr\n.wggggggg.4grrr.\n.wdddddd.344gg..\n.wggggg.33444...\n.wgggg.33443....\n.wddd.33443.....\n.wgg.33443.g....\n.wgg.4433.gg....\n.wg.gw23.ggg....\n.wd.d11.gggg....\n.wg...gggggd....\n.wgggggggdd.....\n.gdddddddd......",
                gold,
            ),
            Search => (
                "....gggg........\n..gw4444wg......\n.gw333333wg.....\n.g34ww3333g.....\ng433w333333g....\ng4333333322g....\ng4333333322g....\n.g33333222g.....\n.gw222222wg.....\n..gg1111ggbb....\n....gggg..bbb...\n..........bobb..\n...........bobb.\n............bobb\n.............bb.",
                blue,
            ),
            Plugin => (
                "......44w.......\n.....43334......\n.....43334......\n..44443334444...\n..43333333332...\n..43333333332...\n.44333333..22...\n43333333....2...\n43333333....2...\n.22333333..32...\n..43333333332...\n..42223332222...\n......3332......\n......3322......\n.......11.......",
                purple,
            ),
            Bot => (
                ".......ww.......\n.......dd.......\n.......dd.......\n...gwwwwwwwwg...\n..wggggggggggd..\n..w..........d..\n.ow..444444..do.\n.ow..422222..do.\n.ow..422222..do.\n.ow..422222..do.\n.ow..222222..do.\n..g..........d..\n..gddddddddddd..\n...dddddddddd...",
                blue,
            ),
            Star => (
                ".......4........\n......434.......\n......434.......\n.....43334......\n.....43334......\n.4444333334444..\n.4333333333332..\n..23333333332...\n...233333332....\n....3333332.....\n...43333332.....\n...433323332....\n...4322..232....\n...22......2....",
                gold,
            ),
            Monitor => (
                "................\n.wwwwwwwwwwwwww.\n.wddddddddddddg.\n.wd4444444444dg.\n.wd4333333322dg.\n.wd4333333222dg.\n.wd4333332222dg.\n.wd4333322222dg.\n.wd2222222222dg.\n.wddddddddddddg.\n.gggggggggggggd.\n......ddd.......\n.....ggggg......\n....ggggggg.....",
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
                "................\n..444444444.....\n.43333333332....\n.43333333332....\n.43.33.33.32....\n.43333333332....\n.43333333332.44.\n..222322222.3322\n.....32...333332\n......2..4333332\n.........4333332\n..........222322\n.............32.",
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
                "......444.......\n.....43332......\n.....43222......\n......222.......\n.......3........\n.......3........\n...333333333....\n...3.......3....\n...3.......3....\n..444.....444...\n.43332...43332..\n.43222...43222..\n..222.....222...",
                purple,
            ),
            Avatar => (
                ".....22333......\n...233444332....\n..23334333332...\n..23333332332...\n.223323323232...\n.2232232o2o22...\n.222o22oooo22...\n..2oowoowoo2....\n..2oo.oo.oo2....\n...boooooob.....\n....boooob......\n.....2ww2.......\n....4w22w4......\n...34w22w43.....\n...23w22w32.....",
                [0x181d2d, 0x242d4c, 0x3e5082, 0x849adb],
            ),
        }
    }
}

fn texture(ctx: &Context, art: Art) -> TextureHandle {
    let id = Id::new(("pixel", art));
    if let Some(handle) = ctx.data(|data| data.get_temp::<TextureHandle>(id)) {
        return handle;
    }
    let (pattern, palette) = art.sprite();
    let mut pixels = ColorImage::filled([16, 16], Color32::TRANSPARENT);
    for (row, line) in pattern.lines().enumerate() {
        for (column, code) in line.bytes().enumerate() {
            let rgb = match code {
                b'1'..=b'4' => palette[(code - b'1') as usize],
                b'w' => 0xfffef5,
                b'g' => 0xbcc1ca,
                b'd' => 0x656976,
                b'r' => 0xf45559,
                b'b' => 0x99552f,
                b'o' => 0xf3bc84,
                b'v' => 0x49c56c,
                b'c' => 0x50cfff,
                _ => continue,
            };
            pixels[(column, row)] =
                Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        }
    }
    let handle = ctx.load_texture("pixel", pixels, TextureOptions::NEAREST);
    ctx.data_mut(|data| data.insert_temp(id, handle.clone()));
    handle
}

pub fn paint(ui: &Ui, art: Art, center: Pos2, size: f32, energy: f32) {
    let texture = texture(ui.ctx(), art);
    let rect = Rect::from_center_size(
        center - vec2(0.0, energy * 2.2),
        Vec2::splat(size * (1.0 + 0.12 * energy)),
    );
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(
        texture.id(),
        rect.translate(vec2(1.0, 2.0)),
        uv,
        Color32::from_black_alpha(110),
    );
    ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
}

pub fn button(ui: &mut Ui, art: Art, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let energy = ui.ctx().animate_bool(response.id, response.hovered());
    paint(ui, art, rect.center(), 23.0, energy);
    response
        .on_hover_text(label)
        .on_hover_cursor(CursorIcon::PointingHand)
}
