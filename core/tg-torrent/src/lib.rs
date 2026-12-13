//! librqbit wrapper: torrent -> Telegram pipeline (F5).
//!
//! F0 stub: compiles and is covered by workspace tests.
//! Full implementation lands per docs/STATUS.md phases.

#![forbid(unsafe_code)]

/// Crate name marker for diagnostics.
pub const CRATE_NAME: &str = "tg-torrent";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "tg-torrent");
    }
}
