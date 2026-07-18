//! Pane hosts: where agent CLIs actually live.
//!
//! drover drives agents through **herdr** (herdr.dev — terminal workspace
//! manager with semantic agent states). If the herdr server isn't running,
//! drover boots it headless and carries on. Plain **tmux** remains only as an
//! explicit legacy escape hatch (`--host tmux`). Both speak the same trait so
//! the supervisor doesn't care which one is underneath.

use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub agent_id: String,
    pub cwd: PathBuf,
    pub command: String,
    pub args: Vec<String>,
}

impl SpawnSpec {
    pub fn shell_command(&self) -> String {
        let mut parts = vec![shell_quote(&self.command)];
        parts.extend(self.args.iter().map(|a| shell_quote(a)));
        parts.join(" ")
    }
}

pub trait PaneHost: Send {
    fn name(&self) -> &'static str;
    /// Spawn an agent pane; returns a host-specific pane id.
    fn spawn_agent(&self, spec: &SpawnSpec) -> Result<String>;
    /// Type text into the pane's interactive CLI and submit it (text + Enter,
    /// atomically — a lesson learned the hard way in earlier prototypes).
    fn inject(&self, pane_id: &str, text: &str) -> Result<()>;
    fn is_alive(&self, pane_id: &str) -> Result<bool>;
    fn close(&self, pane_id: &str) -> Result<()>;
    /// Last `lines` of pane output (for diagnostics).
    fn read_tail(&self, pane_id: &str, lines: u32) -> Result<String>;
    /// The interactive program in the pane is up and ready for input.
    fn is_ready(&self, pane_id: &str) -> Result<bool>;
    /// Attach/point the user at the live session, after `drover up`.
    fn attach_hint(&self) -> String;
}

fn run(cmd: &str, args: &[&str]) -> Result<std::process::Output> {
    Command::new(cmd)
        .args(args)
        .output()
        .with_context(|| format!("failed to run {cmd} {}", args.join(" ")))
}

fn run_ok(cmd: &str, args: &[&str]) -> Result<String> {
    let out = run(cmd, args)?;
    if !out.status.success() {
        bail!(
            "{cmd} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./=:".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

// --- herdr ---

pub struct HerdrHost;

impl HerdrHost {
    pub fn binary_installed() -> bool {
        run("herdr", &["--version"])
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// herdr is usable when the binary exists AND its server is up.
    pub fn available() -> bool {
        let Ok(out) = run("herdr", &["status", "server"]) else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("status:") {
                return trimmed.contains("running") && !trimmed.contains("not running");
            }
        }
        false
    }

    /// Make sure the herdr server is up, booting it headless if needed.
    /// `herdr` (the app) attaches to the same server later.
    pub fn ensure_server() -> Result<()> {
        if Self::available() {
            return Ok(());
        }
        if !Self::binary_installed() {
            bail!(
                "herdr is not installed (drover's pane host). Get it at https://herdr.dev — \
                 or run with --host tmux as a legacy fallback."
            );
        }
        Command::new("herdr")
            .arg("server")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .context("failed to launch `herdr server`")?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if Self::available() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        bail!("`herdr server` did not come up within 10s — check ~/.config/herdr/herdr-server.log");
    }

    /// herdr CLI output is one JSON envelope per call; dig the pane id out of
    /// `result.agent.pane_id`. Falls back to the agent name, which herdr also
    /// accepts as a target for unique agents.
    fn pane_from_start_output(agent_id: &str, output: &str) -> String {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(output.trim()) {
            if let Some(pane) = value
                .pointer("/result/agent/pane_id")
                .and_then(|v| v.as_str())
            {
                return pane.to_string();
            }
        }
        agent_id.to_string()
    }
}

impl PaneHost for HerdrHost {
    fn name(&self) -> &'static str {
        "herdr"
    }

    fn spawn_agent(&self, spec: &SpawnSpec) -> Result<String> {
        let cwd = spec.cwd.to_string_lossy().into_owned();
        let mut args: Vec<&str> = vec![
            "agent",
            "start",
            &spec.agent_id,
            "--cwd",
            &cwd,
            "--no-focus",
            "--",
            &spec.command,
        ];
        for a in &spec.args {
            args.push(a);
        }
        let out = run_ok("herdr", &args)?;
        Ok(Self::pane_from_start_output(&spec.agent_id, &out))
    }

    fn inject(&self, pane_id: &str, text: &str) -> Result<()> {
        // `pane run` = command text plus Enter, in one call.
        run_ok("herdr", &["pane", "run", pane_id, text]).map(|_| ())
    }

    fn is_alive(&self, pane_id: &str) -> Result<bool> {
        Ok(run("herdr", &["pane", "get", pane_id])
            .map(|o| o.status.success())
            .unwrap_or(false))
    }

    fn close(&self, pane_id: &str) -> Result<()> {
        run_ok("herdr", &["pane", "close", pane_id]).map(|_| ())
    }

    fn read_tail(&self, pane_id: &str, lines: u32) -> Result<String> {
        run_ok(
            "herdr",
            &[
                "pane",
                "read",
                pane_id,
                "--source",
                "recent",
                "--lines",
                &lines.to_string(),
            ],
        )
    }

    fn is_ready(&self, pane_id: &str) -> Result<bool> {
        // herdr spawns the argv directly (no wrapping shell), so a live
        // foreground process that isn't a bare shell means the CLI is up.
        let Ok(info) = run_ok("herdr", &["pane", "process-info", "--pane", pane_id]) else {
            return Ok(false);
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(info.trim()) else {
            return Ok(false);
        };
        let procs = value
            .pointer("/result/process_info/foreground_processes")
            .and_then(|v| v.as_array());
        Ok(procs.is_some_and(|list| {
            list.iter().any(|p| {
                let name = p.get("name").and_then(|n| n.as_str()).unwrap_or("");
                !matches!(name, "" | "bash" | "zsh" | "sh" | "fish" | "login")
            })
        }))
    }

    fn attach_hint(&self) -> String {
        "run `herdr` to attach to the live herd".to_string()
    }
}

// --- tmux ---

pub struct TmuxHost {
    pub session: String,
}

impl TmuxHost {
    pub fn available() -> bool {
        run("tmux", &["-V"])
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn new(session: &str) -> Self {
        Self {
            session: session.to_string(),
        }
    }

    pub fn session_exists(&self) -> bool {
        run("tmux", &["has-session", "-t", &self.session])
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn kill_session(&self) -> Result<()> {
        run_ok("tmux", &["kill-session", "-t", &self.session]).map(|_| ())
    }

    /// Create the session with an initial command in pane 0; returns pane id.
    pub fn create_session(&self, cwd: &std::path::Path, first_command: &str) -> Result<String> {
        let cwd = cwd.to_string_lossy().into_owned();
        let out = run_ok(
            "tmux",
            &[
                "new-session",
                "-d",
                "-s",
                &self.session,
                "-c",
                &cwd,
                "-x",
                "250",
                "-y",
                "60",
                "-P",
                "-F",
                "#{pane_id}",
                first_command,
            ],
        )?;
        Ok(out.trim().to_string())
    }

    /// Split a new pane running `command`; returns the new pane id.
    pub fn split(&self, cwd: &std::path::Path, command: &str) -> Result<String> {
        let cwd = cwd.to_string_lossy().into_owned();
        let out = run_ok(
            "tmux",
            &[
                "split-window",
                "-d",
                "-t",
                &self.session,
                "-c",
                &cwd,
                "-P",
                "-F",
                "#{pane_id}",
                command,
            ],
        )?;
        let pane = out.trim().to_string();
        let _ = run("tmux", &["select-layout", "-t", &self.session, "tiled"]);
        Ok(pane)
    }

    pub fn set_pane_title(&self, pane_id: &str, title: &str) {
        let _ = run("tmux", &["select-pane", "-t", pane_id, "-T", title]);
    }

    pub fn attach(&self) -> Result<()> {
        // Replace this process if we're outside tmux; switch client inside.
        let inside = std::env::var_os("TMUX").is_some();
        let (cmd, args) = if inside {
            ("tmux", vec!["switch-client", "-t", self.session.as_str()])
        } else {
            ("tmux", vec!["attach-session", "-t", self.session.as_str()])
        };
        let status = Command::new(cmd)
            .args(&args)
            .status()
            .context("failed to attach to tmux session")?;
        if !status.success() {
            bail!("tmux attach failed");
        }
        Ok(())
    }

    fn pane_command(&self, pane_id: &str) -> Result<String> {
        Ok(run_ok(
            "tmux",
            &[
                "display-message",
                "-p",
                "-t",
                pane_id,
                "#{pane_current_command}",
            ],
        )?
        .trim()
        .to_string())
    }

    /// tmux pane ids (%N) are only unique per server lifetime. After a server
    /// restart an id from the DB can point at a stranger's pane in another
    /// session — injecting keystrokes there would be unforgivable. A pane only
    /// counts as ours if it exists INSIDE this drover session.
    fn pane_in_session(&self, pane_id: &str) -> bool {
        let Ok(list) = run_ok(
            "tmux",
            &["list-panes", "-s", "-t", &self.session, "-F", "#{pane_id}"],
        ) else {
            return false;
        };
        list.lines().any(|line| line.trim() == pane_id)
    }
}

impl PaneHost for TmuxHost {
    fn name(&self) -> &'static str {
        "tmux"
    }

    fn spawn_agent(&self, spec: &SpawnSpec) -> Result<String> {
        let command = spec.shell_command();
        let pane = if self.session_exists() {
            self.split(&spec.cwd, &command)?
        } else {
            self.create_session(&spec.cwd, &command)?
        };
        self.set_pane_title(&pane, &spec.agent_id);
        Ok(pane)
    }

    fn inject(&self, pane_id: &str, text: &str) -> Result<()> {
        if !self.pane_in_session(pane_id) {
            bail!(
                "pane {pane_id} is not part of session {} — refusing to inject",
                self.session
            );
        }
        // paste-buffer keeps the text literal (no key interpretation), then a
        // separate Enter submits — the same atomic recipe squad's launcher
        // uses. The buffer name is unique per injection so concurrent
        // injectors (dash herder + headless herd + manual nudge) can't paste
        // each other's text.
        let buffer = format!(
            "drover-inject-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        );
        let mut child = Command::new("tmux")
            .args(["load-buffer", "-b", &buffer, "-"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .context("failed to spawn tmux load-buffer")?;
        {
            use std::io::Write;
            let stdin = child.stdin.as_mut().context("no stdin")?;
            stdin.write_all(text.as_bytes())?;
        }
        let status = child.wait()?;
        if !status.success() {
            bail!("tmux load-buffer failed");
        }
        let paste = run_ok(
            "tmux",
            &["paste-buffer", "-b", &buffer, "-d", "-t", pane_id],
        );
        if paste.is_err() {
            let _ = run("tmux", &["delete-buffer", "-b", &buffer]);
            paste?;
        }
        run_ok("tmux", &["send-keys", "-t", pane_id, "Enter"])?;
        Ok(())
    }

    fn is_alive(&self, pane_id: &str) -> Result<bool> {
        Ok(self.pane_in_session(pane_id))
    }

    fn close(&self, pane_id: &str) -> Result<()> {
        if !self.pane_in_session(pane_id) {
            bail!(
                "pane {pane_id} is not part of session {} — refusing to close",
                self.session
            );
        }
        run_ok("tmux", &["kill-pane", "-t", pane_id]).map(|_| ())
    }

    fn read_tail(&self, pane_id: &str, lines: u32) -> Result<String> {
        if !self.pane_in_session(pane_id) {
            bail!("pane {pane_id} is not part of session {}", self.session);
        }
        let start = format!("-{lines}");
        run_ok("tmux", &["capture-pane", "-p", "-t", pane_id, "-S", &start])
    }

    fn is_ready(&self, pane_id: &str) -> Result<bool> {
        // Ready once the pane's foreground program is no longer a bare shell.
        let cmd = self.pane_command(pane_id)?;
        Ok(!matches!(
            cmd.as_str(),
            "" | "bash" | "zsh" | "sh" | "fish" | "login"
        ))
    }

    fn attach_hint(&self) -> String {
        format!("tmux attach -t {}", self.session)
    }
}

/// The pane host is herdr. Full stop. `--host tmux` (or `host: tmux` in
/// .drover/drover.yml) remains as an explicit legacy escape hatch, but drover
/// never silently falls back to it — if herdr is missing, say so loudly.
///
/// `boot` controls whether a down herdr server may be started (true for
/// `drover up`); observers (dash/nudge/herd) pass false and simply run
/// host-less until the server is back.
pub fn choose_host(prefer: Option<&str>, session: &str, boot: bool) -> Result<Box<dyn PaneHost>> {
    match prefer {
        Some("tmux") => {
            if !TmuxHost::available() {
                bail!("tmux requested but not installed");
            }
            Ok(Box::new(TmuxHost::new(session)))
        }
        Some("herdr") | None => {
            if boot {
                HerdrHost::ensure_server()?;
            } else if !HerdrHost::available() {
                bail!("herdr server is not running (drover up boots it automatically)");
            }
            Ok(Box::new(HerdrHost))
        }
        Some(other) => bail!("unknown host: {other} (want herdr, or tmux as legacy fallback)"),
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn agents_json_arg_survives_shell_command() {
        let json =
            r#"{"code-architect":{"prompt":"You are X. Don't stop.","tools":["Read","Grep"]}}"#;
        let spec = SpawnSpec {
            agent_id: "worker-1".to_string(),
            cwd: std::path::PathBuf::from("/tmp"),
            command: "claude".to_string(),
            args: vec!["--agents".to_string(), json.to_string()],
        };
        let cmd = spec.shell_command();
        // The JSON is single-quoted as one shell token (POSIX quoting), and an
        // embedded single quote is escaped as '\'' — so a shell re-parse would
        // reproduce the exact bytes.
        assert!(cmd.contains("--agents "));
        assert!(cmd.contains(
            r#"'{"code-architect":{"prompt":"You are X. Don'\''t stop.","tools":["Read","Grep"]}}'"#
        ));
    }
}
