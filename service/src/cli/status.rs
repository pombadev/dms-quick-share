use clap::ValueEnum;
use futures_util::StreamExt;
use serde_json::json;

use super::{say, state};
use crate::api::{QShareProxy, State};
use crate::daemon::notifications::describe;
use crate::engine::protocol::Direction;

#[derive(clap::Args)]
pub struct Args {
    /// Keep going, with a new line for every change
    #[arg(long, short)]
    follow: bool,
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    /// For a custom module in Waybar
    Waybar,
}

impl Format {
    fn apply(self, state: &State) -> String {
        match self {
            Self::Text => summary(state),
            Self::Json => serde_json::to_string(state).expect("the state is plain data"),
            Self::Waybar => {
                let percent = (state.progress * 100.0) as u32;
                let text = if state.active > 0 && percent > 0 { format!("{percent}%") } else { String::new() };
                let class = class(state);
                json!({"text": text, "alt": class, "class": class, "tooltip": tooltip(state), "percentage": percent})
                    .to_string()
            }
        }
    }
}

pub async fn run(service: &QShareProxy<'_>, args: Args) -> anyhow::Result<()> {
    let mut changes = service.receive_state_changed().await;
    let mut last = args.format.apply(&state(service).await?);
    say(&last);
    if !args.follow {
        return Ok(());
    }
    while let Some(change) = changes.next().await {
        let Ok(json) = change.get().await else { continue };
        let line = args.format.apply(&serde_json::from_str(&json)?);
        if line != last {
            say(&line);
            last = line;
        }
    }
    Ok(())
}

fn class(state: &State) -> &'static str {
    match state {
        _ if !state.problem.is_empty() => "problem",
        _ if !state.ready => "starting",
        _ if state.waiting > 0 => "asking",
        _ if state.active > 0 => "sharing",
        _ if state.receive_until > 0 => "receiving",
        _ if state.visible => "visible",
        _ => "hidden",
    }
}

fn summary(state: &State) -> String {
    match class(state) {
        "problem" => format!("Not running: {}", state.problem),
        "starting" => "Starting…".into(),
        "asking" => "Someone wants to share".into(),
        "sharing" => format!("Sharing… {:.0}%", (state.progress * 100.0).floor()),
        "receiving" => format!("Ready to receive as “{}”", state.name),
        "visible" => format!("Visible as “{}”", state.name),
        _ => "Hidden".into(),
    }
}

/// Waybar reads this as markup, and other devices choose their own names.
fn tooltip(state: &State) -> String {
    let mut lines = vec![summary(state)];
    for transfer in state.transfers.iter().filter(|it| !it.phase.is_final()) {
        let arrow = if transfer.direction == Direction::In { "←" } else { "→" };
        lines.push(format!("{arrow} {}: {}", transfer.device, describe(transfer)));
    }
    lines.join("\n").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
