//! `drover dash` — mission control for the herd.
//!
//! Redraws at ~30fps for motion, but only re-queries SQLite when
//! `PRAGMA data_version` says something actually changed. The supervisor
//! (herder) ticks inside this loop unless --no-herd.

mod armory;
mod data;
mod palette;
mod theme;

use anyhow::Result;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Clear, List, ListItem, ListState, Paragraph, Sparkline, Wrap};
use ratatui::Frame;

use crate::herd::Herder;
use crate::store::Store;
use crate::util::{fmt_ago, fmt_clock, fmt_duration, now_ms};
use armory::{Armory, ArmoryAction};
use data::Snapshot;
use palette::{ExecCtx, Palette, PaletteAction};

struct App {
    snapshot: Snapshot,
    selected: usize,
    herd_enabled: bool,
    herd_paused: bool,
    show_help: bool,
    celebrated_at: Option<i64>,
    celebration_dismissed: bool,
    herd_log: Vec<(i64, String)>,
    frame: usize,
    feed_offset: usize, // 0 = follow latest
    palette: Option<Palette>,
    armory: Option<Armory>,
}

/// Handles to the background supervisor thread. The herder runs OFF the
/// render thread — a wedged tmux or a 60s respawn wait must never freeze
/// the dashboard.
struct HerdHandle {
    actions: mpsc::Receiver<(i64, String)>,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

fn spawn_herd_thread(workspace: &Path) -> HerdHandle {
    let (tx, rx) = mpsc::channel();
    let paused = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let workspace = workspace.to_path_buf();
    let thread_paused = paused.clone();
    let thread_stop = stop.clone();
    std::thread::spawn(move || {
        let Ok(store) = crate::open_store(&workspace) else {
            return;
        };
        let host = crate::herd::observer_host(&workspace);
        let mut herder = Herder::new(&workspace, host);
        while !thread_stop.load(Ordering::Relaxed) {
            if !thread_paused.load(Ordering::Relaxed) {
                for line in herder.tick(&store) {
                    let _ = tx.send((now_ms(), line));
                }
            }
            for _ in 0..30 {
                if thread_stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
    HerdHandle {
        actions: rx,
        paused,
        stop,
    }
}

pub fn run(workspace: &Path, herd_enabled: bool) -> Result<()> {
    let store = crate::open_store(workspace)?;
    // A separate host handle for manual nudges from the UI thread.
    let nudge_host = crate::herd::observer_host(workspace);
    let herd = if herd_enabled {
        crate::herd::ensure_supervisor_registered(&store)?;
        Some(spawn_herd_thread(workspace))
    } else {
        None
    };

    let mut terminal = ratatui::init();
    let result = event_loop(
        &mut terminal,
        &store,
        nudge_host.as_deref(),
        herd.as_ref(),
        workspace,
    );
    if let Some(herd) = &herd {
        herd.stop.store(true, Ordering::Relaxed);
    }
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    store: &Store,
    nudge_host: Option<&dyn crate::host::PaneHost>,
    herd: Option<&HerdHandle>,
    workspace: &Path,
) -> Result<()> {
    let mut app = App {
        snapshot: Snapshot::load(store, workspace)?,
        selected: 0,
        herd_enabled: herd.is_some(),
        herd_paused: false,
        show_help: false,
        celebrated_at: None,
        celebration_dismissed: false,
        herd_log: Vec::new(),
        frame: 0,
        feed_offset: 0,
        palette: None,
        armory: None,
    };
    let mut data_version = store.data_version()?;
    let mut last_refresh = Instant::now();

    loop {
        // Refresh data when another connection committed (or 1s failsafe).
        let version_now = store.data_version()?;
        if version_now != data_version || last_refresh.elapsed() > Duration::from_secs(1) {
            data_version = version_now;
            app.snapshot = Snapshot::load(store, workspace)?;
            last_refresh = Instant::now();
            if app.selected >= app.snapshot.agents.len() {
                app.selected = app.snapshot.agents.len().saturating_sub(1);
            }
            // New goal completion → celebrate once.
            if let Some(done) = app.snapshot.goal_done_at {
                if app.celebrated_at != Some(done) {
                    app.celebrated_at = Some(done);
                    app.celebration_dismissed = false;
                }
            }
        }

        // Drain supervisor actions from the background thread.
        if let Some(herd) = herd {
            while let Ok(entry) = herd.actions.try_recv() {
                app.herd_log.push(entry);
            }
            let overflow = app.herd_log.len().saturating_sub(50);
            if overflow > 0 {
                app.herd_log.drain(..overflow);
            }
        }

        app.frame = app.frame.wrapping_add(1);
        terminal.draw(|f| draw(f, &app))?;

        if event::poll(Duration::from_millis(33))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    // Ctrl-C always quits — even mid-celebration, mid-palette.
                    if key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        return Ok(());
                    }
                    let celebrating = app.celebrated_at.is_some() && !app.celebration_dismissed;
                    if celebrating {
                        if key.code == KeyCode::Char('q') {
                            return Ok(());
                        }
                        app.celebration_dismissed = true;
                        continue;
                    }

                    // Armory captures everything while open.
                    if let Some(armory) = app.armory.as_mut() {
                        if armory.handle_key(key) == ArmoryAction::Close {
                            app.armory = None;
                        }
                        continue;
                    }

                    // Palette captures everything while open (q types!).
                    if app.palette.is_some() {
                        let action = {
                            let ctx = ExecCtx {
                                store,
                                host: nudge_host,
                                snapshot: &app.snapshot,
                                workspace,
                            };
                            app.palette.as_mut().unwrap().handle_key(key, &ctx)
                        };
                        match action {
                            PaletteAction::Close => app.palette = None,
                            PaletteAction::Quit => return Ok(()),
                            PaletteAction::OpenArmory(class) => {
                                app.palette = None;
                                app.armory = Some(Armory::open(workspace, class.as_deref()));
                            }
                            PaletteAction::SetPause(pause) => {
                                if let Some(herd) = herd {
                                    app.herd_paused = pause;
                                    herd.paused.store(pause, Ordering::Relaxed);
                                    app.herd_log.push((
                                        now_ms(),
                                        if pause {
                                            "%DROVER-5-HERD: supervision paused".to_string()
                                        } else {
                                            "%DROVER-5-HERD: supervision resumed".to_string()
                                        },
                                    ));
                                }
                            }
                            PaletteAction::None => {}
                        }
                        continue;
                    }

                    if key.code == KeyCode::Char('q') {
                        return Ok(());
                    }
                    match key.code {
                        KeyCode::Char(':') => {
                            app.palette = Some(Palette::new(workspace));
                        }
                        KeyCode::Char('a') => {
                            app.armory = Some(Armory::open(workspace, None));
                        }
                        KeyCode::Char('?') => app.show_help = !app.show_help,
                        KeyCode::Esc => {
                            app.show_help = false;
                            app.feed_offset = 0;
                        }
                        KeyCode::Tab | KeyCode::Down => {
                            if !app.snapshot.agents.is_empty() {
                                app.selected = (app.selected + 1) % app.snapshot.agents.len();
                            }
                        }
                        KeyCode::BackTab | KeyCode::Up => {
                            if !app.snapshot.agents.is_empty() {
                                app.selected = (app.selected + app.snapshot.agents.len() - 1)
                                    % app.snapshot.agents.len();
                            }
                        }
                        KeyCode::Char('n') => {
                            if let Some(agent) = app.snapshot.agents.get(app.selected) {
                                let id = agent.id.clone();
                                if id != crate::herd::SUPERVISOR_ID {
                                    let _ = crate::herd::nudge_now(store, nudge_host, &id, None);
                                    app.herd_log.push((
                                        now_ms(),
                                        format!("%DROVER-5-NUDGE: manual nudge → {id}"),
                                    ));
                                }
                            }
                        }
                        KeyCode::Char('p') => {
                            if let Some(herd) = herd {
                                app.herd_paused = !app.herd_paused;
                                herd.paused.store(app.herd_paused, Ordering::Relaxed);
                                app.herd_log.push((
                                    now_ms(),
                                    if app.herd_paused {
                                        "%DROVER-5-HERD: supervision paused".to_string()
                                    } else {
                                        "%DROVER-5-HERD: supervision resumed".to_string()
                                    },
                                ));
                            }
                        }
                        KeyCode::Char('j') | KeyCode::PageDown => {
                            app.feed_offset = app.feed_offset.saturating_sub(5);
                        }
                        KeyCode::Char('k') | KeyCode::PageUp => {
                            app.feed_offset = (app.feed_offset + 5)
                                .min(app.snapshot.messages.len().saturating_sub(1));
                        }
                        _ => {}
                    }
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
}

// --- drawing ---

fn draw(f: &mut Frame, app: &App) {
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(6),
            Constraint::Length(1),
        ])
        .split(f.area());

    draw_header(f, root[0], app);

    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(34),
            Constraint::Percentage(38),
            Constraint::Min(30),
        ])
        .split(root[1]);
    draw_roster(f, main[0], app);
    draw_board(f, main[1], app);
    draw_feed(f, main[2], app);

    draw_activity(f, root[2], app);
    draw_footer(f, root[3], app);

    if let Some(armory) = &app.armory {
        let area = Rect {
            x: root[1].x,
            y: root[1].y,
            width: root[1].width,
            height: root[1].height + root[2].height,
        };
        armory.draw(f, area, &app.snapshot, app.frame);
    }
    if let Some(palette) = &app.palette {
        draw_palette(f, root[3], palette, app.frame);
    }
    if app.show_help {
        draw_help(f);
    }
    if app.celebrated_at.is_some() && !app.celebration_dismissed {
        draw_celebration(f, app);
    }
}

/// The IOS exec line: console panel floating above a `drover#` prompt.
fn draw_palette(f: &mut Frame, input_area: Rect, palette: &Palette, frame: usize) {
    // Prompt line replaces the footer.
    f.render_widget(Clear, input_area);
    let cursor = if (frame / 8).is_multiple_of(2) {
        "▌"
    } else {
        " "
    };
    let prompt = Line::from(vec![
        Span::styled(
            " drover# ",
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(palette.input.clone(), Style::default().fg(theme::TEXT)),
        Span::styled(cursor, Style::default().fg(theme::ACCENT)),
    ]);
    f.render_widget(Paragraph::new(prompt), input_area);

    // Floating panel: `?` candidates when help is up, console scrollback otherwise.
    let full = f.area();
    let (title, lines): (&str, Vec<Line>) = if palette.show_help {
        let lines = palette
            .help
            .iter()
            .map(|(word, help)| {
                Line::from(vec![
                    Span::styled(format!("  {word:<18}"), Style::default().fg(theme::ACCENT)),
                    Span::styled(help.clone(), Style::default().fg(theme::DIM)),
                ])
            })
            .collect();
        (" ? ", lines)
    } else {
        let visible = 12usize;
        let start = palette.output.len().saturating_sub(visible);
        let lines = palette.output[start..]
            .iter()
            .map(|line| {
                let style = if line.starts_with("drover#") {
                    Style::default().fg(theme::ACCENT)
                } else if line.starts_with('%') {
                    Style::default().fg(theme::DANGER)
                } else {
                    Style::default().fg(theme::TEXT)
                };
                Line::from(Span::styled(line.clone(), style))
            })
            .collect();
        (" CONSOLE ", lines)
    };
    let height = (lines.len() as u16 + 2)
        .clamp(3, 14)
        .min(full.height.saturating_sub(1));
    let area = Rect {
        x: full.x,
        y: input_area.y.saturating_sub(height),
        width: full.width,
        height,
    };
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(Text::from(lines)).block(theme::block(title)),
        area,
    );
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let snap = &app.snapshot;
    let block = theme::block("");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(11),
            Constraint::Min(20),
            Constraint::Length(30),
        ])
        .split(inner);

    let logo = Paragraph::new(Line::from(vec![Span::styled(
        " ⚡ DROVER",
        Style::default()
            .fg(theme::ACCENT)
            .add_modifier(Modifier::BOLD),
    )]));
    f.render_widget(logo, cols[0]);

    let goal_line = match (&snap.goal, snap.goal_done_at) {
        (Some(goal), Some(_)) => Line::from(vec![
            Span::styled("🏁 ", Style::default()),
            Span::styled(
                goal.as_str(),
                Style::default().fg(theme::OK).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  — complete", Style::default().fg(theme::OK)),
        ]),
        (Some(goal), None) => Line::from(vec![
            Span::styled("GOAL ", Style::default().fg(theme::DIM)),
            Span::styled(
                goal.as_str(),
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        (None, _) => Line::from(Span::styled(
            "no goal set — drover goal set \"…\"",
            Style::default().fg(theme::DIM),
        )),
    };
    f.render_widget(Paragraph::new(goal_line), cols[1]);

    let elapsed = if snap.goal_set_at > 0 {
        let end = snap.goal_done_at.unwrap_or(snap.now);
        fmt_duration(end - snap.goal_set_at)
    } else {
        "—".to_string()
    };
    let delivery = snap
        .avg_delivery_ms
        .map(|ms| {
            if ms < 1000.0 {
                format!("{ms:.0}ms")
            } else {
                fmt_duration(ms as i64)
            }
        })
        .unwrap_or_else(|| "—".to_string());
    let right = Paragraph::new(Line::from(vec![
        Span::styled("⏱ ", Style::default().fg(theme::DIM)),
        Span::styled(elapsed, Style::default().fg(theme::TEXT)),
        Span::styled("  ⚡", Style::default().fg(theme::DIM)),
        Span::styled(delivery, Style::default().fg(theme::TEXT)),
        Span::styled(
            format!("  ◩ {}", snap.agents.len()),
            Style::default().fg(theme::TEXT),
        ),
    ]))
    .alignment(Alignment::Right);
    f.render_widget(right, cols[2]);
}

fn draw_roster(f: &mut Frame, area: Rect, app: &App) {
    let snap = &app.snapshot;
    let mut items: Vec<ListItem> = Vec::new();
    for (i, agent) in snap.agents.iter().enumerate() {
        let color = theme::agent_color(&agent.id, &agent.role);
        let seen = agent.last_seen.unwrap_or(agent.joined_at);
        let silent = snap.now - seen;

        // Heartbeat glyph: pulsing when fresh, hollow when stale.
        let (dot, dot_color) = if silent < 15_000 {
            (theme::PULSE[(app.frame / 4) % theme::PULSE.len()], color)
        } else if silent < 120_000 {
            ("◐", theme::DIM)
        } else {
            ("○", theme::DANGER)
        };

        let current_task = snap
            .tasks
            .iter()
            .find(|t| {
                t.assigned_to.as_deref() == Some(&agent.id)
                    && (t.status == "claimed" || t.status == "review")
            })
            .or_else(|| {
                snap.tasks
                    .iter()
                    .find(|t| t.assigned_to.as_deref() == Some(&agent.id) && t.status == "queued")
            });
        let task_line = match current_task {
            Some(t) => {
                let title: String = t.title.chars().take(24).collect();
                Line::from(vec![
                    Span::styled("   ", Style::default()),
                    Span::styled(
                        format!("{} ", t.id),
                        Style::default().fg(theme::status_color(&t.status)),
                    ),
                    Span::styled(title, Style::default().fg(theme::TEXT)),
                ])
            }
            None => Line::from(Span::styled("   —", Style::default().fg(theme::FAINT))),
        };

        let done = snap.done_by_agent.get(&agent.id).copied().unwrap_or(0);
        let unread = snap.unread.get(&agent.id).copied().unwrap_or(0);
        let mut meta = vec![
            Span::styled("   ", Style::default()),
            Span::styled(
                format!("seen {}", fmt_ago(seen, snap.now)),
                Style::default().fg(theme::DIM),
            ),
            Span::styled(format!(" · {done}✓"), Style::default().fg(theme::OK)),
        ];
        if unread > 0 {
            meta.push(Span::styled(
                format!(" · {unread}✉"),
                Style::default().fg(theme::WARN),
            ));
        }

        let name_line = Line::from(vec![
            Span::styled(format!("{dot} "), Style::default().fg(dot_color)),
            Span::styled(
                agent.id.clone(),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {} · {}", snap.persona_of(&agent.role), agent.role),
                Style::default().fg(theme::DIM),
            ),
        ]);

        let _ = i;
        let text = Text::from(vec![name_line, task_line, Line::from(meta)]);
        items.push(ListItem::new(text));
    }
    if items.is_empty() {
        items.push(ListItem::new(Text::from(Span::styled(
            "\n  no agents yet\n  drover up --goal \"…\"",
            Style::default().fg(theme::DIM),
        ))));
    }
    // Stateful list: the selection stays visible even when the roster is
    // taller than the panel — Tab past the fold scrolls instead of vanishing.
    let list = List::new(items)
        .block(theme::block(" HERD "))
        .highlight_style(Style::default().bg(ratatui::style::Color::Rgb(30, 41, 59)));
    let mut state = ListState::default();
    if !app.snapshot.agents.is_empty() {
        state.select(Some(app.selected.min(app.snapshot.agents.len() - 1)));
    }
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_board(f: &mut Frame, area: Rect, app: &App) {
    let snap = &app.snapshot;
    let block = theme::block(" TASKS ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(25),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
        ])
        .split(inner);

    let lanes: [(&str, &str); 4] = [
        ("queued", "QUEUED"),
        ("claimed", "CLAIMED"),
        ("review", "REVIEW"),
        ("done", "DONE"),
    ];
    for (idx, (status, label)) in lanes.iter().enumerate() {
        let tasks: Vec<_> = snap.tasks.iter().filter(|t| t.status == *status).collect();
        let color = theme::status_color(status);
        let mut lines = vec![
            Line::from(Span::styled(
                format!("{label} {}", tasks.len()),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
        ];
        for task in tasks.iter().take(inner.height.saturating_sub(2) as usize) {
            let pri = match task.priority {
                3 => "‼",
                2 => "!",
                _ => " ",
            };
            let assignee = task
                .assigned_to
                .as_deref()
                .map(|a| snap.role_of(a))
                .unwrap_or_default();
            let short: String = task.title.chars().take(14).collect();
            lines.push(Line::from(vec![
                Span::styled(pri, Style::default().fg(theme::WARN)),
                Span::styled(
                    format!("{} ", task.id.trim_start_matches("t-")),
                    Style::default().fg(color),
                ),
                Span::styled(short, Style::default().fg(theme::TEXT)),
            ]));
            if *status != "queued" && !assignee.is_empty() {
                if let Some(agent) = task.assigned_to.as_deref() {
                    lines.push(Line::from(Span::styled(
                        format!("  └ {agent}"),
                        Style::default().fg(theme::agent_color(agent, &assignee)),
                    )));
                }
            }
        }
        let paragraph = Paragraph::new(Text::from(lines));
        f.render_widget(paragraph, columns[idx]);
    }
}

fn draw_feed(f: &mut Frame, area: Rect, app: &App) {
    let snap = &app.snapshot;
    let block = theme::block(" LIVE FEED ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let visible = inner.height as usize;
    let total = snap.messages.len();
    let end = total.saturating_sub(app.feed_offset);
    let start = end.saturating_sub(visible);

    let mut lines: Vec<Line> = Vec::new();
    for msg in &snap.messages[start..end] {
        let from_color = theme::agent_color(&msg.from_agent, &snap.role_of(&msg.from_agent));
        let to_color = theme::agent_color(&msg.to_agent, &snap.role_of(&msg.to_agent));
        let (icon, icon_color) = match msg.kind.as_str() {
            "task_assigned" => ("▶ ", theme::CLAIMED),
            "nudge" => ("⚡ ", theme::WARN),
            "system" => ("◆ ", theme::DROVER),
            _ => ("  ", theme::DIM),
        };
        let first = msg.content.lines().next().unwrap_or_default();
        let width = inner.width as usize;
        let head_len = 10 + msg.from_agent.len() + msg.to_agent.len() + 4;
        let content: String = first.chars().take(width.saturating_sub(head_len)).collect();
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", fmt_clock(msg.created_at)),
                Style::default().fg(theme::FAINT),
            ),
            Span::styled(icon, Style::default().fg(icon_color)),
            Span::styled(msg.from_agent.clone(), Style::default().fg(from_color)),
            Span::styled("→", Style::default().fg(theme::FAINT)),
            Span::styled(msg.to_agent.clone(), Style::default().fg(to_color)),
            Span::styled(" ", Style::default()),
            Span::styled(content, Style::default().fg(theme::TEXT)),
        ]));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "quiet out here… messages appear the instant they're sent",
            Style::default().fg(theme::FAINT),
        )));
    }
    f.render_widget(Paragraph::new(Text::from(lines)), inner);
}

fn draw_activity(f: &mut Frame, area: Rect, app: &App) {
    let snap = &app.snapshot;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(34), Constraint::Min(30)])
        .split(area);

    // Throughput sparkline: 60 buckets × 2s = last two minutes.
    let spark_block = theme::block(" FLOW /2min ");
    let spark_inner = spark_block.inner(cols[0]);
    f.render_widget(spark_block, cols[0]);
    let sparkline = Sparkline::default()
        .data(&snap.throughput)
        .style(Style::default().fg(theme::ACCENT));
    f.render_widget(sparkline, spark_inner);

    // Event ticker: herd actions + store events interleaved (already timestamped).
    let ticker_block = theme::block(" DROVER LOG ");
    let ticker_inner = ticker_block.inner(cols[1]);
    f.render_widget(ticker_block, cols[1]);

    let mut entries: Vec<(i64, Line)> = Vec::new();
    for (ts, line) in app.herd_log.iter().rev().take(10) {
        let color = if line.contains("-3-") {
            theme::DANGER
        } else if line.contains("-4-") {
            theme::WARN
        } else {
            theme::DIM
        };
        entries.push((
            *ts,
            Line::from(vec![
                Span::styled(
                    format!("{} ", fmt_clock(*ts)),
                    Style::default().fg(theme::FAINT),
                ),
                Span::styled(line.clone(), Style::default().fg(color)),
            ]),
        ));
    }
    for event in snap.events.iter().rev().take(10) {
        let color = match event.kind.as_str() {
            "task_pass" | "goal_complete" | "join" | "rejoin" => theme::OK,
            "task_fail" | "lease_expired" | "restart" => theme::DANGER,
            "nudge" => theme::WARN,
            _ => theme::DIM,
        };
        let who = event.agent.as_deref().unwrap_or("-");
        let detail: String = event
            .detail
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(60)
            .collect();
        entries.push((
            event.ts,
            Line::from(vec![
                Span::styled(
                    format!("{} ", fmt_clock(event.ts)),
                    Style::default().fg(theme::FAINT),
                ),
                Span::styled(format!("{:<12} ", event.kind), Style::default().fg(color)),
                Span::styled(format!("{who} "), Style::default().fg(theme::TEXT)),
                Span::styled(detail, Style::default().fg(theme::DIM)),
            ]),
        ));
    }
    entries.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    let lines: Vec<Line> = entries
        .into_iter()
        .take(ticker_inner.height as usize)
        .map(|(_, l)| l)
        .collect();
    f.render_widget(Paragraph::new(Text::from(lines)), ticker_inner);
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    let herd_status = if !app.herd_enabled {
        Span::styled(" HERD OFF ", Style::default().fg(theme::FAINT))
    } else if app.herd_paused {
        Span::styled(" ⏸ PAUSED ", Style::default().fg(theme::WARN))
    } else {
        Span::styled(
            format!(
                " {} HERDING ",
                theme::SHIMMER[(app.frame / 3) % theme::SHIMMER.len()]
            ),
            Style::default().fg(theme::DROVER),
        )
    };
    let keys = Line::from(vec![
        herd_status,
        Span::styled(" :", Style::default().fg(theme::ACCENT)),
        Span::styled(" cmd ", Style::default().fg(theme::DIM)),
        Span::styled("a", Style::default().fg(theme::ACCENT)),
        Span::styled(" armory ", Style::default().fg(theme::DIM)),
        Span::styled("tab", Style::default().fg(theme::ACCENT)),
        Span::styled(" select ", Style::default().fg(theme::DIM)),
        Span::styled("n", Style::default().fg(theme::ACCENT)),
        Span::styled(" nudge ", Style::default().fg(theme::DIM)),
        Span::styled("p", Style::default().fg(theme::ACCENT)),
        Span::styled(" pause ", Style::default().fg(theme::DIM)),
        Span::styled("j/k", Style::default().fg(theme::ACCENT)),
        Span::styled(" scroll ", Style::default().fg(theme::DIM)),
        Span::styled("?", Style::default().fg(theme::ACCENT)),
        Span::styled(" help ", Style::default().fg(theme::DIM)),
        Span::styled("q", Style::default().fg(theme::ACCENT)),
        Span::styled(" quit", Style::default().fg(theme::DIM)),
    ]);
    f.render_widget(Paragraph::new(keys), area);
}

fn draw_help(f: &mut Frame) {
    let area = centered_rect(56, 17, f.area());
    f.render_widget(Clear, area);
    let text = Text::from(vec![
        Line::from(""),
        Line::from(Span::styled(
            "  drover dash — keys",
            Style::default()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from("  :                 command palette (IOS-style exec)"),
        Line::from("                    tab completes · ? lists · sh ag works"),
        Line::from("  a                 armory — class loadouts (perks, gear)"),
        Line::from("  tab / shift-tab   select agent"),
        Line::from("  n                 nudge selected agent"),
        Line::from("  p                 pause / resume supervision"),
        Line::from("  j / k             scroll the live feed"),
        Line::from("  esc               close overlay, follow feed"),
        Line::from("  q                 quit (herd keeps running)"),
        Line::from(""),
        Line::from(Span::styled(
            "  the drover nudges stale agents, restarts dead",
            Style::default().fg(theme::DIM),
        )),
        Line::from(Span::styled(
            "  panes, and requeues expired task leases.",
            Style::default().fg(theme::DIM),
        )),
    ]);
    f.render_widget(Paragraph::new(text).block(theme::block("")), area);
}

fn draw_celebration(f: &mut Frame, app: &App) {
    let snap = &app.snapshot;
    let area = centered_rect(64, 12, f.area());
    f.render_widget(Clear, area);

    let shimmer = theme::SHIMMER[(app.frame / 2) % theme::SHIMMER.len()];
    let elapsed = if snap.goal_set_at > 0 {
        fmt_duration(snap.goal_done_at.unwrap_or(snap.now) - snap.goal_set_at)
    } else {
        "—".to_string()
    };
    let msgs = snap.messages.len();
    let agents = snap.agents.len();
    let summary = snap.goal_summary.clone().unwrap_or_default();

    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {shimmer}  G O A L   C O M P L E T E  {shimmer}"),
            Style::default().fg(theme::OK).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("  ⏱ ", Style::default().fg(theme::DIM)),
            Span::styled(
                elapsed,
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   ✓ {} tasks", snap.counts.done),
                Style::default().fg(theme::OK),
            ),
            Span::styled(
                format!("   ✉ {msgs} messages   ◩ {agents} agents"),
                Style::default().fg(theme::TEXT),
            ),
        ]),
        Line::from(""),
    ];
    if !summary.is_empty() {
        lines.push(Line::from(Span::styled(
            format!("  {summary}"),
            Style::default().fg(theme::TEXT),
        )));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "  press any key",
        Style::default().fg(theme::FAINT),
    )));

    let block = ratatui::widgets::Block::default()
        .borders(ratatui::widgets::Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Double)
        .border_style(Style::default().fg(theme::OK));
    f.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}
