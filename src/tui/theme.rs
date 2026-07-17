//! One restrained palette: deep neutrals, a single amber hero accent, and a
//! fixed color per role so every agent is recognizable at a glance.

use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Rgb(245, 158, 11); // amber — the drover's color
pub const DIM: Color = Color::Rgb(100, 116, 139);
pub const FAINT: Color = Color::Rgb(71, 85, 105);
pub const TEXT: Color = Color::Rgb(226, 232, 240);
pub const OK: Color = Color::Rgb(74, 222, 128);
pub const WARN: Color = Color::Rgb(251, 191, 36);
pub const DANGER: Color = Color::Rgb(248, 113, 113);

pub const ORCHESTRATOR: Color = Color::Rgb(245, 158, 11);
pub const REVIEWER: Color = Color::Rgb(232, 121, 249);
pub const DROVER: Color = Color::Rgb(74, 222, 128);
pub const WORKER_SHADES: &[Color] = &[
    Color::Rgb(34, 211, 238),
    Color::Rgb(96, 165, 250),
    Color::Rgb(45, 212, 191),
    Color::Rgb(125, 211, 252),
    Color::Rgb(56, 189, 248),
];

pub const QUEUED: Color = Color::Rgb(148, 163, 184);
pub const CLAIMED: Color = Color::Rgb(34, 211, 238);
pub const REVIEW: Color = Color::Rgb(232, 121, 249);
pub const DONE: Color = OK;

/// Stable role/agent color: fixed for the named roles, hashed shade for the rest.
pub fn agent_color(id: &str, role: &str) -> Color {
    match crate::roles::canonical_role(role) {
        "orchestrator" => ORCHESTRATOR,
        "reviewer" => REVIEWER,
        "drover" => DROVER,
        _ => {
            let mut hash: u32 = 2166136261;
            for b in id.bytes() {
                hash ^= b as u32;
                hash = hash.wrapping_mul(16777619);
            }
            WORKER_SHADES[(hash as usize) % WORKER_SHADES.len()]
        }
    }
}

pub fn status_color(status: &str) -> Color {
    match status {
        "queued" => QUEUED,
        "claimed" => CLAIMED,
        "review" => REVIEW,
        "done" => DONE,
        _ => FAINT,
    }
}

pub fn title(text: &str) -> ratatui::text::Span<'_> {
    ratatui::text::Span::styled(
        text,
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )
}

pub fn block(label: &str) -> ratatui::widgets::Block<'_> {
    use ratatui::widgets::{Block, BorderType, Borders};
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(FAINT))
        .title(title(label))
}

/// Braille shimmer used by the celebration banner.
pub const SHIMMER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Heartbeat pulse frames for active agents.
pub const PULSE: &[&str] = &["●", "●", "◉", "○", "◉"];
