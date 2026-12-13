use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub const VERSION: u16 = 1;
pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    pub const fn new(hex: u32) -> Self {
        Self([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8])
    }

    fn luminance(self) -> f32 {
        let [red, green, blue] = self.0.map(|channel| {
            let value = channel as f32 / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }

    pub fn contrast(self, other: Self) -> f32 {
        let left = self.luminance() + 0.05;
        let right = other.luminance() + 0.05;
        left.max(right) / left.min(right)
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [red, green, blue] = self.0;
        write!(fmt, "#{red:02X}{green:02X}{blue:02X}")
    }
}

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .map(Self::new)
            .ok_or_else(|| serde::de::Error::custom("颜色必须为 #RRGGBB"))
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    pub background: Rgb,
    pub sidebar: Rgb,
    pub surface: Rgb,
    pub bubble: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub border: Rgb,
    pub selection: Rgb,
    pub danger: Rgb,
    pub terminal: Rgb,
    pub terminal_text: Rgb,
}

impl Palette {
    pub fn validate(&self) -> Result<()> {
        for (name, color) in [
            ("背景", self.background),
            ("侧栏", self.sidebar),
            ("输入区", self.surface),
            ("气泡", self.bubble),
            ("选区", self.selection),
        ] {
            ensure!(
                self.text.contrast(color) >= 3.0,
                "正文与{name}的对比度需达到 3:1"
            );
        }
        ensure!(
            self.terminal_text.contrast(self.terminal) >= 3.0,
            "终端文字对比度需达到 3:1"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ThemePack {
    pub version: u16,
    pub name: String,
    pub dark: Palette,
    pub light: Palette,
}

impl ThemePack {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == VERSION, "不支持主题版本 {}", self.version);
        ensure!(
            (1..=48).contains(&self.name.trim().chars().count())
                && self.name.chars().count() <= 48
                && !self.name.chars().any(char::is_control),
            "主题名称需为 1 到 48 个可见字符"
        );
        self.dark
            .validate()
            .map_err(|err| anyhow::anyhow!("深色：{err}"))?;
        self.light
            .validate()
            .map_err(|err| anyhow::anyhow!("浅色：{err}"))?;
        Ok(())
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= MAX_BYTES, "主题包不能超过 64 KiB");
        let theme: Self = serde_json::from_slice(bytes)?;
        theme.validate()?;
        Ok(theme)
    }

    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn palette(&self, dark: bool) -> Palette {
        if dark { self.dark } else { self.light }
    }
}

impl Default for ThemePack {
    fn default() -> Self {
        let rgb = Rgb::new;
        Self {
            version: VERSION,
            name: "像素经典".into(),
            dark: Palette {
                background: rgb(0x030303),
                sidebar: rgb(0x101010),
                surface: rgb(0x202020),
                bubble: rgb(0x282828),
                text: rgb(0xf2f2f2),
                muted: rgb(0xbcbcbc),
                accent: rgb(0x35ed96),
                border: rgb(0x424242),
                selection: rgb(0x3c3c3c),
                danger: rgb(0xff7285),
                terminal: rgb(0x090909),
                terminal_text: rgb(0xe0e5ec),
            },
            light: Palette {
                background: rgb(0xffffff),
                sidebar: rgb(0xf6f7f8),
                surface: rgb(0xf6f7f8),
                bubble: rgb(0xeff1f4),
                text: rgb(0x24262a),
                muted: rgb(0x646970),
                accent: rgb(0x148261),
                border: rgb(0xd7dbe0),
                selection: rgb(0xc7e1fc),
                danger: rgb(0xc7304a),
                terminal: rgb(0xf9fafb),
                terminal_text: rgb(0x22262b),
            },
        }
    }
}
