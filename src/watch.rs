//! Change detection: the reason drover feels instant.
//!
//! squad's `receive --wait` sleeps 500ms between full inbox queries. drover
//! polls SQLite's `PRAGMA data_version` — a sub-microsecond, in-memory check
//! that flips whenever *any other connection* commits — every 25ms, and only
//! touches real tables when something actually changed. Wake latency drops
//! from ~250ms average to ~12ms, and idle cost is near zero.

use anyhow::Result;
use std::time::{Duration, Instant};

use crate::store::Store;

pub const POLL_INTERVAL: Duration = Duration::from_millis(25);
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

pub enum WaitOutcome {
    Changed,
    TimedOut,
}

/// Block until another connection commits to the DB, or the deadline passes.
/// `on_tick` runs every poll (session re-validation, heartbeats); returning
/// an error aborts the wait.
pub fn wait_for_change(
    store: &Store,
    deadline: Instant,
    mut on_tick: impl FnMut() -> Result<()>,
) -> Result<WaitOutcome> {
    let baseline = store.data_version()?;
    loop {
        on_tick()?;
        if store.data_version()? != baseline {
            return Ok(WaitOutcome::Changed);
        }
        if Instant::now() >= deadline {
            return Ok(WaitOutcome::TimedOut);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}
