use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use fs2::FileExt;
use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use drover::backlog::{self, Item, Status};
use drover::store::{
    AddDepOutcome, MessageRecord, RemoveDepOutcome, Store, KIND_NUDGE, KIND_TASK_ASSIGNED,
};
use drover::util::{fmt_ago, fmt_clock, fmt_duration, fmt_rfc3339, now_ms, parse_since_ms};
use drover::watch;

const DEFAULT_WAIT_TIMEOUT_SECS: u64 = 3_600;

#[derive(Parser)]
#[command(
    name = "drover",
    version,
    about = "drover — herd a team of AI CLI agents at full gallop, through herdr",
    after_help = "QUICK START\n  drover up --goal \"build the thing\"     spawn team + dashboard in herdr, brief the manager\n  drover dash                              mission-control dashboard (`:` palette, `a` armory)\n  drover loadout list                      per-class gear: runtime, model, perks, MCP\n\nAGENT LOOP (what each agent runs)\n  drover join <id> --role <role>           register + read role instructions + loadout\n  drover receive <id> --wait               block until work arrives (25ms wake)\n  drover task claim|done|pass|fail ...     tracked task lifecycle\n  drover send <you> <to> \"msg\"             direct message (@all broadcasts)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Initialize a drover workspace in the current directory
    Init {
        /// Rewrite builtin role prompts (keeps custom ones)
        #[arg(long)]
        refresh_roles: bool,
    },
    /// Spawn the whole team + dashboard in one command (inside herdr)
    Up {
        /// Team template from .drover/teams/ (builtin: dev, duo; default from drover.yml)
        #[arg(long)]
        team: Option<String>,
        /// The mission — briefed to the manager
        #[arg(long, short)]
        goal: Option<String>,
        /// Override the number of workers
        #[arg(long)]
        workers: Option<usize>,
        /// Pane host: herdr (default) or tmux (legacy escape hatch)
        #[arg(long)]
        host: Option<String>,
        /// Close panes from a previous herd first
        #[arg(long)]
        fresh: bool,
        /// Do not attach after launch (tmux host only)
        #[arg(long)]
        no_attach: bool,
        /// Skip git worktree isolation for writing agents (spawn in the shared tree)
        #[arg(long)]
        no_isolation: bool,
        /// Spawn without verifying the environment first (last resort)
        #[arg(long)]
        skip_preflight: bool,
        /// Hard spend ceiling for this run (45m, 2h, 900s). The supervisor stops
        /// the herd when it is reached, whether or not anyone is watching.
        /// `--deadline 0` disarms a ceiling configured in drover.yml.
        #[arg(long, value_name = "DURATION")]
        deadline: Option<String>,
    },
    // Declared next to `Up` on purpose: `--help` lists subcommands in
    // declaration order, not alphabetically, so the two read as the pair they
    // are. (`src/verbs.rs`'s inventory is a different surface and IS sorted, so
    // the `down` row there sits between `doctor` and `export`.)
    /// Stop the herd: close its panes and archive its agents (state is kept)
    Down,
    /// Show, arm or clear the herd's hard spend ceiling
    ///
    /// With no argument it PRINTS the ceiling — the only way to ask "is this
    /// run bounded, and for how much longer". `drover deadline 45m` arms or
    /// re-arms it on a herd that is already running; `--clear` removes it.
    Deadline {
        /// New ceiling measured from now (45m, 2h, 900s). Omit to show.
        duration: Option<String>,
        /// Remove the ceiling — the herd runs unbounded until `up` re-arms it
        #[arg(long, conflicts_with = "duration")]
        clear: bool,
    },
    /// Live mission-control dashboard (embeds the supervisor)
    Dash {
        /// Watch only — do not nudge/restart/requeue
        #[arg(long)]
        no_herd: bool,
    },
    /// Headless supervision loop (nudge/restart/requeue without a TUI)
    Herd {
        /// Seconds between supervision passes
        #[arg(long, default_value_t = 5)]
        interval: u64,
    },
    /// Join the herd as an agent
    Join {
        id: String,
        #[arg(long)]
        role: Option<String>,
        #[arg(long)]
        client: Option<String>,
    },
    /// Archive an agent (unread messages are kept; its claimed task is requeued)
    Leave { id: String },
    /// List agents
    Agents {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Send a message: drover send <from> <to> <message...>
    Send {
        from: String,
        to: String,
        /// Message words (or use --file)
        message: Vec<String>,
        #[arg(long)]
        task_id: Option<String>,
        #[arg(long)]
        reply_to: Option<i64>,
        /// Read the message from a file, or - for stdin
        #[arg(long)]
        file: Option<String>,
    },
    /// Check the inbox (--wait blocks with ~12ms wake latency)
    Receive {
        id: String,
        #[arg(long)]
        wait: bool,
        /// Seconds to wait before giving up (with --wait)
        #[arg(long, default_value_t = DEFAULT_WAIT_TIMEOUT_SECS)]
        timeout: u64,
        #[arg(long)]
        json: bool,
    },
    /// Task lifecycle: create → claim → done → pass|fail
    #[command(subcommand)]
    Task(TaskCommand),
    /// Show or set the mission goal
    #[command(subcommand)]
    Goal(GoalCommand),
    /// Persistent, ordered work queue at .drover/backlog.yml (survives `drover clean`)
    Backlog {
        #[command(subcommand)]
        cmd: BacklogCommand,
    },
    /// Auto-dispatch: set the mode, or show mode + pending gates + stranded tasks
    Dispatch {
        #[command(subcommand)]
        cmd: DispatchCommand,
    },
    /// Approve or hold a dispatch gate (gated mode)
    #[command(subcommand)]
    Gate(GateCommand),
    /// Set a goal the orchestrator must fully roadmap as tasks BEFORE dispatching (then runs to completion).
    Plan { goal: Vec<String> },
    /// Set a goal the orchestrator decomposes and dispatches as it goes.
    Create { goal: Vec<String> },
    /// Send a scoped directive to the orchestrator: exactly the tasks it needs, no goal-scale replanning.
    Prompt { text: Vec<String> },
    /// Nudge an agent right now (message + pane injection)
    Nudge { agent: String, message: Vec<String> },
    /// Restart an agent (or a whole class) with its current loadout
    Respawn {
        /// The agent id to respawn (mutually exclusive with --class)
        agent: Option<String>,
        /// Respawn every LIVE agent of this class instead
        #[arg(long)]
        class: Option<String>,
    },
    /// Stream the event log
    Tail {
        #[arg(long)]
        follow: bool,
        #[arg(long, default_value_t = 50)]
        limit: i64,
    },
    /// Herd statistics. `--remote` queries OpenObserve instead of the local db.
    Stats {
        /// Query the OpenObserve `_search` API rather than the local SQLite store.
        #[arg(long)]
        remote: bool,
        /// Look-back window for `--remote`, e.g. `30m`, `2h`, `1d` (default `1h`).
        #[arg(long)]
        since: Option<String>,
    },
    /// Ship any un-exported events to OpenObserve now.
    Export {
        /// Drain until the local backlog is empty (default is one pass).
        #[arg(long)]
        flush: bool,
    },
    /// One-screen mission brief: goal, task counts, agents, open tasks
    Digest,
    /// Ask the operator a question (they answer with `drover reply`)
    Ask {
        /// The question — quote it, or pass it as words
        question: Vec<String>,
        /// Who is asking; defaults to the online orchestrator. Self-declared
        /// and unverified, like every other agent-facing verb.
        #[arg(long = "as")]
        as_agent: Option<String>,
        /// The answer to fall back on if nobody replies in time. Required unless --no-wait.
        #[arg(long)]
        default: Option<String>,
        /// The backlog item this question is about (defaults to the active item).
        #[arg(long)]
        about: Option<String>,
        /// Record the question and return immediately, without waiting for an answer
        #[arg(long)]
        no_wait: bool,
        /// Seconds to block before falling back to --default (default: policy.ask_timeout_s)
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// All unread messages across the herd
    Pending,
    /// Open questions from the herd, waiting on the operator
    Inbox {
        #[arg(long)]
        json: bool,
    },
    /// Answer a question from `drover inbox`, threaded back to the asker
    Reply {
        message_id: i64,
        /// The answer — quote it, or pass it as words
        text: Vec<String>,
        /// Retire the question instead of answering it: stamps it closed and
        /// delivers NO answer (the text becomes the recorded reason). For a
        /// question whose asker has left and can never receive one.
        #[arg(long)]
        close: bool,
    },
    /// Message history with filters
    History {
        agent: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        /// RFC3339 or unix time
        #[arg(long)]
        since: Option<String>,
    },
    /// Per-class loadouts: runtime, model, doctrine, perks, MCP gear
    #[command(subcommand)]
    Loadout(LoadoutCommand),
    /// Show the main config (.drover/drover.yml)
    Config,
    /// List available roles
    Roles,
    /// List available teams
    Teams,
    /// Show a team template
    Team { name: String },
    /// Diagnostics: templates, hosts, herd state
    Doctor {
        /// Only the herd-state checks (invariants + advisories)
        #[arg(long)]
        herd: bool,
    },
    /// Install the /drover slash command for AI CLIs
    Setup {
        /// Platform name (claude|gemini|codex|opencode); omit to auto-detect
        platform: Option<String>,
        #[arg(long)]
        list: bool,
    },
    /// Delete all herd state (DB + sessions)
    Clean {
        /// Also delete unmerged drover/* branches (kept by default)
        #[arg(long)]
        force: bool,
        /// Wipe state even though agent panes are still alive (they keep running)
        #[arg(long)]
        orphan_panes: bool,
    },
    /// Remove installed slash commands
    Cleanup,
    /// Unknown subcommands join as that role: `drover cto` = join cto --role cto
    #[command(external_subcommand)]
    External(Vec<String>),
}

#[derive(Subcommand)]
enum TaskCommand {
    /// Create a task — pinned to an agent (<to>) or pooled to a role (--role)
    Create {
        from: String,
        /// Pin the task to this agent (assigned-at-birth). Exactly one of
        /// <to> or --role is required.
        to: Option<String>,
        /// Pool the task to a worker role for auto-dispatch (leaves it
        /// unassigned). Exactly one of <to> or --role is required.
        #[arg(long)]
        role: Option<String>,
        /// Flag a pooled task as a gate: in `gated` dispatch mode it is
        /// withheld until `drover gate approve <id>`.
        #[arg(long)]
        gate: bool,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        body: String,
        /// 0=low 1=normal 2=high 3=critical
        #[arg(long, default_value_t = 1)]
        priority: i64,
        /// Prerequisite task ids — this task cannot be claimed until all are done.
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
    /// List tasks whose prerequisites are all done (the claimable set).
    Ready,
    /// Claim an assigned task (starts the lease)
    Claim { agent: String, task_id: String },
    /// Submit a claimed task for review
    Done {
        agent: String,
        task_id: String,
        #[arg(long)]
        summary: String,
    },
    /// Approve a task in review
    Pass {
        agent: String,
        task_id: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// Reject a task in review (auto-requeues to the worker)
    Fail {
        agent: String,
        task_id: String,
        #[arg(long)]
        reason: String,
    },
    /// Requeue a task, optionally to a different agent
    Requeue {
        task_id: String,
        #[arg(long)]
        to: Option<String>,
    },
    /// Cancel a task
    Cancel { task_id: String },
    /// List tasks
    List {
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show one task in full
    Show { task_id: String },
    /// Add prerequisite edge(s) to a queued task (post-hoc `--after`).
    Block {
        task_id: String,
        /// Prerequisite task ids to add — this task waits until each is done.
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
    /// Remove prerequisite edge(s) from a queued task.
    Unblock {
        task_id: String,
        /// Prerequisite task ids to remove.
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
}

#[derive(Subcommand)]
enum BacklogCommand {
    /// Append an item. The title becomes the goal; the body becomes the brief.
    Add {
        /// One-line title — this is what renders as the goal
        title: Vec<String>,
        /// The plan text (defaults to the title)
        #[arg(long)]
        body: Option<String>,
        /// Read the body from a file, or - for stdin
        #[arg(long)]
        file: Option<String>,
        /// Goal mode for this item: plan | create
        #[arg(long, default_value = "plan")]
        mode: String,
        /// Self-declared creator; anything but `drover` lands the item held
        #[arg(long = "as")]
        as_agent: Option<String>,
    },
    /// List the backlog in queue order
    List {
        /// One JSON object per line
        #[arg(long)]
        json: bool,
        /// Include done items
        #[arg(long)]
        all: bool,
    },
    /// Show one item in full, including its complete body
    Show { id: String },
    /// Delete an item (refuses the active one)
    Rm { id: String },
    /// Move an item to a 0-based position in the queue (past the end = back)
    Move { id: String, position: usize },
    /// Park an item so it never auto-starts (refuses the active one)
    Hold { id: String },
    /// Return a held item to the queue (refuses the active one)
    Resume { id: String },
    /// Force a stamp-mismatched ACTIVE item back to pending — the only escape
    /// from an item whose goal was retargeted by hand
    Release { id: String },
    /// Effective steering mode and its source, the active item, and counts
    Status,
    /// Set the steering mode for the running herd (or the project)
    Mode {
        /// auto | manual
        mode: String,
        /// Write .drover/drover.yml instead of the running herd's meta
        #[arg(long)]
        project: bool,
    },
    /// Settle the finished item and start the next one, once, whatever the mode
    Next,
}

#[derive(Subcommand)]
enum GateCommand {
    /// Approve a gated task so dispatch resumes on the next tick
    Approve { task_id: String },
    /// Withhold a gated task until it is re-approved
    Hold { task_id: String },
}

#[derive(Subcommand)]
enum DispatchCommand {
    /// Set the dispatch mode for the running herd: auto | gated | manual
    Mode {
        /// auto | gated | manual
        mode: String,
    },
    /// Resolved mode + source, pending gates, and any stranded tasks
    Status,
}

#[derive(Subcommand)]
enum LoadoutCommand {
    /// List all classes with a one-line loadout summary
    List,
    /// Show one class loadout in full
    Show { class: String },
    /// Set loadout fields (only the flags you pass change)
    Set {
        class: String,
        /// Model override passed to the CLI (opus, sonnet, haiku, …)
        #[arg(long)]
        model: Option<String>,
        /// Runtime command (claude, gemini, codex, opencode, …)
        #[arg(long)]
        command: Option<String>,
        /// Runtime args, space separated (quote the whole string)
        #[arg(long)]
        args: Option<String>,
        /// One glyph shown next to the class
        #[arg(long)]
        emblem: Option<String>,
        /// Role prompt to brief instead of the class's own
        #[arg(long)]
        doctrine: Option<String>,
        /// Clear the model override
        #[arg(long)]
        clear_model: bool,
        /// Clear the runtime override (fall back to the team runtime)
        #[arg(long)]
        clear_runtime: bool,
    },
    /// Add a perk: a standing directive delivered on join
    PerkAdd { class: String, text: Vec<String> },
    /// Remove a perk by its number (see `loadout show`)
    PerkRm { class: String, index: usize },
    /// Equip an MCP server from ~/.claude.json
    GearAdd { class: String, name: String },
    /// Unequip an MCP server
    GearRm { class: String, name: String },
    /// List MCP servers available to equip
    Gear,
    /// Equip a Claude Code subagent (from .claude/agents or the bundled set)
    SubagentAdd { class: String, name: String },
    /// Unequip a subagent
    SubagentRm { class: String, name: String },
    /// List subagents available to equip
    Subagents,
}

#[derive(Subcommand)]
enum GoalCommand {
    /// Set the mission goal
    Set { text: Vec<String> },
    /// Declare the goal complete (triggers the celebration)
    Done { summary: Vec<String> },
    /// Show the current goal
    #[command(name = "show")]
    Show,
}

fn main() -> Result<()> {
    // Piping stdout into a tool that closes early (e.g. `drover goal | head`)
    // trips SIGPIPE→EPIPE→println! panic ("Broken pipe"). That's normal Unix
    // tool behavior, not a bug: swallow it and exit 0 instead of panicking.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .map(|s| s.as_str())
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.contains("Broken pipe") || msg.contains("os error 32") {
            std::process::exit(0);
        }
        default_hook(info);
    }));
    // `drover goal` with no subcommand should show the goal; clap requires a
    // subcommand, so rewrite the bare form before parsing.
    let mut argv: Vec<String> = std::env::args().collect();
    if argv.len() == 2 && argv[1] == "goal" {
        argv.push("show".into());
    }
    let cli = Cli::parse_from(argv);
    match cli.command {
        Command::Init { refresh_roles } => cmd_init(refresh_roles),
        Command::Up {
            team,
            goal,
            workers,
            host,
            fresh,
            no_attach,
            no_isolation,
            skip_preflight,
            deadline,
        } => {
            let workspace = std::env::current_dir()?;
            // Parsed BEFORE the workspace is touched: a malformed ceiling must
            // stop the command while a human is still reading its output, not
            // after four agents are live (util::parse_duration_secs).
            let deadline_s = deadline
                .as_deref()
                .map(drover::util::parse_duration_secs)
                .transpose()?;
            drover::herd::up(
                &workspace,
                drover::herd::UpOptions {
                    team,
                    goal,
                    workers,
                    host,
                    fresh,
                    attach: !no_attach,
                    no_isolation,
                    skip_preflight,
                    deadline_s,
                },
            )
        }
        Command::Down => cmd_down(),
        Command::Deadline { duration, clear } => cmd_deadline(duration, clear),
        Command::Dash { no_herd } => {
            let workspace = drover::find_workspace()?;
            drover::tui::run(&workspace, !no_herd)
        }
        Command::Herd { interval } => {
            let workspace = drover::find_workspace()?;
            drover::herd::herd_loop(&workspace, interval)
        }
        Command::Join { id, role, client } => cmd_join(&id, role.as_deref(), client.as_deref()),
        Command::Leave { id } => cmd_leave(&id),
        Command::Agents { all, json } => cmd_agents(all, json),
        Command::Send {
            from,
            to,
            message,
            task_id,
            reply_to,
            file,
        } => {
            let content = match file {
                Some(path) => read_send_content(&path)?,
                None => {
                    let msg = message.join(" ");
                    if msg.is_empty() {
                        bail!("empty message. Usage: drover send <from> <to> <message...> or --file <path|->");
                    }
                    msg
                }
            };
            cmd_send(&from, &to, &content, task_id.as_deref(), reply_to)
        }
        Command::Receive {
            id,
            wait,
            timeout,
            json,
        } => cmd_receive(&id, wait, timeout, json),
        Command::Task(task) => cmd_task(task),
        Command::Goal(goal) => cmd_goal(goal),
        Command::Backlog { cmd } => cmd_backlog(cmd),
        Command::Dispatch { cmd } => cmd_dispatch(cmd),
        Command::Gate(gate) => cmd_gate(gate),
        Command::Plan { goal } => cmd_goal_mode(&goal.join(" "), "plan"),
        Command::Create { goal } => cmd_goal_mode(&goal.join(" "), "create"),
        Command::Prompt { text } => cmd_prompt(&text.join(" ")),
        Command::Nudge { agent, message } => {
            let workspace = drover::find_workspace()?;
            let store = drover::open_store(&workspace)?;
            let host = drover::herd::observer_host(&workspace);
            let msg = if message.is_empty() {
                None
            } else {
                Some(message.join(" "))
            };
            drover::herd::nudge_now(&store, host.as_deref(), &agent, msg.as_deref())?;
            println!("Nudged {agent}.");
            Ok(())
        }
        Command::Respawn { agent, class } => cmd_respawn(agent, class),
        Command::Tail { follow, limit } => cmd_tail(follow, limit),
        Command::Loadout(loadout) => cmd_loadout(loadout),
        Command::Config => {
            let workspace = drover::find_workspace()?;
            let config = drover::config::load(&workspace);
            println!("# {}", drover::config::config_path(&workspace).display());
            print!("{}", serde_yaml::to_string(&config)?);
            Ok(())
        }
        Command::Stats { remote, since } => cmd_stats(remote, since),
        Command::Export { flush } => cmd_export(flush),
        Command::Digest => cmd_digest(),
        Command::Ask {
            question,
            as_agent,
            default,
            about,
            no_wait,
            timeout,
        } => cmd_ask(
            &question.join(" "),
            as_agent.as_deref(),
            default.as_deref(),
            about.as_deref(),
            no_wait,
            timeout,
        ),
        Command::Pending => cmd_pending(),
        Command::Inbox { json } => cmd_inbox(json),
        Command::Reply {
            message_id,
            text,
            close,
        } => cmd_reply(message_id, &text.join(" "), close),
        Command::History {
            agent,
            from,
            to,
            since,
        } => cmd_history(
            agent.as_deref(),
            from.as_deref(),
            to.as_deref(),
            since.as_deref(),
        ),
        Command::Roles => {
            let workspace = drover::find_workspace()?;
            println!("Available roles:");
            for role in drover::roles::list_roles(&workspace) {
                println!("  {role}");
            }
            Ok(())
        }
        Command::Teams => {
            let workspace = drover::find_workspace()?;
            println!("Available teams:");
            for team in drover::teams::list_teams(&workspace) {
                println!("  {team}");
            }
            Ok(())
        }
        Command::Team { name } => {
            let workspace = drover::find_workspace()?;
            let team = drover::teams::load_team(&workspace, &name)?;
            println!("Team: {}", team.name);
            println!(
                "Runtime: {} {}",
                team.runtime.command,
                team.runtime.args.join(" ")
            );
            println!("Agents:");
            for agent in &team.agents {
                println!("  {} (role: {})", agent.id, agent.role);
            }
            Ok(())
        }
        Command::Doctor { herd } => cmd_doctor(herd),
        Command::Setup { platform, list } => cmd_setup(platform.as_deref(), list),
        Command::Clean {
            force,
            orphan_panes,
        } => cmd_clean(force, orphan_panes),
        Command::Cleanup => {
            let removed = drover::setup::cleanup_commands();
            if removed.is_empty() {
                println!("No slash command files found to remove.");
            } else {
                for (name, path) in &removed {
                    println!("  Removed {} → {}", name, path.display());
                }
            }
            Ok(())
        }
        Command::External(args) => {
            // `drover cto` = join as role cto
            let id = args.first().cloned().unwrap_or_default();
            if id.is_empty() || id.starts_with('-') {
                bail!("unknown command. Run `drover help`.");
            }
            // A token one keystroke from a real verb is a typo, not a roster
            // addition. `drover tasks` registered a SIXTH agent in a running
            // four-agent herd and `doctor --herd` then certified all seven
            // (E2E-01-7). See `verbs::nearest_verb` for the threshold and for
            // what this deliberately does not close.
            if let Some(verb) = drover::verbs::nearest_verb(&id) {
                bail!(
                    "`{id}` is not a command — did you mean `drover {verb}`?\n\
                     Joining is `drover <id>`, so an unrecognised word would otherwise \
                     have added an agent called `{id}` to the herd.\n\
                     If that is what you meant, say it outright: `drover join {id} --role <role>`."
                );
            }
            cmd_join(&id, Some(&id), None)
        }
    }
}

// --- command impls ---

fn cmd_init(refresh_roles: bool) -> Result<()> {
    // An agent's pane cwd is its worktree, which lives INSIDE the herd's own
    // `.drover/` (herd.rs:1796-1807). Join doctrine tells every agent to run
    // `drover init` (setup.rs:46), so a plain `current_dir()` init there would
    // create a NESTED workspace with its own empty herd.db — and every later
    // command stops at the nearest `.drover` (lib.rs:33-43), so the agent joins
    // a database nobody is watching and `up`'s poll times out.
    //
    // Narrow on purpose: only a cwd *inside* `<ws>/.drover/` resolves outward.
    // A plain sibling subdirectory still gets its own workspace, so subproject
    // herds keep working. (`find_workspace().or_else(current_dir)` would be
    // wrong: a stray `~/.drover` would then capture every future `init` under
    // $HOME.)
    let cwd = std::env::current_dir()?;
    let workspace = match drover::find_workspace_from(&cwd) {
        Ok(ws) if cwd.starts_with(ws.join(".drover")) => ws,
        _ => cwd,
    };
    drover::init::init_workspace(&workspace, refresh_roles)?;
    println!("Initialized drover workspace at {}.", workspace.display());
    let updated = drover::setup::check_and_update_commands();
    for (name, path) in &updated {
        println!(
            "  slash command installed for {} → {}",
            name,
            path.display()
        );
    }
    Ok(())
}

fn cmd_join(id: &str, role: Option<&str>, client: Option<&str>) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    // No --role on a fresh id defaults to the id; on an archived id the
    // stored role is preserved (so a plain re-join doesn't corrupt the role).
    let role = role.map(drover::roles::canonical_role);
    let (actual_id, role, token) = store.register_agent_unique(id, role, client, None)?;
    let role = role.as_str();
    drover::session::write_token(&drover::sessions_dir(&workspace), &actual_id, &token)?;
    if actual_id != id {
        println!("ID '{id}' was taken. Joined as {actual_id} (role: {role}).");
    } else {
        println!("Joined as {actual_id} (role: {role}).");
    }
    let goal = store.goal().ok().flatten();
    // The goal is only the item's TITLE (D2a) and `Herder::respawn` never
    // re-briefs (herd.rs:505-604 injects only the join command), so without
    // this line a respawned orchestrator has no route back to the item's
    // body (BACK-F15).
    let pointer = active_item_pointer(&workspace, &store);
    if goal.is_some() || !matches!(pointer, ItemPointer::None) {
        println!();
    }
    if let Some(goal) = &goal {
        println!("GOAL: {goal}");
        // `ItemPointer::Finished` says this in the item's own terms — but only
        // when there IS an item that owns the goal. With no backlog at all, or
        // with one whose active item was retargeted away, nothing else on this
        // page corrects the reader, and `store.goal()` keeps returning the
        // closed-out text: `goal done` leaves `goal` and `goal_set_at`
        // untouched and only adds `goal_done_at`. A respawned orchestrator
        // would then read the previous mission's goal as its live assignment
        // and redo finished work — the exact failure the `Finished` arm exists
        // to prevent, in every case that arm does not reach.
        if !matches!(pointer, ItemPointer::Finished(_)) && goal_is_complete(&store) {
            println!(
                "  ...and that goal is already recorded complete (`drover goal show`) — it is the \
                 previous mission's, not your assignment. Wait for the next brief rather than \
                 redoing it; `drover ask \"<question>\" --as <you> --default \"<value>\"` reaches \
                 the operator (it BLOCKS until they answer)."
            );
        }
    }
    match &pointer {
        ItemPointer::Owns(item_id) => {
            println!("BACKLOG ITEM: {item_id} — full plan: `drover backlog show {item_id}`")
        }
        // Named, but not offered: the mission is already recorded complete and
        // the item is only waiting for the next `backlog_pass` to settle it —
        // which, in manual mode or with the supervisor down, may be never.
        ItemPointer::Finished(item_id) => println!(
            "BACKLOG ITEM: none — backlog item {item_id} owns the goal above, but that goal is \
             already recorded complete (`drover goal show`); the item is awaiting settlement, so \
             do not start work from it (`drover backlog next` settles it and starts the next item)"
        ),
        // Named, but explicitly not offered as the joiner's work: an
        // orchestrator that goes and reads this body would roadmap the wrong
        // item. The id is still printed because a stranded `active` item is
        // something the operator has to resolve (`drover backlog release`).
        //
        // Split on `goal`, not on `goal_set_at`, because what this text may
        // refer to is what was actually PRINTED above: `cmd_join` prints a
        // `GOAL:` line only when `store.goal()` is `Some`. `Disowned`'s other
        // reachable state — stamped for no goal at all, e.g. after a `drover
        // clean` wipes `herd.db` and leaves `backlog.yml` — has no GOAL line,
        // and "work from GOAL above" would point a respawned orchestrator at
        // text it cannot see.
        // Split again on whether that goal is still open. "Work from GOAL
        // above" is the one instruction here, and it is wrong the moment the
        // goal above is recorded complete — the caveat printed under the GOAL
        // line says so, and these two must not contradict each other.
        ItemPointer::Disowned(item_id) if goal.is_some() && !goal_is_complete(&store) => println!(
            "BACKLOG ITEM: none — backlog item {item_id} is active but does not own the live goal; \
             work from GOAL above, not from that item (operator: `drover backlog release {item_id}`)"
        ),
        ItemPointer::Disowned(item_id) if goal.is_some() => println!(
            "BACKLOG ITEM: none — backlog item {item_id} is active but does not own the goal \
             above, and that goal is already complete, so there is nothing here to work from — \
             wait for the next brief (operator: `drover backlog release {item_id}`)"
        ),
        ItemPointer::Disowned(item_id) => println!(
            "BACKLOG ITEM: none — backlog item {item_id} is active but there is no live goal \
             (a `drover clean` wipes the goal and leaves the backlog standing); resume the herd \
             with `drover up`, or requeue the item with `drover backlog release {item_id}`"
        ),
        ItemPointer::None => {}
    }

    // The loadout may point at a different doctrine (role prompt).
    let loadout = drover::loadout::load(&workspace, role)
        .unwrap_or_else(|_| drover::loadout::Loadout::new(role));
    let doctrine = loadout.doctrine.as_deref().unwrap_or(role);
    match drover::roles::load_role(&workspace, doctrine) {
        Ok(prompt) => println!("\n=== Role Instructions ===\n{prompt}"),
        Err(_) => {
            println!(
                "\nNo predefined template for \"{doctrine}\". Interpret this role autonomously."
            );
            println!("Coordinate with: drover send / drover receive / drover task / drover agents");
            println!("Tip: create .drover/roles/{doctrine}.md to customize this role.");
        }
    }
    let persona = drover::personas::persona_name(&workspace, role);
    println!(
        "\n⚡ {} online — {} ({})",
        persona.to_uppercase(),
        actual_id,
        role
    );
    if let Some(brief) = loadout.briefing() {
        println!("\n{brief}");
    }
    Ok(())
}

fn cmd_loadout(cmd: LoadoutCommand) -> Result<()> {
    let workspace = drover::find_workspace()?;
    match cmd {
        LoadoutCommand::List => {
            println!("CLASS LOADOUTS  (edit: drover loadout set …, or press `a` in drover dash)");
            for class in drover::loadout::list_classes(&workspace) {
                let loadout = drover::loadout::load(&workspace, &class)?;
                let runtime = loadout
                    .runtime
                    .as_ref()
                    .map(|r| r.command.clone())
                    .unwrap_or_else(|| "team default".to_string());
                let model = loadout.model.as_deref().unwrap_or("default");
                println!(
                    "  {} {:<12} runtime: {:<12} model: {:<10} perks: {}  gear: {}  subs: {}",
                    loadout.emblem(),
                    class,
                    runtime,
                    model,
                    loadout.perks.len(),
                    loadout.gear.len(),
                    loadout.subagents.len()
                );
            }
            Ok(())
        }
        LoadoutCommand::Show { class } => {
            let loadout = drover::loadout::load(&workspace, &class)?;
            println!("{} {}", loadout.emblem(), loadout.class);
            match &loadout.runtime {
                Some(r) => println!("  runtime:  {} {}", r.command, r.args.join(" ")),
                None => println!("  runtime:  team default"),
            }
            println!(
                "  model:    {}",
                loadout.model.as_deref().unwrap_or("cli default")
            );
            println!(
                "  doctrine: {}",
                loadout.doctrine.as_deref().unwrap_or(&loadout.class)
            );
            if loadout.perks.is_empty() {
                println!("  perks:    none");
            } else {
                println!("  perks:");
                for (i, perk) in loadout.perks.iter().enumerate() {
                    println!("    {}. {perk}", i + 1);
                }
            }
            if loadout.gear.is_empty() {
                println!("  gear:     none");
            } else {
                println!("  gear:     {}", loadout.gear.join(", "));
            }
            if loadout.subagents.is_empty() {
                println!("  subagents: none");
            } else {
                println!("  subagents: {}", loadout.subagents.join(", "));
            }
            Ok(())
        }
        LoadoutCommand::Set {
            class,
            model,
            command,
            args,
            emblem,
            doctrine,
            clear_model,
            clear_runtime,
        } => {
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            if clear_model {
                loadout.model = None;
            }
            if clear_runtime {
                loadout.runtime = None;
            }
            if let Some(model) = model {
                loadout.model = Some(model);
            }
            if command.is_some() || args.is_some() {
                let mut runtime = loadout.runtime.clone().unwrap_or_default();
                if let Some(command) = command {
                    runtime.command = command;
                }
                if let Some(args) = args {
                    runtime.args = args.split_whitespace().map(str::to_string).collect();
                }
                loadout.runtime = Some(runtime);
            }
            if let Some(emblem) = emblem {
                loadout.emblem = emblem;
            }
            if let Some(doctrine) = doctrine {
                loadout.doctrine = Some(doctrine);
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Loadout saved for {class}. Applies on next spawn/respawn.");
            Ok(())
        }
        LoadoutCommand::PerkAdd { class, text } => {
            let text = text.join(" ");
            if text.is_empty() {
                bail!("Usage: drover loadout perk-add <class> <directive...>");
            }
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            loadout.perks.push(text);
            drover::loadout::save(&workspace, &loadout)?;
            println!("Perk equipped on {class} ({} total).", loadout.perks.len());
            Ok(())
        }
        LoadoutCommand::PerkRm { class, index } => {
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            if index == 0 || index > loadout.perks.len() {
                bail!("no perk #{index} on {class} (run `drover loadout show {class}`)");
            }
            let removed = loadout.perks.remove(index - 1);
            drover::loadout::save(&workspace, &loadout)?;
            println!("Unequipped: {removed}");
            Ok(())
        }
        LoadoutCommand::GearAdd { class, name } => {
            let available = drover::loadout::available_mcp_servers();
            if !available.contains(&name) {
                bail!(
                    "MCP server '{name}' is not defined in ~/.claude.json. Available: {}",
                    if available.is_empty() {
                        "none".to_string()
                    } else {
                        available.join(", ")
                    }
                );
            }
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            if !loadout.gear.contains(&name) {
                loadout.gear.push(name.clone());
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Gear equipped on {class}: {name}");
            Ok(())
        }
        LoadoutCommand::GearRm { class, name } => {
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            let before = loadout.gear.len();
            loadout.gear.retain(|g| g != &name);
            if loadout.gear.len() == before {
                bail!("{class} does not carry gear '{name}'");
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Gear unequipped from {class}: {name}");
            Ok(())
        }
        LoadoutCommand::Gear => {
            let available = drover::loadout::available_mcp_servers();
            if available.is_empty() {
                println!("No MCP servers found in ~/.claude.json.");
            } else {
                println!("MCP servers available to equip:");
                for name in available {
                    println!("  {name}");
                }
            }
            Ok(())
        }
        LoadoutCommand::SubagentAdd { class, name } => {
            let available = drover::loadout::available_subagents(&workspace);
            if !available.contains(&name) {
                eprintln!(
                    "warning: '{name}' is not in .claude/agents or the bundled set (available: {}). Equipping anyway.",
                    if available.is_empty() { "none".to_string() } else { available.join(", ") }
                );
            }
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            if !loadout.subagents.contains(&name) {
                loadout.subagents.push(name.clone());
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Subagent equipped on {class}: {name}");
            Ok(())
        }
        LoadoutCommand::SubagentRm { class, name } => {
            let mut loadout = drover::loadout::load(&workspace, &class)?;
            let before = loadout.subagents.len();
            loadout.subagents.retain(|s| s != &name);
            if loadout.subagents.len() == before {
                bail!("{class} does not carry subagent '{name}'");
            }
            drover::loadout::save(&workspace, &loadout)?;
            println!("Subagent unequipped from {class}: {name}");
            Ok(())
        }
        LoadoutCommand::Subagents => {
            let available = drover::loadout::available_subagents(&workspace);
            if available.is_empty() {
                println!("No subagents found (checked .claude/agents and the bundled set).");
            } else {
                println!("Subagents available to equip:");
                for name in available {
                    println!("  {name}");
                }
            }
            Ok(())
        }
    }
}

enum RespawnTarget {
    Agent(String),
    Class(String),
}

fn parse_respawn(agent: Option<String>, class: Option<String>) -> Result<RespawnTarget> {
    match (agent, class) {
        (Some(a), None) => Ok(RespawnTarget::Agent(a)),
        (None, Some(c)) => Ok(RespawnTarget::Class(c)),
        (Some(_), Some(_)) => bail!("pass either an agent id or --class, not both"),
        (None, None) => bail!("pass an agent id or --class <class>"),
    }
}

fn cmd_respawn(agent: Option<String>, class: Option<String>) -> Result<()> {
    let workspace = drover::find_workspace()?;
    match parse_respawn(agent, class)? {
        RespawnTarget::Agent(id) => {
            let ok = drover::herd::respawn_agent(&workspace, &id)?;
            if ok {
                println!("Respawned {id}.");
            } else {
                println!("Could not respawn {id} (no pane host).");
            }
            Ok(())
        }
        RespawnTarget::Class(class) => {
            let results = drover::herd::respawn_class(&workspace, &class)?;
            if results.is_empty() {
                println!("No live agents of class '{class}' to respawn.");
            }
            for (id, ok) in results {
                println!("{} {id}", if ok { "✓ respawned" } else { "✗ failed" });
            }
            Ok(())
        }
    }
}

/// `retire_agent`, not `unregister_agent`: leaving means the agent is GONE, so
/// whatever it had `claimed` is released in the same transaction as the
/// archival (`store.rs:Store::retire_agent`). `unregister_agent` stays the
/// restart-shaped archive — see `herd.rs:Herder::respawn`.
///
/// The old line said "Unread work was preserved", which was true of messages and
/// false of the claimed task it silently orphaned. Name what actually moved.
///
/// P8 found the same shape one level down: "Unread messages were preserved" is
/// true of messages and FALSE of a question this agent is still waiting on. The
/// instant the row goes archived, `store.rs:Store::answer_question` refuses to
/// stamp an answer that cannot be delivered (BACK-F14), so the question is
/// frozen until the id comes back — and nothing said so.
///
/// `doctor.rs:check_stranded_question` DOES name this strand in the ordinary
/// case — one agent departing a herd that keeps running — because its
/// suppression is keyed on "no non-supervisor agent is active", not on
/// "somebody left"; `doctor.rs:stranded_question_warns_when_the_asker_is_not_active`
/// archives an asker with two other agents still up and the check fires. What
/// it cannot name is the LAST departure: once this agent was the last
/// non-supervisor row the check goes deliberately silent — unscoped it would
/// WARN after every ordinary stop, and noise is how a WARN tier gets ignored.
/// `drover inbox` still names it there (`cmd_inbox` marks every `!asker_active`
/// row with the same pair of exits, `herd.rs:departed_asker_exits`), so what is
/// unique to `cmd_leave` is not the fact but the PROMPTING: it is the only
/// surface that says so without being asked, at the moment the strand is
/// created. Printing on every
/// departure costs one line and spares the operator working out which case they
/// are in — or knowing to go looking.
fn cmd_leave(id: &str) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let released = store.retire_agent(id)?;
    drover::session::delete_token(&drover::sessions_dir(&workspace), id)?;
    println!("{id} archived. Unread messages were preserved.");
    for task in &released {
        if task.pooled {
            println!("  ↩ {} returned to the dispatch pool", task.id);
        } else {
            println!("  ↩ {} requeued — still pinned to {id}", task.id);
        }
    }
    // Read-only, and it degrades to silence instead of `?`: the archival has
    // already committed by the time this runs, so a failing projection must not
    // report a failed `leave` over work that succeeded. Both exits are named
    // because both are real — rejoining makes the question answerable again
    // (measured: `ask` → `leave` → `join` → `reply` delivers and threads), so
    // `--close` must not be offered as the only way out.
    for question in store.open_questions().unwrap_or_default() {
        if question.from_agent != id {
            continue;
        }
        println!(
            "  ⚠ question #{} is now unanswerable until {id} rejoins — \
             `drover reply {} --close \"<reason>\"` retires it",
            question.id, question.id
        );
    }
    Ok(())
}

/// The off switch. Closes every pane the herd owns and archives every agent it
/// stopped, leaving every byte of state intact.
///
/// Until P7 the word was not free: `down` fell through clap's
/// `external_subcommand` to `cmd_join`, so `drover down` printed "Joined as
/// down (role: down)." and wrote an agent row. Reclaiming it is the point of
/// the verb.
///
/// ⚠ `find_workspace()`, **not** `std::env::current_dir()` — which is what
/// `Command::Up` uses. Run from a subdirectory (an agent's worktree lives
/// inside `.drover/`, so that is the normal case) `current_dir()` would hand
/// `open_store` a path with no workspace, and `open_store` CREATES the file:
/// `down` would quietly build an empty herd.db in the wrong place and report a
/// herd of nobody.
///
/// Thin wiring by design (the plan's testability contract): the whole verb is
/// Show, arm or clear the herd's hard spend ceiling.
///
/// The ceiling shipped in v0.21.0 with exactly one writer (`drover up`) and NO
/// reader at all — it lives in a meta row that appears in no snapshot, no dash
/// and no `doctor` output. The first real use found both halves of that gap in
/// one session: a live run needed extending, and the only way to do it was to
/// edit the database by hand; and nothing anywhere could answer "is this run
/// bounded". A limit nobody can see is a limit nobody can trust.
///
/// Operator-only, and that is the point of the verb existing rather than the
/// value being agent-writable: an agent that could raise or clear its own
/// herd's spend ceiling is not bounded by one.
///
/// Arming here is deliberately measured FROM NOW rather than from when the herd
/// started — "give it another 45 minutes" is the thing an operator actually
/// means when a run is going well, and computing it from a start time they
/// cannot see would make the flag's effect unpredictable.
fn cmd_deadline(duration: Option<String>, clear: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;

    if clear {
        let had = drover::herd::herd_deadline_at(&store).is_some();
        store.delete_meta(drover::herd::META_DEADLINE_AT)?;
        let _ = store.log_event(
            "herd_deadline_set",
            None,
            None,
            Some("cleared by the operator"),
        );
        println!(
            "{}",
            if had {
                "Ceiling cleared — this herd now runs unbounded."
            } else {
                "No ceiling was armed. Nothing to clear."
            }
        );
        return Ok(());
    }

    if let Some(text) = duration {
        let secs = drover::util::parse_duration_secs(&text)?;
        if secs == 0 {
            store.delete_meta(drover::herd::META_DEADLINE_AT)?;
            println!("Ceiling cleared (0) — this herd now runs unbounded.");
            return Ok(());
        }
        let span_ms = i64::try_from(secs)
            .ok()
            .and_then(|s| s.checked_mul(1_000))
            .and_then(|ms| drover::util::now_ms().checked_add(ms).map(|at| (ms, at)))
            .ok_or_else(|| anyhow::anyhow!("{text} is too far in the future to represent"))?;
        let (span_ms, at) = span_ms;
        store.set_meta(drover::herd::META_DEADLINE_AT, &at.to_string())?;
        let _ = store.log_event(
            "herd_deadline_set",
            None,
            None,
            Some(&drover::util::fmt_duration(span_ms)),
        );
        println!(
            "Ceiling armed: {} from now — the herd stops at {}.",
            drover::util::fmt_duration(span_ms),
            drover::util::fmt_clock(at)
        );
        return Ok(());
    }

    // No argument: report. This is the read surface the feature shipped without.
    match drover::herd::herd_deadline_at(&store) {
        None => {
            println!("No spend ceiling armed — this herd runs until someone stops it.");
            println!("  Arm one: drover deadline 45m   (or `policy.max_runtime_s` in drover.yml)");
        }
        Some(at) => {
            let left = at - drover::util::now_ms();
            if left > 0 {
                println!(
                    "Spend ceiling: {} remaining — the herd stops at {}.",
                    drover::util::fmt_duration(left),
                    drover::util::fmt_clock(at)
                );
            } else {
                // Armed but already passed: the supervisor stops the herd on its
                // next tick. Saying "0s remaining" would read as still-running.
                println!(
                    "Spend ceiling PASSED {} ago (deadline {}) — the supervisor \
                     stops the herd on its next tick.",
                    drover::util::fmt_duration(-left),
                    drover::util::fmt_clock(at)
                );
            }
        }
    }
    Ok(())
}

/// `herd.rs:stop_herd` — panes, agent rows, and the "may I say it stopped"
/// verdict — unit-tested against a recording fake host and a real store. What
/// is left here is a workspace, a host handle, and printing.
///
/// Idempotent and exit 0 when nothing is live, because that is how an off
/// switch gets typed — twice, or after a crash. The quiet "nothing to stop"
/// line needs BOTH halves empty: no pane closed or left unaccounted for, and no
/// agent left to archive (`retire_herd` skips the already-archived rows every
/// second `down` hands it).
///
/// An unreachable pane host (`teardown_host` returns `None` when the herdr
/// server is down) is exit 0 as well — it is not an error — but it is not
/// silence either when the herd has panes on record: nothing was closed and
/// nothing was even checked, so the banner says so.
fn cmd_down() -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let session = drover::session_name(&workspace);
    let host = drover::herd::teardown_host(&workspace, &store);
    let report = drover::herd::stop_herd(&store, host.as_deref(), &session)?;
    let (panes, retired) = (&report.panes, &report.retired);

    if report.nothing_to_stop() {
        println!("Nothing to stop — no live pane and no active agent. State is untouched.");
        return Ok(());
    }

    // "Stopped" is a claim, so it is only made when it is true — see
    // `herd.rs:StopReport::wholly_stopped` for what makes it false.
    println!();
    if report.wholly_stopped() {
        println!("\x1b[1m  🛑 herd stopped\x1b[0m");
    } else {
        println!("\x1b[1m  🛑 herd partially stopped\x1b[0m");
    }
    if panes.session_killed {
        println!("  \x1b[32m✓\x1b[0m tmux session '{session}' killed");
    }
    if !panes.agent_panes.is_empty() {
        println!(
            "  \x1b[32m✓\x1b[0m closed {} agent pane(s)",
            panes.agent_panes.len()
        );
    }
    if panes.dash_pane.is_some() {
        println!("  \x1b[32m✓\x1b[0m closed the dashboard pane");
    }
    // A warning, not a dim aside: these panes were not closed AND not checked,
    // so as far as drover knows the agents in them are still running — while
    // their rows have just been archived out of the supervisor's sight.
    if !panes.unreachable.is_empty() {
        println!(
            "  \x1b[33m⚠\x1b[0m no pane host reachable — {} pane(s) could not be closed or even checked: {}",
            panes.unreachable.len(),
            panes.unreachable.join(", ")
        );
        println!(
            "     \x1b[2mtheir ids are kept — start the pane host and run `drover down` again\x1b[0m"
        );
    }
    for pane in &panes.survivors {
        println!("  \x1b[33m⚠\x1b[0m pane {pane} is STILL alive after close — close it by hand");
    }
    for id in &retired.archived {
        println!("  \x1b[32m✓\x1b[0m {id} archived");
        for (holder, task) in &retired.released {
            if holder != id {
                continue;
            }
            if task.pooled {
                println!("      ↩ {} returned to the dispatch pool", task.id);
            } else {
                println!("      ↩ {} requeued — still pinned to {id}", task.id);
            }
        }
    }
    for (id, reason) in &retired.failed {
        println!("  \x1b[33m⚠\x1b[0m could not archive {id}: {reason}");
    }
    // `down` archives every asker and nothing retires their questions, so a
    // question outlives the herd that asked it — measured on v0.18.0: `drover
    // inbox` still listed it the moment after `State preserved` was printed.
    // `doctor.rs:check_stranded_question` goes silent here only once the stop
    // is COMPLETE: its suppression is keyed on "no non-supervisor agent is
    // active" (unscoped it would warn after every ordinary stop). A PARTIAL
    // stop — anything in `retired.failed` above, or an agent that rejoined —
    // leaves a non-supervisor row active and the check still fires. This notice
    // is unconditional either way, which is what makes it the surface that
    // always speaks. The wording points at `up`, not at `--close`: the questions
    // are preserved like everything else and become answerable again on rejoin.
    //
    // Degrades to silence rather than `?` — the herd is already stopped, and a
    // projection error must not turn a successful stop into a failed verb.
    let open_questions = store.open_questions().unwrap_or_default();
    if !open_questions.is_empty() {
        println!(
            "  \x1b[33m⚠\x1b[0m {} unanswered question(s) remain — `drover inbox` (they survive `drover up`)",
            open_questions.len()
        );
    }
    println!(
        "  \x1b[2mState preserved — `drover up` resumes the mission; `drover clean` wipes it.\x1b[0m"
    );
    Ok(())
}

fn cmd_agents(all: bool, json: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let agents = store.list_agents(all)?;
    if json {
        for agent in &agents {
            println!("{}", serde_json::to_string(agent)?);
        }
        return Ok(());
    }
    if agents.is_empty() {
        println!("No agents online. Join with `drover join <id> --role <role>`.");
        return Ok(());
    }
    let now = now_ms();
    for agent in &agents {
        let status = if agent.status == "archived" {
            format!(
                "archived{}",
                agent
                    .archived_at
                    .map(|ts| format!(" {}", fmt_ago(ts, now)))
                    .unwrap_or_default()
            )
        } else {
            match agent.last_seen {
                Some(ts) if now - ts < 60_000 => format!("● active ({} ago)", fmt_ago(ts, now)),
                Some(ts) if now - ts < 600_000 => format!("◐ idle ({} ago)", fmt_ago(ts, now)),
                Some(ts) => format!("○ stale ({} ago)", fmt_ago(ts, now)),
                None => "unknown".to_string(),
            }
        };
        let client = agent
            .client_type
            .as_deref()
            .map(|c| format!(" [{c}]"))
            .unwrap_or_default();
        println!(
            "  {} (role: {}) — {}{}",
            agent.id, agent.role, status, client
        );
    }
    Ok(())
}

fn cmd_send(
    from: &str,
    to: &str,
    content: &str,
    task_id: Option<&str>,
    reply_to: Option<i64>,
) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    store.require_active_agent(from)?;
    check_session(&workspace, &store, from)?;
    store.touch_agent(from)?;
    if to == "@all" {
        if task_id.is_some() || reply_to.is_some() {
            bail!("task metadata is only supported on direct messages");
        }
        let recipients = store.broadcast_message(from, content)?;
        println!(
            "Broadcast to {} agents: {}",
            recipients.len(),
            recipients.join(", ")
        );
    } else {
        store.send_message(from, to, content, "note", task_id, reply_to)?;
        println!("Sent to {to}.");
        if let Ok(Some(agent)) = store.get_agent(to) {
            let now = now_ms();
            if let Some(seen) = agent.last_seen {
                if now - seen >= 600_000 {
                    println!(
                        "Warning: {to} is stale (last seen {} ago). The drover will nudge it.",
                        fmt_ago(seen, now)
                    );
                }
            }
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct ReceiveEnvelope {
    id: i64,
    from: String,
    to: String,
    content: String,
    created_at: i64,
    kind: String,
    task_id: Option<String>,
    reply_to: Option<i64>,
    task: Option<drover::store::TaskRecord>,
}

/// Deliver-then-consume: print first, mark read after. A broken output pipe
/// re-delivers instead of silently swallowing a task assignment.
fn deliver_messages(store: &Store, agent: &str, json: bool) -> Result<bool> {
    let messages = store.peek_unread(agent)?;
    if messages.is_empty() {
        return Ok(false);
    }
    let ids: Vec<i64> = messages.iter().map(|m| m.id).collect();
    print_received(store, messages, agent, json)?;
    store.mark_read(&ids)?;
    Ok(true)
}

fn cmd_receive(agent: &str, wait: bool, timeout_secs: u64, json: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    drover::store::validate_name("agent id", agent)?;
    store.require_active_agent(agent)?;
    let session_token = store.get_session_token(agent)?;
    check_session(&workspace, &store, agent)?;
    store.touch_agent(agent)?;

    if !wait {
        let delivered = deliver_messages(&store, agent, json)?;
        if !delivered && !json {
            println!("No new messages. Run `drover receive {agent} --wait` to keep listening.");
        }
        return Ok(());
    }

    // One --wait consumer per agent, enforced with a file lock.
    let lock_dir = drover::locks_dir(&workspace);
    std::fs::create_dir_all(&lock_dir)?;
    let lock_path = lock_dir.join(format!("{agent}.receive.lock"));
    let lock_file = std::fs::File::create(&lock_path)
        .with_context(|| format!("failed to create lock file: {}", lock_path.display()))?;
    if lock_file.try_lock_exclusive().is_err() {
        bail!(
            "Another `drover receive --wait` is already running for '{agent}'. \
             Use `drover receive {agent}` (without --wait) for one-shot polling."
        );
    }
    let _lock_guard = lock_file;

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut last_heartbeat = Instant::now();
    let mut last_session_check = Instant::now();

    loop {
        if store.has_unread_messages(agent)? && deliver_messages(&store, agent, json)? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            if !json {
                println!(
                    "No new messages (timed out after {timeout_secs}s). Run `drover receive {agent} --wait` to continue listening."
                );
            }
            return Ok(());
        }
        let sub_deadline = std::cmp::min(deadline, Instant::now() + Duration::from_secs(1));
        watch::wait_for_change(&store, sub_deadline, || {
            if last_session_check.elapsed() >= Duration::from_secs(1) {
                check_session_token(&workspace, &store, agent, session_token.as_deref())?;
                last_session_check = Instant::now();
            }
            if last_heartbeat.elapsed() >= watch::HEARTBEAT_INTERVAL {
                store.touch_agent(agent)?;
                last_heartbeat = Instant::now();
            }
            Ok(())
        })?;
    }
}

/// A one-line quote of the message `id` threads, for the agent reading it.
///
/// Scoped to messages `receiver` was party to on purpose: `get_message` is
/// deliberately unscoped so `drover reply` can refuse an id with an accurate
/// reason (BACK-F14), and echoing an arbitrary row here would hand an agent
/// text from a conversation it is not in. Missing rows and foreign rows both
/// degrade to the bare id, never to a wrong quote.
fn quoted_line(store: &Store, id: i64, receiver: &str) -> Option<String> {
    let quoted = store.get_message(id).ok().flatten()?;
    if quoted.from_agent != receiver && quoted.to_agent != receiver {
        return None;
    }
    let flat = quoted
        .content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut short: String = flat.chars().take(120).collect();
    if flat.chars().count() > 120 {
        short.push('…');
    }
    Some(short)
}

fn print_received(
    store: &Store,
    messages: Vec<MessageRecord>,
    receiver: &str,
    json: bool,
) -> Result<()> {
    if json {
        for msg in messages {
            let task = if msg.kind == KIND_TASK_ASSIGNED {
                msg.task_id
                    .as_deref()
                    .and_then(|tid| store.get_task(tid).transpose())
                    .transpose()?
            } else {
                None
            };
            let envelope = ReceiveEnvelope {
                id: msg.id,
                from: msg.from_agent,
                to: msg.to_agent,
                content: msg.content,
                created_at: msg.created_at,
                kind: msg.kind,
                task_id: msg.task_id,
                reply_to: msg.reply_to,
                task,
            };
            println!("{}", serde_json::to_string(&envelope)?);
        }
        return Ok(());
    }
    for msg in &messages {
        match msg.kind.as_str() {
            k if k == KIND_TASK_ASSIGNED => {
                let task_id = msg.task_id.as_deref().unwrap_or("unknown");
                println!("[task {task_id}] from {}", msg.from_agent);
                println!("  Title: {}", msg.content);
                let task = msg
                    .task_id
                    .as_deref()
                    .and_then(|t| store.get_task(t).ok().flatten());
                if let Some(task) = &task {
                    if !task.body.is_empty() {
                        println!("  Body: {}", task.body);
                    }
                    println!(
                        "  Status: {} | priority {} | attempt {}",
                        task.status,
                        task.priority,
                        task.attempts + 1
                    );
                    if let Some(note) = &task.review_note {
                        println!("  Reviewer said: {note}");
                    }
                }
                // The next step has FOUR arms, not one (P8 STALL A). `→ Claim it`
                // used to be a sibling of the task lookup, so it also fired for a
                // message whose `task_id` is `None` (printing `drover task claim
                // <you> unknown`), for a task already claimed or done, for a task
                // still waiting on a prerequisite — the one that stalls a herd —
                // and for a queued task that is no longer this receiver's.
                // `Store::claim_task` refuses every one of them flatly. A pinned
                // assignee's create-time message is the ONLY signal it ever gets
                // about that task, so the lie was the first thing its first message
                // told it to do.
                //
                // Both remaining lines are gated on the predicate the ENGINE
                // honours, not on a weaker one that happens to be true today:
                //
                // * `→ Claim it` needs `assigned_to == receiver`, because that is
                //   `claim_task`'s own guard — a task returned to the pool or
                //   reassigned under an unread message is refused with `assigned to
                //   X, not you`. Not `pinned`: a ROUTED task drover dispatched to
                //   this receiver is assigned to it and claims normally.
                // * the "drover will message you when it is ready" promise needs
                //   PINNED-to-receiver (`target_role IS NULL AND assigned_to ==
                //   receiver`), because `Store::notify_pinned_ready` — the thing
                //   that keeps it — sends to exactly that set. For a routed task
                //   drover dispatched and an operator then held with `task block`,
                //   that helper will never message this receiver, so the blockers
                //   are named with no promise attached.
                //
                // ⚠ This gate is a READ-TIME check, NOT a delivery guarantee. It
                // says only that the receiver is pinned to the task at the moment
                // it reads; whether a message ever arrives is decided later, by
                // whatever writer moves the task next. Three of those shipped
                // without keeping it — `pass_task`/`remove_task_dep`, then
                // `Store::cancel_task`, then `Store::requeue_task_in_tx` — so
                // passing this predicate has never been sufficient. The register of
                // who owes the assignee a message lives on
                // `Store::notify_pinned_ready`; that doc comment, not this
                // predicate, is what makes the promise true.
                //
                // Order is deliberate: status is checked BEFORE blockers, so the
                // promise is never made about a task that is not queued.
                //
                // ⚠ The blockers read is NOT error-swallowed back into the claim
                // arm. `store.task_blockers` is the public face of the private
                // `Store::unsatisfied_deps`; degrading a store error to "no
                // blockers" would restore the unconditional `→ Claim it` at exactly
                // the moment drover cannot tell whether it is true, so an error
                // falls through to silence instead — the same degradation the task
                // lookup above already takes.
                let assignee = task.as_ref().and_then(|t| t.assigned_to.as_deref());
                let mine = assignee == Some(receiver);
                let promised = mine && task.as_ref().is_some_and(|t| t.target_role.is_none());
                match task
                    .as_ref()
                    .filter(|t| t.status == drover::store::TASK_QUEUED)
                    .map(|t| store.task_blockers(&t.id))
                {
                    Some(Ok(blockers)) if !blockers.is_empty() && promised => println!(
                        "  ⏳ blocked on: {} — drover will message you when it is ready.",
                        blockers.join(", ")
                    ),
                    Some(Ok(blockers)) if !blockers.is_empty() => {
                        println!("  ⏳ blocked on: {}", blockers.join(", "))
                    }
                    Some(Ok(_)) if mine => {
                        println!("  → Claim it: drover task claim {receiver} {task_id}")
                    }
                    Some(Ok(_)) => match assignee {
                        Some(other) => println!(
                            "  ↪ {task_id} is assigned to {other} now, not you — nothing to claim."
                        ),
                        None => println!(
                            "  ↪ {task_id} is no longer assigned to anybody — nothing for you to claim."
                        ),
                    },
                    Some(Err(_)) | None => {}
                }
            }
            k if k == KIND_NUDGE => {
                println!("⚡ [nudge from {}] {}", msg.from_agent, msg.content);
            }
            // An open question is closed by `drover reply`, which stamps
            // `answered_at` and threads the answer back (`reply_to`). The
            // generic arm's `drover send` hint does neither: it would leave the
            // question open in `drover inbox` forever — answerable a second
            // time by the next operator who looks — and deliver an answer the
            // asker cannot attribute to the question it answers.
            k if k == drover::store::KIND_QUESTION && receiver == drover::herd::SUPERVISOR_ID => {
                println!("[question from {}] {}", msg.from_agent, msg.content);
                println!("  → Answer: drover reply {} \"<response>\"", msg.id);
                println!("  Until then it stays open in `drover inbox`.");
            }
            _ => {
                println!("[from {}] {}", msg.from_agent, msg.content);
                // A threaded message is unattributable without this. `reply`
                // sets `reply_to` to the question's id, and a clarification
                // round normally has several questions outstanding from the
                // same agent — so `[from drover] behind a flag` alone does not
                // say which question was answered.
                if let Some(quoted) = msg.reply_to {
                    match quoted_line(store, quoted, receiver) {
                        Some(text) => println!("  ↳ in reply to #{quoted}: \"{text}\""),
                        None => println!("  ↳ in reply to #{quoted}"),
                    }
                }
                // A `KIND_SYSTEM` message from the supervisor is a ONE-WAY notice
                // and gets no reply hint. The P8 notices contradicted this very
                // renderer: the close notice says "nobody is going to reply to it"
                // and the next line told the agent to reply, and the cancellation
                // and reassignment notices would have done the same.
                //
                // The hint is not merely redundant there. `drover send <you> drover`
                // does NOT vanish — the row is unread, so `drover pending` lists it,
                // `drover history` lists it, and `Store::insert_message` logs a
                // `send` event that `drover tail` and the GUI chronicle both render.
                // What it never reaches is the operator's QUESTION queue: `drover
                // inbox` reads `questions_for_supervisor`, which is scoped to
                // `kind = question`. So an agent obeying the hint files its response
                // as undifferentiated chatter while believing it has answered the
                // operator. The agent→operator channel is `drover ask`.
                //
                // The predicate matches far more than the P8 notices its wording
                // once named, and every member is correctly hint-free. The full
                // matched set, and why each wants no reply:
                //   * `herd.rs:publish_goal`'s mission brief and
                //     `herd.rs:send_prompt_directive`'s operator directive —
                //     standing instructions; the orchestrator ACTS on them.
                //   * the tick's lease-reclaim, settle-prod, loop-break, momentum
                //     (orchestrator and reviewer), dispatch-park and
                //     no-idle-agent-for-this-role notices — prods and reports of
                //     facts, each already naming the command that answers it.
                //   * `herd.rs:up`'s shared-working-tree warning — a standing
                //     constraint for the whole session.
                //   * `Store::notify_pinned_cancelled` and
                //     `Store::notify_pinned_reassigned` — terminal notices that say
                //     in their own text that nothing more is coming.
                //   * `Store::close_orphaned_question` — says "nobody is going to
                //     reply to it"; a reply hint under that line is a contradiction.
                //   * `Store::answer_question`'s ANSWER — the one that would most
                //     tempt a reply. Doctrine deliberately routes the follow-up
                //     through `drover ask` instead: one question, one answer.
                // If a future sender does want a reply, NARROW the predicate rather
                // than restoring the hint for all of them.
                //
                // The threading line above stays: it is how a notice is attributed
                // to the question it retires or answers.
                let one_way = msg.kind == drover::store::KIND_SYSTEM
                    && msg.from_agent == drover::herd::SUPERVISOR_ID;
                if !one_way {
                    println!(
                        "  → Reply: drover send {receiver} {} \"<response>\"",
                        msg.from_agent
                    );
                }
            }
        }
    }
    if !messages.is_empty() {
        println!("  → When done, run `drover receive {receiver} --wait` to keep listening.");
    }
    Ok(())
}

/// Validate a `--role` target for a pooled task. It must be a known role a
/// worker can actually `claim`: the orchestrator (the WHO-decider) and the
/// supervisor never claim, so routing to them would strand the task forever
/// (spec decision 9). Returns the canonical role name to store as `target_role`.
fn validate_pooled_role(workspace: &Path, role: &str) -> Result<String> {
    let canon = drover::roles::canonical_role(role);
    if canon == "orchestrator" || canon == drover::herd::SUPERVISOR_ID {
        bail!(
            "--role {role} cannot be a dispatch target: the orchestrator and supervisor never claim tasks. Pool to a worker role."
        );
    }
    let poolable: Vec<String> = drover::roles::list_roles(workspace)
        .into_iter()
        .filter(|r| {
            drover::roles::canonical_role(r) != "orchestrator"
                && r.as_str() != drover::herd::SUPERVISOR_ID
        })
        .collect();
    if !poolable
        .iter()
        .any(|r| drover::roles::canonical_role(r) == canon)
    {
        bail!(
            "unknown role '{role}'. Poolable roles: {}",
            poolable.join(", ")
        );
    }
    Ok(canon.to_string())
}

/// Validate an `--after` list for `task block`/`unblock` BEFORE touching the
/// store. `value_delimiter = ','` turns `--after ""` and a trailing comma into
/// blank segments, which used to reach the store and come back as the invisible
/// `task  does not exist` — an error message with a hole where the id should be.
/// Name the flag instead, the way `create_pooled_task_with_deps` does
/// (`store.rs`: "no task with id {dep} to depend on (--after)").
fn check_after_ids(after: &[String]) -> Result<()> {
    if after.is_empty() {
        bail!("pass at least one prerequisite: --after <id,...>");
    }
    if after.iter().any(|id| id.trim().is_empty()) {
        bail!(
            "--after contains a blank task id (an empty value or a stray comma): --after <id,...>"
        );
    }
    Ok(())
}

/// Report the honest state of a partially-applied `--after` list. `block` and
/// `unblock` are per-edge and deliberately NON-atomic (spec §4b), unlike
/// `task create --after`, which validates the whole list under one write lock.
/// So a mid-list store refusal leaves every earlier edge **committed** and never
/// even attempts the later ids — and until this note existed the operator was
/// told about neither half. Printed on stderr beside the refusal itself; the
/// caller still exits non-zero with the store's original error, unchanged.
fn report_partial_after(applied: &[String], failed: &str, pending: &[String]) {
    if applied.is_empty() && pending.is_empty() {
        // A single-id `--after` cannot be partial — the refusal says it all.
        return;
    }
    if applied.is_empty() {
        eprintln!("note: nothing was applied before {failed} failed");
    } else {
        eprintln!(
            "note: already applied before {failed} failed (and kept): {}",
            applied.join(", ")
        );
    }
    if pending.is_empty() {
        eprintln!("note: {failed} was the last id — nothing was skipped");
    } else {
        eprintln!(
            "note: never attempted because {failed} failed: {}",
            pending.join(", ")
        );
    }
}

fn cmd_task(task: TaskCommand) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    match task {
        TaskCommand::Create {
            from,
            to,
            role,
            gate,
            title,
            body,
            priority,
            after,
        } => {
            if !(0..=3).contains(&priority) {
                bail!("priority must be 0-3");
            }
            check_session(&workspace, &store, &from)?;
            store.touch_agent(&from)?;
            match (to, role) {
                (Some(_), Some(_)) => bail!(
                    "pass exactly one of <to> or --role: a task is either pinned to an agent or pooled to a role"
                ),
                (None, None) => bail!(
                    "a task needs an owner: pass a <to> agent (pinned) or --role <role> (pooled)"
                ),
                (Some(to), None) => {
                    if gate {
                        bail!(
                            "--gate applies only to pooled tasks (--role); a pinned task is never auto-dispatched"
                        );
                    }
                    let task_id =
                        store.create_task_with_deps(&from, &to, &title, &body, priority, &after)?;
                    if after.is_empty() {
                        println!("Created task {task_id} for {to}: {title}");
                    } else {
                        println!(
                            "Created task {task_id} for {to}: {title} (after {})",
                            after.join(", ")
                        );
                    }
                }
                (None, Some(role)) => {
                    let target_role = validate_pooled_role(&workspace, &role)?;
                    let task_id = store.create_pooled_task_with_deps(
                        &from,
                        &target_role,
                        &title,
                        &body,
                        priority,
                        &after,
                    )?;
                    // `required` is set silently at create (no event) — routed
                    // through `set_gate`; the approve/hold verbs and the
                    // `gate_pending` emission land there (DISP-F06).
                    if gate {
                        store.set_gate(&task_id, "required")?;
                    }
                    let after_note = if after.is_empty() {
                        String::new()
                    } else {
                        format!(" (after {})", after.join(", "))
                    };
                    let gate_note = if gate { " [gated]" } else { "" };
                    println!(
                        "Pooled task {task_id} → role {target_role}: {title}{after_note}{gate_note}"
                    );
                }
            }
            Ok(())
        }
        TaskCommand::Ready => {
            let tasks = store.ready_tasks()?;
            if tasks.is_empty() {
                println!("No ready tasks (all blocked or none queued).");
            } else {
                for t in tasks {
                    println!(
                        "{}  {}  → {}",
                        t.id,
                        t.title,
                        t.assigned_to.as_deref().unwrap_or("-")
                    );
                }
            }
            Ok(())
        }
        TaskCommand::Claim { agent, task_id } => {
            check_session(&workspace, &store, &agent)?;
            store.touch_agent(&agent)?;
            store.claim_task(&agent, &task_id)?;
            println!("Claimed {task_id}. Lease: 15 minutes — finish or it requeues.");
            Ok(())
        }
        TaskCommand::Done {
            agent,
            task_id,
            summary,
        } => {
            check_session(&workspace, &store, &agent)?;
            store.touch_agent(&agent)?;
            store.finish_task(&agent, &task_id, &summary)?;
            println!("Task {task_id} submitted for review.");
            Ok(())
        }
        TaskCommand::Pass {
            agent,
            task_id,
            note,
        } => {
            check_session(&workspace, &store, &agent)?;
            store.touch_agent(&agent)?;
            store.pass_task(&agent, &task_id, note.as_deref())?;
            println!("✓ Task {task_id} passed review.");
            let cfg = drover::config::load(&workspace);
            if cfg.git.prune_on_pass {
                if let Ok(Some(task)) = store.get_task(&task_id) {
                    if let Some(agent) = task.assigned_to.as_deref() {
                        match drover::gitspace::prune_agent(&workspace, agent) {
                            Ok(lines) => {
                                for line in lines {
                                    println!("  {line}");
                                }
                            }
                            Err(e) => eprintln!("warning: prune_agent failed: {e}"),
                        }
                    }
                }
            }
            Ok(())
        }
        TaskCommand::Fail {
            agent,
            task_id,
            reason,
        } => {
            check_session(&workspace, &store, &agent)?;
            store.touch_agent(&agent)?;
            store.fail_task(&agent, &task_id, &reason)?;
            println!("✗ Task {task_id} failed review — requeued to the worker with your reason.");
            Ok(())
        }
        TaskCommand::Requeue { task_id, to } => {
            store.requeue_task(&task_id, to.as_deref())?;
            match to {
                Some(agent) => println!("Requeued {task_id} to {agent}."),
                None => println!("Requeued {task_id}."),
            }
            Ok(())
        }
        TaskCommand::Cancel { task_id } => {
            let cancelled = store.cancel_task(&task_id)?;
            match cancelled.len() {
                0 => println!("Nothing to cancel ({task_id} was already terminal)."),
                1 => println!("Cancelled {task_id}."),
                n => println!(
                    "Cancelled {task_id} and {} dependent task(s): {}",
                    n - 1,
                    cancelled[1..].join(", ")
                ),
            }
            Ok(())
        }
        TaskCommand::List {
            agent,
            status,
            json,
        } => {
            let tasks = store.list_tasks(agent.as_deref(), status.as_deref())?;
            if json {
                for task in &tasks {
                    println!("{}", serde_json::to_string(task)?);
                }
                return Ok(());
            }
            if tasks.is_empty() {
                println!("No tasks found.");
                return Ok(());
            }
            for task in &tasks {
                let pri = match task.priority {
                    3 => "‼ ",
                    2 => "! ",
                    _ => "",
                };
                let deps = store.task_deps(&task.id)?;
                let dep_annotation = if deps.is_empty() {
                    String::new()
                } else {
                    let blockers = store.task_blockers(&task.id)?;
                    if blockers.is_empty() {
                        format!("  [after: {}; ready]", deps.join(", "))
                    } else {
                        format!(
                            "  [after: {}; blocked on: {}]",
                            deps.join(", "),
                            blockers.join(", ")
                        )
                    }
                };
                println!(
                    "[{}] {}{} — {} (assignee: {}, attempts: {}){}",
                    task.id,
                    pri,
                    task.title,
                    task.status,
                    task.assigned_to.as_deref().unwrap_or("unassigned"),
                    task.attempts,
                    dep_annotation
                );
            }
            Ok(())
        }
        TaskCommand::Show { task_id } => {
            let task = store
                .get_task(&task_id)?
                .with_context(|| format!("task {task_id} does not exist"))?;
            println!("Task {}", task.id);
            println!("  title:     {}", task.title);
            println!("  status:    {}", task.status);
            println!("  priority:  {}", task.priority);
            println!("  attempts:  {}", task.attempts);
            println!(
                "  created_by: {} at {}",
                task.created_by,
                fmt_rfc3339(task.created_at)
            );
            println!(
                "  assignee:  {}",
                task.assigned_to.as_deref().unwrap_or("unassigned")
            );
            if !task.body.is_empty() {
                println!("  body:");
                for line in task.body.lines() {
                    println!("    {line}");
                }
            }
            if let Some(summary) = &task.result_summary {
                println!("  result: {summary}");
            }
            if let Some(note) = &task.review_note {
                println!("  review: {note}");
            }
            if let Some(done) = task.completed_at {
                println!("  completed: {}", fmt_rfc3339(done));
            }
            let deps = store.task_deps(&task_id)?;
            if deps.is_empty() {
                println!("  after: (none)");
            } else {
                let blockers = store.task_blockers(&task_id)?;
                println!(
                    "  after: {} [{}]",
                    deps.join(", "),
                    if blockers.is_empty() {
                        "ready"
                    } else {
                        "blocked"
                    }
                );
                if !blockers.is_empty() {
                    println!("  blocked on: {}", blockers.join(", "));
                }
            }
            Ok(())
        }
        TaskCommand::Block { task_id, after } => {
            check_after_ids(&after)?;
            for (i, dep) in after.iter().enumerate() {
                match store.add_task_dep(&task_id, dep) {
                    Ok(AddDepOutcome::Added) => println!("Blocked {task_id} on {dep}"),
                    Ok(AddDepOutcome::AlreadyPresent) => {
                        println!("{task_id} already blocked on {dep}")
                    }
                    Err(e) => {
                        report_partial_after(&after[..i], dep, &after[i + 1..]);
                        return Err(e);
                    }
                }
            }
            // Courtesy note (review minor 9): the board renders the owner chip
            // right above the edit rail, but a CLI operator sees nothing — and an
            // assignee that already consumed its assign message gets no
            // stand-down from a hold. Read AFTER the loop so a routed task that
            // `add_task_dep` just returned to the pool prints no stale owner.
            let owner = store.get_task(&task_id)?.and_then(|t| t.assigned_to);
            if let Some(owner) = owner {
                println!(
                    "note: {task_id} is assigned to {owner} — they were not notified of the hold"
                );
            }
            Ok(())
        }
        TaskCommand::Unblock { task_id, after } => {
            check_after_ids(&after)?;
            for (i, dep) in after.iter().enumerate() {
                match store.remove_task_dep(&task_id, dep) {
                    Ok(RemoveDepOutcome::Removed) => println!("Unblocked {task_id} from {dep}"),
                    Ok(RemoveDepOutcome::NotPresent) => {
                        println!("{task_id} was not blocked on {dep}")
                    }
                    Err(e) => {
                        report_partial_after(&after[..i], dep, &after[i + 1..]);
                        return Err(e);
                    }
                }
            }
            Ok(())
        }
    }
}

fn cmd_goal(goal: GoalCommand) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    match goal {
        GoalCommand::Show => {
            match store.goal()? {
                Some(goal) => {
                    println!("GOAL: {goal}");
                    println!("mode: {}", store.goal_mode()?);
                    if let Some(ts) = store.meta_timestamp("goal_done_at")? {
                        println!("STATUS: complete ({})", fmt_rfc3339(ts));
                        if let Some(summary) = store.get_meta("goal_summary")? {
                            println!("SUMMARY: {summary}");
                        }
                    }
                }
                None => println!("No goal set. Set one with `drover goal set \"...\"`."),
            }
            Ok(())
        }
        GoalCommand::Set { text } => {
            let text = text.join(" ");
            if text.is_empty() {
                bail!("Usage: drover goal set <text...>");
            }
            // A new goal reopens the mission — cleared BEFORE the goal is
            // published, because `goal_done_at` is the flag a concurrently
            // ticking `advance_backlog` gates its start on: with the new goal
            // visible and the old `goal_done_at` still standing, the pass reads
            // "finished mission" and starts a backlog item straight over it.
            store.delete_meta("goal_done_at")?;
            store.delete_meta("goal_summary")?;
            store.set_goal("human", &text)?;
            // …and re-arms the settle prod, whose latch is keyed on the active
            // backlog item and would otherwise stay latched for this goal.
            drover::herd::rearm_settle_prod(&store);
            println!("Goal set.");
            Ok(())
        }
        GoalCommand::Done { summary } => {
            let summary = summary.join(" ");
            if summary.is_empty() {
                bail!("Usage: drover goal done <summary...>");
            }
            if store.goal()?.is_none() {
                bail!("No goal set — nothing to complete.");
            }
            // Summary before flag: `advance_backlog` gates the settle on
            // `goal_done_at` and then reads `goal_summary` into the item's
            // permanent `result`. Settling is one-way (`Backlog::release`
            // refuses non-`active` items), so a reader landing between the two
            // writes records the item done with no result and nothing can
            // repair it short of hand-editing `backlog.yml`.
            store.set_meta("goal_summary", &summary)?;
            store.set_meta("goal_done_at", &now_ms().to_string())?;
            store.log_event("goal_complete", None, None, Some(&summary))?;
            let started: i64 = store
                .get_meta("goal_set_at")?
                .and_then(|s| s.parse().ok())
                .unwrap_or(now_ms());
            let counts = store.task_counts()?;
            println!(
                "🏁 GOAL COMPLETE in {} — {} tasks done",
                fmt_duration(now_ms() - started),
                counts.done
            );
            println!("   {summary}");
            Ok(())
        }
    }
}

/// Set the goal (in the given mode) and brief the orchestrator — shared by
/// `drover plan` and `drover create`, which differ only in mode.
fn cmd_goal_mode(goal: &str, mode: &str) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let briefed = drover::herd::set_goal_and_brief(&store, &workspace, goal, mode, None, None)?;
    if briefed {
        println!("goal set (mode: {mode}) — orchestrator briefed");
    } else {
        println!("goal set (mode: {mode}) — no orchestrator online yet; `drover up` will brief it");
    }
    Ok(())
}

/// The persistent, ordered work queue at `.drover/backlog.yml` — the one
/// thing that outlives a mission, since `drover clean` deletes `herd.db`.
fn cmd_backlog(cmd: BacklogCommand) -> Result<()> {
    let workspace = drover::find_workspace()?;
    match cmd {
        BacklogCommand::Add {
            title,
            body,
            file,
            mode,
            as_agent,
        } => {
            let title = title.join(" ").trim().to_string();
            if title.is_empty() {
                bail!("Usage: drover backlog add \"<title>\" [--body <text> | --file <path|->]");
            }
            if body.is_some() && file.is_some() {
                bail!("pass --body or --file, not both");
            }
            if !matches!(mode.as_str(), "plan" | "create") {
                bail!("--mode must be plan or create (got '{mode}')");
            }
            // Opened BEFORE anything is written: D8 requires creation to be
            // logged either way, so an unusable store fails the command rather
            // than leaving a silently unlogged item on disk. That is a
            // narrowing, NOT a guarantee — the log is written after the item is
            // durable (below, inside the guard), so a store that dies between
            // the two still leaves a queued, unlogged item. The alternative —
            // logging first — trades that for logging items that were never
            // created, which is the worse lie in a chronicle. The residual
            // window is named here so no reader mistakes it for closed.
            let store = drover::open_store(&workspace)?;
            // With neither flag the body IS the title: drover never reads
            // stdin implicitly, so the interactive form cannot block on a
            // terminal read. `--file -` is the explicit stdin sentinel.
            let body = match (body, file) {
                (Some(text), _) => text,
                (None, Some(path)) => read_file_arg(&path, "--file", "item body")?,
                (None, None) => title.clone(),
            };
            let created_by = as_agent.unwrap_or_else(|| drover::herd::SUPERVISOR_ID.to_string());
            // An item the operator did not write lands held, never pending:
            // a herd can never start work it queued for itself (D8). The
            // attribution is self-declared and unverified (D8a).
            let status = if created_by == drover::herd::SUPERVISOR_ID {
                Status::Pending
            } else {
                Status::Held
            };
            let item = Item {
                id: backlog::short_backlog_id(),
                title: title.clone(),
                body,
                mode,
                status,
                created_by: created_by.clone(),
                created_at: now_ms(),
                started_goal_at: None,
                completed_at: None,
                result: None,
            };
            let id = item.id.clone();
            let guard = backlog::lock(&workspace)?;
            warn_if_broke_stale(&guard);
            let mut backlog = backlog::load(&guard)?;
            backlog.push(item);
            let position = backlog.items.len() - 1;
            backlog::save(&guard, &backlog)?;
            // Inside the guard: the save and the chronicle entry are one
            // transition, so no other lock-taker can observe the item queued
            // while the chronicle has no record of where it came from.
            store.log_event("backlog_item_added", Some(&created_by), None, Some(&title))?;
            drop(guard);
            println!("Added {id} ({status}) at position {position} — {title}");
            if status == Status::Held {
                println!(
                    "  agent-created by {created_by}: run `drover backlog resume {id}` to queue it."
                );
            }
            Ok(())
        }
        BacklogCommand::List { json, all } => {
            // READ-ONLY: a broken stale lock is deliberately NOT reported here
            // or in `show`/`status`. Nothing this verb does is at risk from a
            // crashed writer, `--json` is scripted against, and an advisory on
            // a pure read would fire on every list until someone mutates. The
            // mutating verbs all report it — see `warn_if_broke_stale`.
            let guard = backlog::lock(&workspace)?;
            let backlog = backlog::load(&guard)?;
            drop(guard);
            let items: Vec<&Item> = backlog
                .items
                .iter()
                .filter(|i| all || i.status != Status::Done)
                .collect();
            if json {
                // JSONL, one object per line — the convention `TaskCommand::List`
                // already sets for `task list --json`, never a wrapping array.
                for item in &items {
                    println!("{}", serde_json::to_string(item)?);
                }
                return Ok(());
            }
            if items.is_empty() {
                println!("Backlog is empty. Queue work with `drover backlog add \"<title>\"`.");
                return Ok(());
            }
            for item in &items {
                // `Status::as_str`, not a hand-kept copy: `Display` uses
                // `write_str`, which ignores the `{:<7}` width, so the padded
                // column has to go through `as_str`.
                println!(
                    "[{}] {:<7} {:<6} {} (by {})",
                    item.id,
                    item.status.as_str(),
                    item.mode,
                    item.title,
                    item.created_by
                );
            }
            Ok(())
        }
        BacklogCommand::Show { id } => {
            // Read-only — silent about a broken stale lock, see `List`.
            let guard = backlog::lock(&workspace)?;
            let backlog = backlog::load(&guard)?;
            drop(guard);
            let item = backlog
                .find(&id)
                .with_context(|| format!("no backlog item with id {id}"))?;
            println!("Item {}", item.id);
            println!("  title:      {}", item.title);
            println!("  status:     {}", item.status);
            println!("  mode:       {}", item.mode);
            println!(
                "  created_by: {} at {}",
                item.created_by,
                fmt_rfc3339(item.created_at)
            );
            if let Some(ts) = item.started_goal_at {
                println!("  goal stamp: {ts}");
            }
            if let Some(ts) = item.completed_at {
                println!("  completed:  {}", fmt_rfc3339(ts));
            }
            println!("  body:");
            for line in item.body.lines() {
                println!("    {line}");
            }
            if let Some(result) = &item.result {
                println!("  result:     {result}");
            }
            Ok(())
        }
        BacklogCommand::Rm { id } => {
            let guard = backlog::lock(&workspace)?;
            warn_if_broke_stale(&guard);
            let mut backlog = backlog::load(&guard)?;
            // `Backlog::remove` already refuses the active item and already
            // names the three exits — duplicating that guard here would mean
            // two texts for one rule, drifting the moment either changes.
            backlog.remove(&id)?;
            backlog::save(&guard, &backlog)?;
            drop(guard);
            println!("Removed {id}.");
            Ok(())
        }
        BacklogCommand::Move { id, position } => {
            let guard = backlog::lock(&workspace)?;
            warn_if_broke_stale(&guard);
            let mut backlog = backlog::load(&guard)?;
            backlog.move_to(&id, position)?;
            // Where the item ACTUALLY is, not what was asked for: `move_to`
            // clamps a past-the-end position to the back on purpose
            // (BACK-F06), so echoing `position` would report an index that does
            // not exist and that no follow-up `move` would reproduce.
            let landed = backlog
                .items
                .iter()
                .position(|i| i.id == id)
                .expect("move_to just placed it");
            backlog::save(&guard, &backlog)?;
            drop(guard);
            println!("Moved {id} to position {landed}.");
            Ok(())
        }
        BacklogCommand::Hold { id } => set_backlog_status(&workspace, &id, Status::Held),
        BacklogCommand::Resume { id } => set_backlog_status(&workspace, &id, Status::Pending),
        BacklogCommand::Release { id } => {
            // The guard comes FIRST: the stamp comparison is the load-bearing
            // half of BACK-F18, so it must be sampled inside the same guard
            // that will write the release (D9/BACK-N05). Read outside it, a
            // concurrent `set_goal` — CLI, TUI palette, or either of the two
            // normally-ticking supervisors — could re-legitimize the item
            // between the read and the write, and release would yank out an
            // item that legitimately owns the live goal.
            let guard = backlog::lock(&workspace)?;
            warn_if_broke_stale(&guard);
            let mut backlog = backlog::load(&guard)?;
            let (status, stamp) = {
                let item = backlog
                    .find(&id)
                    .with_context(|| format!("no backlog item with id {id}"))?;
                (item.status, item.started_goal_at)
            };
            let store = drover::open_store(&workspace)?;
            let live_stamp = store.meta_timestamp("goal_set_at")?;
            if status == Status::Active && stamp.is_some() && stamp == live_stamp {
                bail!(
                    "{id} still owns the live goal — close it with `drover goal done \"<summary>\"` \
                     or advance the queue with `drover backlog next`"
                );
            }
            // No result is written: settling an item on a foreign goal_summary
            // is exactly what the ownership rule exists to prevent. A
            // non-active item is rejected by `release` itself.
            backlog.release(&id)?;
            backlog::save(&guard, &backlog)?;
            // BACK-F18 + the cross-phase invariant: `release` is the one exit
            // from `active` that does not go through `drover::herd::advance_backlog`
            // (herd.rs), the other exit — so it owns clearing the meta cache
            // the settle prod scopes itself by.
            // STILL UNDER THE GUARD: the file write and these meta writes are
            // one transition. Done after `drop(guard)`, the next lock-taker
            // could observe the item pending while META_ACTIVE_ITEM still names
            // it as active — precisely the desync the cache must never show.
            clear_active_item_meta(&guard, &store);
            store.log_event(
                "backlog_item_released",
                Some(drover::herd::SUPERVISOR_ID),
                None,
                Some(&id),
            )?;
            drop(guard);
            // THREE states reach this line, and the reason differs in each.
            // The guard above bails only on `status == Status::Active &&
            // stamp.is_some() && stamp == live_stamp`, so everything else
            // arrives here — and a line that states a cause has to state the
            // one that applied, or it sends the operator hunting a cause that
            // does not exist. A stampless item never had a stamp to mismatch,
            // and when there is no live goal at all (`drover goal show` says
            // "No goal set.") nothing was compared against anything.
            match (stamp, live_stamp) {
                (Some(_), Some(_)) => {
                    println!("Released {id} back to pending — its goal stamp no longer matched.")
                }
                (Some(_), None) => {
                    println!("Released {id} back to pending — there is no live goal.")
                }
                (None, _) => println!("Released {id} back to pending — it carried no goal stamp."),
            }
            Ok(())
        }
        BacklogCommand::Status => {
            let store = drover::open_store(&workspace)?;
            // ONE call to the one seam (BACK-N07), read fresh: meta →
            // drover.yml → "auto". Asking a second reader which tier spoke
            // would let the printed mode and the printed source disagree.
            let (mode, source) = drover::herd::resolve_mode(&store, &workspace);
            // Read-only — silent about a broken stale lock, see `List`.
            let guard = backlog::lock(&workspace)?;
            let backlog = backlog::load(&guard)?;
            drop(guard);
            let (mut pending, mut active, mut done, mut held) = (0, 0, 0, 0);
            for item in &backlog.items {
                match item.status {
                    Status::Pending => pending += 1,
                    Status::Active => active += 1,
                    Status::Done => done += 1,
                    Status::Held => held += 1,
                }
            }
            println!("BACKLOG");
            println!("  mode:    {mode} ({})", source.label());
            match backlog.active() {
                Some(item) => println!("  active:  {} — {}", item.id, item.title),
                None => println!("  active:  none"),
            }
            println!("  items:   {pending} pending, {active} active, {done} done, {held} held");
            if mode == "manual" && active == 0 && pending > 0 {
                println!("  waiting for `drover backlog next` (manual mode).");
            }
            if held > 0 {
                println!("  {held} held (agent-created or parked) — `drover backlog resume <id>`.");
            }
            Ok(())
        }
        BacklogCommand::Mode { mode, project } => {
            // Validated against the same list the seam resolves against, so a
            // mode this command accepts is always a mode the tick can steer by.
            if !drover::config::BACKLOG_MODES.contains(&mode.as_str()) {
                bail!("mode must be auto or manual (got '{mode}')");
            }
            if project {
                // A SURGICAL edit of `drover.yml`, not a load/mutate/save round
                // trip: `config::load` is infallible and answers a malformed
                // file with the defaults, and `config::save` re-emits from the
                // struct — together they would replace the operator's whole
                // config with defaults, destroy every comment in a file drover
                // itself ships as a commented template, and (because the
                // stanza is `skip_serializing_if` default) write nothing at all
                // for `auto`. See `config::set_backlog_mode`.
                // …and a request for the mode the file already declares writes
                // NOTHING, so the line says so rather than claiming an edit
                // that never happened: the operator's formatting is left
                // exactly as they wrote it.
                let path = drover::config::config_path(&workspace);
                match drover::config::set_backlog_mode(&workspace, &mode)? {
                    drover::config::ModeWrite::Wrote => {
                        println!(
                            "Backlog mode set to {mode} for this project ({}).",
                            path.display()
                        )
                    }
                    drover::config::ModeWrite::AlreadyDeclared => println!(
                        "Backlog mode is already {mode} for this project ({}) — left unchanged.",
                        path.display()
                    ),
                }
            } else {
                let store = drover::open_store(&workspace)?;
                store.set_meta(drover::herd::META_BACKLOG_MODE, &mode)?;
                println!(
                    "Backlog mode set to {mode} for the running herd — takes effect on the next \
                     tick, no restart needed (cleared by `drover clean`)."
                );
            }
            Ok(())
        }
        BacklogCommand::Next => {
            let store = drover::open_store(&workspace)?;
            match drover::herd::advance_backlog(&workspace, &store)? {
                drover::herd::AdvanceOutcome::Idle => {
                    // The third clause is not padding: after `drover clean` an
                    // active item's goal is gone, so the settle step exits on
                    // "nothing is stamped done" and the pass is `Idle` — the
                    // two-clause version of this line was affirmatively false
                    // there, since the item is neither running nor absent.
                    println!(
                        "Nothing to start — no pending item, the active item is still running, or \
                         its goal went with a `drover clean` (in which case `drover up` resumes \
                         it, and `drover backlog release <id>` requeues it instead)."
                    );
                }
                drover::herd::AdvanceOutcome::StampMismatch { id } => {
                    println!(
                        "{id} is active but the goal was retargeted by hand — it was NOT settled."
                    );
                    // NOT "let the orchestrator finish it with `goal done`":
                    // `StampMismatch` is only reachable once `goal_done_at` is
                    // already set, and the mismatch is on `goal_set_at`, which
                    // `goal done` never touches — that advice could not work.
                    // `backlog release` is the only escape that exists (§9).
                    println!(
                        "The live goal belongs to something else, so settling {id} on its summary \
                         would be wrong. Requeue it with `drover backlog release {id}` — that \
                         returns it to `pending` and clears its stamp, so the next pass starts it \
                         cleanly."
                    );
                }
                drover::herd::AdvanceOutcome::Settled { settled } => {
                    println!("Recorded {settled} done. Nothing pending to start.");
                }
                drover::herd::AdvanceOutcome::Started { id, title } => {
                    println!("Started {id} — {title}");
                }
                drover::herd::AdvanceOutcome::SettledAndStarted { settled, id, title } => {
                    println!("Recorded {settled} done. Started {id} — {title}");
                }
            }
            Ok(())
        }
    }
}

/// Surface a broken stale lock. `BacklogGuard::broke_stale` is documented
/// "Callers should report it rather than swallow it" (backlog.rs:379), and the
/// backlog CLI is one of its two populations of callers.
/// `drover::herd::advance_backlog` is the other: it reports the same condition
/// to the chronicle as a `backlog_lock_broken` event rather than as an
/// advisory, because it returns an `AdvanceOutcome` and renders no strings.
/// So this function is not the only reporter — it is the only one an operator
/// sees on stderr.
///
/// THE MUTATING VERBS THAT TAKE THEIR OWN GUARD. Four verbs are silent, all
/// deliberately:
///
/// - `list`, `show`, `status` take the lock purely to READ. `list --json` is
///   scripted against, and a read cannot clear the condition, so the advisory
///   would repeat on every read until somebody happened to write.
/// - `next` MUTATES and is silent anyway, because it holds no guard of its
///   own: it delegates straight to `advance_backlog`, which takes the lock
///   itself and reports the break as the chronicle event above. Surfacing it
///   here would mean plumbing `broke_stale` out through `AdvanceOutcome`, a
///   return-type contract the tick, the CLI and the provenance appendix all
///   pin. Operators see it in `drover tail`, the TUI chronicle and the GUI
///   feed instead of on `next`'s stderr. Both halves — the empty stderr and
///   the chronicle event that has to make up for it — are pinned by
///   `mutating_backlog_verbs_report_a_broken_stale_lock` (tests/cli.rs).
///
/// stderr, not stdout: `backlog add`'s stdout is a one-line machine-readable
/// result and this is an aside about the workspace, not about the item.
fn warn_if_broke_stale(guard: &backlog::BacklogGuard) {
    if guard.broke_stale() {
        eprintln!(
            "warning: broke a stale backlog lock — another drover process may have crashed \
             mid-write. Check `drover backlog list` before trusting the queue."
        );
    }
}

/// Clear the active-item meta cache. It is written by
/// `drover::herd::advance_backlog` (on every start), by
/// `heal_interrupted_start` (rebuilding what an interrupted start never wrote)
/// and by `apply_resume` (rebuilding it for the resumed item) — so these
/// deletes are load-bearing on the live system, not scaffolding: `release` is
/// the one exit from `active` that does not run through `advance_backlog`, and
/// without them the settle prod would scope its task counts to a released item
/// for ever.
///
/// The `&BacklogGuard` is unused at runtime and load-bearing at compile time —
/// `backlog::save`'s idiom (backlog.rs:840): it is the borrow checker's proof
/// that the backlog lock is STILL held, so these writes cannot drift back out
/// of the transition that released the item. Best-effort (BACK-N04): a meta
/// write must never fail the release.
fn clear_active_item_meta(_guard: &backlog::BacklogGuard, store: &drover::store::Store) {
    let _ = store.delete_meta(drover::herd::META_ACTIVE_ITEM);
    let _ = store.delete_meta(drover::herd::META_ACTIVE_ITEM_SINCE);
    let _ = store.delete_meta(drover::herd::META_SETTLE_PRODDED_FOR);
    // And the start record, or `heal_interrupted_start` would re-drive the
    // item the operator just requeued straight back to `active`.
    let _ = store.delete_meta(drover::herd::META_STARTING_ITEM);
}

/// The refusal text for a verb that must not touch the active item, naming all
/// three legitimate exits.
///
/// `Backlog::set_status` (via `backlog::active_item_error`) already refuses
/// every transition off `active`, and its text already names
/// `drover backlog release <id>` — so this is NOT the only place `release` is
/// surfaced. The plan (Task 7) mandates this CLI copy as defence-in-depth for
/// the `resume` path; what it adds over the library text is spelling out the
/// argument `goal done` requires (`"<summary>"`) and the precondition under
/// which `release` is the right exit (a stamp-mismatched item), rather than
/// presenting `release` as an unconditional "return it to the queue".
/// If either text changes, change both.
fn refuse_active(id: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "{id} is the active item — close it with `drover goal done \"<summary>\"`, \
         advance the queue with `drover backlog next`, or free a stamp-mismatched \
         item with `drover backlog release {id}`"
    )
}

/// `hold` and `resume` differ only in the status they write.
fn set_backlog_status(workspace: &Path, id: &str, status: Status) -> Result<()> {
    let guard = backlog::lock(workspace)?;
    warn_if_broke_stale(&guard);
    let mut backlog = backlog::load(&guard)?;
    let current = backlog
        .find(id)
        .with_context(|| format!("no backlog item with id {id}"))?
        .status;
    // `Backlog::set_status` already refuses this with a text that also names
    // `drover backlog release <id>`, so this guard changes no behaviour — it is
    // the plan-mandated defence-in-depth copy that words the `resume` case more
    // precisely (see `refuse_active`). Two texts for one rule: keep them in step.
    if current == Status::Active && status == Status::Pending {
        return Err(refuse_active(id));
    }
    backlog.set_status(id, status)?;
    backlog::save(&guard, &backlog)?;
    drop(guard);
    println!("{id} is now {status}.");
    Ok(())
}

/// Send a scoped directive straight to the online orchestrator — no goal
/// change, no replanning, exactly the task(s) the directive names.
fn cmd_prompt(text: &str) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let orch = drover::herd::send_prompt_directive(&store, text)?;
    println!("directive sent to {orch}");
    Ok(())
}

fn cmd_tail(follow: bool, limit: i64) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let events = store.recent_events(limit)?;
    let mut last_id = events.last().map(|e| e.id).unwrap_or(0);
    for event in &events {
        println!("{}", format_event(event));
    }
    if !follow {
        return Ok(());
    }
    loop {
        // Drain fully (bursts can exceed one page), then wait with a short
        // sub-deadline: a commit landing between the drain and the next
        // baseline capture is picked up by the 2s re-check instead of
        // sitting invisible until the next unrelated write.
        loop {
            let batch = store.events_after(last_id, 500)?;
            if batch.is_empty() {
                break;
            }
            for event in batch {
                println!("{}", format_event(&event));
                last_id = event.id;
            }
        }
        let sub_deadline = Instant::now() + Duration::from_secs(2);
        watch::wait_for_change(&store, sub_deadline, || Ok(()))?;
    }
}

fn format_event(event: &drover::store::EventRecord) -> String {
    let who = event.agent.as_deref().unwrap_or("-");
    let task = event
        .task_id
        .as_deref()
        .map(|t| format!(" [{t}]"))
        .unwrap_or_default();
    let detail = event.detail.as_deref().unwrap_or("");
    format!(
        "{} {:<13} {:<10}{} {}",
        fmt_clock(event.ts),
        event.kind,
        who,
        task,
        detail
    )
}

fn cmd_digest() -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    println!("{}", drover::digest::render(&store)?);
    Ok(())
}

fn cmd_stats(remote: bool, since: Option<String>) -> Result<()> {
    #[cfg(feature = "telemetry")]
    if remote {
        return cmd_stats_remote(since);
    }
    #[cfg(not(feature = "telemetry"))]
    let _ = (remote, since);
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let counts = store.task_counts()?;
    let agents = store.list_agents(false)?;
    let leaderboard = store.completed_by_agent()?;
    let latency = store.avg_delivery_ms()?;
    let messages = store.all_messages(None)?;

    println!("HERD STATS");
    println!("  agents online:   {}", agents.len());
    println!(
        "  tasks:           {} total — {} queued, {} claimed, {} in review, {} done, {} cancelled",
        counts.total, counts.queued, counts.claimed, counts.review, counts.done, counts.cancelled
    );
    println!("  messages:        {}", messages.len());
    match latency {
        Some(ms) if ms < 1000.0 => println!("  avg delivery:    {ms:.0} ms"),
        Some(ms) => println!("  avg delivery:    {}", fmt_duration(ms as i64)),
        None => println!("  avg delivery:    —"),
    }
    if let Some(goal) = store.goal()? {
        println!("  goal:            {goal}");
    }
    if !leaderboard.is_empty() {
        println!("  leaderboard:");
        for (agent, done) in leaderboard {
            println!("    {agent:<12} {done} done");
        }
    }
    Ok(())
}

/// Look-back window in milliseconds for `stats --remote`. Defaults to 1h and
/// is clamped to [0, 365d] so the later microsecond conversion cannot overflow.
/// Unknown units or unparseable/non-positive values fall back to the 1h default.
#[cfg(feature = "telemetry")]
fn parse_since(s: Option<String>) -> i64 {
    const HOUR_MS: i64 = 3_600_000;
    const MAX_MS: i64 = 365 * 86_400_000; // one year
    let Some(raw) = s else { return HOUR_MS };
    let digits_end = raw.trim_end_matches(|c: char| c.is_alphabetic()).len();
    let (num, unit) = raw.split_at(digits_end);
    let n: i64 = match num.parse() {
        Ok(n) if n > 0 => n,
        _ => return HOUR_MS,
    };
    let mult = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => HOUR_MS,
        "d" => 86_400_000,
        _ => return HOUR_MS, // unknown unit → 1h default, never a silent mis-scale
    };
    n.saturating_mul(mult).clamp(0, MAX_MS)
}

#[cfg(feature = "telemetry")]
fn cmd_stats_remote(since: Option<String>) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let cfg = drover::config::load(&workspace);
    if !cfg.telemetry.enabled {
        println!("Telemetry disabled; showing local stats instead.\n");
        return cmd_stats(false, None);
    }
    let client = drover::telemetry::client::OtlpClient::from_config(&cfg.telemetry);
    let now_ms = drover::util::now_ms();
    let lookback = parse_since(since);
    let end_us = now_ms.saturating_mul(1_000);
    let start_us = (now_ms - lookback).saturating_mul(1_000);
    let sql = format!(
        "SELECT drover_kind AS kind, COUNT(*) AS n FROM \"{}\" GROUP BY drover_kind ORDER BY n DESC",
        cfg.telemetry.stream);
    match client.search(&sql, start_us, end_us) {
        Ok(v) => {
            println!(
                "REMOTE STATS (OpenObserve, since {}):",
                since_label(lookback)
            );
            if let Some(hits) = v["hits"].as_array() {
                for h in hits {
                    println!("  {:<16} {}", h["kind"].as_str().unwrap_or("?"), h["n"]);
                }
            }
            Ok(())
        }
        Err(e) => {
            eprintln!("remote query failed ({e}); falling back to local stats.\n");
            cmd_stats(false, None)
        }
    }
}

/// Human label for the resolved look-back window (echoes what was actually used).
#[cfg(feature = "telemetry")]
fn since_label(ms: i64) -> String {
    fmt_duration(ms)
}

#[cfg(feature = "telemetry")]
fn cmd_export(_flush: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let cfg = drover::config::load(&workspace);
    if !cfg.telemetry.enabled {
        println!("Telemetry disabled ([telemetry] enabled: false). Nothing to do.");
        return Ok(());
    }
    let store = drover::open_store(&workspace)?;
    let res = drover::telemetry::Resource::new(&workspace);
    let mut exp = drover::telemetry::Exporter::from_config(
        &cfg.telemetry,
        res,
        cfg.policy.stale_after_s * 1000,
    );
    let n = exp.export_tick(&store)?;
    println!("Shipped {n} event(s).");
    Ok(())
}

#[cfg(not(feature = "telemetry"))]
fn cmd_export(_flush: bool) -> Result<()> {
    println!("This build has no telemetry feature.");
    Ok(())
}

/// Ask the operator a question and — unless `--no-wait` — BLOCK until it is
/// answered or the deadline falls back to `--default` (E2E-01-8).
///
/// The question rides the existing message bus as a `question`-kind message to
/// the supervisor, and is logged so it shows up in the chronicle (D7). `--as`
/// is self-declared and unverified (D8a): drover has no ambient caller
/// identity, so every agent-facing verb takes the caller explicitly.
///
/// ## Why this blocks
///
/// It did not, and doctrine said it did. `roles/orchestrator.md` step 6 has read
/// *"DO NOT compile further until the answer arrives"* since v0.19.0, and P8
/// built [`drover::store::Store::agent_is_awaiting_answer`] on the assumption
/// that askers block — four supervisor behaviours exempt an asker because it is
/// believed to be stopped. In the first live run the orchestrator asked at
/// 23:28:04 and was answered at 23:32:34, and in between it published a full
/// plan, two agents ACKed it, and worker-2 finished and committed T1. The
/// decomposition was authored without the answer it had asked for.
///
/// Nothing enforced the wait, so the instruction was advice, and the model took
/// the other option. Making the CLI block is the only version of this that is
/// true by construction — an instruction a model can decline is not a
/// guarantee, and every carrier of that instruction was already correct.
///
/// ## Why `--default` is required
///
/// Blocking without a fallback is how E2E-01 overran a 45-minute ceiling by four
/// hours: a question went unanswered and the herd sat behind it with nobody
/// watching. A deadline is only safe if something happens at the end of it, so
/// the fallback is not optional — which also turns doctrine's long-standing
/// "include a recommended default" from an instruction into a structural
/// barrier. `--no-wait` is the honest escape for a caller that genuinely wants
/// fire-and-forget (scripts, tests, and an agent that has already decided it
/// will proceed regardless); it is refused as a pair with `--default` only in
/// the sense that the default then has nothing to fall back FROM.
fn cmd_ask(
    question: &str,
    as_agent: Option<&str>,
    default: Option<&str>,
    about: Option<&str>,
    no_wait: bool,
    timeout: Option<u64>,
) -> Result<()> {
    if question.trim().is_empty() {
        bail!(
            "empty question. Usage: drover ask \"<question>\" --default \"<value>\" \
             [--as <agent>]  (or pass --no-wait instead of --default)"
        );
    }
    if !no_wait && default.is_none() {
        bail!(
            "`drover ask` waits for the answer, so it needs something to fall back on \
             if nobody replies: pass `--default \"<value>\"`.\n\
             To record the question and keep working instead, pass `--no-wait` — but \
             then the answer may arrive after the work it should have shaped."
        );
    }
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    // Resolve the asker BEFORE touching the herd: a refused `ask` must leave
    // no trace, and registering the supervisor here would add a permanently
    // active `drover` agent that then receives every @all broadcast.
    let asker = match as_agent {
        Some(agent) => agent.to_string(),
        None => {
            // Same resolution brief_orchestrator uses (herd.rs:45-49):
            // canonical_role is a pure mapper and Herder::find_by_role is
            // private. canonical_role("drover") == "drover", so the supervisor
            // can never be picked up here.
            let orch = store
                .list_agents(false)?
                .into_iter()
                .find(|a| drover::roles::canonical_role(&a.role) == "orchestrator")
                .map(|a| a.id);
            match orch {
                Some(id) => id,
                None => bail!(
                    "no orchestrator online to attribute this question to — \
                     start the herd with `drover up`, or pass `--as <your-agent-id>` \
                     to say who is asking"
                ),
            }
        }
    };
    // The asker-existence guard lives in `touch_agent`, which calls
    // `require_active_agent` first (store.rs:601) and writes nothing when it
    // refuses. An explicit `require_active_agent` here would be dead code — no
    // mutation of it is observable — so the guarantee is stated instead of
    // duplicated: this call must stay ABOVE `ensure_supervisor_registered`,
    // because a refused ask that has already registered `drover` leaves a
    // permanently active supervisor that then absorbs every @all broadcast.
    // Not authentication (`--as` is self-declared, D8a) — but the answer has to
    // be deliverable, and `reply` hits require_active_agent on the way back.
    //
    // Same heartbeat every other agent-facing verb refreshes (`cmd_send`,
    // `cmd_receive`, all five `task` subcommands). Load-bearing here in
    // particular: the answer is asynchronous by design, so an agent that just
    // proved it is alive by asking is then expected to be quiet — and without
    // this it looks stale to the supervisor's sweep and gets nudged, then
    // respawned, for doing exactly what the brief told it to do. No
    // `check_session`: `--as` is self-declared (D8a), and `ask` must work for
    // an agent with no session file.
    store.touch_agent(&asker)?;
    // send_message calls require_active_agent(to), so the supervisor has to
    // exist before anything can be addressed to it (the same guard
    // `herd.rs:send_prompt_directive` uses).
    drover::herd::ensure_supervisor_registered(&store)?;
    // The active backlog item, unless the caller named one. A CACHE read
    // (META_ACTIVE_ITEM), never the backlog lock — matches the tick's contract.
    let item = about.map(str::to_string).or_else(|| {
        store
            .get_meta(drover::herd::META_ACTIVE_ITEM)
            .ok()
            .flatten()
    });
    let id = store.insert_question(&asker, item.as_deref(), question, default)?;
    store.log_event(
        "question_asked",
        Some(asker.as_str()),
        item.as_deref(),
        Some(question),
    )?;
    println!("Asked the operator (question #{id}, from {asker}).");
    if no_wait {
        // The wait instruction is NOT inlined here. It lived here as a `println!`
        // saying "Keep working — the answer arrives on your next `drover
        // receive <you>`" while seven model-facing carriers said the opposite
        // (see `herd.rs:ASK_WAIT_LINE` for the roll-call and the cost), and an
        // inline literal is unpinnable: `tests/cli.rs` cannot import from this
        // binary crate. Reading it from the lib is what lets both the agreement
        // test and the orphan guard hold the CLI and the doctrine to one
        // instruction.
        let wait_line = drover::herd::ask_wait_line(&asker);
        println!("{wait_line}");
        return Ok(());
    }

    let default = default.expect("guarded above: a waiting ask requires --default");
    let timeout_secs =
        timeout.unwrap_or_else(|| drover::config::load(&workspace).policy.ask_timeout_s);
    println!("Waiting up to {timeout_secs}s — `drover reply {id} \"<answer>\"` to unblock.");

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut last_heartbeat = Instant::now();
    loop {
        // `answered_at`, not message delivery: the answer is ALSO delivered as a
        // threaded message, and consuming it here would steal it from the
        // agent's own `drover receive`. The stamp is the resolution; the message
        // is the record.
        if let Some(text) = store.question_resolution(id)? {
            println!("ANSWER: {text}");
            return Ok(());
        }
        if Instant::now() >= deadline {
            let Some(q) = store.get_message(id)? else {
                bail!("question #{id} disappeared while waiting for an answer");
            };
            // The CAS inside `default_question` decides this, not the clock: an
            // operator who replied in this same instant WINS, and we re-read
            // rather than announce a default that was never written.
            if !store.default_question(&q, default)? {
                let text = store
                    .question_resolution(id)?
                    .unwrap_or_else(|| "(answered)".to_string());
                println!("ANSWER: {text}");
                return Ok(());
            }
            println!(
                "TIMED OUT after {timeout_secs}s — proceeding with your default: {default}\n\
                 Nobody decided this. Say so if it turns out to matter, rather than \
                 building further on it."
            );
            return Ok(());
        }
        // Same heartbeat cadence `receive --wait` keeps. The supervisor already
        // exempts an agent with an open question, but the exemption turns on
        // `created_at >= joined_at` (store.rs:agent_is_awaiting_answer) and a
        // heartbeat is the direct statement rather than the inferred one.
        let sub_deadline = std::cmp::min(deadline, Instant::now() + Duration::from_secs(1));
        watch::wait_for_change(&store, sub_deadline, || {
            if last_heartbeat.elapsed() >= watch::HEARTBEAT_INTERVAL {
                store.touch_agent(&asker)?;
                last_heartbeat = Instant::now();
            }
            Ok(())
        })?;
    }
}

fn cmd_pending() -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let messages = store.pending_messages()?;
    if messages.is_empty() {
        println!("No pending messages.");
        return Ok(());
    }
    println!("Pending messages:");
    for msg in &messages {
        let preview: String = msg.content.chars().take(60).collect();
        let suffix = if msg.content.chars().count() > 60 {
            "…"
        } else {
            ""
        };
        println!(
            "  {} → {}: {}{}",
            msg.from_agent, msg.to_agent, preview, suffix
        );
    }
    Ok(())
}

/// Whether the live goal is stamped `goal_done_at` — the mission is closed out.
///
/// `drover goal done` leaves `goal` and `goal_set_at` untouched, so nothing that
/// reads `store.goal()` can tell a finished mission from a live one; this is the
/// only thing that can. `publish_goal` (herd.rs:298) and `goal set` both delete
/// `goal_done_at` before publishing, so its presence is unambiguous.
///
/// A store read that fails is treated as "not complete": every caller uses this
/// to ADD a caveat, and a caveat printed on no evidence is its own falsehood.
fn goal_is_complete(store: &Store) -> bool {
    store
        .meta_timestamp("goal_done_at")
        .ok()
        .flatten()
        .is_some()
}

/// What `drover join` may say about the backlog's active item.
enum ItemPointer {
    /// The active item owns the live goal (D5a) — its `started_goal_at` is
    /// the store's `meta["goal_set_at"]` — so it IS what the joiner is
    /// working on and its body is worth reading.
    Owns(String),
    /// The active item owns the live goal, but the goal is stamped
    /// `goal_done_at` — the mission is closed out and the item is only waiting
    /// for a `backlog_pass` to settle it. Offering its body as work would send
    /// a respawned orchestrator to redo finished work.
    Finished(String),
    /// There is an active item, but it does not own the live goal: it is
    /// stamped for a goal that has since been replaced, or for no goal at
    /// all. Naming it as the joiner's work would be a lie.
    Disowned(String),
    /// No backlog, no active item, or an unreadable file.
    None,
}

/// The active backlog item and whether it owns the live goal.
///
/// The D5a ownership check is the same `started_goal_at == meta["goal_set_at"]`
/// comparison `backlog release` and the feed pass make, and it is required
/// here for the same reason it is required there: `active` alone does not mean
/// "this item is the live goal". `Herder::respawn` never re-briefs, so this
/// line is a respawned orchestrator's only source of truth about which item it
/// is on — pointing it at the wrong body is worse than printing nothing.
///
/// `goal_done_at` is the other half of that check, exactly as `resume_goal`
/// (herd.rs:815) and `heal_interrupted_start` (herd.rs:554) pair it: `drover
/// goal done` leaves `goal` and `goal_set_at` untouched, so the stamps still
/// match for a mission already recorded complete. `publish_goal` (herd.rs:298)
/// and `goal set` both delete `goal_done_at` before publishing, so its presence
/// unambiguously means the live goal is closed out — `Finished`, not `Owns`.
///
/// Deliberately lock-free: `backlog::save` commits by atomic rename
/// (BACK-N05), so a reader never sees a torn file, and taking the D9 guard
/// here would make every `drover join` contend with the herder's
/// `backlog_pass` — losing that race would silently drop the one line a
/// respawned orchestrator needs (BACK-F15). `peek` may therefore be one `save`
/// stale, and that is acceptable *because of* the stamp comparison: a stale
/// read can only lose the pointer, never falsify it. If the herder has just
/// started a newer item, the stale item's stamp cannot match the new
/// `goal_set_at`, so this returns `Disowned` — a missing pointer, which the
/// next join or brief repairs. A stale item whose stamp still equals the live
/// `goal_set_at` is an item that still legitimately owns that goal, because a
/// new item's start rewrites both — so staleness alone cannot falsify `Owns`.
/// What can, and what the stamp comparison does not see, is a goal completed
/// under a stamp that still matches; that is what the `goal_done_at` read
/// below is for, and it is read from the store, not the stale file.
///
/// Never fails a join: a broken backlog must not stop an agent from coming
/// online — but it degrades *visibly*, warning on stderr, so an unreadable file
/// is diagnosable instead of being indistinguishable from "no active item".
/// stdout is untouched.
fn active_item_pointer(workspace: &Path, store: &Store) -> ItemPointer {
    let backlog = match drover::backlog::peek(workspace) {
        Ok(backlog) => backlog,
        Err(e) => {
            eprintln!("warning: could not read backlog ({e:#}); no item pointer");
            return ItemPointer::None;
        }
    };
    let Some(item) = backlog.active() else {
        return ItemPointer::None;
    };
    // A store read that fails is treated as "no live goal": it cannot prove
    // ownership, and this line may only be printed on proof.
    let live = store.meta_timestamp("goal_set_at").ok().flatten();
    match (item.started_goal_at, live) {
        (Some(stamp), Some(live)) if stamp == live => {
            if goal_is_complete(store) {
                ItemPointer::Finished(item.id.clone())
            } else {
                ItemPointer::Owns(item.id.clone())
            }
        }
        _ => ItemPointer::Disowned(item.id.clone()),
    }
}

fn cmd_dispatch(cmd: DispatchCommand) -> Result<()> {
    let workspace = drover::find_workspace()?;
    match cmd {
        DispatchCommand::Mode { mode } => {
            // Validated against the same list the seam resolves against (DISP-F02),
            // so a mode this command accepts is always one the tick can steer by.
            if !drover::config::DISPATCH_MODES.contains(&mode.as_str()) {
                bail!("mode must be auto, gated, or manual (got '{mode}')");
            }
            let store = drover::open_store(&workspace)?;
            store.set_meta(drover::herd::META_DISPATCH_MODE, &mode)?;
            println!(
                "Dispatch mode set to {mode} for the running herd — takes effect on the next \
                 tick, no restart needed (cleared by `drover clean`)."
            );
            Ok(())
        }
        DispatchCommand::Status => {
            let store = drover::open_store(&workspace)?;
            // ONE read of the one seam (mirrors `backlog status`): meta →
            // drover.yml → "auto", so the printed mode and source never disagree.
            let (mode, source) = drover::herd::resolve_dispatch_mode(&store, &workspace);
            println!("DISPATCH");
            println!("  mode:    {mode} ({})", source.label());

            // Gates the operator must clear (DISP-F06/F09) — the meta gate scan.
            let gates = store.pending_gates()?;
            if gates.is_empty() {
                println!("  gates:   none pending");
            } else {
                println!(
                    "  gates:   {} pending — `drover gate approve <id>`",
                    gates.len()
                );
                for t in &gates {
                    println!("    {} — {}", t.id, t.title);
                }
            }

            // Stranded = ready pooled tasks the dispatch pass WOULD try to place
            // this tick but has no idle, role-matched worker for (DISP-F08/F09).
            // It must mirror what the pass actually strands, so it is gated on
            // the resolved disposition (via the same `dispatch_disposition` the
            // pass uses): in `manual` every task is `Skip` (the pass is a no-op —
            // nothing strands); a gated/`required` task is `Gated` and belongs to
            // the gates surface above, not double-surfaced here; a `held` task is
            // `Skip`. Only an `Auto`-disposition task can strand. The role match
            // reuses the shared `role_matches` seam `pick_agent` uses, so the two
            // cannot drift when a later affinity/skills policy lands (F4).
            let stale_after_ms = drover::herd::Policy::default().stale_after_ms;
            let idle = store.idle_agents(stale_after_ms)?;
            let dispatchable = store.dispatchable_tasks()?;
            let stranded: Vec<&drover::store::TaskRecord> = dispatchable
                .iter()
                .filter(|t| {
                    drover::herd::dispatch_disposition(t, &mode, &store)
                        == drover::herd::DispatchDisposition::Auto
                })
                .filter(|t| {
                    t.target_role.as_deref().is_some_and(|role| {
                        !idle.iter().any(|a| drover::herd::role_matches(a, role))
                    })
                })
                .collect();
            if stranded.is_empty() {
                println!("  stranded: none");
            } else {
                println!(
                    "  stranded: {} (ready, but no idle agent of the target role)",
                    stranded.len()
                );
                for t in &stranded {
                    let role = t.target_role.as_deref().unwrap_or("?");
                    println!("    {role}: {} — {}", t.id, t.title);
                }
            }
            Ok(())
        }
    }
}

/// Approve or hold a gated pooled task (DISP-F06).
fn cmd_gate(cmd: GateCommand) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    // A bogus id (operator typo / already-cleaned task) must fail loudly and
    // write NOTHING — no orphan `meta[gate:<id>]` and no phantom `gate_*`
    // chronicle event referencing a task that does not exist (F5). Checked once
    // for both verbs, before any `set_gate` write.
    let task_id = match &cmd {
        GateCommand::Approve { task_id } | GateCommand::Hold { task_id } => task_id.as_str(),
    };
    if store.get_task(task_id)?.is_none() {
        bail!("task {task_id} does not exist");
    }
    match cmd {
        GateCommand::Approve { task_id } => {
            store.set_gate(&task_id, "approved")?;
            println!("Gate approved for {task_id} — dispatches on the next tick.");
            Ok(())
        }
        GateCommand::Hold { task_id } => {
            store.set_gate(&task_id, "held")?;
            println!("Gate held for {task_id} — withheld until re-approved.");
            Ok(())
        }
    }
}

/// The operator's inbox: unanswered questions from the herd, oldest first.
fn cmd_inbox(json: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    if json {
        // JSONL, one object per line — the `task list --json` convention.
        // Gates are a human-readable surface only; the JSON stays questions-only.
        // Stays on MessageRecord (via questions_for_supervisor) so the
        // `inbox --json` schema (kind, to_agent, etc.) is byte-identical.
        let questions = store.questions_for_supervisor()?;
        for question in &questions {
            println!("{}", serde_json::to_string(question)?);
        }
        return Ok(());
    }
    let questions = store.open_questions()?;
    let gates = store.pending_gates()?;
    if questions.is_empty() && gates.is_empty() {
        println!("No open questions.");
        return Ok(());
    }
    let now = now_ms();
    if !questions.is_empty() {
        println!("OPEN QUESTIONS  (answer: drover reply <id> \"<text>\")");
        for question in &questions {
            // An unanswerable question used to render byte-for-byte like an
            // answerable one, so the only way to find out its asker had left was
            // to try answering it and read the refusal — and there was then no
            // verb that could retire it (P8 §3.6). The marker and its exit are
            // this HUMAN arm only: `inbox --json` rides
            // `questions_for_supervisor`/`MessageRecord` and its schema is
            // pinned byte-identical by
            // `tests/cli.rs:inbox_lists_only_unanswered_questions_for_the_supervisor`.
            println!(
                "\n  #{} from {}{} ({} ago)",
                question.id,
                question.from_agent,
                if question.asker_active {
                    ""
                } else {
                    "  ⚠ no longer active"
                },
                fmt_ago(question.created_at, now)
            );
            for line in question.content.lines() {
                println!("    {line}");
            }
            if let Some(def) = &question.default_answer {
                println!("    recommended: {def}");
            }
            if !question.asker_active {
                // Both exits, rejoin first, in the ONE shape all three departed-asker
                // surfaces share (`herd.rs:departed_asker_exits`). This line used to
                // read "Retire it: … --close", which is the destructive exit offered
                // as the only one.
                println!(
                    "    → no answer can be delivered while {} is away. {}",
                    question.from_agent,
                    drover::herd::departed_asker_exits(&question.from_agent, question.id)
                );
            }
        }
    }
    if !gates.is_empty() {
        if !questions.is_empty() {
            println!();
        }
        println!("GATES PENDING  (approve: drover gate approve <id>)");
        for gate in &gates {
            println!("\n  {}  {}", gate.id, gate.title);
        }
    }
    Ok(())
}

/// Answer one open question — or, with `--close`, retire one that can never be
/// answered. Scope-checked hard: it may only ever touch an UNANSWERED
/// `question` addressed to the supervisor, so it cannot be turned into a way to
/// forge a message from `drover` to an arbitrary agent (BACK-F14).
///
/// **`--close` is a flag and not automatic, and that is a safety property.**
/// The Deck's QuestionsTray shells `drover reply` FLAGLESS and `Deck.tsx:fire`
/// reads only `.ok`, so closing a departed asker's question automatically would
/// turn today's loud, correct `REPLY · failed` into a green `REPLY · fired` with
/// the answer silently undelivered — P8 manufacturing the exact failure class P8
/// exists to kill. With a flag the GUI keeps failing honestly and unchanged, and
/// the operator opts in to a retirement they can see.
fn cmd_reply(message_id: i64, text: &str, close: bool) -> Result<()> {
    if text.trim().is_empty() {
        bail!(
            "empty reply. Usage: drover reply <message_id> \"<text>\" \
             (with --close the text is the reason the question is being retired)"
        );
    }
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let supervisor = drover::herd::SUPERVISOR_ID;
    let Some(question) = store.get_message(message_id)? else {
        bail!("no message #{message_id}. Open questions: `drover inbox`.");
    };
    if question.to_agent != supervisor {
        bail!(
            "message #{message_id} is addressed to {}, not the operator — \
             `drover reply` only answers questions sent to {supervisor}.",
            question.to_agent
        );
    }
    if question.kind != drover::store::KIND_QUESTION {
        bail!(
            "message #{message_id} is a '{}' message, not a question — \
             `drover reply` only answers questions.",
            question.kind
        );
    }
    // `answered_at`, NOT `read_at`: `drover receive drover` marks the
    // supervisor's mail read like any other agent's, and a delivered question
    // is still an open one.
    //
    // Neutral about WHICH path stamped it, because two now can:
    // `answer_question` and `close_orphaned_question` share the one
    // `answered_at` latch, so "was already answered" would claim a delivery
    // that a `--close` explicitly did not make — the exact false-guarantee
    // class this slice exists to kill.
    if question.answered_at.is_some() {
        bail!(
            "question #{message_id} is already resolved (answered or closed). \
             Open questions: `drover inbox`."
        );
    }
    drover::herd::ensure_supervisor_registered(&store)?;
    if close {
        // The receipt is printed from what the STORE did, never from a read of
        // our own. `close_orphaned_question` decides liveness inside the same
        // transaction as the stamp, so a pre-call `agent_is_active` here could
        // only be stale — and it printed "<asker> was told" for an asker that had
        // left in between, or stayed silent about one that had joined. A receipt
        // that describes a delivery the store did not make is this slice's own
        // defect class.
        let outcome = store
            .close_orphaned_question(&question, text)
            .with_context(|| {
                format!("could not close question #{message_id} (it is still open)")
            })?;
        let drover::store::CloseOutcome::Closed { asker_woken } = outcome else {
            bail!(
                "question #{message_id} was answered or closed by somebody else just now. \
                 Open questions: `drover inbox`."
            );
        };
        println!(
            "Closed question #{message_id} — NO answer was delivered to {}.",
            question.from_agent
        );
        println!("  Reason recorded: {text}");
        if asker_woken {
            println!(
                "  {} was told the question was closed without an answer.",
                question.from_agent
            );
        }
        return Ok(());
    }
    // Stamp-deliver-log is ONE write transaction (`answer_question`). The four
    // checks above are advisory: `kind` and `to_agent` are immutable, but
    // `answered_at` is not, so the store re-tests it under the write lock and
    // says so when another writer got there first. Without that, two operators
    // answering the same question both delivered an answer and the orchestrator
    // acted on whichever it read last. `require_active_agent` on the asker runs
    // inside the same transaction, so a departed asker aborts the whole answer
    // and the question stays open (BACK-F14).
    // Neutral by design: `answer_question` can fail in the write layer as well
    // as on the asker guard, and the guard attaches its own "<asker> is no
    // longer active" context where that is the actual reason. Blaming the asker
    // for every error was a false headline on a busy-timeout or disk failure.
    let answered = store
        .answer_question(&question, text)
        .with_context(|| reply_failure_context(&store, &question))?;
    if !answered {
        bail!(
            "question #{message_id} was answered by somebody else just now — \
             your reply was not sent. Open questions: `drover inbox`."
        );
    }
    println!(
        "Answered question #{message_id} — replied to {}.",
        question.from_agent
    );
    Ok(())
}

/// The context wrapped around a failed `drover reply`, and the one place the
/// operator is offered a way out.
///
/// Neutral by default, for the reason `cmd_reply` records: `answer_question`
/// fails in the write layer as well as on the departed-asker guard, and only the
/// guard knows which. So the remedy is named ONLY when the asker is provably
/// gone — otherwise a busy timeout would push the operator to retire a question
/// their agent is still waiting on. `agent_is_active` degrades to *"assume still
/// there"*, because that is the failure whose cost is a missing hint rather than
/// a destroyed question.
///
/// Both exits, rejoin first (`herd.rs:departed_asker_exits`): this message used
/// to name `--close` alone, which is the exit that throws the question away.
fn reply_failure_context(store: &Store, question: &MessageRecord) -> String {
    let base = format!(
        "could not answer question #{} (it is still open)",
        question.id
    );
    if store.agent_is_active(&question.from_agent).unwrap_or(true) {
        return base;
    }
    format!(
        "{base}\n\n{} has left the herd, so no answer can reach it right now. {}.",
        question.from_agent,
        drover::herd::departed_asker_exits(&question.from_agent, question.id)
    )
}

fn cmd_history(
    agent: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    since: Option<&str>,
) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    let since_ms = since.map(parse_since_ms).transpose()?;
    let messages: Vec<_> = store
        .all_messages(agent)?
        .into_iter()
        .filter(|m| from.map(|f| m.from_agent == f).unwrap_or(true))
        .filter(|m| to.map(|t| m.to_agent == t).unwrap_or(true))
        .filter(|m| since_ms.map(|s| m.created_at >= s).unwrap_or(true))
        .collect();
    if messages.is_empty() {
        println!("No message history.");
        return Ok(());
    }
    for msg in &messages {
        let marker = if msg.read_at.is_none() { "* " } else { "  " };
        let mut lines = msg.content.lines();
        let first = lines.next().unwrap_or_default();
        println!(
            "{marker}[{}] {} → {}: {first}",
            fmt_rfc3339(msg.created_at),
            msg.from_agent,
            msg.to_agent
        );
        for line in lines {
            println!("  | {line}");
        }
    }
    Ok(())
}

/// Two halves. The **machine** half — slash templates, runtime capabilities,
/// pane host — needs nothing but the machine, and is exactly what you want on a
/// fresh clone. The **workspace** half — the on-disk brief advisory, the herd
/// checks, telemetry — needs a workspace, and says so in one line when there is
/// none instead of taking the whole command down with it.
///
/// So `find_workspace` is deliberately not `?` here. `doctor` refusing to run
/// without a workspace meant it refused at the one moment its diagnosis was most
/// wanted: before `drover init` had ever been run.
///
/// The store is opened **only** on the workspace path, and only once a workspace
/// was actually found: `open_store` CREATES the database file, so a speculative
/// open would turn a diagnosis into a write.
fn cmd_doctor(herd_only: bool) -> Result<()> {
    let workspace = drover::find_workspace().ok();

    if !herd_only {
        let home = std::path::PathBuf::from(std::env::var("HOME").context("HOME not set")?);
        let installed: Vec<&drover::setup::Platform> = drover::setup::PLATFORMS
            .iter()
            .filter(|p| drover::setup::is_installed(p.binary))
            .collect();
        for line in drover::setup::diagnose_templates_for_platforms(&installed, &home)? {
            println!("{line}");
        }
        // The workspace analogue of the slash-template diagnosis, and an
        // ADVISORY by design (P6 §6.5): it never touches `failures`, so a
        // deliberately customized brief cannot move the exit code.
        //
        // It reads `.drover/roles/`, so it is workspace-dependent and guarded
        // — but it stays HERE, inside the `!herd_only` block, rather than moving
        // down into the workspace half. Moving it would have to re-apply that
        // guard, and `doctor_herd_does_not_print_the_brief_advisory` is the test
        // that bites when it is not re-applied.
        if let Some(workspace) = workspace.as_deref() {
            for line in drover::doctor::brief_drift(workspace) {
                println!("WARN: {line}");
            }
        }

        println!("RUNTIME CAPABILITIES");
        for bin in drover::loadout::KNOWN_RUNTIMES {
            let caps = drover::loadout::cli_caps(bin);
            println!(
                "  {:<10} installed: {:<5} model_flag: {:<8} mcp: {}",
                bin,
                drover::setup::is_installed(bin),
                caps.model_flag.unwrap_or("-"),
                caps.mcp
            );
        }

        if drover::host::HerdrHost::available() {
            println!("OK: herdr server is running (pane host)");
        } else if drover::host::HerdrHost::binary_installed() {
            println!("OK: herdr installed; server down — `drover up` boots it automatically");
        } else if drover::host::TmuxHost::available() {
            println!(
                "WARN: herdr not installed (https://herdr.dev) — only `--host tmux` (legacy) will work"
            );
        } else {
            println!("WARN: no pane host — install herdr (https://herdr.dev) for `drover up`");
        }
    }

    // --- workspace half ---
    let Some(workspace) = workspace else {
        if herd_only {
            // `--herd` is inherently workspace-scoped. Printing an empty herd
            // report would be worse than refusing: it would read as "clean".
            bail!("`drover doctor --herd` inspects a herd, and there is no drover workspace here. Run `drover init` first.");
        }
        println!("HERD");
        println!(
            "WARN: no drover workspace here — run `drover init` to create one (herd checks skipped)"
        );
        return Ok(());
    };
    let store = drover::open_store(&workspace)?;

    println!("HERD");
    let mut orphaned = false;
    for agent in store.list_agents(true)? {
        if agent.status != "archived" {
            continue;
        }
        let tasks = store.list_tasks(Some(&agent.id), None)?;
        let pending: Vec<_> = tasks
            .iter()
            .filter(|t| t.status == "queued" || t.status == "claimed" || t.status == "review")
            .collect();
        if !pending.is_empty() {
            orphaned = true;
            println!(
                "WARN: archived agent {} still holds: {}",
                agent.id,
                pending
                    .iter()
                    .map(|t| t.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    if !orphaned {
        println!("OK: no orphaned tasks on archived agents");
    }

    // Payload-only checks: severity decides both the prefix and the exit code.
    // The module returns lines; this function owns every `println!` — the
    // `setup::diagnose_templates_for_platforms` split, one layer stricter
    // (those strings are self-prefixed; these are not).
    let mut failures = 0usize;
    for check in drover::doctor::herd_checks(&store)? {
        if check.violations.is_empty() {
            println!("OK: {}", check.ok);
            continue;
        }
        let prefix = match check.severity {
            drover::doctor::HerdSeverity::Fail => "FAIL",
            drover::doctor::HerdSeverity::Warn => "WARN",
        };
        if check.severity == drover::doctor::HerdSeverity::Fail {
            failures += check.violations.len();
        }
        for violation in &check.violations {
            println!("{prefix}: {violation}");
        }
    }

    #[cfg(feature = "telemetry")]
    if !herd_only {
        let cfg = drover::config::load(&workspace);
        println!("\nTELEMETRY");
        println!("  enabled:   {}", cfg.telemetry.enabled);
        if cfg.telemetry.enabled {
            let client = drover::telemetry::client::OtlpClient::from_config(&cfg.telemetry);
            println!(
                "  endpoint:  {} ({})",
                cfg.telemetry.endpoint,
                if client.reachable() {
                    "reachable"
                } else {
                    "UNREACHABLE"
                }
            );
            println!(
                "  auth:      {}",
                if drover::config::telemetry_auth_from_env().is_some() {
                    "env creds present"
                } else {
                    "MISSING (set DROVER_OTLP_USER/PASSWORD)"
                }
            );
        }
    }

    if failures > 0 {
        bail!(
            "{failures} herd invariant violation(s) — the herd is in a state drover's own rules say is impossible"
        );
    }
    Ok(())
}

fn cmd_setup(platform: Option<&str>, list: bool) -> Result<()> {
    if list {
        println!("Supported platforms:");
        for p in drover::setup::PLATFORMS {
            let status = if drover::setup::is_installed(p.binary) {
                "installed"
            } else {
                "not found"
            };
            println!("  {} ({}: {})", p.name, p.binary, status);
        }
        return Ok(());
    }
    match platform {
        Some(name) => {
            let platform = drover::setup::PLATFORMS
                .iter()
                .find(|p| p.name == name)
                .with_context(|| format!("unknown platform: {name}. Run `drover setup --list`"))?;
            let path = drover::setup::install_for_platform(platform)?;
            println!("Installed /drover for {} → {}", name, path.display());
            Ok(())
        }
        None => {
            println!("Detecting installed AI tools...");
            let results = drover::setup::run_setup();
            if results.is_empty() {
                println!("No supported AI tools found in PATH (claude, gemini, codex, opencode).");
                return Ok(());
            }
            for (name, path, result) in &results {
                match result {
                    Ok(()) => println!("  {} → {}", name, path.display()),
                    Err(e) => println!("  {} — {}", name, e),
                }
            }
            Ok(())
        }
    }
}

/// ⚠ The live-herd refusal comes FIRST, before any deletion, and it is
/// deliberately tolerant.
///
/// `clean` deletes the herd database while `up` leaves every agent pane running
/// — so over a live herd it orphaned the whole herd silently, and QUICKSTART's
/// "start over completely" row pointed straight at it. It now refuses and names
/// `drover down`.
///
/// The probe **degrades, never hard-fails** (spec §3.5): before this, the store
/// was opened only under `#[cfg(feature = "telemetry")]`, and making that
/// unconditional-and-fatal would break `clean` on exactly the corrupt-database
/// case it exists to rescue. A store that will not open, or a pane host that
/// will not answer, means there is nothing live to protect — proceed.
///
/// The opt-out is its OWN flag. `--force` already means "also delete unmerged
/// `drover/*` branches"; overloading it would have made the only escape from
/// this refusal a command that also destroys the agents' work.
fn cmd_clean(force: bool, orphan_panes: bool) -> Result<()> {
    let workspace = drover::find_workspace()?;
    if !orphan_panes {
        if let Ok(store) = drover::open_store(&workspace) {
            let host = drover::herd::teardown_host(&workspace, &store);
            let live = drover::herd::live_agent_panes(&store, host.as_deref());
            if !live.is_empty() {
                let named = live
                    .iter()
                    .map(drover::herd::LivePane::describe)
                    .collect::<Vec<_>>()
                    .join(", ");
                bail!(
                    "{} agent pane(s) still running: {named}\n  \
                     `clean` deletes the herd database and would leave them running against \
                     nothing.\n  \
                     Stop the herd first:  drover down\n  \
                     Or wipe anyway:       drover clean --orphan-panes",
                    live.len()
                );
            }
        }
    }
    #[cfg(feature = "telemetry")]
    {
        let cfg = drover::config::load(&workspace);
        if cfg.telemetry.enabled {
            if let Ok(store) = drover::open_store(&workspace) {
                let res = drover::telemetry::Resource::new(&workspace);
                let mut exp = drover::telemetry::Exporter::from_config(
                    &cfg.telemetry,
                    res,
                    cfg.policy.stale_after_s * 1000,
                );
                match exp.export_tick(&store) {
                    Ok(n) if n > 0 => println!("Flushed {n} pending event(s) before clean."),
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("warning: could not flush telemetry ({e}); cleaning anyway.")
                    }
                }
            }
        }
    }
    let drover_dir = workspace.join(".drover");
    for name in ["herd.db", "herd.db-wal", "herd.db-shm"] {
        let path = drover_dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
    }
    drover::session::delete_all(&drover::sessions_dir(&workspace))?;
    for line in drover::gitspace::prune(&workspace, force)? {
        println!("  {line}");
    }
    println!("Cleaned herd state.");
    Ok(())
}

// --- session helpers ---

fn check_session(workspace: &Path, store: &Store, agent_id: &str) -> Result<()> {
    let token = store.get_session_token(agent_id)?;
    check_session_token(workspace, store, agent_id, token.as_deref())
}

fn check_session_token(
    workspace: &Path,
    store: &Store,
    agent_id: &str,
    expected_token: Option<&str>,
) -> Result<()> {
    store.require_active_agent(agent_id)?;
    let current = store.get_session_token(agent_id)?;
    if let Some(expected) = expected_token {
        match current.as_deref() {
            Some(current) if current == expected => {}
            _ => bail!(
                "Session replaced: another terminal joined as {agent_id}. \
                 Re-join with a different ID (e.g. drover join {agent_id}-2 --role <your-role>)."
            ),
        }
        drover::session::validate(&drover::sessions_dir(workspace), agent_id, expected)?;
    }
    Ok(())
}

fn read_send_content(path: &str) -> Result<String> {
    read_file_arg(path, "--file", "message body")
}

/// Read a `<path|->` flag argument. `flag` and `noun` are the caller's, not
/// `send`'s: `backlog add --file` reads an item body, and inheriting a
/// "message file" error would send the operator hunting for a message they
/// never sent.
fn read_file_arg(path: &str, flag: &str, noun: &str) -> Result<String> {
    let content = if path == "-" {
        let mut content = String::new();
        std::io::stdin()
            .read_to_string(&mut content)
            .with_context(|| format!("failed to read the {noun} from stdin ({flag} -)"))?;
        content
    } else {
        std::fs::read_to_string(path)
            .with_context(|| format!("failed to read the {noun} from {flag} {path}"))?
    };
    if content.is_empty() {
        bail!("the {noun} given by {flag} is empty");
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn clap_paths() -> Vec<String> {
        fn walk(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
            for sub in cmd.get_subcommands() {
                let path = if prefix.is_empty() {
                    sub.get_name().to_string()
                } else {
                    format!("{prefix} {}", sub.get_name())
                };
                out.push(path.clone());
                walk(sub, &path, out);
            }
        }
        let mut out = Vec::new();
        // Walk the UNBUILT command: a built one also exposes clap's generated
        // `help` subcommands (213 paths instead of 79).
        walk(&Cli::command(), "", &mut out);
        out.sort();
        out
    }

    #[test]
    fn every_clap_verb_is_classified_and_every_classified_verb_exists() {
        let paths = clap_paths();
        // Assert the help-path check FIRST: on the `.build()` mistake this gives
        // the right diagnosis, where a bare count mismatch would not.
        assert!(
            !paths.iter().any(|p| p.split(' ').any(|seg| seg == "help")),
            "generated help paths present — the command was built before walking"
        );
        let inventory: Vec<String> = drover::verbs::ALL_VERBS
            .iter()
            .map(|v| v.path.to_string())
            .collect();
        // Set equality, no subtraction: EXTRA_INVOCABLE_FORMS are not rows.
        assert_eq!(
            paths, inventory,
            "clap tree and src/verbs.rs inventory disagree"
        );
        assert_eq!(
            paths.len(),
            80,
            "clap path count changed — classify it in src/verbs.rs"
        );
    }

    #[test]
    fn the_two_extra_invocable_forms_are_still_needed() {
        // `drover goal` parses ONLY because of the bare-`goal` argv rewrite in
        // `main.rs:main`. If this starts succeeding, that rewrite is dead code.
        assert!(Cli::try_parse_from(["drover", "goal"]).is_err());
        assert_eq!(drover::verbs::EXTRA_INVOCABLE_FORMS.len(), 2);
    }

    #[test]
    fn respawn_requires_exactly_one_target() {
        assert!(matches!(
            parse_respawn(Some("coder-1".into()), None).unwrap(),
            RespawnTarget::Agent(ref a) if a == "coder-1"
        ));
        assert!(matches!(
            parse_respawn(None, Some("reviewer".into())).unwrap(),
            RespawnTarget::Class(ref c) if c == "reviewer"
        ));
        // both → rejected
        assert!(parse_respawn(Some("a".into()), Some("b".into())).is_err());
        // neither → rejected
        assert!(parse_respawn(None, None).is_err());
    }
}
