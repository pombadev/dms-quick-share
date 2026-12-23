use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use futures_util::StreamExt;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::{Instant, sleep, timeout_at};

use super::connect::description;
use super::{say, state};
use crate::api::{Device, QShareProxy, State};
use crate::daemon::notifications::bytes;
use crate::engine::protocol::{Phase, Route, Via};

const SEARCH_TIME: Duration = Duration::from_secs(30);
/// More devices often follow right after the first
const MORE_DEVICES_TIME: Duration = Duration::from_secs(3);

#[derive(clap::Args)]
#[command(arg_required_else_help = true)]
pub struct Args {
    #[arg(required_unless_present = "text", conflicts_with = "text")]
    files: Vec<PathBuf>,
    #[arg(long)]
    text: Option<String>,
    /// The device's name. Asks when left out.
    #[arg(long)]
    to: Option<String>,
}

pub async fn run(service: &QShareProxy<'_>, args: Args) -> anyhow::Result<()> {
    let files = args.files.iter().map(|it| full_path(it)).collect::<anyhow::Result<Vec<_>>>()?;
    service.set_discovering(true).await?;
    let device = match args.to {
        Some(name) => find(service, &name).await?,
        None => choose(service).await?,
    };
    let sent = match &args.text {
        Some(text) => service.send_text(&device.id, text).await,
        None => service.send_files(&device.id, &files).await,
    };
    let id = sent.map_err(|e| anyhow::anyhow!(description(&e)))?;
    service.set_discovering(false).await?;
    follow(service, &id).await
}

fn full_path(file: &PathBuf) -> anyhow::Result<String> {
    let path = file.canonicalize().with_context(|| format!("Can't find {}", file.display()))?;
    path.into_os_string().into_string().map_err(|it| anyhow::anyhow!("{it:?} isn't readable text"))
}

/// Waits until `pick` finds something in the state.
async fn wait_for<T>(
    service: &QShareProxy<'_>,
    until: Instant,
    pick: impl Fn(State) -> Option<T>,
) -> anyhow::Result<Option<T>> {
    let mut changes = service.receive_state_changed().await;
    if let Some(found) = pick(state(service).await?) {
        return Ok(Some(found));
    }
    while let Ok(Some(change)) = timeout_at(until, changes.next()).await {
        if let Some(found) = pick(serde_json::from_str(&change.get().await?)?) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

async fn find(service: &QShareProxy<'_>, wanted: &str) -> anyhow::Result<Device> {
    let is_wanted = |it: &Device| it.id == wanted || it.name.to_lowercase() == wanted.to_lowercase();
    let found = wait_for(service, Instant::now() + SEARCH_TIME, |state| {
        state.devices.into_iter().find(is_wanted)
    });
    found.await?.with_context(|| format!("Couldn't find “{wanted}”. Is Quick Share open on it?"))
}

async fn choose(service: &QShareProxy<'_>) -> anyhow::Result<Device> {
    if !std::io::stdin().is_terminal() {
        bail!("Say which device with --to");
    }
    eprintln!("Looking for devices…");
    let any = |state: State| (!state.devices.is_empty()).then_some(());
    if wait_for(service, Instant::now() + SEARCH_TIME, any).await?.is_none() {
        bail!("Found no devices. Is Quick Share open on the other device?");
    }
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        sleep(MORE_DEVICES_TIME).await;
        let mut devices = state(service).await?.devices;
        for (i, device) in devices.iter().enumerate() {
            eprintln!("{}. {}", i + 1, label(device));
        }
        eprint!("Send to (number, or Enter to look again): ");
        std::io::stderr().flush()?;
        let Some(answer) = lines.next_line().await? else { bail!("No device chosen") };
        match answer.trim().parse::<usize>() {
            Ok(number) if (1..=devices.len()).contains(&number) => return Ok(devices.swap_remove(number - 1)),
            _ => continue,
        }
    }
}

fn label(device: &Device) -> String {
    match device.via {
        Via::Network => device.name.clone(),
        Via::Bluetooth => format!("{} (over Bluetooth)", device.name),
    }
}

pub async fn list_devices(service: &QShareProxy<'_>, seconds: u64) -> anyhow::Result<()> {
    service.set_discovering(true).await?;
    sleep(Duration::from_secs(seconds)).await;
    for device in state(service).await?.devices {
        say(&label(&device));
    }
    Ok(())
}

async fn follow(service: &QShareProxy<'_>, id: &str) -> anyhow::Result<()> {
    let mut last = String::new();
    let mut show = |line: String| {
        if line != last {
            eprintln!("{line}");
            last = line;
        }
    };
    let mut changes = service.receive_state_changed().await;
    let mut current = state(service).await?;
    let mut was_seen = false;
    loop {
        match current.transfers.iter().find(|it| it.id == id) {
            Some(transfer) => {
                was_seen = true;
                match transfer.phase {
                    Phase::Packing => show("Zipping…".into()),
                    Phase::Connecting => show(format!("Connecting to {}…", transfer.device)),
                    Phase::Waiting => {
                        show(format!("Waiting for {} to accept. PIN {}", transfer.device, transfer.pin));
                    }
                    Phase::Active => match transfer.route {
                        Route::AskingForNetwork
                        | Route::JoiningNetwork
                        | Route::JoiningSlowNetwork
                        | Route::MakingNetwork => {
                            show("Switching to its Wi-Fi…".into());
                        }
                        _ => {
                            let tenths = (transfer.done * 10).checked_div(transfer.total).unwrap_or(0);
                            show(format!("{}% of {}", tenths * 10, bytes(transfer.total)));
                        }
                    },
                    Phase::Finished => {
                        show("Sent".into());
                        return Ok(());
                    }
                    Phase::Rejected => bail!("{} declined", transfer.device),
                    Phase::Cancelled => bail!("Cancelled"),
                    Phase::Failed => bail!("Couldn't send to {}", transfer.device),
                }
            }
            None if was_seen => bail!("The transfer was taken off the list"),
            None => {}
        }
        tokio::select! {
            change = changes.next() => {
                let change = change.context("The service stopped")?;
                current = serde_json::from_str(&change.get().await?)?;
            }
            _ = tokio::signal::ctrl_c() => {
                service.cancel(id).await?;
            }
        }
    }
}
