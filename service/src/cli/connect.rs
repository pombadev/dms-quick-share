//! For shells that can run a program but can't talk D-Bus.
//!
//! Prints `{"event":"state",…}` on every change, and `{"event":"message",…}`, `{"event":"error",…}`
//! and `{"event":"stopped"}` as they happen. Reads one `api::Request` per line.

use anyhow::Context;
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;
use zbus::Connection;
use zbus::fdo::PropertiesProxy;

use super::say;
use crate::api::{BUS_INTERFACE, BUS_NAME, BUS_PATH, QShareProxy, Request};

pub async fn run() -> anyhow::Result<()> {
    let connection = Connection::session().await.context("Couldn't reach the session bus")?;
    let service = QShareProxy::new(&connection).await?;
    let properties = PropertiesProxy::builder(&connection).destination(BUS_NAME).path(BUS_PATH).build().await?;
    let mut owners = service.inner().receive_owner_changed().await?;
    let mut changes = service.receive_state_changed().await;
    let mut messages = service.receive_message_posted().await?;
    match service.state().await {
        Ok(state) => print("state", &state),
        Err(e) => say(&json!({"event": "stopped", "text": e.to_string()}).to_string()),
    }

    let mut requests = lines_from_stdin();
    // A restarted service doesn't know who was looking for devices or showing messages
    let mut is_discovering = false;
    let mut shows_messages = false;
    let mut was_stopped = false;
    loop {
        tokio::select! {
            Some(change) = changes.next() => {
                if let Ok(state) = change.get().await {
                    print("state", &state);
                }
            }
            Some(message) = messages.next() => {
                if let Ok(args) = message.args() {
                    print("message", args.message());
                }
            }
            () = connection.closed() => {
                eprintln!("The session bus is gone");
                // Returning would wait for the unfinished read of stdin
                std::process::exit(1);
            }
            Some(owner) = owners.next() => {
                if owner.is_none() {
                    was_stopped = true;
                    say(&json!({"event": "stopped", "text": ""}).to_string());
                } else if std::mem::take(&mut was_stopped) {
                    let _ = service.set_discovering(is_discovering).await;
                    let _ = service.shows_messages(shows_messages).await;
                    // Its first changes may have come before its name was known here
                    if let Ok(state) = fresh_state(&properties).await {
                        print("state", &state);
                    }
                }
            }
            line = requests.recv() => {
                let Some(line) = line else { return Ok(()) };
                let result = match serde_json::from_str::<Request>(&line) {
                    Ok(Request::History) => service.history().await.map_err(|e| description(&e)).map(|entries| {
                        print("history", &format!("{{\"entries\":{entries}}}"));
                    }),
                    Ok(request) => {
                        match &request {
                            Request::SetDiscovering { value } => is_discovering = *value,
                            Request::ShowsMessages { value } => shows_messages = *value,
                            _ => {}
                        }
                        service.request(request).await.map_err(|e| description(&e))
                    }
                    Err(e) => Err(format!("Bad request: {e}")),
                };
                if let Err(text) = result {
                    say(&json!({"event": "error", "text": text}).to_string());
                }
            }
        }
    }
}

async fn fresh_state(properties: &PropertiesProxy<'_>) -> anyhow::Result<String> {
    let state = properties.get(BUS_INTERFACE.try_into()?, "State").await?;
    Ok(state.try_into()?)
}

/// tokio's stdin can't be cancelled, so it gets a task of its own.
fn lines_from_stdin() -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel(16);
    tokio::spawn(async move {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if !line.trim().is_empty() && sender.send(line).await.is_err() {
                return;
            }
        }
    });
    receiver
}

fn print(event: &str, json: &str) {
    if let Ok(Value::Object(mut fields)) = serde_json::from_str(json) {
        fields.insert("event".into(), event.into());
        say(&Value::Object(fields).to_string());
    }
}

/// Without the D-Bus error name
pub fn description(error: &zbus::fdo::Error) -> String {
    use zbus::DBusError;
    error.description().map_or_else(|| error.to_string(), str::to_owned)
}
