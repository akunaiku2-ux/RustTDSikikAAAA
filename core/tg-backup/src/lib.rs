//! Backup rules, incremental, retention, restore (F5).
//!
//! F0 stub: compiles and is covered by workspace tests.
//! Full implementation lands per docs/STATUS.md phases.

#![forbid(unsafe_code)]

/// Crate name marker for diagnostics.
pub const CRATE_NAME: &str = "tg-backup";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "tg-backup");
    }
}
