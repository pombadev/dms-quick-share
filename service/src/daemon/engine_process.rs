use std::process::Stdio;

use anyhow::Context;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::mpsc;

use super::Input;
use crate::engine::protocol;

pub const ENGINE_ARGUMENT: &str = "engine";

pub struct Engine {
    pub args: Vec<String>,
    /// Closing it tells the engine to exit
    stdin: Option<ChildStdin>,
}

impl Engine {
    pub fn start(args: Vec<String>, visible: bool, inputs: mpsc::UnboundedSender<Input>) -> anyhow::Result<Self> {
        let mut command = Command::new("/proc/self/exe");
        command.arg(ENGINE_ARGUMENT).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped());
        if !visible {
            command.arg("--hidden");
        }
        let mut child = command.spawn().context("Couldn't start the engine")?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout is piped");
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str(&line) {
                    Ok(event) => drop(inputs.send(Input::Engine(event))),
                    Err(e) => log::warn!("unreadable engine output: {e}"),
                }
            }
            let status = match child.wait().await {
                Ok(status) => status.to_string(),
                Err(e) => e.to_string(),
            };
            let _ = inputs.send(Input::EngineExited(status));
        });
        Ok(Self { args, stdin })
    }

    pub async fn send(&mut self, command: &protocol::Command) {
        let Some(stdin) = &mut self.stdin else { return };
        let line = serde_json::to_string(command).expect("commands are plain data") + "\n";
        if let Err(e) = stdin.write_all(line.as_bytes()).await {
            log::warn!("the engine isn't listening: {e}");
        }
    }

    pub fn stop(&mut self) {
        self.stdin = None;
    }

    pub fn is_stopping(&self) -> bool {
        self.stdin.is_none()
    }
}
