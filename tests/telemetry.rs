#![cfg(feature = "telemetry")]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Sender};
use std::thread;

use drover::config::TelemetryConfig;
use drover::store::Store;
use drover::telemetry::{Exporter, Resource};

/// Minimal one-thread mock: records each request body, replies with `status`.
struct Mock { addr: String, rx: std::sync::mpsc::Receiver<String> }

fn mock_server(status: u16) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx): (Sender<String>, _) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            // A single fixed-size read() is not guaranteed to capture the
            // full request: the client may write headers and body in
            // separate TCP segments, and under load the second segment can
            // arrive after this read() already returned. Accumulate bytes
            // until we've seen the header terminator AND `Content-Length`
            // bytes of body, so the body is never truncated.
            let mut acc: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 8192];
            let body = loop {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break String::new();
                }
                acc.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&acc);
                if let Some(idx) = text.find("\r\n\r\n") {
                    let headers = &text[..idx];
                    let body_so_far = &text[idx + 4..];
                    let content_length = headers
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if body_so_far.len() >= content_length {
                        break body_so_far[..content_length].to_string();
                    }
                }
            };
            let _ = tx.send(body);
            let line = format!("HTTP/1.1 {status} X\r\nContent-Length: 2\r\n\r\n{{}}");
            let _ = s.write_all(line.as_bytes());
        }
    });
    Mock { addr, rx }
}

fn tmp_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("herd.db")).unwrap();
    (dir, store)
}

fn cfg(endpoint: &str) -> TelemetryConfig {
    TelemetryConfig { enabled: true, endpoint: endpoint.into(), org: "default".into(),
        stream: "drover".into(), batch_size: 500 }
}

#[test]
fn ships_events_and_advances_checkpoint() {
    let mock = mock_server(200);
    let (_d, store) = tmp_store();
    store.log_event("task_create", Some("worker-1"), Some("t-1"), Some("made")).unwrap();
    store.log_event("task_done", Some("worker-1"), Some("t-1"), Some("done")).unwrap();

    let mut exp = Exporter::from_config(&cfg(&mock.addr), Resource::new(std::path::Path::new("/tmp/ws")), 120_000);
    let shipped = exp.export_tick(&store).unwrap();
    assert_eq!(shipped, 2);

    // A logs POST body arrived and contains our event kind.
    let body = mock.rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert!(body.contains("task_create"));

    // Checkpoint advanced → a second tick ships nothing new.
    assert_eq!(exp.export_tick(&store).unwrap(), 0);
}

#[test]
fn failed_post_leaves_checkpoint_for_retry() {
    let mock = mock_server(500);
    let (_d, store) = tmp_store();
    store.log_event("task_create", Some("w"), Some("t"), None).unwrap();

    let mut exp = Exporter::from_config(&cfg(&mock.addr), Resource::new(std::path::Path::new("/tmp/ws")), 120_000);
    assert!(exp.export_tick(&store).is_err(), "5xx must surface as Err");
    // Checkpoint untouched: the event is still pending (OBS-N03).
    assert_eq!(store.get_meta("telemetry.last_shipped_id").unwrap(), None);
}
