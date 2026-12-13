//! F2 spike: touch the real grammers API surface so the compiler proves the
//! types, traits and signatures exist in 0.12.0, and so the linker includes
//! the whole stack (giving an honest size measurement for arm64-v8a).
//!
//! This binary is never shipped and never connects to Telegram. It only
//! constructs a MemorySession + SenderPool + Client (network I/O is lazy in
//! grammers: connections are created on demand) and prints the boundary.
use std::sync::Arc;

use grammers_client::{Client, SenderPool};
use grammers_session::storages::MemorySession;

/// Dummy (obviously invalid) application id; nothing connects.
const SPIKE_API_ID: i32 = 1;

fn main() {
    let session = Arc::new(MemorySession::default());
    let pool = SenderPool::new(Arc::clone(&session), SPIKE_API_ID);
    let client: Client = Client::new(pool.handle);
    // Keep the runner alive without starting network work we cannot verify here.
    drop(pool.runner);
    drop(client);
    println!("grammers 0.12.0 api surface ok");
}
