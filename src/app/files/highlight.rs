//! Fast, bounded, theme-aware syntax highlighter for the built-in source preview.
//! Multiline lexer state is computed once on the worker thread; visible rows are
//! highlighted on demand and cached as egui galleys for smooth scrolling.
use super::*;
use eframe::egui::text::LayoutJob;
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(super) enum Lang {
    #[default]
    Plain,
    Rust,
    Python,
    JsTs,
    CLike,
    Go,
    Shell,
    PowerShell,
    Sql,
    Json,
    Toml,
    Yaml,
    Ini,
    Markup,
    Css,
    Markdown,
    Diff,
    Log,
}

impl Lang {
    pub(super) fn detect(name: &str) -> Self {
        let base = file_name(name).to_ascii_lowercase();
        match base.as_str() {
            "dockerfile" | "makefile" | "justfile" | ".bashrc" | ".zshrc" | ".profile" => {
                return Self::Shell;
            }
            ".env" | ".gitignore" | ".gitattributes" | ".editorconfig" | ".npmrc" => {
                return Self::Ini;
            }
            "cargo.lock" => return Self::Toml,
            _ => {}
        }
        match crate::media::ext(name).as_str() {
            "rs" => Self::Rust,
            "py" | "pyi" | "pyw" => Self::Python,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => Self::JsTs,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "java" | "kt" | "kts" | "cs"
            | "swift" | "zig" | "dart" | "m" | "mm" | "proto" | "wgsl" | "glsl" | "hlsl" => {
                Self::CLike
            }
            "go" => Self::Go,
            "sh" | "bash" | "zsh" | "fish" | "mk" | "cmake" | "dockerfile" => Self::Shell,
            "ps1" | "psm1" | "psd1" | "bat" | "cmd" => Self::PowerShell,
            "sql" => Self::Sql,
            "json" | "jsonc" | "jsonl" | "ndjson" | "webmanifest" => Self::Json,
            "toml" => Self::Toml,
            "yml" | "yaml" => Self::Yaml,
            "ini" | "cfg" | "conf" | "env" | "properties" | "service" | "socket" | "timer" => {
                Self::Ini
            }
            "html" | "htm" | "xml" | "xhtml" | "svg" | "plist" | "csproj" | "xaml" | "manifest"
            | "vue" | "svelte" => Self::Markup,
            "css" | "scss" | "sass" | "less" => Self::Css,
            "md" | "markdown" | "mdown" | "mkdn" | "mkd" | "mdx" => Self::Markdown,
            "diff" | "patch" => Self::Diff,
            "log" => Self::Log,
            _ => Self::Plain,
        }
    }

    pub(super) fn label(self) -> Option<&'static str> {
        Some(match self {
            Self::Plain => return None,
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::JsTs => "JS / TS",
            Self::CLike => "C / C++",
            Self::Go => "Go",
            Self::Shell => "Shell",
            Self::PowerShell => "PowerShell",
            Self::Sql => "SQL",
            Self::Json => "JSON",
            Self::Toml => "TOML",
            Self::Yaml => "YAML",
            Self::Ini => "Config",
            Self::Markup => "HTML / XML",
            Self::Css => "CSS",
            Self::Markdown => "Markdown",
            Self::Diff => "Diff",
            Self::Log => "Log",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum LineState {
    #[default]
    Normal,
    BlockComment,
    HtmlComment,
    TripleDouble,
    TripleSingle,
    BacktickString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Token {
    Plain,
    Keyword,
    Type,
    String,
    Number,
    Comment,
    Attr,
    Key,
    Punct,
    Added,
    Removed,
    Heading,
    Warn,
}

pub(super) struct Palette {
    plain: Color32,
    keyword: Color32,
    ty: Color32,
    string: Color32,
    number: Color32,
    comment: Color32,
    attr: Color32,
    key: Color32,
    punct: Color32,
    added: Color32,
    removed: Color32,
    heading: Color32,
    warn: Color32,
    match_bg: Color32,
    match_active_bg: Color32,
    match_fg: Color32,
}

impl Palette {
    pub(super) fn for_ui(ui: &Ui) -> Self {
        let dark = ui.visuals().dark_mode;
        let plain = ink(ui);
        let comment = muted(ui);
        let acc = accent(ui);
        if dark {
            Self {
                plain,
                keyword: Color32::from_rgb(198, 152, 255),
                ty: Color32::from_rgb(104, 214, 224),
                string: Color32::from_rgb(138, 226, 155),
                number: Color32::from_rgb(255, 184, 108),
                comment,
                attr: Color32::from_rgb(245, 206, 114),
                key: Color32::from_rgb(122, 188, 255),
                punct: plain.lerp_to_gamma(comment, 0.42),
                added: Color32::from_rgb(92, 225, 160),
                removed: ui.visuals().error_fg_color,
                heading: acc,
                warn: Color32::from_rgb(255, 198, 88),
                match_bg: Color32::from_rgba_unmultiplied(255, 204, 72, 68),
                match_active_bg: Color32::from_rgba_unmultiplied(255, 168, 48, 170),
                match_fg: Color32::from_rgb(255, 248, 220),
            }
        } else {
            Self {
                plain,
                keyword: Color32::from_rgb(124, 52, 184),
                ty: Color32::from_rgb(12, 118, 134),
                string: Color32::from_rgb(22, 122, 62),
                number: Color32::from_rgb(184, 86, 12),
                comment,
                attr: Color32::from_rgb(148, 96, 8),
                key: Color32::from_rgb(18, 92, 178),
                punct: plain.lerp_to_gamma(comment, 0.35),
                added: Color32::from_rgb(11, 118, 74),
                removed: ui.visuals().error_fg_color,
                heading: acc,
                warn: Color32::from_rgb(168, 98, 0),
                match_bg: Color32::from_rgba_unmultiplied(255, 206, 70, 125),
                match_active_bg: Color32::from_rgba_unmultiplied(245, 152, 24, 210),
                match_fg: Color32::from_rgb(20, 20, 20),
            }
        }
    }

    fn color(&self, token: Token) -> Color32 {
        match token {
            Token::Plain => self.plain,
            Token::Keyword => self.keyword,
            Token::Type => self.ty,
            Token::String => self.string,
            Token::Number => self.number,
            Token::Comment => self.comment,
            Token::Attr => self.attr,
            Token::Key => self.key,
            Token::Punct => self.punct,
            Token::Added => self.added,
            Token::Removed => self.removed,
            Token::Heading => self.heading,
            Token::Warn => self.warn,
        }
    }
}

/// Precompute the lexer state at the start of every line in a single O(N) pass.
pub(super) fn line_states(lang: Lang, lines: &[String]) -> Vec<LineState> {
    let mut states = Vec::with_capacity(lines.len());
    let mut state = LineState::Normal;
    for line in lines {
        states.push(state);
        state = advance_state(lang, state, line);
    }
    states
}

fn advance_state(lang: Lang, mut state: LineState, line: &str) -> LineState {
    if !matches!(
        lang,
        Lang::Rust | Lang::CLike | Lang::JsTs | Lang::Go | Lang::Python | Lang::Markup | Lang::Css
    ) {
        return LineState::Normal;
    }
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match state {
            LineState::BlockComment => {
                if bytes[i..].starts_with(b"*/") {
                    state = LineState::Normal;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            LineState::HtmlComment => {
                if bytes[i..].starts_with(b"-->") {
                    state = LineState::Normal;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            LineState::TripleDouble => {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i..].starts_with(b"\"\"\"") {
                    state = LineState::Normal;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            LineState::TripleSingle => {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i..].starts_with(b"'''") {
                    state = LineState::Normal;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            LineState::BacktickString => {
                if lang == Lang::JsTs && bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'`' {
                    state = LineState::Normal;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            LineState::Normal => match lang {
                Lang::Python => {
                    if bytes[i] == b'#' {
                        break;
                    } else if bytes[i..].starts_with(b"\"\"\"") {
                        state = LineState::TripleDouble;
                        i += 3;
                    } else if bytes[i..].starts_with(b"'''") {
                        state = LineState::TripleSingle;
                        i += 3;
                    } else if matches!(bytes[i], b'"' | b'\'') {
                        i = skip_quoted(bytes, i, bytes[i]);
                    } else {
                        i += 1;
                    }
                }
                Lang::Markup => {
                    if bytes[i..].starts_with(b"<!--") {
                        state = LineState::HtmlComment;
                        i += 4;
                    } else {
                        i += 1;
                    }
                }
                Lang::Css => {
                    if bytes[i..].starts_with(b"/*") {
                        state = LineState::BlockComment;
                        i += 2;
                    } else if matches!(bytes[i], b'"' | b'\'') {
                        i = skip_quoted(bytes, i, bytes[i]);
                    } else {
                        i += 1;
                    }
                }
                _ => {
                    if bytes[i..].starts_with(b"//") {
                        break;
                    } else if bytes[i..].starts_with(b"/*") {
                        state = LineState::BlockComment;
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i = skip_quoted(bytes, i, b'"');
                    } else if bytes[i] == b'\'' && lang == Lang::JsTs {
                        i = skip_quoted(bytes, i, b'\'');
                    } else if bytes[i] == b'`' && matches!(lang, Lang::JsTs | Lang::Go) {
                        state = LineState::BacktickString;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
            },
        }
    }
    state
}

fn skip_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// Tokenize a single source line (without trailing newline) into `(byte_end, Token)` spans.
pub(super) fn tokenize_line(lang: Lang, start_state: LineState, line: &str) -> Vec<(usize, Token)> {
    let mut out = Vec::new();
    let len = line.len();
    if len == 0 {
        return out;
    }
    let push = |out: &mut Vec<(usize, Token)>, end: usize, tok: Token| {
        if end == 0 {
            return;
        }
        if let Some(last) = out.last_mut()
            && last.1 == tok
        {
            last.0 = end;
            return;
        }
        out.push((end, tok));
    };

    match lang {
        Lang::Plain => {
            push(&mut out, len, Token::Plain);
            return out;
        }
        Lang::Diff => {
            let tok = if line.starts_with("+++") || line.starts_with("---") {
                Token::Key
            } else if line.starts_with('+') {
                Token::Added
            } else if line.starts_with('-') {
                Token::Removed
            } else if line.starts_with("@@") {
                Token::Heading
            } else if line.starts_with("diff ") || line.starts_with("index ") {
                Token::Attr
            } else {
                Token::Plain
            };
            push(&mut out, len, tok);
            return out;
        }
        Lang::Log => {
            tokenize_log(line, &mut out, push);
            return out;
        }
        Lang::Markdown => {
            tokenize_markdown(line, &mut out, push);
            return out;
        }
        Lang::Toml | Lang::Ini => {
            tokenize_config(lang, line, &mut out, push);
            return out;
        }
        Lang::Yaml => {
            tokenize_yaml(line, &mut out, push);
            return out;
        }
        Lang::Json => {
            tokenize_json(line, &mut out, push);
            return out;
        }
        Lang::Markup => {
            tokenize_markup(start_state, line, &mut out, push);
            return out;
        }
        _ => {}
    }

    let bytes = line.as_bytes();
    let mut i = 0;
    let mut state = start_state;

    // Leading preprocessor / decorator / Rust attribute detection.
    let trimmed_start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(len);
    if state == LineState::Normal
        && trimmed_start < len
        && (lang == Lang::Rust && bytes[trimmed_start..].starts_with(b"#[")
            || lang == Lang::Rust && bytes[trimmed_start..].starts_with(b"#![")
            || lang == Lang::Python && bytes[trimmed_start] == b'@'
            || lang == Lang::CLike && bytes[trimmed_start] == b'#')
    {
        push(&mut out, len, Token::Attr);
        return out;
    }

    while i < len {
        match state {
            LineState::BlockComment => {
                if let Some(rel) = find_bytes(&bytes[i..], b"*/") {
                    i += rel + 2;
                    push(&mut out, i, Token::Comment);
                    state = LineState::Normal;
                } else {
                    push(&mut out, len, Token::Comment);
                    break;
                }
            }
            LineState::TripleDouble => {
                let end = scan_triple(bytes, i, b"\"\"\"");
                push(&mut out, end, Token::String);
                if end < len || bytes[i..].ends_with(b"\"\"\"") && end - i >= 3 {
                    state = LineState::Normal;
                }
                i = end;
            }
            LineState::TripleSingle => {
                let end = scan_triple(bytes, i, b"'''");
                push(&mut out, end, Token::String);
                if end < len || bytes[i..].ends_with(b"'''") && end - i >= 3 {
                    state = LineState::Normal;
                }
                i = end;
            }
            LineState::BacktickString => {
                let mut j = i;
                let mut closed = false;
                while j < len {
                    if lang == Lang::JsTs && bytes[j] == b'\\' {
                        j = (j + 2).min(len);
                    } else if bytes[j] == b'`' {
                        j += 1;
                        closed = true;
                        break;
                    } else {
                        j += 1;
                    }
                }
                push(&mut out, j, Token::String);
                if closed {
                    state = LineState::Normal;
                }
                i = j;
            }
            LineState::HtmlComment => {
                push(&mut out, len, Token::Comment);
                break;
            }
            LineState::Normal => {
                let b = bytes[i];
                if b.is_ascii_whitespace() {
                    let start = i;
                    while i < len && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    let _ = start;
                    push(&mut out, i, Token::Plain);
                    continue;
                }
                // Line comments
                if matches!(lang, Lang::Rust | Lang::CLike | Lang::JsTs | Lang::Go)
                    && bytes[i..].starts_with(b"//")
                    || matches!(lang, Lang::Python | Lang::Shell | Lang::PowerShell) && b == b'#'
                    || lang == Lang::Sql && bytes[i..].starts_with(b"--")
                    || lang == Lang::PowerShell
                        && i == trimmed_start
                        && line[i..].len() >= 4
                        && line[i..i + 4].eq_ignore_ascii_case("rem ")
                {
                    push(&mut out, len, Token::Comment);
                    break;
                }
                // Block comments
                if matches!(
                    lang,
                    Lang::Rust | Lang::CLike | Lang::JsTs | Lang::Go | Lang::Css | Lang::Sql
                ) && bytes[i..].starts_with(b"/*")
                {
                    if let Some(rel) = find_bytes(&bytes[i + 2..], b"*/") {
                        i = i + 2 + rel + 2;
                        push(&mut out, i, Token::Comment);
                    } else {
                        push(&mut out, len, Token::Comment);
                        break;
                    }
                    continue;
                }
                // Python triple quotes
                if lang == Lang::Python && bytes[i..].starts_with(b"\"\"\"") {
                    let end = scan_triple(bytes, i + 3, b"\"\"\"");
                    push(&mut out, end, Token::String);
                    i = end;
                    continue;
                }
                if lang == Lang::Python && bytes[i..].starts_with(b"'''") {
                    let end = scan_triple(bytes, i + 3, b"'''");
                    push(&mut out, end, Token::String);
                    i = end;
                    continue;
                }
                // Quoted strings
                if b == b'"'
                    || (b == b'\''
                        && matches!(
                            lang,
                            Lang::Python
                                | Lang::JsTs
                                | Lang::Shell
                                | Lang::PowerShell
                                | Lang::Sql
                                | Lang::Css
                        ))
                {
                    i = skip_quoted(bytes, i, b);
                    push(&mut out, i, Token::String);
                    continue;
                }
                // Rust char literal vs lifetime
                if b == b'\'' && lang == Lang::Rust {
                    let next = skip_rust_tick(bytes, i);
                    let tok = if bytes.get(next.saturating_sub(1)) == Some(&b'\'') && next > i + 1 {
                        Token::String
                    } else {
                        Token::Attr
                    };
                    i = next;
                    push(&mut out, i, tok);
                    continue;
                }
                if b == b'\'' && matches!(lang, Lang::CLike | Lang::Go) {
                    i = skip_quoted(bytes, i, b'\'');
                    push(&mut out, i, Token::String);
                    continue;
                }
                // Template / raw backtick strings
                if b == b'`' && matches!(lang, Lang::JsTs | Lang::Go) {
                    let mut j = i + 1;
                    while j < len {
                        if lang == Lang::JsTs && bytes[j] == b'\\' {
                            j = (j + 2).min(len);
                        } else if bytes[j] == b'`' {
                            j += 1;
                            break;
                        } else {
                            j += 1;
                        }
                    }
                    i = j;
                    push(&mut out, i, Token::String);
                    continue;
                }
                // Shell / PowerShell variables `$foo`
                if b == b'$' && matches!(lang, Lang::Shell | Lang::PowerShell) {
                    i += 1;
                    while i < len
                        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b':'))
                    {
                        i += 1;
                    }
                    push(&mut out, i, Token::Key);
                    continue;
                }
                // CSS hex color or property
                if lang == Lang::Css && b == b'#' {
                    i += 1;
                    while i < len && bytes[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                    push(&mut out, i, Token::Number);
                    continue;
                }
                // Numbers
                if b.is_ascii_digit() {
                    i += 1;
                    while i < len
                        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
                    {
                        i += 1;
                    }
                    push(&mut out, i, Token::Number);
                    continue;
                }
                // Identifiers / keywords / types
                if b.is_ascii_alphabetic() || b == b'_' || (lang == Lang::Css && b == b'-') {
                    let start = i;
                    i += 1;
                    while i < len
                        && (bytes[i].is_ascii_alphanumeric()
                            || bytes[i] == b'_'
                            || (lang == Lang::Css && bytes[i] == b'-'))
                    {
                        i += 1;
                    }
                    let word = &line[start..i];
                    let tok = if lang == Lang::Css && bytes.get(i) == Some(&b':') {
                        Token::Key
                    } else if is_keyword(lang, word) {
                        Token::Keyword
                    } else if is_type(lang, word) {
                        Token::Type
                    } else if lang == Lang::Rust && bytes.get(i) == Some(&b'!') {
                        i += 1;
                        Token::Attr
                    } else if bytes.get(i) == Some(&b'(') && word.len() > 1 {
                        Token::Key
                    } else if word.as_bytes()[0].is_ascii_uppercase()
                        && word.bytes().any(|c| c.is_ascii_lowercase())
                        && matches!(lang, Lang::Rust | Lang::CLike | Lang::JsTs | Lang::Go)
                    {
                        Token::Type
                    } else {
                        Token::Plain
                    };
                    push(&mut out, i, tok);
                    continue;
                }
                // Non-ASCII UTF-8 characters (e.g., CJK identifiers/text)
                if !b.is_ascii() {
                    let ch = line[i..].chars().next().unwrap();
                    i += ch.len_utf8();
                    push(&mut out, i, Token::Plain);
                    continue;
                }
                // Punctuation / operators
                i += 1;
                push(&mut out, i, Token::Punct);
            }
        }
    }
    out
}

fn skip_rust_tick(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    if start + 1 >= len {
        return len;
    }
    if bytes[start + 1] == b'\\' {
        let mut j = start + 2;
        while j < len && bytes[j] != b'\'' && j - start < 10 {
            j += 1;
        }
        if j < len && bytes[j] == b'\'' {
            return j + 1;
        }
    } else if bytes.get(start + 2) == Some(&b'\'') {
        return start + 3;
    } else if !bytes[start + 1].is_ascii() {
        // Multi-byte UTF-8 char literal like `'中'`
        if let Ok(rest) = std::str::from_utf8(&bytes[start + 1..])
            && let Some(ch) = rest.chars().next()
        {
            let close = start + 1 + ch.len_utf8();
            if bytes.get(close) == Some(&b'\'') {
                return close + 1;
            }
        }
    }
    // Lifetime like `'a` or `'static`
    let mut j = start + 1;
    while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    j.max(start + 1)
}

fn scan_triple(bytes: &[u8], start: usize, delim: &[u8; 3]) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i..].starts_with(delim) {
            return i + 3;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn tokenize_json(
    line: &str,
    out: &mut Vec<(usize, Token)>,
    push: impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push(out, i, Token::Plain);
        } else if bytes[i..].starts_with(b"//") {
            push(out, len, Token::Comment);
            break;
        } else if b == b'"' {
            let end = skip_quoted(bytes, i, b'"');
            let mut look = end;
            while look < len && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            let tok = if bytes.get(look) == Some(&b':') {
                Token::Key
            } else {
                Token::String
            };
            i = end;
            push(out, i, tok);
        } else if b.is_ascii_digit()
            || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'-' | b'+'))
            {
                i += 1;
            }
            push(out, i, Token::Number);
        } else if b.is_ascii_alphabetic() {
            let start = i;
            while i < len && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let tok = if matches!(&line[start..i], "true" | "false" | "null") {
                Token::Keyword
            } else {
                Token::Plain
            };
            push(out, i, tok);
        } else if !b.is_ascii() {
            let ch = line[i..].chars().next().unwrap();
            i += ch.len_utf8();
            push(out, i, Token::Plain);
        } else {
            i += 1;
            push(out, i, Token::Punct);
        }
    }
}

fn tokenize_config(
    lang: Lang,
    line: &str,
    out: &mut Vec<(usize, Token)>,
    push: impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.is_empty() {
        push(out, line.len(), Token::Plain);
        return;
    }
    if trimmed.starts_with('#') || (lang == Lang::Ini && trimmed.starts_with(';')) {
        push(out, line.len(), Token::Comment);
        return;
    }
    if trimmed.starts_with('[') {
        push(out, line.len(), Token::Heading);
        return;
    }
    if let Some(eq) = trimmed.find('=') {
        let eq_pos = indent + eq;
        push(out, eq_pos, Token::Key);
        push(out, eq_pos + 1, Token::Punct);
        tokenize_value(&line[eq_pos + 1..], eq_pos + 1, out, &push);
    } else {
        push(out, line.len(), Token::Plain);
    }
}

fn tokenize_yaml(
    line: &str,
    out: &mut Vec<(usize, Token)>,
    push: impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.is_empty() {
        push(out, line.len(), Token::Plain);
        return;
    }
    if trimmed.starts_with('#') {
        push(out, line.len(), Token::Comment);
        return;
    }
    if trimmed == "---" || trimmed == "..." {
        push(out, line.len(), Token::Heading);
        return;
    }
    let body_start = if let Some(rest) = trimmed.strip_prefix("- ") {
        let dash = indent + 2;
        push(out, indent + 1, Token::Punct);
        push(out, dash, Token::Plain);
        let _ = rest;
        dash
    } else {
        indent
    };
    let rest = &line[body_start..];
    if let Some(colon) = rest.find(':')
        && (colon + 1 == rest.len() || rest.as_bytes()[colon + 1].is_ascii_whitespace())
        && !rest[..colon].contains(['"', '\''])
    {
        let cpos = body_start + colon;
        push(out, cpos, Token::Key);
        push(out, cpos + 1, Token::Punct);
        tokenize_value(&line[cpos + 1..], cpos + 1, out, &push);
    } else {
        tokenize_value(rest, body_start, out, &push);
    }
}

fn tokenize_value(
    slice: &str,
    base: usize,
    out: &mut Vec<(usize, Token)>,
    push: &impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let bytes = slice.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push(out, base + i, Token::Plain);
        } else if b == b'#' {
            push(out, base + len, Token::Comment);
            break;
        } else if b == b'"' || b == b'\'' {
            i = skip_quoted(bytes, i, b);
            push(out, base + i, Token::String);
        } else if b.is_ascii_digit()
            || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'.' | b'-' | b':' | b'_'))
            {
                i += 1;
            }
            push(out, base + i, Token::Number);
        } else if b.is_ascii_alphabetic() {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
                i += 1;
            }
            let word = &slice[start..i];
            let tok = if matches!(
                word,
                "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "True" | "False"
            ) {
                Token::Keyword
            } else {
                Token::String
            };
            push(out, base + i, tok);
        } else if !b.is_ascii() {
            let ch = slice[i..].chars().next().unwrap();
            i += ch.len_utf8();
            push(out, base + i, Token::String);
        } else {
            i += 1;
            push(out, base + i, Token::Punct);
        }
    }
}

fn tokenize_markup(
    mut state: LineState,
    line: &str,
    out: &mut Vec<(usize, Token)>,
    push: impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if state == LineState::HtmlComment {
            if let Some(rel) = find_bytes(&bytes[i..], b"-->") {
                i += rel + 3;
                push(out, i, Token::Comment);
                state = LineState::Normal;
            } else {
                push(out, len, Token::Comment);
                break;
            }
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(rel) = find_bytes(&bytes[i + 4..], b"-->") {
                i = i + 4 + rel + 3;
                push(out, i, Token::Comment);
            } else {
                push(out, len, Token::Comment);
                break;
            }
            continue;
        }
        if bytes[i] == b'<' {
            i += 1;
            if bytes
                .get(i)
                .is_some_and(|b| matches!(b, b'/' | b'!' | b'?'))
            {
                i += 1;
            }
            push(out, i, Token::Punct);
            // Tag name
            let name_start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
            {
                i += 1;
            }
            if i > name_start {
                push(out, i, Token::Keyword);
            }
            // Attributes until '>'
            while i < len && bytes[i] != b'>' {
                if bytes[i].is_ascii_whitespace() {
                    while i < len && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    push(out, i, Token::Plain);
                } else if matches!(bytes[i], b'"' | b'\'') {
                    i = skip_quoted(bytes, i, bytes[i]);
                    push(out, i, Token::String);
                } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                    while i < len
                        && (bytes[i].is_ascii_alphanumeric()
                            || matches!(bytes[i], b'-' | b'_' | b':'))
                    {
                        i += 1;
                    }
                    push(out, i, Token::Attr);
                } else if !bytes[i].is_ascii() {
                    let ch = line[i..].chars().next().unwrap();
                    i += ch.len_utf8();
                    push(out, i, Token::Plain);
                } else {
                    i += 1;
                    push(out, i, Token::Punct);
                }
            }
            if i < len && bytes[i] == b'>' {
                i += 1;
                push(out, i, Token::Punct);
            }
        } else {
            let next = bytes[i..]
                .iter()
                .position(|&b| b == b'<')
                .map_or(len, |rel| i + rel);
            i = next;
            push(out, i, Token::Plain);
        }
    }
}

fn tokenize_markdown(
    line: &str,
    out: &mut Vec<(usize, Token)>,
    push: impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        push(out, line.len(), Token::Heading);
    } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        push(out, line.len(), Token::Attr);
    } else if trimmed.starts_with('>') {
        push(out, line.len(), Token::Comment);
    } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        let indent = line.len() - trimmed.len();
        push(out, indent + 1, Token::Keyword);
        push(out, line.len(), Token::Plain);
    } else {
        push(out, line.len(), Token::Plain);
    }
}

fn tokenize_log(
    line: &str,
    out: &mut Vec<(usize, Token)>,
    push: impl Fn(&mut Vec<(usize, Token)>, usize, Token),
) {
    let upper = line.to_ascii_uppercase();
    let level = if upper.contains("ERROR") || upper.contains("FATAL") || upper.contains("PANIC") {
        Some(Token::Removed)
    } else if upper.contains("WARN") {
        Some(Token::Warn)
    } else if upper.contains("DEBUG") || upper.contains("TRACE") {
        Some(Token::Comment)
    } else {
        None
    };
    let bytes = line.as_bytes();
    // Highlight leading ISO / bracketed timestamp if present.
    let ts_end =
        if bytes.len() >= 19 && bytes[0].is_ascii_digit() && bytes[4] == b'-' && bytes[7] == b'-' {
            bytes
                .iter()
                .position(|&b| b == b' ' || b == b'\t')
                .unwrap_or(19)
                .min(32)
        } else if bytes.first() == Some(&b'[')
            && let Some(close) = bytes.iter().take(40).position(|&b| b == b']')
        {
            close + 1
        } else {
            0
        };
    if ts_end > 0 {
        push(out, ts_end, Token::Comment);
    }
    push(out, line.len(), level.unwrap_or(Token::Plain));
}

fn is_keyword(lang: Lang, w: &str) -> bool {
    match lang {
        Lang::Rust => matches!(
            w,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        Lang::Python => matches!(
            w,
            "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "False"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "match"
                | "case"
                | "None"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "True"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        Lang::JsTs => matches!(
            w,
            "as" | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "of"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        Lang::CLike => matches!(
            w,
            "auto"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "constexpr"
                | "continue"
                | "default"
                | "defer"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "explicit"
                | "extern"
                | "false"
                | "final"
                | "finally"
                | "fn"
                | "for"
                | "func"
                | "goto"
                | "if"
                | "implements"
                | "import"
                | "inline"
                | "interface"
                | "let"
                | "namespace"
                | "new"
                | "noexcept"
                | "null"
                | "nullptr"
                | "operator"
                | "override"
                | "package"
                | "private"
                | "protected"
                | "pub"
                | "public"
                | "return"
                | "sizeof"
                | "static"
                | "struct"
                | "super"
                | "switch"
                | "template"
                | "this"
                | "throw"
                | "throws"
                | "true"
                | "try"
                | "typedef"
                | "typename"
                | "union"
                | "using"
                | "val"
                | "var"
                | "virtual"
                | "void"
                | "volatile"
                | "while"
        ),
        Lang::Go => matches!(
            w,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "false"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "iota"
                | "map"
                | "nil"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "true"
                | "type"
                | "var"
        ),
        Lang::Shell => matches!(
            w,
            "if" | "then"
                | "else"
                | "elif"
                | "fi"
                | "for"
                | "in"
                | "do"
                | "done"
                | "while"
                | "until"
                | "case"
                | "esac"
                | "function"
                | "return"
                | "local"
                | "export"
                | "readonly"
                | "set"
                | "unset"
                | "exit"
                | "true"
                | "false"
                | "FROM"
                | "RUN"
                | "COPY"
                | "ADD"
                | "WORKDIR"
                | "ENV"
                | "EXPOSE"
                | "CMD"
                | "ENTRYPOINT"
                | "ARG"
        ),
        Lang::PowerShell => {
            let lower = w.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "if" | "else"
                    | "elseif"
                    | "switch"
                    | "for"
                    | "foreach"
                    | "while"
                    | "do"
                    | "until"
                    | "function"
                    | "param"
                    | "return"
                    | "try"
                    | "catch"
                    | "finally"
                    | "throw"
                    | "break"
                    | "continue"
                    | "in"
                    | "begin"
                    | "process"
                    | "end"
                    | "set"
                    | "echo"
                    | "call"
                    | "goto"
                    | "exit"
            )
        }
        Lang::Sql => {
            let upper = w.to_ascii_uppercase();
            matches!(
                upper.as_str(),
                "SELECT"
                    | "FROM"
                    | "WHERE"
                    | "INSERT"
                    | "INTO"
                    | "VALUES"
                    | "UPDATE"
                    | "SET"
                    | "DELETE"
                    | "CREATE"
                    | "TABLE"
                    | "INDEX"
                    | "VIEW"
                    | "DROP"
                    | "ALTER"
                    | "JOIN"
                    | "LEFT"
                    | "RIGHT"
                    | "INNER"
                    | "OUTER"
                    | "ON"
                    | "AS"
                    | "AND"
                    | "OR"
                    | "NOT"
                    | "NULL"
                    | "IS"
                    | "IN"
                    | "ORDER"
                    | "BY"
                    | "GROUP"
                    | "HAVING"
                    | "LIMIT"
                    | "OFFSET"
                    | "DISTINCT"
                    | "UNION"
                    | "ALL"
                    | "PRIMARY"
                    | "KEY"
                    | "FOREIGN"
                    | "REFERENCES"
                    | "DEFAULT"
                    | "UNIQUE"
                    | "CHECK"
                    | "CASCADE"
                    | "BEGIN"
                    | "COMMIT"
                    | "ROLLBACK"
                    | "PRAGMA"
                    | "IF"
                    | "EXISTS"
                    | "CONFLICT"
                    | "DO"
                    | "WITHOUT"
                    | "ROWID"
            )
        }
        Lang::Css => matches!(
            w,
            "important" | "media" | "keyframes" | "import" | "supports"
        ),
        _ => false,
    }
}

fn is_type(lang: Lang, w: &str) -> bool {
    match lang {
        Lang::Rust => matches!(
            w,
            "bool"
                | "char"
                | "str"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "f32"
                | "f64"
                | "String"
                | "Vec"
                | "Option"
                | "Result"
                | "Box"
                | "Arc"
                | "Rc"
                | "HashMap"
                | "HashSet"
                | "Path"
                | "PathBuf"
        ),
        Lang::Python => matches!(
            w,
            "int" | "float" | "str" | "bool" | "bytes" | "list" | "dict" | "set" | "tuple" | "self"
        ),
        Lang::JsTs => matches!(
            w,
            "string"
                | "number"
                | "boolean"
                | "any"
                | "unknown"
                | "never"
                | "object"
                | "symbol"
                | "bigint"
                | "Promise"
                | "Array"
                | "Record"
                | "Map"
                | "Set"
        ),
        Lang::CLike => matches!(
            w,
            "bool"
                | "char"
                | "short"
                | "int"
                | "long"
                | "float"
                | "double"
                | "signed"
                | "unsigned"
                | "size_t"
                | "int8_t"
                | "int16_t"
                | "int32_t"
                | "int64_t"
                | "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "string"
                | "String"
                | "boolean"
        ),
        Lang::Go => matches!(
            w,
            "bool"
                | "byte"
                | "rune"
                | "string"
                | "error"
                | "any"
                | "int"
                | "int8"
                | "int16"
                | "int32"
                | "int64"
                | "uint"
                | "uint8"
                | "uint16"
                | "uint32"
                | "uint64"
                | "uintptr"
                | "float32"
                | "float64"
        ),
        Lang::Sql => {
            let upper = w.to_ascii_uppercase();
            matches!(
                upper.as_str(),
                "INTEGER"
                    | "INT"
                    | "BIGINT"
                    | "TEXT"
                    | "VARCHAR"
                    | "BLOB"
                    | "REAL"
                    | "FLOAT"
                    | "DOUBLE"
                    | "BOOLEAN"
                    | "BOOL"
                    | "DATE"
                    | "TIMESTAMP"
                    | "NUMERIC"
            )
        }
        _ => false,
    }
}

/// Build an egui `LayoutJob` for a slice `line[slice_start..slice_end]` with syntax colors
/// and optional case-insensitive search match highlights.
pub(super) fn build_job(
    lang: Lang,
    state: LineState,
    full_line: &str,
    slice_range: std::ops::Range<usize>,
    font: &FontId,
    palette: &Palette,
    search: (&str, Option<usize>),
) -> LayoutJob {
    let slice_start = slice_range.start;
    let slice_end = slice_range.end;
    let (query_lower, active_col) = search;
    let mut job = LayoutJob::default();
    let tokens = tokenize_line(lang, state, full_line);
    let slice = &full_line[slice_start..slice_end];

    // Find case-insensitive search match byte ranges inside `slice`.
    let mut matches: Vec<(usize, usize, bool)> = Vec::new();
    if !query_lower.is_empty() {
        let mut cursor = 0;
        let q_len = query_lower.len();
        let lower = slice.to_ascii_lowercase();
        if lower.len() == slice.len() {
            while let Some(rel) = lower[cursor..].find(query_lower) {
                let start = cursor + rel;
                let end = start + q_len;
                let is_active = active_col == Some(slice_start + start);
                matches.push((start, end, is_active));
                cursor = end.max(start + 1);
            }
        } else {
            // Unicode-safe fallback when case folding changes byte lengths.
            let q_chars: Vec<char> = query_lower.chars().collect();
            let s_chars: Vec<(usize, char)> = slice.char_indices().collect();
            let mut ci = 0;
            while ci + q_chars.len() <= s_chars.len() {
                if s_chars[ci..ci + q_chars.len()]
                    .iter()
                    .zip(&q_chars)
                    .all(|((_, sc), qc)| sc.to_lowercase().next() == Some(*qc))
                {
                    let start = s_chars[ci].0;
                    let end = s_chars
                        .get(ci + q_chars.len())
                        .map_or(slice.len(), |(b, _)| *b);
                    let is_active = active_col == Some(slice_start + start);
                    matches.push((start, end, is_active));
                    ci += q_chars.len();
                } else {
                    ci += 1;
                }
            }
        }
    }

    // Walk token spans intersecting `[slice_start, slice_end)`.
    let mut tok_start = 0usize;
    let mut mi = 0usize;
    for (tok_end, tok) in tokens {
        let seg_start = tok_start.max(slice_start);
        let seg_end = tok_end.min(slice_end);
        tok_start = tok_end;
        if seg_start >= seg_end {
            continue;
        }
        let mut cur = seg_start - slice_start;
        let end = seg_end - slice_start;
        let base_color = palette.color(tok);
        while cur < end {
            while mi < matches.len() && matches[mi].1 <= cur {
                mi += 1;
            }
            if mi < matches.len() && matches[mi].0 < end {
                let (ms, me, active) = matches[mi];
                if cur < ms {
                    append_expanded(&mut job, &slice[cur..ms], font, base_color, None);
                    cur = ms;
                }
                let hit_end = me.min(end);
                let bg = if active {
                    palette.match_active_bg
                } else {
                    palette.match_bg
                };
                append_expanded(
                    &mut job,
                    &slice[cur..hit_end],
                    font,
                    if active { palette.match_fg } else { base_color },
                    Some(bg),
                );
                cur = hit_end;
            } else {
                append_expanded(&mut job, &slice[cur..end], font, base_color, None);
                cur = end;
            }
        }
    }
    if job.text.is_empty() && !slice.is_empty() {
        append_expanded(&mut job, slice, font, palette.plain, None);
    }
    job
}

fn append_expanded(
    job: &mut LayoutJob,
    text: &str,
    font: &FontId,
    color: Color32,
    bg: Option<Color32>,
) {
    let mut fmt = TextFormat::simple(font.clone(), color);
    if let Some(bg) = bg {
        fmt.background = bg;
    }
    if text.contains('\t') {
        job.append(&text.replace('\t', "    "), 0.0, fmt);
    } else {
        job.append(text, 0.0, fmt);
    }
}

/// Bounded visible-row galley cache so scrolling 12,000-line files does zero
/// repeated tokenization or shaping on steady-state frames.
#[derive(Default)]
pub(super) struct GalleyCache {
    epoch: u64,
    entries: HashMap<usize, Arc<Galley>>,
}

impl GalleyCache {
    pub(super) fn sync(&mut self, key: (bool, u32, Color32, usize, u64, Option<(usize, usize)>)) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        let epoch = h.finish();
        if self.epoch != epoch {
            self.epoch = epoch;
            self.entries.clear();
        }
    }

    pub(super) fn get_or_insert(
        &mut self,
        row: usize,
        build: impl FnOnce() -> Arc<Galley>,
    ) -> Arc<Galley> {
        if let Some(existing) = self.entries.get(&row) {
            return Arc::clone(existing);
        }
        if self.entries.len() >= 192 {
            self.entries.clear();
        }
        let galley = build();
        self.entries.insert(row, Arc::clone(&galley));
        galley
    }
}

pub(super) fn hash_str(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
