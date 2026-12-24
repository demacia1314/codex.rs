//! codex.rs account email addresses and verification codes.
//! Keep native clients and the server in sync.
pub const MAX_BYTES: usize = 254;

pub fn normalize(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

pub fn valid(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 5 || s.len() > MAX_BYTES || !s.is_ascii() {
        return false;
    }
    if s.bytes().any(|b| b <= 0x20 || b >= 0x7f) {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if domain.contains('@')
        || local.is_empty()
        || local.len() > 64
        || domain.len() < 3
        || domain.len() > 253
    {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    if !local.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'.' | b'!'
                    | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'/'
                    | b'='
                    | b'?'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'{'
                    | b'|'
                    | b'}'
                    | b'~'
            )
    }) {
        return false;
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let tld = labels[labels.len() - 1];
    if tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

pub fn valid_code(raw: &str) -> bool {
    let s = raw.trim();
    s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit())
}
