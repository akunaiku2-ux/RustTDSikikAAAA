//! `uniffi-bindgen` for TG Cloud.
//!
//! Using our own thin binary (instead of `cargo install uniffi-bindgen`) pins
//! the generator to the exact `uniffi` version compiled into `tg-ffi`. Version
//! skew between scaffolding and generated Kotlin is rejected at runtime with
//! "UniFFI API checksum mismatch", which is hard to debug from the app; this
//! binary makes the versions identical by construction.

fn main() {
    uniffi::uniffi_bindgen_main()
}
