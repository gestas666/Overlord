//! The command palette: a Cisco-IOS-style exec line inside the dash.
//!
//! `:` opens it. `?` lists what can come next, Tab completes, unique prefixes
//! execute (`sh ag` → `show agents`), Up/Down walk history. Errors speak
//! IOS: `% Ambiguous command.`, `% Incomplete command.`.

use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::host::PaneHost;
use crate::store::Store;
use crate::util::{fmt_ago, now_ms};

use super::data::Snapshot;

#[derive(Debug, PartialEq)]
pub enum PaletteAction {
    None,
    Close,
    Quit,
    OpenArmory(Option<String>),
    SetPause(bool),
}

pub struct ExecCtx<'a> {
    pub store: &'a Store,
    pub host: Option<&'a dyn PaneHost>,
    pub snapshot: &'a Snapshot,
    pub workspace: &'a Path,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Arg {
    Agent,      // one token, completes to agent ids
    AgentOrAll, // one token, agent ids + @all
    Task,       // one token, open task ids
    OptClass,   // zero or one token, loadout classes
    Text,       // greedy rest, required
    OptText,    // greedy rest, optional
}

impl Arg {
    fn placeholder(&self) -> &'static str {
        match self {
            Arg::Agent => "<agent>",
            Arg::AgentOrAll => "<agent|@all>",
            Arg::Task => "<task-id>",
            Arg::OptClass => "[class]",
            Arg::Text => "<text...>",
            Arg::OptText => "[text...]",
        }
    }
}

#[derive(Debug)]
struct Cmd {
    path: &'static [&'static str],
    args: &'static [Arg],
    help: &'static str,
}

const COMMANDS: &[Cmd] = &[
    Cmd {
        path: &["show", "agents"],
        args: &[],
        help: "roster with status and score",
    },
    Cmd {
        path: &["show", "tasks"],
        args: &[],
        help: "every task and where it stands",
    },
    Cmd {
        path: &["show", "goal"],
        args: &[],
        help: "the mission",
    },
    Cmd {
        path: &["show", "stats"],
        args: &[],
        help: "counts, latency, leaderboard",
    },
    Cmd {
        path: &["show", "events"],
        args: &[],
        help: "recent event log",
    },
    Cmd {
        path: &["show", "loadouts"],
        args: &[],
        help: "class loadout summaries",
    },
    Cmd {
        path: &["send"],
        args: &[Arg::AgentOrAll, Arg::Text],
        help: "message an agent (@all broadcasts)",
    },
    Cmd {
        path: &["nudge"],
        args: &[Arg::Agent, Arg::OptText],
        help: "nudge an agent right now",
    },
    Cmd {
        path: &["task", "create"],
        args: &[Arg::Agent, Arg::Text],
        help: "create + assign a task",
    },
    Cmd {
        path: &["task", "pass"],
        args: &[Arg::Task, Arg::OptText],
        help: "approve a task in review",
    },
    Cmd {
        path: &["task", "fail"],
        args: &[Arg::Task, Arg::Text],
        help: "reject with a reason (requeues)",
    },
    Cmd {
        path: &["task", "requeue"],
        args: &[Arg::Task],
        help: "put a task back in the queue",
    },
    Cmd {
        path: &["task", "cancel"],
        args: &[Arg::Task],
        help: "cancel a task",
    },
    Cmd {
        path: &["goal", "set"],
        args: &[Arg::Text],
        help: "set the mission goal",
    },
    Cmd {
        path: &["goal", "done"],
        args: &[Arg::Text],
        help: "declare victory (with summary)",
    },
    Cmd {
        path: &["plan"],
        args: &[Arg::Text],
        help: "goal — orchestrator roadmaps everything before dispatch",
    },
    Cmd {
        path: &["create"],
        args: &[Arg::Text],
        help: "goal — orchestrator decomposes and dispatches as it goes",
    },
    Cmd {
        path: &["prompt"],
        args: &[Arg::Text],
        help: "scoped directive straight to the orchestrator",
    },
    Cmd {
        path: &["digest"],
        args: &[],
        help: "one-screen mission brief",
    },
    Cmd {
        path: &["armory"],
        args: &[Arg::OptClass],
        help: "open the class loadout armory",
    },
    Cmd {
        path: &["pause"],
        args: &[],
        help: "pause supervision",
    },
    Cmd {
        path: &["resume"],
        args: &[],
        help: "resume supervision",
    },
    Cmd {
        path: &["clear"],
        args: &[],
        help: "clear the console",
    },
    Cmd {
        path: &["help"],
        args: &[],
        help: "list all commands",
    },
    Cmd {
        path: &["exit"],
        args: &[],
        help: "close the palette",
    },
    Cmd {
        path: &["quit"],
        args: &[],
        help: "quit the dashboard",
    },
];

fn min_args(cmd: &Cmd) -> usize {
    cmd.args
        .iter()
        .map(|a| match a {
            Arg::Agent | Arg::AgentOrAll | Arg::Task | Arg::Text => 1,
            Arg::OptClass | Arg::OptText => 0,
        })
        .sum()
}

fn max_args(cmd: &Cmd) -> usize {
    if cmd
        .args
        .iter()
        .any(|a| matches!(a, Arg::Text | Arg::OptText))
    {
        usize::MAX
    } else {
        cmd.args.len()
    }
}

/// Commands whose literal path is compatible with the typed tokens.
fn compatible<'c>(tokens: &[&str]) -> Vec<&'c Cmd> {
    COMMANDS
        .iter()
        .filter(|cmd| {
            for (i, token) in tokens.iter().enumerate() {
                if i < cmd.path.len() {
                    if !cmd.path[i].starts_with(token) {
                        return false;
                    }
                } else {
                    // Tokens beyond the path are args.
                    return tokens.len() - cmd.path.len() <= max_args(cmd);
                }
            }
            true
        })
        .collect()
}

/// Resolve a full input line to one command + its raw arg tokens.
fn resolve<'t>(tokens: &[&'t str]) -> Result<(&'static Cmd, Vec<&'t str>), String> {
    if tokens.is_empty() {
        return Err(String::new());
    }
    let compat = compatible(tokens);
    if compat.is_empty() {
        return Err(format!("% Invalid input: {}", tokens.join(" ")));
    }
    let satisfied: Vec<&Cmd> = compat
        .iter()
        .filter(|cmd| {
            tokens.len() >= cmd.path.len() && tokens.len() - cmd.path.len() >= min_args(cmd)
        })
        .copied()
        .collect();
    match satisfied.len() {
        0 => {
            // IOS semantics: a token that prefix-matches several distinct
            // keywords (without being an exact match for one) is ambiguous;
            // otherwise the command is merely incomplete.
            for (i, token) in tokens.iter().enumerate() {
                let mut words: Vec<&str> = compat
                    .iter()
                    .filter_map(|cmd| cmd.path.get(i))
                    .copied()
                    .collect();
                words.sort_unstable();
                words.dedup();
                if words.len() > 1 && !words.contains(token) {
                    return Err("% Ambiguous command.".to_string());
                }
            }
            Err("% Incomplete command.".to_string())
        }
        1 => {
            let cmd = satisfied[0];
            Ok((cmd, tokens[cmd.path.len()..].to_vec()))
        }
        _ => Err("% Ambiguous command.".to_string()),
    }
}

/// Split greedy/non-greedy args: each non-greedy arg takes one token, a
/// greedy Text/OptText arg swallows the rest (joined by spaces).
fn split_args(cmd: &Cmd, raw: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut idx = 0;
    for arg in cmd.args {
        match arg {
            Arg::Text | Arg::OptText => {
                out.push(raw[idx..].join(" "));
                idx = raw.len();
            }
            _ => {
                if idx < raw.len() {
                    out.push(raw[idx].to_string());
                    idx += 1;
                } else {
                    out.push(String::new());
                }
            }
        }
    }
    out
}

pub struct Palette {
    pub input: String,
    history: Vec<String>,
    hist_idx: Option<usize>,
    pub output: Vec<String>,
    pub help: Vec<(String, String)>,
    pub show_help: bool,
    workspace: PathBuf,
}

impl Palette {
    pub fn new(workspace: &Path) -> Self {
        Self {
            input: String::new(),
            history: Vec::new(),
            hist_idx: None,
            output: vec!["drover exec — ? for help, Tab completes, Esc closes".to_string()],
            help: Vec::new(),
            show_help: false,
            workspace: workspace.to_path_buf(),
        }
    }

    fn tokens(&self) -> (Vec<&str>, bool) {
        let trailing = self.input.ends_with(' ');
        (self.input.split_whitespace().collect(), trailing)
    }

    /// Candidates for whatever comes next (IOS `?` semantics).
    fn candidates(&self, snapshot: &Snapshot) -> Vec<(String, String)> {
        let (tokens, trailing) = self.tokens();
        // The position being completed and its already-typed prefix.
        let (done, prefix): (&[&str], &str) = if trailing || tokens.is_empty() {
            (&tokens[..], "")
        } else {
            (&tokens[..tokens.len() - 1], tokens[tokens.len() - 1])
        };
        let pos = done.len();
        let mut all_done = done.to_vec();
        all_done.push(prefix);
        let compat = if prefix.is_empty() {
            compatible(done)
        } else {
            compatible(&all_done)
        };

        let mut out: Vec<(String, String)> = Vec::new();
        for cmd in &compat {
            if pos < cmd.path.len() {
                let word = cmd.path[pos];
                if !word.starts_with(prefix) {
                    continue;
                }
                let help = if cmd.path.len() == pos + 1 {
                    cmd.help.to_string()
                } else {
                    format!("{} …", cmd.path[pos + 1..].join("|"))
                };
                if let Some(existing) = out.iter_mut().find(|(w, _)| w == word) {
                    if !existing.1.contains('…') {
                        existing.1 = format!("{} commands", word);
                    }
                } else {
                    out.push((word.to_string(), help));
                }
            } else {
                let arg_idx = pos - cmd.path.len();
                let Some(arg) = cmd.args.get(arg_idx.min(cmd.args.len().saturating_sub(1))) else {
                    continue;
                };
                if arg_idx >= cmd.args.len() {
                    continue;
                }
                match arg {
                    Arg::Agent | Arg::AgentOrAll => {
                        for agent in &snapshot.agents {
                            if agent.id != crate::herd::SUPERVISOR_ID
                                && agent.id.starts_with(prefix)
                            {
                                out.push((agent.id.clone(), format!("{} ", agent.role)));
                            }
                        }
                        if matches!(arg, Arg::AgentOrAll) && "@all".starts_with(prefix) {
                            out.push(("@all".to_string(), "broadcast".to_string()));
                        }
                    }
                    Arg::Task => {
                        for task in &snapshot.tasks {
                            if task.status != "done"
                                && task.status != "cancelled"
                                && task.id.starts_with(prefix)
                            {
                                let title: String = task.title.chars().take(28).collect();
                                out.push((task.id.clone(), format!("{} · {}", task.status, title)));
                            }
                        }
                    }
                    Arg::OptClass => {
                        for class in crate::loadout::list_classes(&self.workspace) {
                            if class.starts_with(prefix) {
                                out.push((class, "class".to_string()));
                            }
                        }
                    }
                    Arg::Text | Arg::OptText => {
                        if prefix.is_empty() {
                            out.push((arg.placeholder().to_string(), "free text".to_string()));
                        }
                    }
                }
            }
        }
        out.sort();
        out.dedup_by(|a, b| a.0 == b.0);
        out
    }

    fn complete(&mut self, snapshot: &Snapshot) {
        let candidates: Vec<String> = self
            .candidates(snapshot)
            .into_iter()
            .map(|(w, _)| w)
            .filter(|w| !w.starts_with('<') && !w.starts_with('['))
            .collect();
        let (tokens, trailing) = self.tokens();
        let prefix = if trailing || tokens.is_empty() {
            ""
        } else {
            tokens[tokens.len() - 1]
        };
        match candidates.len() {
            0 => {}
            1 => {
                let word = &candidates[0];
                self.replace_last_token(word, prefix.is_empty());
                self.input.push(' ');
                self.show_help = false;
            }
            _ => {
                // Extend to the longest common prefix; show the rest.
                let lcp = longest_common_prefix(&candidates);
                if lcp.len() > prefix.len() {
                    self.replace_last_token(&lcp, prefix.is_empty());
                }
                self.help = self.candidates(snapshot);
                self.show_help = true;
            }
        }
    }

    fn replace_last_token(&mut self, word: &str, append: bool) {
        if append {
            self.input.push_str(word);
        } else {
            let cut = self.input.trim_end_matches(|c: char| !c.is_whitespace());
            self.input = format!("{cut}{word}");
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &ExecCtx) -> PaletteAction {
        match key.code {
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.clear();
                self.show_help = false;
            }
            KeyCode::Char('?') => {
                self.help = self.candidates(ctx.snapshot);
                if self.help.is_empty() {
                    self.help
                        .push(("% No matching commands".to_string(), String::new()));
                }
                self.show_help = true;
            }
            KeyCode::Char(c) => {
                self.input.push(c);
                self.show_help = false;
                self.hist_idx = None;
            }
            KeyCode::Backspace => {
                self.input.pop();
                self.show_help = false;
            }
            KeyCode::Tab => self.complete(ctx.snapshot),
            KeyCode::Up => {
                if !self.history.is_empty() {
                    let idx = match self.hist_idx {
                        Some(i) if i > 0 => i - 1,
                        Some(i) => i,
                        None => self.history.len() - 1,
                    };
                    self.hist_idx = Some(idx);
                    self.input = self.history[idx].clone();
                }
            }
            KeyCode::Down => match self.hist_idx {
                Some(i) if i + 1 < self.history.len() => {
                    self.hist_idx = Some(i + 1);
                    self.input = self.history[i + 1].clone();
                }
                Some(_) => {
                    self.hist_idx = None;
                    self.input.clear();
                }
                None => {}
            },
            KeyCode::Enter => {
                if self.show_help {
                    self.show_help = false;
                }
                let line = self.input.trim().to_string();
                if line.is_empty() {
                    return PaletteAction::None;
                }
                self.history.push(line.clone());
                self.hist_idx = None;
                self.input.clear();
                self.output.push(format!("drover# {line}"));
                let action = self.execute(&line, ctx);
                let overflow = self.output.len().saturating_sub(200);
                if overflow > 0 {
                    self.output.drain(..overflow);
                }
                return action;
            }
            KeyCode::Esc => {
                if self.show_help {
                    self.show_help = false;
                } else {
                    return PaletteAction::Close;
                }
            }
            _ => {}
        }
        PaletteAction::None
    }

    fn say(&mut self, line: impl Into<String>) {
        self.output.push(line.into());
    }

    fn execute(&mut self, line: &str, ctx: &ExecCtx) -> PaletteAction {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let (cmd, raw_args) = match resolve(&tokens) {
            Ok(hit) => hit,
            Err(msg) => {
                self.say(msg);
                return PaletteAction::None;
            }
        };
        let args = split_args(cmd, &raw_args);
        let result = self.run(cmd, &args, ctx);
        match result {
            Ok(action) => action,
            Err(e) => {
                self.say(format!("% {e:#}"));
                PaletteAction::None
            }
        }
    }

    fn run(&mut self, cmd: &Cmd, args: &[String], ctx: &ExecCtx) -> anyhow::Result<PaletteAction> {
        let snap = ctx.snapshot;
        match cmd.path.join(" ").as_str() {
            "show agents" => {
                if snap.agents.is_empty() {
                    self.say("  no agents online");
                }
                for agent in &snap.agents {
                    let seen = agent.last_seen.unwrap_or(agent.joined_at);
                    let done = snap.done_by_agent.get(&agent.id).copied().unwrap_or(0);
                    self.say(format!(
                        "  {:<14} {:<10} seen {:<8} {done}✓",
                        agent.id,
                        agent.role,
                        fmt_ago(seen, snap.now)
                    ));
                }
            }
            "show tasks" => {
                if snap.tasks.is_empty() {
                    self.say("  no tasks yet");
                }
                for task in &snap.tasks {
                    self.say(format!(
                        "  {:<9} {:<8} {:<12} {}",
                        task.id,
                        task.status,
                        task.assigned_to.as_deref().unwrap_or("-"),
                        task.title.chars().take(48).collect::<String>()
                    ));
                }
            }
            "show goal" => match (&snap.goal, snap.goal_done_at) {
                (Some(goal), Some(_)) => self.say(format!("  🏁 {goal} — complete")),
                (Some(goal), None) => self.say(format!("  GOAL: {goal}")),
                (None, _) => self.say("  no goal set — goal set <text>"),
            },
            "show stats" => {
                let c = &snap.counts;
                self.say(format!(
                    "  tasks {} — {} queued / {} claimed / {} review / {} done",
                    c.total, c.queued, c.claimed, c.review, c.done
                ));
                if let Some(ms) = snap.avg_delivery_ms {
                    self.say(format!("  avg delivery {ms:.0} ms"));
                }
                let mut board: Vec<(&String, &i64)> = snap.done_by_agent.iter().collect();
                board.sort_by(|a, b| b.1.cmp(a.1));
                for (agent, done) in board.into_iter().take(5) {
                    self.say(format!("  {agent:<14} {done}✓"));
                }
            }
            "show events" => {
                for event in snap
                    .events
                    .iter()
                    .rev()
                    .take(12)
                    .collect::<Vec<_>>()
                    .iter()
                    .rev()
                {
                    self.say(format!(
                        "  {} {:<13} {}",
                        crate::util::fmt_clock(event.ts),
                        event.kind,
                        event.agent.as_deref().unwrap_or("-")
                    ));
                }
            }
            "show loadouts" => {
                for class in crate::loadout::list_classes(ctx.workspace) {
                    let loadout = crate::loadout::load(ctx.workspace, &class)?;
                    self.say(format!(
                        "  {} {:<12} model {:<9} perks {}  gear {}  subs {}",
                        loadout.emblem(),
                        class,
                        loadout.model.as_deref().unwrap_or("default"),
                        loadout.perks.len(),
                        loadout.gear.len(),
                        loadout.subagents.len()
                    ));
                }
            }
            "send" => {
                crate::herd::ensure_supervisor_registered(ctx.store)?;
                let (to, text) = (&args[0], &args[1]);
                if to == "@all" {
                    let n = ctx
                        .store
                        .broadcast_message(crate::herd::SUPERVISOR_ID, text)?;
                    self.say(format!("  → broadcast to {} agents", n.len()));
                } else {
                    ctx.store.send_message(
                        crate::herd::SUPERVISOR_ID,
                        to,
                        text,
                        "note",
                        None,
                        None,
                    )?;
                    self.say(format!("  → sent to {to}"));
                }
            }
            "nudge" => {
                let msg = if args[1].is_empty() {
                    None
                } else {
                    Some(args[1].as_str())
                };
                crate::herd::nudge_now(ctx.store, ctx.host, &args[0], msg)?;
                self.say(format!("  ⚡ nudged {}", args[0]));
            }
            "task create" => {
                crate::herd::ensure_supervisor_registered(ctx.store)?;
                let id =
                    ctx.store
                        .create_task(crate::herd::SUPERVISOR_ID, &args[0], &args[1], "", 1)?;
                self.say(format!("  ✓ {id} → {}", args[0]));
            }
            "task pass" => {
                crate::herd::ensure_supervisor_registered(ctx.store)?;
                let note = if args[1].is_empty() {
                    None
                } else {
                    Some(args[1].as_str())
                };
                ctx.store
                    .pass_task(crate::herd::SUPERVISOR_ID, &args[0], note)?;
                self.say(format!("  ✓ {} passed", args[0]));
            }
            "task fail" => {
                crate::herd::ensure_supervisor_registered(ctx.store)?;
                ctx.store
                    .fail_task(crate::herd::SUPERVISOR_ID, &args[0], &args[1])?;
                self.say(format!("  ✗ {} failed → requeued", args[0]));
            }
            "task requeue" => {
                ctx.store.requeue_task(&args[0], None)?;
                self.say(format!("  ↺ {} requeued", args[0]));
            }
            "task cancel" => {
                ctx.store.cancel_task(&args[0])?;
                self.say(format!("  ⊘ {} cancelled", args[0]));
            }
            "goal set" => {
                // The two clears come FIRST: `goal_done_at` is the flag a
                // concurrently ticking `advance_backlog` gates its start on, so
                // publishing the new goal while the OLD `goal_done_at` still
                // stands is a window in which the pass reads "goal finished"
                // for a goal that was just set and starts a backlog item over
                // it. Clearing first only ever makes the pass read
                // "live-and-unfinished", which is the safe direction.
                ctx.store.delete_meta("goal_done_at")?;
                ctx.store.delete_meta("goal_summary")?;
                ctx.store.set_goal("human", &args[0])?;
                // …and re-arms the settle prod, exactly as the identical CLI
                // write does (`main.rs`, `GoalCommand::Set`). This must happen
                // on EVERY goal write (BACK-F17): without it the prod's cache
                // still names the item the operator just abandoned.
                crate::herd::rearm_settle_prod(ctx.store);
                self.say("  goal set");
            }
            "goal done" => {
                if ctx.store.goal()?.is_none() {
                    anyhow::bail!("no goal set — nothing to complete");
                }
                // Summary before flag: `advance_backlog` gates the settle on
                // `goal_done_at` and then reads `goal_summary`, and settling is
                // one-way (`Backlog::release` refuses non-`active` items), so a
                // reader landing between the two writes would record the item
                // `done` with `result: None` and nothing could repair it.
                ctx.store.set_meta("goal_summary", &args[0])?;
                ctx.store.set_meta("goal_done_at", &now_ms().to_string())?;
                ctx.store
                    .log_event("goal_complete", None, None, Some(&args[0]))?;
                self.say("  🏁 goal complete");
            }
            "plan" | "create" => {
                let mode = cmd.path[0];
                let briefed = crate::herd::set_goal_and_brief(
                    ctx.store,
                    ctx.workspace,
                    &args[0],
                    mode,
                    None,
                    None,
                )?;
                self.say(format!(
                    "  goal set (mode: {mode}){}",
                    if briefed {
                        " — orchestrator briefed"
                    } else {
                        " — no orchestrator online yet"
                    }
                ));
            }
            "prompt" => {
                let orch = crate::herd::send_prompt_directive(ctx.store, &args[0])?;
                self.say(format!("  directive sent to {orch}"));
            }
            "digest" => {
                for line in crate::digest::render(ctx.store)?.lines() {
                    self.say(format!("  {line}"));
                }
            }
            "armory" => {
                let class = if args[0].is_empty() {
                    None
                } else {
                    Some(args[0].clone())
                };
                return Ok(PaletteAction::OpenArmory(class));
            }
            "pause" => {
                self.say("  supervision paused");
                return Ok(PaletteAction::SetPause(true));
            }
            "resume" => {
                self.say("  supervision resumed");
                return Ok(PaletteAction::SetPause(false));
            }
            "clear" => self.output.clear(),
            "help" => {
                for cmd in COMMANDS {
                    let args: Vec<&str> = cmd.args.iter().map(|a| a.placeholder()).collect();
                    self.say(format!(
                        "  {:<28} {}",
                        format!("{} {}", cmd.path.join(" "), args.join(" ")),
                        cmd.help
                    ));
                }
            }
            "exit" => return Ok(PaletteAction::Close),
            "quit" => return Ok(PaletteAction::Quit),
            other => anyhow::bail!("unhandled command: {other}"),
        }
        Ok(PaletteAction::None)
    }
}

fn longest_common_prefix(words: &[String]) -> String {
    let Some(first) = words.first() else {
        return String::new();
    };
    let mut lcp = first.clone();
    for word in &words[1..] {
        while !word.starts_with(&lcp) {
            lcp.pop();
            if lcp.is_empty() {
                return lcp;
            }
        }
    }
    lcp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_prefixes_resolve() {
        let (cmd, args) = resolve(&["sh", "ag"]).unwrap();
        assert_eq!(cmd.path, &["show", "agents"]);
        assert!(args.is_empty());

        let (cmd, args) = resolve(&["se", "worker-1", "hello", "there"]).unwrap();
        assert_eq!(cmd.path, &["send"]);
        assert_eq!(args, vec!["worker-1", "hello", "there"]);
    }

    #[test]
    fn ambiguous_and_incomplete_speak_ios() {
        // `s` → send/show both possible.
        assert!(resolve(&["s"]).unwrap_err().contains("Ambiguous"));
        // `show` alone is missing its subcommand.
        assert!(resolve(&["show"]).unwrap_err().contains("Incomplete"));
        // `task fail t-x` is missing the reason.
        assert!(resolve(&["task", "fail", "t-x"])
            .unwrap_err()
            .contains("Incomplete"));
        // Garbage.
        assert!(resolve(&["xyzzy"]).unwrap_err().contains("Invalid"));
    }

    #[test]
    fn arity_disambiguates_shared_prefixes() {
        // `task c <id>`: create needs 2+ args, cancel exactly 1 → cancel wins.
        let (cmd, _) = resolve(&["task", "c", "t-abc"]).unwrap();
        assert_eq!(cmd.path, &["task", "cancel"]);
        // With two extra tokens only create fits.
        let (cmd, _) = resolve(&["task", "c", "worker-1", "fix the bug"]).unwrap();
        assert_eq!(cmd.path, &["task", "create"]);
    }

    #[test]
    fn greedy_args_join() {
        let (cmd, raw) = resolve(&["goal", "set", "ship", "it", "today"]).unwrap();
        let args = split_args(cmd, &raw);
        assert_eq!(args, vec!["ship it today"]);

        let (cmd, raw) = resolve(&["nudge", "worker-1"]).unwrap();
        let args = split_args(cmd, &raw);
        assert_eq!(args, vec!["worker-1", ""]);
    }

    #[test]
    fn goal_mode_verbs_resolve_by_prefix() {
        let (cmd, args) = resolve(&["pl", "ship", "the", "demo"]).unwrap();
        assert_eq!(cmd.path, &["plan"]);
        assert_eq!(args, vec!["ship", "the", "demo"]);

        let (cmd, _) = resolve(&["cr", "ship", "it"]).unwrap();
        assert_eq!(cmd.path, &["create"]);

        let (cmd, _) = resolve(&["pr", "fix", "the", "login"]).unwrap();
        assert_eq!(cmd.path, &["prompt"]);
    }

    /// Every goal write in the tree must re-arm the settle prod
    /// (`herd::rearm_settle_prod`, whose doc comment says so in as many words —
    /// BACK-F17). The palette was the one path that skipped it, so a `goal set`
    /// typed into the dash left `META_ACTIVE_ITEM`, `META_ACTIVE_ITEM_SINCE`
    /// and `META_SETTLE_PRODDED_FOR` pointing at the item the operator had just
    /// abandoned: the next tick counts the OLD item's already-terminal tasks,
    /// fires a premature `%DROVER-5-SETTLED` for an objective with no tasks of
    /// its own, and latches the persistent meta latch to the old id — after
    /// which the new objective's genuine settle is never prodded at all.
    ///
    /// Driven through `execute`, not by re-running the arm's statements, so the
    /// test fails if the wiring is ever removed rather than only the helper.
    #[test]
    fn palette_goal_set_re_arms_the_settle_prod() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal("human", "the item title").unwrap();
        store
            .set_meta(crate::herd::META_ACTIVE_ITEM, "b-000001")
            .unwrap();
        store
            .set_meta(crate::herd::META_ACTIVE_ITEM_SINCE, &now_ms().to_string())
            .unwrap();
        store
            .set_meta(crate::herd::META_SETTLE_PRODDED_FOR, "b-000001")
            .unwrap();
        store
            .set_meta("goal_done_at", &now_ms().to_string())
            .unwrap();
        store.set_meta("goal_summary", "shipped").unwrap();

        let snapshot = crate::snapshot::Snapshot::load(&store, dir.path()).unwrap();
        let ctx = ExecCtx {
            store: &store,
            host: None,
            snapshot: &snapshot,
            workspace: dir.path(),
        };
        let mut palette = Palette::new(dir.path());
        palette.execute("goal set a brand new objective", &ctx);

        assert_eq!(
            store.goal().unwrap(),
            Some("a brand new objective".to_string()),
            "{:?}",
            palette.output
        );
        assert!(store.get_meta("goal_done_at").unwrap().is_none());
        assert!(store.get_meta("goal_summary").unwrap().is_none());
        assert!(
            store
                .get_meta(crate::herd::META_SETTLE_PRODDED_FOR)
                .unwrap()
                .is_none(),
            "the palette's goal write must re-arm the settle prod (BACK-F17)"
        );
        assert!(
            store
                .get_meta(crate::herd::META_ACTIVE_ITEM)
                .unwrap()
                .is_none(),
            "the prod's item cache must go with the latch — a goal the backlog \
             did not set has no item"
        );
        assert!(
            store
                .get_meta(crate::herd::META_ACTIVE_ITEM_SINCE)
                .unwrap()
                .is_none(),
            "the since stamp must go with the id"
        );
    }

    /// `goal done` writes the flag a concurrent reader gates on
    /// (`advance_backlog` settles as soon as `goal_done_at` is set) and the
    /// payload that reader consumes (`goal_summary`). The payload must land
    /// first, or a tick landing between the two statements settles the item
    /// `done` with `result: None` — permanently, since `release` refuses
    /// non-`active` items.
    #[test]
    fn palette_goal_done_writes_the_summary_before_the_flag() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        let store = crate::open_store(dir.path()).unwrap();
        store.set_goal("human", "the mission").unwrap();

        let snapshot = crate::snapshot::Snapshot::load(&store, dir.path()).unwrap();
        let ctx = ExecCtx {
            store: &store,
            host: None,
            snapshot: &snapshot,
            workspace: dir.path(),
        };
        let mut palette = Palette::new(dir.path());
        palette.execute("goal done shipped the parser", &ctx);

        assert_eq!(
            store.get_meta("goal_summary").unwrap().as_deref(),
            Some("shipped the parser"),
            "{:?}",
            palette.output
        );
        assert!(store.get_meta("goal_done_at").unwrap().is_some());
        assert_eq!(
            store
                .recent_events(50)
                .unwrap()
                .into_iter()
                .filter(|e| e.kind == "goal_complete")
                .count(),
            1
        );
        // The ORDER of the two writes is not observable from outside the
        // process — there is no hook between two autocommit statements — so it
        // is pinned by the comment at the write site, not here. This test pins
        // the postcondition, which is what the palette had no coverage of at
        // all.
    }

    #[test]
    fn lcp_extends() {
        assert_eq!(
            longest_common_prefix(&["requeue".to_string(), "resume".to_string()]),
            "re"
        );
    }
}
