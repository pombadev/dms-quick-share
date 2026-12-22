mod connect;
mod send;
mod status;

use std::io::Write;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use zbus::Connection;

use crate::api::{HistoryEntry, QShareProxy, State};
use crate::daemon;
use crate::engine::protocol::{Content, Direction, Phase, Transfer};

/// Send and receive files, links and text with Android phones and other Quick Share devices.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Send files or text
    Send(send::Args),
    /// List nearby devices
    Devices {
        /// How long to look for them
        #[arg(long, default_value_t = 8)]
        seconds: u64,
    },
    /// Be visible for ten minutes
    Receive {
        #[arg(value_enum, default_value_t = Switch::On)]
        value: Switch,
    },
    /// Let nearby devices find this computer
    Visible { value: Switch },
    /// Accept a request
    Accept {
        /// Only needed when there are several
        id: Option<String>,
        /// Accept later requests from this device too
        #[arg(long)]
        always: bool,
    },
    /// Show past transfers
    History {
        /// Forget all of them
        #[arg(long)]
        clear: bool,
        #[arg(long, conflicts_with = "clear")]
        json: bool,
    },
    /// Decline a request
    Decline { id: Option<String> },
    /// Stop a transfer
    Cancel { id: Option<String> },
    /// Show what's going on
    Status(status::Args),
    /// Show or change settings
    Settings {
        #[arg(requires = "value")]
        name: Option<String>,
        value: Option<String>,
    },
    /// Try again after a problem
    Retry,
    /// Exchange JSON lines with the service, for shell plugins
    Connect,
    /// Run the background service
    Daemon,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
    Toggle,
}

impl Switch {
    fn apply(self, current: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !current,
        }
    }
}

pub async fn run() -> anyhow::Result<()> {
    let command = Cli::parse().command;
    match command {
        Command::Daemon => return daemon::run().await,
        Command::Connect => return connect::run().await,
        _ => {}
    }
    let service = service(&Connection::session().await.context("Couldn't reach the session bus")?).await?;
    match command {
        Command::Send(args) => send::run(&service, args).await?,
        Command::Devices { seconds } => send::list_devices(&service, seconds).await?,
        Command::Receive { value } => {
            let on = value.apply(state(&service).await?.receive_until > 0);
            service.set_receiving(on).await?;
            say(if on { "Visible for ten minutes" } else { "Receive mode is off" });
        }
        Command::Visible { value } => {
            let on = value.apply(state(&service).await?.settings.visible);
            service.change_settings(&json!({"visible": on}).to_string()).await?;
            say(if on { "Visible" } else { "Hidden" });
        }
        Command::Accept { id, always } => {
            let id = pick(&service, id, is_request).await?;
            if always { service.always_accept(&id).await? } else { service.accept(&id).await? }
        }
        Command::History { clear: true, .. } => service.clear_history().await?,
        Command::History { json: true, .. } => say(&service.history().await?),
        Command::History { .. } => {
            for entry in serde_json::from_str::<Vec<HistoryEntry>>(&service.history().await?)? {
                say(&history_line(&entry));
            }
        }
        Command::Decline { id } => service.reject(&pick(&service, id, is_request).await?).await?,
        Command::Cancel { id } => service.cancel(&pick(&service, id, |it| !it.phase.is_final()).await?).await?,
        Command::Status(args) => status::run(&service, args).await?,
        Command::Settings { name: Some(name), value: Some(value) } => {
            service.change_settings(&json!({name: setting_value(&value)}).to_string()).await?;
        }
        Command::Settings { .. } => {
            say(&serde_json::to_string_pretty(&state(&service).await?.settings)?);
        }
        Command::Retry => service.retry().await?,
        Command::Connect | Command::Daemon => unreachable!("handled above"),
    }
    Ok(())
}

async fn service(connection: &Connection) -> anyhow::Result<QShareProxy<'static>> {
    let service = QShareProxy::new(connection).await?;
    // Starts it if needed
    service.state().await.context("The qshare service isn't running and couldn't be started")?;
    Ok(service)
}

async fn state(service: &QShareProxy<'_>) -> anyhow::Result<State> {
    Ok(serde_json::from_str(&service.state().await?)?)
}

fn is_request(transfer: &Transfer) -> bool {
    transfer.direction == Direction::In && transfer.phase == Phase::Waiting
}

async fn pick(
    service: &QShareProxy<'_>,
    id: Option<String>,
    fits: impl Fn(&Transfer) -> bool,
) -> anyhow::Result<String> {
    if let Some(id) = id {
        return Ok(id);
    }
    let state = state(service).await?;
    let fitting: Vec<_> = state.transfers.iter().filter(|it| fits(it)).collect();
    match fitting[..] {
        [] => bail!("There's nothing to choose from"),
        [only] => Ok(only.id.clone()),
        _ => {
            let list: Vec<_> = fitting.iter().map(|it| format!("  {}  {}", it.id, it.device)).collect();
            bail!("Say which one:\n{}", list.join("\n"))
        }
    }
}

/// `true`, `false` and numbers count as such; anything else is text.
fn setting_value(text: &str) -> Value {
    match text {
        "on" => json!(true),
        "off" => json!(false),
        _ => serde_json::from_str(text).ok().filter(|it: &Value| !it.is_string()).unwrap_or(json!(text)),
    }
}

fn history_line(entry: &HistoryEntry) -> String {
    let what = match entry.content {
        Content::Files => entry.files.join(", "),
        Content::Wifi => format!("Wi-Fi network {}", entry.ssid),
        Content::Text | Content::Url => entry.text.split_whitespace().collect::<Vec<_>>().join(" "),
    };
    let end = match (entry.direction, entry.phase) {
        (Direction::In, Phase::Finished) => "received from",
        (Direction::Out, Phase::Finished) => "sent to",
        (_, Phase::Rejected) => "declined by",
        (_, Phase::Cancelled) => "cancelled with",
        _ => "failed with",
    };
    let time = chrono::DateTime::from_timestamp(entry.time as i64, 0).unwrap_or_default();
    format!("{}  {end} {}: {what}", time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"), entry.device)
}

/// Ends quietly when nobody reads the output any more.
fn say(line: &str) {
    if writeln!(std::io::stdout(), "{line}").is_err() {
        std::process::exit(0);
    }
}
