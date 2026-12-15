//! Consistent decimal token counts in the native composer and remote footer.
//! Zero capacity means the provider has not reported a context window.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub used: u64,
    pub window: u64,
}

fn short(n: u64, terse: bool) -> String {
    if n < 1_000 {
        return n.to_string();
    }
    let (scale, unit) = match n {
        1_000..=999_499 => (1e3, "K"),
        999_500..=999_499_999 => (1e6, "M"),
        999_500_000..=999_499_999_999 => (1e9, "G"),
        _ => return ">999G".into(),
    };
    let count = n as f64 / scale;
    if count < if terse { 10. } else { 1000. } {
        let s = format!("{count:.1}");
        format!("{}{unit}", s.strip_suffix(".0").unwrap_or(&s))
    } else {
        format!("{count:.0}{unit}")
    }
}

impl Tokens {
    pub fn ratio(self) -> Option<f64> {
        (self.window > 0).then(|| self.used as f64 / self.window as f64)
    }

    pub fn percent(self) -> String {
        match self.ratio() {
            None => "—".into(),
            Some(v) if v > 1. => ">100%".into(),
            Some(v) if v > 0. && v < 0.01 => "<1%".into(),
            Some(v) if v > 0.99 && v < 1. => ">99%".into(),
            Some(v) => format!("{:.0}%", v * 100.),
        }
    }

    pub fn pair(self, terse: bool) -> String {
        let used = short(self.used, terse);
        if self.window == 0 {
            if self.used == 0 { "—".into() } else { used }
        } else {
            let separator = if terse { "/" } else { " / " };
            format!("{used}{separator}{}", short(self.window, terse))
        }
    }

    pub fn exact(self) -> String {
        match (self.used, self.window) {
            (0, 0) => "—".into(),
            (n, 0) => format!("{n} tokens"),
            (n, m) => format!("{n} / {m} tokens · {}", self.percent()),
        }
    }
}

#[test]
fn unavailable_capacity_does_not_hide_the_last_available_count() {
    let pair = |used, window| Tokens { used, window };
    assert_eq!(pair(0, 0).pair(true), "—");
    assert_eq!(pair(5328, 0).pair(true), "5.3K");
    assert_eq!(pair(12400, 258400).pair(false), "12.4K / 258.4K");
    assert_eq!(pair(1, 258400).pair(true), "1/258K");
    assert_eq!(pair(1, 258400).percent(), "<1%");
    assert_eq!(pair(1981, 2000).percent(), ">99%");
    assert_eq!(pair(u64::MAX, 10).percent(), ">100%");
    assert_eq!(pair(123, 1_000_000).pair(true), "123/1M");
}
