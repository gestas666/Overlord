//! The armory: a full-screen class loadout editor with action-RPG energy.
//! Pick a class on the left, equip its build on the right — runtime, model,
//! doctrine, perks, MCP gear. Missions completed feed each class's level.
//! Nothing applies mid-flight: `s` saves to .drover/loadouts/<class>.yml and
//! the next spawn/respawn arms with it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::loadout::{self, Loadout};
use crate::teams::Runtime;

use super::data::Snapshot;
use super::theme;

#[derive(Debug, PartialEq)]
pub enum ArmoryAction {
    None,
    Close,
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Runtime,
    Model,
    Doctrine,
    Perk(usize),
    AddPerk,
    Gear(usize),
    AddGear,
    Subagent(usize),
    AddSubagent,
}

pub struct Armory {
    workspace: PathBuf,
    classes: Vec<String>,
    class_idx: usize,
    /// In-memory edited loadouts; switching classes keeps unsaved edits.
    edits: HashMap<String, Loadout>,
    dirty: HashMap<String, bool>,
    row: usize,
    /// Inline perk input, when equipping a new perk.
    adding: Option<String>,
    flash: Option<(Instant, String)>,
    runtimes: Vec<String>,
    mcp_available: Vec<String>,
    subagents_available: Vec<String>,
    roles: Vec<String>,
}

impl Armory {
    pub fn open(workspace: &Path, focus: Option<&str>) -> Self {
        let classes = loadout::list_classes(workspace);
        let class_idx = focus
            .and_then(|c| classes.iter().position(|x| x == c))
            .unwrap_or(0);
        Self {
            workspace: workspace.to_path_buf(),
            classes,
            class_idx,
            edits: HashMap::new(),
            dirty: HashMap::new(),
            row: 0,
            adding: None,
            flash: None,
            runtimes: loadout::installed_runtimes(),
            mcp_available: loadout::available_mcp_servers(),
            subagents_available: loadout::available_subagents(workspace),
            roles: crate::roles::list_roles(workspace),
        }
    }

    fn class(&self) -> String {
        self.classes
            .get(self.class_idx)
            .cloned()
            .unwrap_or_else(|| "worker".to_string())
    }

    fn loadout(&mut self) -> &mut Loadout {
        let class = self.class();
        let workspace = self.workspace.clone();
        self.edits.entry(class.clone()).or_insert_with(|| {
            loadout::load(&workspace, &class).unwrap_or_else(|_| Loadout::new(&class))
        })
    }

    fn loadout_view(&self) -> Loadout {
        let class = self.class();
        self.edits.get(&class).cloned().unwrap_or_else(|| {
            loadout::load(&self.workspace, &class).unwrap_or_else(|_| Loadout::new(&class))
        })
    }

    fn rows(loadout: &Loadout) -> Vec<Row> {
        let mut rows = vec![Row::Runtime, Row::Model, Row::Doctrine];
        for i in 0..loadout.perks.len() {
            rows.push(Row::Perk(i));
        }
        rows.push(Row::AddPerk);
        for i in 0..loadout.gear.len() {
            rows.push(Row::Gear(i));
        }
        rows.push(Row::AddGear);
        for i in 0..loadout.subagents.len() {
            rows.push(Row::Subagent(i));
        }
        rows.push(Row::AddSubagent);
        rows
    }

    fn mark_dirty(&mut self) {
        let class = self.class();
        self.dirty.insert(class, true);
    }

    fn flash(&mut self, msg: impl Into<String>) {
        self.flash = Some((Instant::now(), msg.into()));
    }

    fn cycle_runtime(&mut self) {
        let runtimes = self.runtimes.clone();
        let loadout = self.loadout();
        let current = loadout.runtime.as_ref().map(|r| r.command.clone());
        let next = match current {
            None => runtimes.first().cloned(),
            Some(cur) => {
                let pos = runtimes.iter().position(|r| *r == cur);
                match pos {
                    Some(i) if i + 1 < runtimes.len() => Some(runtimes[i + 1].clone()),
                    _ => None, // wrap back to "team default"
                }
            }
        };
        loadout.runtime = next.map(|command| Runtime {
            args: default_args_for(&command),
            command,
        });
        self.mark_dirty();
    }

    fn cycle_model(&mut self) {
        let loadout = self.loadout();
        let presets = loadout::MODEL_PRESETS;
        loadout.model = match &loadout.model {
            None => Some(presets[0].to_string()),
            Some(cur) => match presets.iter().position(|p| p == cur) {
                Some(i) if i + 1 < presets.len() => Some(presets[i + 1].to_string()),
                _ => None,
            },
        };
        self.mark_dirty();
    }

    fn cycle_doctrine(&mut self) {
        let roles = self.roles.clone();
        let loadout = self.loadout();
        loadout.doctrine = match &loadout.doctrine {
            None => roles.first().cloned(),
            Some(cur) => match roles.iter().position(|r| r == cur) {
                Some(i) if i + 1 < roles.len() => Some(roles[i + 1].clone()),
                _ => None,
            },
        };
        self.mark_dirty();
    }

    fn add_gear(&mut self) {
        let available = self.mcp_available.clone();
        let loadout = self.loadout();
        let next = available
            .iter()
            .find(|g| !loadout.gear.contains(g))
            .cloned();
        match next {
            Some(gear) => {
                loadout.gear.push(gear.clone());
                self.mark_dirty();
                self.flash(format!("equipped {gear}"));
            }
            None => {
                if available.is_empty() {
                    self.flash("no MCP servers found in ~/.claude.json");
                } else {
                    self.flash("all available gear already equipped");
                }
            }
        }
    }

    fn add_subagent(&mut self) {
        let available = self.subagents_available.clone();
        let loadout = self.loadout();
        let next = available
            .iter()
            .find(|s| !loadout.subagents.contains(s))
            .cloned();
        match next {
            Some(sub) => {
                loadout.subagents.push(sub.clone());
                self.mark_dirty();
                self.flash(format!("equipped {sub}"));
            }
            None => {
                if available.is_empty() {
                    self.flash("no subagents found (.claude/agents + bundled)");
                } else {
                    self.flash("all available subagents already equipped");
                }
            }
        }
    }

    fn save(&mut self) {
        let class = self.class();
        let loadout = self.loadout_view();
        match loadout::save(&self.workspace, &loadout) {
            Ok(()) => {
                self.dirty.insert(class, false);
                self.flash("⚡ LOADOUT EQUIPPED — applies on next spawn");
            }
            Err(e) => self.flash(format!("save failed: {e:#}")),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> ArmoryAction {
        // Inline perk input captures everything first.
        if let Some(buffer) = &mut self.adding {
            match key.code {
                KeyCode::Char(c) => buffer.push(c),
                KeyCode::Backspace => {
                    buffer.pop();
                }
                KeyCode::Enter => {
                    let text = buffer.trim().to_string();
                    self.adding = None;
                    if !text.is_empty() {
                        self.loadout().perks.push(text);
                        self.mark_dirty();
                    }
                }
                KeyCode::Esc => self.adding = None,
                _ => {}
            }
            return ArmoryAction::None;
        }

        let loadout = self.loadout_view();
        let rows = Self::rows(&loadout);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return ArmoryAction::Close,
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => {
                self.class_idx =
                    (self.class_idx + self.classes.len().max(1) - 1) % self.classes.len().max(1);
                self.row = 0;
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => {
                self.class_idx = (self.class_idx + 1) % self.classes.len().max(1);
                self.row = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.row = (self.row + 1) % rows.len();
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.row = (self.row + rows.len() - 1) % rows.len();
            }
            KeyCode::Enter | KeyCode::Char(' ') => match rows[self.row.min(rows.len() - 1)] {
                Row::Runtime => self.cycle_runtime(),
                Row::Model => self.cycle_model(),
                Row::Doctrine => self.cycle_doctrine(),
                Row::Perk(i) => {
                    let removed = {
                        let loadout = self.loadout();
                        if i < loadout.perks.len() {
                            Some(loadout.perks.remove(i))
                        } else {
                            None
                        }
                    };
                    if removed.is_some() {
                        self.mark_dirty();
                        self.row = self.row.saturating_sub(1);
                    }
                }
                Row::AddPerk => self.adding = Some(String::new()),
                Row::Gear(i) => {
                    let removed = {
                        let loadout = self.loadout();
                        if i < loadout.gear.len() {
                            Some(loadout.gear.remove(i))
                        } else {
                            None
                        }
                    };
                    if removed.is_some() {
                        self.mark_dirty();
                        self.row = self.row.saturating_sub(1);
                    }
                }
                Row::AddGear => self.add_gear(),
                Row::Subagent(i) => {
                    let removed = {
                        let loadout = self.loadout();
                        if i < loadout.subagents.len() {
                            Some(loadout.subagents.remove(i))
                        } else {
                            None
                        }
                    };
                    if removed.is_some() {
                        self.mark_dirty();
                        self.row = self.row.saturating_sub(1);
                    }
                }
                Row::AddSubagent => self.add_subagent(),
            },
            KeyCode::Char('s') => self.save(),
            _ => {}
        }
        ArmoryAction::None
    }

    pub fn draw(&self, f: &mut Frame, area: Rect, snapshot: &Snapshot, frame: usize) {
        f.render_widget(Clear, area);
        let block = theme::block(" ⚔ ARMORY — class loadouts ");
        let inner = block.inner(area);
        f.render_widget(block, area);

        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(26), Constraint::Min(40)])
            .split(inner);

        self.draw_classes(f, cols[0], snapshot);
        self.draw_card(f, cols[1], snapshot, frame);
    }

    fn class_stats(&self, snapshot: &Snapshot, class: &str) -> (i64, i64, i64) {
        // (missions done, retries, agents online) for agents of this class.
        let ids: Vec<&str> = snapshot
            .agents
            .iter()
            .filter(|a| {
                crate::roles::canonical_role(&a.role) == crate::roles::canonical_role(class)
            })
            .map(|a| a.id.as_str())
            .collect();
        let missions: i64 = snapshot
            .done_by_agent
            .iter()
            .filter(|(id, _)| ids.contains(&id.as_str()))
            .map(|(_, n)| *n)
            .sum();
        let retries: i64 = snapshot
            .tasks
            .iter()
            .filter(|t| t.assigned_to.as_deref().is_some_and(|a| ids.contains(&a)))
            .map(|t| t.attempts)
            .sum();
        (missions, retries, ids.len() as i64)
    }

    fn draw_classes(&self, f: &mut Frame, area: Rect, snapshot: &Snapshot) {
        let mut lines: Vec<Line> = vec![Line::from("")];
        for (i, class) in self.classes.iter().enumerate() {
            let loadout = self.edits.get(class).cloned().unwrap_or_else(|| {
                loadout::load(&self.workspace, class).unwrap_or_else(|_| Loadout::new(class))
            });
            let (missions, _, online) = self.class_stats(snapshot, class);
            let level = 1 + missions / 5;
            let color = theme::agent_color(class, class);
            let selected = i == self.class_idx;
            let marker = if selected { "▸ " } else { "  " };
            let dirty = if self.dirty.get(class).copied().unwrap_or(false) {
                "●"
            } else {
                " "
            };
            let style = if selected {
                Style::default().fg(color).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::DIM)
            };
            lines.push(Line::from(vec![
                Span::styled(marker, Style::default().fg(theme::ACCENT)),
                Span::styled(format!("{} ", loadout.emblem()), Style::default().fg(color)),
                Span::styled(format!("{class:<11}"), style),
                Span::styled(format!("LV{level}"), Style::default().fg(theme::WARN)),
                Span::styled(dirty, Style::default().fg(theme::WARN)),
            ]));
            // XP bar toward the next level (5 missions each).
            let filled = (missions % 5) as usize;
            let bar: String = "▮".repeat(filled) + &"▯".repeat(5 - filled);
            lines.push(Line::from(vec![
                Span::styled("     ", Style::default()),
                Span::styled(
                    bar,
                    Style::default().fg(if selected { color } else { theme::FAINT }),
                ),
                Span::styled(
                    format!(" {online} online"),
                    Style::default().fg(theme::FAINT),
                ),
            ]));
            lines.push(Line::from(""));
        }
        f.render_widget(Paragraph::new(Text::from(lines)), area);
    }

    fn draw_card(&self, f: &mut Frame, area: Rect, snapshot: &Snapshot, frame: usize) {
        let class = self.class();
        let loadout = self.loadout_view();
        let rows = Self::rows(&loadout);
        let color = theme::agent_color(&class, &class);
        let (missions, retries, _) = self.class_stats(snapshot, &class);
        let level = 1 + missions / 5;

        let selected_style = Style::default()
            .bg(ratatui::style::Color::Rgb(30, 41, 59))
            .add_modifier(Modifier::BOLD);
        let row_style = |row: Row| -> Style {
            if rows.get(self.row.min(rows.len() - 1)) == Some(&row) {
                selected_style
            } else {
                Style::default()
            }
        };

        let mut lines: Vec<Line> = Vec::new();
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {} {}", loadout.emblem(), class.to_uppercase()),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   LV {level} · {missions} missions"),
                Style::default().fg(theme::WARN),
            ),
        ]));
        lines.push(Line::from(""));

        let runtime_label = match &loadout.runtime {
            Some(r) => format!("{} {}", r.command, r.args.join(" ")),
            None => "team default".to_string(),
        };
        lines.push(Line::from(vec![
            Span::styled("  RUNTIME   ", Style::default().fg(theme::DIM)),
            Span::styled(runtime_label, row_style(Row::Runtime).fg(theme::TEXT)),
            Span::styled("  ⏎ cycle", Style::default().fg(theme::FAINT)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("  MODEL     ", Style::default().fg(theme::DIM)),
            Span::styled(
                loadout
                    .model
                    .clone()
                    .unwrap_or_else(|| "inherit".to_string()),
                row_style(Row::Model).fg(theme::TEXT),
            ),
            Span::styled("  ⏎ cycle", Style::default().fg(theme::FAINT)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("  DOCTRINE  ", Style::default().fg(theme::DIM)),
            Span::styled(
                loadout
                    .doctrine
                    .clone()
                    .unwrap_or_else(|| format!("{class}.md")),
                row_style(Row::Doctrine).fg(theme::TEXT),
            ),
            Span::styled("  ⏎ cycle", Style::default().fg(theme::FAINT)),
        ]));

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  PERKS — standing directives briefed on join",
            Style::default().fg(theme::DIM),
        )));
        for (i, perk) in loadout.perks.iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled("   ◆ ", Style::default().fg(theme::ACCENT)),
                Span::styled(perk.clone(), row_style(Row::Perk(i)).fg(theme::TEXT)),
                Span::styled("  ⏎ unequip", Style::default().fg(theme::FAINT)),
            ]));
        }
        match &self.adding {
            Some(buffer) => {
                let cursor = if (frame / 8).is_multiple_of(2) {
                    "▌"
                } else {
                    " "
                };
                lines.push(Line::from(vec![
                    Span::styled("   + ", Style::default().fg(theme::OK)),
                    Span::styled(buffer.clone(), Style::default().fg(theme::TEXT)),
                    Span::styled(cursor, Style::default().fg(theme::ACCENT)),
                    Span::styled("  ⏎ equip · esc cancel", Style::default().fg(theme::FAINT)),
                ]));
            }
            None => {
                lines.push(Line::from(Span::styled(
                    "   + equip new perk…",
                    row_style(Row::AddPerk).fg(theme::DIM),
                )));
            }
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  GEAR — MCP servers wired in at spawn",
            Style::default().fg(theme::DIM),
        )));
        for (i, gear) in loadout.gear.iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled("   ⬡ ", Style::default().fg(theme::CLAIMED)),
                Span::styled(gear.clone(), row_style(Row::Gear(i)).fg(theme::TEXT)),
                Span::styled("  ⏎ unequip", Style::default().fg(theme::FAINT)),
            ]));
        }
        let unequipped = self
            .mcp_available
            .iter()
            .filter(|g| !loadout.gear.contains(g))
            .count();
        lines.push(Line::from(Span::styled(
            format!("   + equip gear ({unequipped} available)"),
            row_style(Row::AddGear).fg(theme::DIM),
        )));

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  SUBAGENTS — specialists wired in at spawn (claude)",
            Style::default().fg(theme::DIM),
        )));
        for (i, sub) in loadout.subagents.iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled("   ✦ ", Style::default().fg(theme::ACCENT)),
                Span::styled(sub.clone(), row_style(Row::Subagent(i)).fg(theme::TEXT)),
                Span::styled("  ⏎ unequip", Style::default().fg(theme::FAINT)),
            ]));
        }
        let subs_unequipped = self
            .subagents_available
            .iter()
            .filter(|s| !loadout.subagents.contains(s))
            .count();
        lines.push(Line::from(Span::styled(
            format!("   + equip subagent ({subs_unequipped} available)"),
            row_style(Row::AddSubagent).fg(theme::DIM),
        )));

        // Stats footer.
        lines.push(Line::from(""));
        let total = missions + retries;
        let rate = if total > 0 {
            (missions as f64 / total as f64 * 100.0).round() as i64
        } else {
            100
        };
        let filled = (rate / 10).clamp(0, 10) as usize;
        let bar: String = "▓".repeat(filled) + &"░".repeat(10 - filled);
        lines.push(Line::from(vec![
            Span::styled("  PASS RATE ", Style::default().fg(theme::DIM)),
            Span::styled(bar, Style::default().fg(theme::OK)),
            Span::styled(format!(" {rate}%"), Style::default().fg(theme::TEXT)),
        ]));

        if let Some((at, msg)) = &self.flash {
            if at.elapsed().as_secs() < 3 {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!("  {msg}"),
                    Style::default().fg(theme::OK).add_modifier(Modifier::BOLD),
                )));
            }
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  ←/→ class · j/k row · ⏎ cycle/equip · s save · esc back",
            Style::default().fg(theme::FAINT),
        )));

        f.render_widget(Paragraph::new(Text::from(lines)), area);
    }
}

fn default_args_for(command: &str) -> Vec<String> {
    match command {
        "claude" => vec!["--dangerously-skip-permissions".to_string()],
        "gemini" => vec!["--yolo".to_string()],
        "codex" => vec!["--full-auto".to_string()],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_include_subagent_and_add_rows() {
        let mut l = Loadout::new("worker");
        l.subagents = vec!["code-architect".to_string()];
        let rows = Armory::rows(&l);
        assert!(rows.iter().any(|r| matches!(r, Row::Subagent(0))));
        assert!(rows.iter().any(|r| matches!(r, Row::AddSubagent)));
    }

    #[test]
    fn add_subagent_equips_next_available() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = Armory::open(tmp.path(), Some("worker"));
        a.subagents_available = vec!["code-architect".to_string(), "web-researcher".to_string()];
        a.loadout().subagents.clear();
        a.add_subagent();
        assert_eq!(a.loadout().subagents, vec!["code-architect".to_string()]);
    }
}
