//! Windows application updates. Both the online client and the offline
//! upgrade package use the same constrained delta format and file checks.
pub mod files;
pub mod recipe;

pub const MAX_SIZE: u64 = 384 * 1024 * 1024;
