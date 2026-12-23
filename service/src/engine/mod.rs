//! Does the transfers, in a process of its own so a crash can't take the service down.
//!
//! Reads one JSON command per line on stdin and writes one JSON event per line on stdout.
//! Exits when stdin closes, so it never outlives the service that started it.

mod devices;
mod neighbours;
mod packing;
pub mod protocol;
pub mod service;
mod speed;

use std::path::PathBuf;

use anyhow::{Context, bail};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use protocol::{Command, Event};
use service::{Config, Service};

const USAGE: &str = "qshare engine --dir PATH [--name NAME] [--port PORT] [--hidden] [--no-bluetooth] [--interface NAME]...";

fn parse_args(mut args: impl Iterator<Item = String>) -> anyhow::Result<Config> {
    let mut config = Config {
        name: None,
        port: 0,
        download_dir: PathBuf::new(),
        visible: true,
        use_bluetooth: true,
        interfaces: vec![],
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--dir" => config.download_dir = value()?.into(),
            "--name" => config.name = Some(value()?).filter(|it| !it.trim().is_empty()),
            "--port" => config.port = value()?.parse().context("--port must be 0-65535")?,
            "--hidden" => config.visible = false,
            "--interface" => config.interfaces.push(value()?),
            "--no-bluetooth" => config.use_bluetooth = false,
            _ => bail!("Unknown argument {arg}\n{USAGE}"),
        }
    }
    if !config.download_dir.is_absolute() {
        bail!("--dir must be an absolute path\n{USAGE}");
    }
    Ok(config)
}

pub async fn run(args: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let config = parse_args(args)?;

    let (events, mut event_queue) = mpsc::unbounded_channel::<Event>();
    let printer = tokio::spawn(async move {
        while let Some(event) = event_queue.recv().await {
            event.print();
        }
    });

    let mut service = match Service::start(config, events.clone()).await {
        Ok(service) => service,
        Err(e) => {
            Event::Fatal { message: format!("{e:#}") }.print();
            std::process::exit(1);
        }
    };

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = terminate.recv() => break,
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let result = match serde_json::from_str::<Command>(&line) {
                    Ok(command) => service.handle(command).await,
                    Err(e) => Err(anyhow::anyhow!("Bad command: {e}")),
                };
                if let Err(e) = result {
                    let _ = events.send(Event::Error { message: format!("{e:#}") });
                }
            }
        }
    }

    service.stop().await;
    printer.abort();
    // tokio's stdin reader sits in a blocking read that would keep the runtime alive after a signal.
    std::process::exit(0);
}
