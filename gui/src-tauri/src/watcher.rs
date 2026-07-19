//! The live pipeline (spec D5/D7): poll `data_version` @25ms with a 1s
//! failsafe, reload the Snapshot read-model, push fully-derived DTOs through
//! an EventSink. The sink trait exists so tests use a channel and production
//! uses Tauri events — the loop never knows the difference.
//!
//! Not yet wired into `main` (Task 7 constructs the watcher over IPC), so the
//! bin target sees the public surface as unused — the module-level allow keeps
//! clippy honest until then, mirroring `dto.rs`.
#![allow(dead_code)]

use crate::dto::{build_arena_dto, feed_item, ArenaDto, FeedItemDto};
use drover::snapshot::Snapshot;
use drover::store::Store;
use drover::util::fmt_ago;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const TAIL_BATCH: i64 = 200;

pub trait EventSink: Send + 'static {
    fn snapshot(&self, dto: &ArenaDto);
    fn events(&self, batch: &[FeedItemDto]);
    fn error(&self, message: &str);
}

pub struct WatcherHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl WatcherHandle {
    /// Signal the loop and wait for the thread to finish (sub-second: the
    /// stop flag is checked inside the 25ms poll tick).
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn spawn_watcher(workspace: PathBuf, since: i64, sink: Box<dyn EventSink>) -> WatcherHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let join = std::thread::Builder::new()
        .name("drover-gui-watcher".into())
        .spawn(move || run(workspace, since, sink, flag))
        .expect("failed to spawn watcher thread");
    WatcherHandle {
        stop,
        join: Some(join),
    }
}

fn run(workspace: PathBuf, since: i64, sink: Box<dyn EventSink>, stop: Arc<AtomicBool>) {
    let store = match Store::open_read_only(&drover::db_path(&workspace)) {
        Ok(store) => store,
        Err(e) => {
            sink.error(&format!("{e:#}"));
            return;
        }
    };
    // Cursor = the max event id the command-layer backfill already covered
    // (spec D7 — never telemetry's key). Seeding from the backfill boundary,
    // rather than re-reading the live max here, closes the event-gap race:
    // anything written between the backfill and this thread's first read is
    // still tailed (store.ts dedupes by id, so re-emitting the boundary is
    // harmless).
    let mut cursor: i64 = since;

    let emit_all = |cursor: &mut i64| match Snapshot::load(&store, &workspace) {
        Ok(snap) => {
            sink.snapshot(&build_arena_dto(&snap, &workspace));
            match store.events_after(*cursor, TAIL_BATCH) {
                Ok(evs) if !evs.is_empty() => {
                    *cursor = evs.last().map(|e| e.id).unwrap_or(*cursor);
                    let batch: Vec<FeedItemDto> = evs
                        .iter()
                        .map(|ev| {
                            let mut item = feed_item(ev);
                            item.ago = fmt_ago(item.ts, snap.now);
                            item
                        })
                        .collect();
                    sink.events(&batch);
                }
                Ok(_) => {}
                Err(e) => sink.error(&format!("event tail failed: {e:#}")),
            }
            true
        }
        Err(e) => {
            sink.error(&format!("snapshot reload failed: {e:#}"));
            false
        }
    };

    emit_all(&mut cursor); // initial paint

    while !stop.load(Ordering::Relaxed) {
        let deadline = Instant::now() + Duration::from_secs(1);
        let flag = stop.clone();
        // Changed OR TimedOut both fall through to an emit: the 1s failsafe
        // keeps presence buckets and ago-strings fresh on an idle herd.
        let wait = drover::watch::wait_for_change(&store, deadline, move || {
            if flag.load(Ordering::Relaxed) {
                anyhow::bail!("stopped");
            }
            Ok(())
        });
        if let Err(e) = wait {
            if stop.load(Ordering::Relaxed) {
                break; // stop() aborted the poll tick
            }
            // A transient read failure (e.g. `data_version()` mid-write) also
            // surfaces here. Don't kill the watcher — surface it, back off, and
            // keep looping so the live view recovers once reads succeed again.
            sink.error(&format!("watch poll failed: {e:#}"));
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        if !emit_all(&mut cursor) {
            std::thread::sleep(Duration::from_millis(500)); // reload error backoff
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{ArenaDto, FeedItemDto};
    use drover::store::Store;
    use std::sync::mpsc::{channel, Sender};
    use std::time::Duration;

    // The channel-sink test scaffold ships an ArenaDto by value; boxing it just
    // to placate the lint would obscure the plan's verbatim test shape.
    #[allow(clippy::large_enum_variant)]
    enum Emitted {
        Snap(ArenaDto),
        Events(Vec<FeedItemDto>),
        Error(String),
    }

    struct ChannelSink(Sender<Emitted>);
    impl EventSink for ChannelSink {
        fn snapshot(&self, dto: &ArenaDto) {
            let _ = self.0.send(Emitted::Snap(dto.clone()));
        }
        fn events(&self, batch: &[FeedItemDto]) {
            let _ = self.0.send(Emitted::Events(batch.to_vec()));
        }
        fn error(&self, message: &str) {
            let _ = self.0.send(Emitted::Error(message.to_string()));
        }
    }

    fn tmp_workspace() -> (std::path::PathBuf, Store) {
        let ws = std::env::temp_dir().join(format!("drover-gui-w-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let writer = Store::open(&drover::db_path(&ws)).unwrap();
        writer
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        (ws, writer)
    }

    /// The backfill boundary a command-layer would hand the watcher: the max
    /// event id present right now (mirrors `open_workspace`'s backfill max).
    fn max_event_id(store: &Store) -> i64 {
        store
            .recent_events(1)
            .ok()
            .and_then(|evs| evs.last().map(|e| e.id))
            .unwrap_or(0)
    }

    fn next_snap(rx: &std::sync::mpsc::Receiver<Emitted>, ms: u64) -> ArenaDto {
        let deadline = std::time::Instant::now() + Duration::from_millis(ms);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match rx.recv_timeout(left).expect("expected an emission") {
                Emitted::Snap(s) => return s,
                _ => continue,
            }
        }
    }

    #[test]
    fn emits_initial_snapshot_then_reacts_to_writes() {
        let (ws, writer) = tmp_workspace();
        let (tx, rx) = channel();
        let since = max_event_id(&writer);
        let handle = spawn_watcher(ws.clone(), since, Box::new(ChannelSink(tx)));

        let first = next_snap(&rx, 3_000);
        assert_eq!(first.roster.len(), 1);

        writer
            .register_agent_unique("coder-1", Some("coder"), None, None)
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let snap = next_snap(&rx, 3_000);
            if snap.roster.len() == 2 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "never saw the second agent"
            );
        }
        handle.stop();
    }

    #[test]
    fn tails_only_new_events_with_a_monotonic_cursor() {
        let (ws, writer) = tmp_workspace();
        // Two events exist BEFORE the watcher starts (join + this send):
        writer
            .log_event("send", Some("worker-1"), None, Some("pre-start"))
            .unwrap();
        let (tx, rx) = channel();
        let since = max_event_id(&writer); // backfill boundary (join + pre-start)
        let handle = spawn_watcher(ws.clone(), since, Box::new(ChannelSink(tx)));
        let _ = next_snap(&rx, 3_000); // initial

        writer
            .log_event("task_fail", Some("worker-1"), None, Some("post-start"))
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let batch = loop {
            match rx.recv_timeout(Duration::from_secs(3)).expect("emission") {
                Emitted::Events(b) => break b,
                _ => assert!(
                    std::time::Instant::now() < deadline,
                    "no event batch arrived"
                ),
            }
        };
        // Only the post-start event — nothing from before the cursor init.
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].kind, "task_fail");
        assert_eq!(batch[0].verb, "FAILED");
        handle.stop();
    }

    #[test]
    fn failsafe_emits_on_an_idle_herd_and_stop_terminates() {
        let (ws, writer) = tmp_workspace();
        let (tx, rx) = channel();
        let since = max_event_id(&writer);
        let handle = spawn_watcher(ws, since, Box::new(ChannelSink(tx)));
        let _ = next_snap(&rx, 3_000); // initial
        let a = next_snap(&rx, 2_500); // failsafe tick ~1s, no writes at all
        let b = next_snap(&rx, 2_500);
        assert!(b.now >= a.now);
        handle.stop(); // must not hang (join happens inside stop)
    }

    #[test]
    fn watcher_never_advances_the_telemetry_checkpoint() {
        let (ws, writer) = tmp_workspace();
        writer.set_meta("telemetry.last_shipped_id", "7").unwrap();
        let (tx, rx) = channel();
        let since = max_event_id(&writer);
        let handle = spawn_watcher(ws, since, Box::new(ChannelSink(tx)));
        let _ = next_snap(&rx, 3_000);
        writer.log_event("send", None, None, None).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        handle.stop();
        assert_eq!(
            writer
                .get_meta("telemetry.last_shipped_id")
                .unwrap()
                .as_deref(),
            Some("7")
        );
    }
}
