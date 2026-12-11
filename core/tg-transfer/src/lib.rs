//! Transfer queue and upload/download engines (F3).
//!
//! F0 stub: compiles and is covered by workspace tests.
//! Full implementation lands per docs/STATUS.md phases.

#![forbid(unsafe_code)]

/// Crate name marker for diagnostics.
pub const CRATE_NAME: &str = "tg-transfer";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "tg-transfer");
    }
}
