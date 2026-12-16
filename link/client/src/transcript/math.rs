//! Native, bounded math layout. Unsupported commands stay copyable as source.
use super::*;
use std::borrow::Cow;

fn looks_like_inline_math(before: Option<u8>, body: &str, after: Option<u8>) -> bool {
    if body.is_empty()
        || body.len() > 300
        || body.starts_with(char::is_whitespace)
        || body.ends_with(char::is_whitespace)
        || body.contains(['\n', '，', '。', '、', '；', '"', '\'', ';', '`', '$'])
        || body.contains("&&")
        || body.contains("||")
        || body.contains("===")
    {
        return false;
    }
    if before.is_some_and(|b| b == b'$' || b == b'\\' || b.is_ascii_alphanumeric()) {
        return false;
    }
    if after.is_some_and(|b| b == b'$' || b == b'_' || b.is_ascii_alphanumeric()) {
        return false;
    }
    if body.as_bytes()[0].is_ascii_digit()
        && body.contains(char::is_whitespace)
        && !body.contains(['\\', '^', '_', '=', '+', '-', '*', '/', '<', '>', '(', ')'])
    {
        return false;
    }
    true
}

// CommonMark treats \( and \[ as escaped punctuation. Translate paired math
// delimiters before parsing, leaving code, links, shell variables and currency alone.
pub(super) fn delimiters(src: &str) -> Cow<'_, str> {
    if !src.contains(r"\(") && !src.contains(r"\[") && !src.contains('$') {
        return Cow::Borrowed(src);
    }
    let mut out = String::new();
    let mut last = 0;
    let plain = |out: &mut String, s: &str| {
        let mut p = 0;
        while let Some(i) = s[p..].find(['\\', '$']).map(|n| p + n) {
            out.push_str(&s[p..i]);
            if s.as_bytes()[i] == b'$' {
                // Leave display math `$$...$$` untouched.
                if s.as_bytes().get(i + 1) == Some(&b'$') {
                    if let Some(close) = s[i + 2..].find("$$").map(|n| i + 2 + n) {
                        out.push_str(&s[i..close + 2]);
                        p = close + 2;
                        continue;
                    }
                    out.push_str("$$");
                    p = i + 2;
                    continue;
                }
                let before = i.checked_sub(1).map(|k| s.as_bytes()[k]);
                let rest = &s[i + 1..];
                if let Some((body, tail)) = rest.split_once('$') {
                    let after = tail.as_bytes().first().copied();
                    if looks_like_inline_math(before, body, after) {
                        out.push('$');
                        out.push_str(body);
                        out.push('$');
                        p = i + 1 + body.len() + 1;
                        continue;
                    }
                }
                // Escape standalone or shell/currency `$` so CommonMark math never eats it.
                out.push('\\');
                out.push('$');
                p = i + 1;
                continue;
            }
            let (end, sign) = match s.as_bytes().get(i + 1) {
                Some(b'(') => (r"\)", "$"),
                Some(b'[') => (r"\]", "$$"),
                Some(b'\\' | b'$') => {
                    out.push_str(&s[i..i + 2]);
                    p = i + 2;
                    continue;
                }
                _ => {
                    out.push('\\');
                    p = i + 1;
                    continue;
                }
            };
            let Some(tail) = s[i + 2..].find(end).map(|n| i + 2 + n) else {
                out.push_str(&s[i..]);
                return;
            };
            let body = s[i + 2..tail].trim();
            if !body.is_empty() && !body.contains('$') {
                out.push_str(sign);
                out.push_str(body);
                out.push_str(sign);
            } else {
                out.push_str(&s[i..tail + 2]);
            }
            p = tail + 2;
        }
        out.push_str(&s[p..]);
    };
    for (ev, span) in Parser::new(src).into_offset_iter() {
        if span.start >= last
            && matches!(
                ev,
                Md::Code(_) | Md::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. })
            )
        {
            plain(&mut out, &src[last..span.start]);
            last = span.end;
            out.push_str(&src[span]);
        }
    }
    plain(&mut out, &src[last..]);
    Cow::Owned(out)
}

enum Expr {
    Text(String),
    Line(Vec<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Root(Box<Expr>),
    Script(bool, Box<Expr>),
}

struct Reader<'a> {
    s: &'a str,
}

impl Reader<'_> {
    fn pop(&mut self) -> Option<char> {
        let c = self.s.chars().next()?;
        self.s = &self.s[c.len_utf8()..];
        Some(c)
    }
    fn line(&mut self, depth: u8) -> Option<Expr> {
        if depth > 20 {
            return None;
        }
        let mut xs = Vec::new();
        while !self.s.is_empty() && !self.s.starts_with('}') {
            let atom = self.atom(depth)?;
            match (xs.last_mut(), atom) {
                (Some(Expr::Text(a)), Expr::Text(b)) => a.push_str(&b),
                (_, other) => xs.push(other),
            }
        }
        if depth > 0 && self.pop() != Some('}') {
            return None;
        }
        Some(Expr::Line(xs))
    }
    fn arg(&mut self, d: u8) -> Option<Box<Expr>> {
        self.s = self.s.trim_start();
        self.atom(d + 1).map(Box::new)
    }
    fn atom(&mut self, d: u8) -> Option<Expr> {
        if d > 20 {
            return None;
        }
        let c = self.pop()?;
        match c {
            '{' => self.line(d + 1),
            '}' => None,
            '^' | '_' => Some(Expr::Script(c == '^', self.arg(d)?)),
            '\\' => {
                let n = self.s.bytes().take_while(u8::is_ascii_alphabetic).count();
                if n == 0 {
                    return Some(Expr::Text(match self.pop()? {
                        ',' | ';' | ':' | ' ' => " ".into(),
                        '!' => String::new(),
                        '\\' => return None,
                        c => c.to_string(),
                    }));
                }
                let cmd = &self.s[..n];
                self.s = self.s[n..].trim_start();
                match cmd {
                    "frac" | "dfrac" | "tfrac" => Some(Expr::Div(self.arg(d)?, self.arg(d)?)),
                    "sqrt" if !self.s.starts_with('[') => Some(Expr::Root(self.arg(d)?)),
                    "left" | "right" | "displaystyle" | "textstyle" => {
                        Some(Expr::Text(String::new()))
                    }
                    "text" | "mathrm" | "mathbf" | "mathit" | "operatorname" | "boxed"
                    | "mathsf" => self.arg(d).map(|b| *b),
                    _ => Some(Expr::Text(symbol(cmd)?.to_owned())),
                }
            }
            c => Some(Expr::Text(if c.is_whitespace() {
                " ".to_string()
            } else {
                c.to_string()
            })),
        }
    }
}

fn symbol(cmd: &str) -> Option<&str> {
    Some(match cmd {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "propto" => "∝",
        "infty" => "∞",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "Rightarrow" | "implies" => "⇒",
        "iff" | "Leftrightarrow" => "⇔",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "in" => "∈",
        "notin" => "∉",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "cup" => "∪",
        "cap" => "∩",
        "forall" => "∀",
        "exists" => "∃",
        "emptyset" => "∅",
        "land" => "∧",
        "lor" => "∨",
        "ldots" | "dots" => "…",
        "cdots" => "⋯",
        "circ" => "°",
        "quad" => "  ",
        "qquad" => "    ",
        "langle" => "⟨",
        "rangle" => "⟩",
        "vert" => "|",
        "Vert" => "‖",
        "sin" | "cos" | "tan" | "cot" | "log" | "ln" | "lim" | "exp" | "max" | "min" | "det"
        | "mod" | "gcd" | "arctan" | "arcsin" | "arccos" => cmd,
        _ => return None,
    })
}
fn parse(body: &str) -> Option<Expr> {
    if body.len() > 4096 || body.trim().is_empty() {
        return None;
    }
    let mut r = Reader { s: body.trim() };
    let result = r.line(0)?;
    r.s.is_empty().then_some(result)
}

impl Expr {
    fn inline(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Line(items) => items.iter().map(Expr::inline).collect(),
            Self::Root(arg) => format!("√({})", arg.inline()),
            Self::Div(a, b) => {
                let group = |s: String| {
                    if s.chars().all(char::is_alphanumeric) {
                        s
                    } else {
                        format!("({s})")
                    }
                };
                format!("{}/{}", group(a.inline()), group(b.inline()))
            }
            Self::Script(top, arg) => {
                let s = arg.inline();
                let glyphs = if *top {
                    "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾"
                } else {
                    "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎"
                };
                s.chars()
                    .map(|c| glyphs.chars().nth("0123456789+-=()".find(c)?))
                    .collect::<Option<String>>()
                    .unwrap_or_else(|| format!("{}({s})", if *top { "^" } else { "_" }))
            }
        }
    }
    fn layout(&self, ui: &Ui, size: f32) -> Boxed {
        let ink = ui.visuals().text_color();
        let rule = Stroke::new(1.3_f32, ink);
        let small = (size * 0.8).max(11.);
        match self {
            Self::Text(s) => {
                let text =
                    ui.painter()
                        .layout_no_wrap(s.to_owned(), FontId::proportional(size), ink);
                let h = text.size().y * 0.5;
                Boxed {
                    width: text.size().x,
                    up: h,
                    down: h,
                    parts: vec![Shape::galley(pos2(0., -h), text, ink)],
                }
            }
            Self::Line(items) => {
                let mut result = Boxed::default();
                let mut script = None;
                for item in items {
                    let child = item.layout(ui, size);
                    let x = result.width;
                    let origin = match item {
                        Self::Script(upper, _) => match script.take() {
                            Some((prev, offset)) if prev != *upper => offset,
                            _ => {
                                script = Some((*upper, x));
                                x
                            }
                        },
                        _ => {
                            script = None;
                            x
                        }
                    };
                    result.add(child, vec2(origin, 0.));
                }
                result
            }
            Self::Script(top, expr) => {
                let mut result = Boxed::default();
                result.add(
                    expr.layout(ui, small),
                    vec2(0., size * if *top { -0.42 } else { 0.35 }),
                );
                result
            }
            Self::Div(a, b) => {
                let a = a.layout(ui, small);
                let b = b.layout(ui, small);
                let width = a.width.max(b.width) + 8.;
                let mut result = Boxed {
                    width,
                    parts: vec![Shape::line_segment(
                        [pos2(1., 0.), pos2(width - 1., 0.)],
                        rule,
                    )],
                    ..Default::default()
                };
                let num = vec2((width - a.width) * 0.5, -a.down - 2.);
                let den = vec2((width - b.width) * 0.5, b.up + 2.);
                result.add(a, num);
                result.add(b, den);
                result
            }
            Self::Root(arg) => {
                let content = arg.layout(ui, size);
                let mut result = Boxed::default();
                result.add(content, vec2(15., 0.));
                let y = -result.up - 1.;
                result.parts.push(Shape::line(
                    vec![
                        pos2(1., 0.),
                        pos2(4., -2.),
                        pos2(8., result.down - 2.),
                        pos2(13., y),
                        pos2(result.width + 2., y),
                    ],
                    rule,
                ));
                result.width += 4.;
                result.up += 3.;
                result
            }
        }
    }
}

#[derive(Default)]
struct Boxed {
    width: f32,
    up: f32,
    down: f32,
    parts: Vec<Shape>,
}
impl Boxed {
    fn add(&mut self, mut child: Self, at: Vec2) {
        self.width = self.width.max(at.x + child.width);
        self.up = self.up.max(child.up - at.y);
        self.down = self.down.max(child.down + at.y);
        for p in &mut child.parts {
            p.translate(at);
        }
        self.parts.append(&mut child.parts);
    }
}

pub(super) fn inline(input: &str) -> String {
    parse(input).map_or_else(|| input.to_owned(), |expr| expr.inline())
}

pub(super) fn display(ui: &mut Ui, body: &str, en: bool, touch: bool) {
    let Some(expr) = parse(body) else {
        return snippet::show(ui, body, Kind::Code(Some("LaTeX")), en, touch);
    };
    let rendered = expr.layout(ui, 19.);
    let hit = if touch { 48. } else { 34. };
    let height = (rendered.up + rendered.down + 22.).max(hit);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    panel(
        ui.painter(),
        rect,
        ui.visuals().faint_bg_color,
        Stroke::new(1_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
    );
    let copy = rect.with_min_x(rect.right() - hit);
    if snippet::copy_button(
        ui,
        (copy, copy),
        r.id.with("copy"),
        en,
        touch,
        false,
        tint(ui),
    ) {
        ui.ctx().copy_text(body.to_owned());
    }
    let body = rect.with_max_x(copy.left() - 3.).shrink2(vec2(8., 0.));
    let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt(r.id));
    child.shrink_clip_rect(body);
    ScrollArea::horizontal()
        .auto_shrink([false, true])
        .show(&mut child, |ui| {
            let w = rendered.width.max(ui.available_width());
            let (slot, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
            let at = slot.left_center()
                + vec2(
                    (w - rendered.width) * 0.5,
                    (rendered.up - rendered.down) * 0.5,
                );
            let mut drawing = Shape::Vec(rendered.parts);
            drawing.translate(at.to_vec2());
            ui.painter().add(drawing);
        });
}
