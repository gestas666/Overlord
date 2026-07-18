#![cfg(feature = "telemetry")]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Sender};
use std::thread;

use drover::config::TelemetryConfig;
use drover::store::Store;
use drover::telemetry::{Exporter, Resource};

/// Minimal one-thread mock: records each request body, replies with `status`.
struct Mock {
    addr: String,
    rx: std::sync::mpsc::Receiver<String>,
}

fn mock_server(status: u16) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx): (Sender<String>, _) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            // Accumulate RAW bytes until the full request (headers + Content-Length
            // body) has arrived. All header/body-length arithmetic happens on the
            // raw byte buffer — decoding a PARTIAL buffer with
            // String::from_utf8_lossy (as this used to) can insert a 3-byte
            // U+FFFD replacement character when a multi-byte UTF-8 char is split
            // across a TCP read boundary, inflating the apparent length and
            // letting the loop return a truncated body silently. Only decode to
            // String once the complete body bytes have arrived.
            let mut acc: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 8192];
            let body = loop {
                if let Some(hdr_end) = acc.windows(4).position(|w| w == b"\r\n\r\n") {
                    let body_start = hdr_end + 4;
                    let headers = String::from_utf8_lossy(&acc[..hdr_end]);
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
                    if acc.len() >= body_start + content_length {
                        // Full body present — decode ONLY the complete body bytes.
                        break String::from_utf8_lossy(
                            &acc[body_start..body_start + content_length],
                        )
                        .into_owned();
                    }
                }
                match s.read(&mut chunk) {
                    Ok(0) => break String::from_utf8_lossy(&acc).into_owned(), // peer closed
                    Ok(n) => acc.extend_from_slice(&chunk[..n]),
                    Err(_) => break String::from_utf8_lossy(&acc).into_owned(),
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
    TelemetryConfig {
        enabled: true,
        endpoint: endpoint.into(),
        org: "default".into(),
        stream: "drover".into(),
        batch_size: 500,
    }
}

#[test]
fn ships_events_and_advances_checkpoint() {
    let mock = mock_server(200);
    let (_d, store) = tmp_store();
    store
        .log_event("task_create", Some("worker-1"), Some("t-1"), Some("made"))
        .unwrap();
    store
        .log_event("task_done", Some("worker-1"), Some("t-1"), Some("done"))
        .unwrap();

    let mut exp = Exporter::from_config(
        &cfg(&mock.addr),
        Resource::new(std::path::Path::new("/tmp/ws")),
        120_000,
    );
    let shipped = exp.export_tick(&store).unwrap();
    assert_eq!(shipped, 2);

    // A logs POST body arrived and contains our event kind.
    let body = mock
        .rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert!(body.contains("task_create"));

    // Checkpoint advanced → a second tick ships nothing new.
    assert_eq!(exp.export_tick(&store).unwrap(), 0);
}

#[test]
fn failed_post_leaves_checkpoint_for_retry() {
    let mock = mock_server(500);
    let (_d, store) = tmp_store();
    store
        .log_event("task_create", Some("w"), Some("t"), None)
        .unwrap();

    let mut exp = Exporter::from_config(
        &cfg(&mock.addr),
        Resource::new(std::path::Path::new("/tmp/ws")),
        120_000,
    );
    assert!(exp.export_tick(&store).is_err(), "5xx must surface as Err");
    // Checkpoint untouched: the event is still pending (OBS-N03).
    assert_eq!(store.get_meta("telemetry.last_shipped_id").unwrap(), None);
}

#[test]
fn herder_tick_ships_when_enabled() {
    let mock = mock_server(200);
    let dir = tempfile::tempdir().unwrap();
    // Write an enabled telemetry config pointing at the mock.
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!(
        "host: herdr\nteam: dev\ntelemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n",
        mock.addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();

    let store = drover::open_store(dir.path()).unwrap();
    store
        .log_event("task_create", Some("w"), Some("t"), Some("x"))
        .unwrap();

    let mut herder = drover::herd::Herder::new(dir.path(), None);
    let _ = herder.tick(&store);

    let body = mock
        .rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert!(body.contains("task_create"));
}

#[test]
fn export_command_drains_backlog() {
    let mock = mock_server(200);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!(
        "telemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n",
        mock.addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();
    let store = drover::open_store(dir.path()).unwrap();
    store
        .log_event("task_done", Some("w"), Some("t"), Some("d"))
        .unwrap();
    drop(store);

    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .arg("export")
        .arg("--flush")
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicates::str::contains("Shipped 1"));
}

#[test]
fn stats_remote_renders_search_result() {
    // Mock that replies with a fixed OpenObserve _search JSON.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            // Drain the FULL request (headers + Content-Length body) before
            // responding, so the client's write always completes and ureq
            // reliably reads our canned response (no early-close race).
            let mut acc: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                if let Some(hdr_end) = acc.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&acc[..hdr_end]);
                    let content_length = headers
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
                        .and_then(|l| l.split(':').nth(1))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if acc.len() >= hdr_end + 4 + content_length {
                        break;
                    }
                }
                match s.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => acc.extend_from_slice(&chunk[..n]),
                    Err(_) => break,
                }
            }
            let json = r#"{"hits":[{"kind":"task_done","n":5}],"total":1}"#;
            let resp = format!(
                "HTTP/1.1 200 X\r\nContent-Length: {}\r\n\r\n{}",
                json.len(),
                json
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!("telemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n", addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();
    drover::open_store(dir.path()).unwrap();

    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .arg("stats")
        .arg("--remote")
        .arg("--since")
        .arg("1h")
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(predicates::str::contains("task_done"));
}

#[test]
fn clean_flushes_before_delete() {
    let mock = mock_server(200);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
    let yaml = format!("telemetry:\n  enabled: true\n  endpoint: \"{}\"\n  org: default\n  stream: drover\n  batch_size: 500\n", mock.addr);
    std::fs::write(dir.path().join(".drover").join("drover.yml"), yaml).unwrap();
    let store = drover::open_store(dir.path()).unwrap();
    store
        .log_event("task_done", Some("w"), Some("t"), Some("d"))
        .unwrap();
    drop(store);

    assert_cmd::Command::cargo_bin("drover")
        .unwrap()
        .arg("clean")
        .arg("--force")
        .current_dir(dir.path())
        .assert()
        .success();
    // The event was flushed before the db was removed.
    let body = mock
        .rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert!(body.contains("task_done"));
}

#[test]
fn shipped_observability_json_is_valid() {
    for path in [
        "docs/observability/alerts/no-throughput.json",
        "docs/observability/alerts/loop-break-spike.json",
        "docs/observability/alerts/task-fail-spike.json",
        "docs/observability/dashboards/drover-overview.json",
    ] {
        let raw = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("missing {path}"));
        let _: serde_json::Value =
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{path} is not valid JSON: {e}"));
    }
}

#[test]
fn full_mission_ships_every_event() {
    let mock = mock_server(200);
    let (_d, store) = tmp_store();
    // A realistic lifecycle sequence.
    store
        .log_event(
            "task_create",
            Some("orchestrator"),
            Some("t-1"),
            Some("build"),
        )
        .unwrap();
    store
        .log_event("task_done", Some("worker-1"), Some("t-1"), Some("built"))
        .unwrap();
    store
        .log_event("loop_break", Some("worker-2"), None, Some("stuck"))
        .unwrap();
    store
        .log_event("task_fail", Some("worker-2"), Some("t-2"), Some("blew up"))
        .unwrap();

    let mut exp = Exporter::from_config(
        &cfg(&mock.addr),
        Resource::new(std::path::Path::new("/tmp/ws")),
        120_000,
    );
    assert_eq!(exp.export_tick(&store).unwrap(), 4);

    let body = mock
        .rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    // WARN/ERROR severities present so OpenObserve alert rules can fire.
    assert!(body.contains("\"severityText\":\"ERROR\""));
    assert!(body.contains("\"severityText\":\"WARN\""));
}
