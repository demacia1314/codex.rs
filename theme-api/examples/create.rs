use codex_theme::{Rgb, ThemePack};

fn main() -> anyhow::Result<()> {
    let mut pack = ThemePack {
        name: "薄荷".into(),
        ..ThemePack::default()
    };
    pack.dark.accent = Rgb::new(0x74f5cc);
    pack.light.accent = Rgb::new(0x006d58);
    let json = pack.to_json()?;
    println!("{json}");
    Ok(())
}
