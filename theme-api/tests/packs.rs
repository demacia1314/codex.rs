use codex_theme::{MAX_BYTES, Rgb, ThemePack};

#[test]
fn dual_mode_roundtrip() {
    let mut theme = ThemePack::from_json(include_bytes!("../examples/lagoon.json")).unwrap();
    let light = theme.light;
    theme.dark.accent = Rgb::new(0xfedcba);
    let json = theme.to_json().unwrap();
    assert!(json.contains("#FEDCBA"));
    let restored = ThemePack::from_json(json.as_bytes()).unwrap();
    assert_eq!(restored.palette(false), light);
    assert_eq!(restored, theme);
}

#[test]
fn invalid_pack_is_rejected() {
    let theme = ThemePack::default();
    let json = theme.to_json().unwrap();
    assert!(ThemePack::from_json(json.replace("#030303", "#abc").as_bytes()).is_err());
    assert!(ThemePack::from_json(json.replace("#030303", "#F2F2F2").as_bytes()).is_err());
    assert!(
        ThemePack::from_json(json.replace("\"version\": 1", "\"version\": 2").as_bytes()).is_err()
    );
    assert!(ThemePack::from_json(json.replacen('{', "{\"execute\":true,", 1).as_bytes()).is_err());
    assert!(ThemePack::from_json(&vec![b' '; MAX_BYTES + 1]).is_err());
}
