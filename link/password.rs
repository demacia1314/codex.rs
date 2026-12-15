//! codex.rs account passwords. Keep native clients and the registration endpoint in sync.
pub const MAX_BYTES: usize = 256;

pub fn valid(password: &str) -> bool {
    password.len() <= MAX_BYTES
        && password.chars().count() >= 6
        && !password.chars().any(char::is_control)
}
