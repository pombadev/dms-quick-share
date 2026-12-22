use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::timeout;
use zbus::{Connection, Variant, proxy};

use super::Input;
use crate::api::{Message, Request};
use crate::engine::protocol::{Content, Transfer};

const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PREVIEW: usize = 200;

#[proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;
}

#[derive(Debug, Clone)]
pub enum Topic {
    Request(String),
    Received(Transfer),
}

struct Note {
    topic: Option<Topic>,
    summary: String,
    body: String,
    actions: Vec<&'static str>,
    urgency: u8,
}

pub struct Notifier {
    proxy: NotificationsProxy<'static>,
    inputs: mpsc::UnboundedSender<Input>,
    shown: HashMap<u32, Topic>,
    /// Notifications whose number isn't known yet
    on_their_way: usize,
    /// Buttons pressed on what may be one of those
    early_actions: HashMap<u32, String>,
}

impl Notifier {
    pub async fn new(connection: &Connection, inputs: mpsc::UnboundedSender<Input>) -> zbus::Result<Self> {
        let proxy = NotificationsProxy::new(connection).await?;
        // One stream for both, because a press usually closes the notification and has to be seen first
        let mut signals = proxy.inner().receive_all_signals().await?;
        let events = inputs.clone();
        tokio::spawn(async move {
            while let Some(signal) = signals.next().await {
                let body = signal.body();
                let input = match signal.header().member().map(|it| it.as_str()) {
                    Some("ActionInvoked") => body.deserialize().map(|(id, action)| Input::NotificationAction(id, action)),
                    Some("NotificationClosed") => body.deserialize().map(|(id, _): (u32, u32)| Input::NotificationClosed(id)),
                    _ => continue,
                };
                if let Ok(input) = input {
                    let _ = events.send(input);
                }
            }
        });
        Ok(Self { proxy, inputs, shown: HashMap::new(), on_their_way: 0, early_actions: HashMap::new() })
    }

    pub fn ask(&mut self, transfer: &Transfer) {
        self.show(Note {
            topic: Some(Topic::Request(transfer.id.clone())),
            summary: format!("{} wants to share", transfer.device),
            body: format!("{}\nPIN {}", describe(transfer), transfer.pin),
            actions: vec!["accept", "Accept", "decline", "Decline"],
            urgency: 2,
        });
    }

    pub fn received(&mut self, transfer: &Transfer) {
        let is_text = matches!(transfer.content, Content::Text | Content::Url);
        let mut actions = match transfer.content {
            Content::Files => vec!["folder", "Show in folder"],
            _ => vec!["copy", "Copy"],
        };
        if transfer.content == Content::Url {
            actions.splice(0..0, ["link", "Open link"]);
        }
        self.show(Note {
            topic: Some(Topic::Received(transfer.clone())),
            summary: format!("Received from {}", transfer.device),
            body: if is_text {
                transfer.text.chars().take(MAX_PREVIEW).collect()
            } else {
                describe(transfer)
            },
            actions,
            urgency: 1,
        });
    }

    pub fn say(&mut self, message: &Message) {
        self.show(Note {
            topic: None,
            summary: message.text.clone(),
            body: String::new(),
            actions: vec![],
            urgency: if message.kind.is_problem() { 2 } else { 0 },
        });
    }

    /// Runs on its own, because a notification server may be slow or missing.
    fn show(&mut self, note: Note) {
        self.on_their_way += 1;
        let (proxy, inputs) = (self.proxy.clone(), self.inputs.clone());
        tokio::spawn(async move {
            let body = escape_markup(&note.body);
            let hints = HashMap::from([("urgency", Variant::new(note.urgency))]);
            let shown = proxy.notify(
                "Quick Share",
                0,
                "network-wireless",
                &note.summary,
                &body,
                &note.actions,
                hints,
                -1,
            );
            let id = match timeout(ANSWER_TIMEOUT, shown).await {
                Ok(Ok(id)) => Some(id),
                Ok(Err(e)) => {
                    log::warn!("couldn't show a notification: {e}");
                    None
                }
                Err(_) => {
                    log::warn!("the notification server doesn't answer");
                    None
                }
            };
            let _ = inputs.send(Input::NotificationShown(id.zip(note.topic)));
        });
    }

    /// Returns the button that was pressed before this was known, if any.
    pub fn shown(&mut self, note: Option<(u32, Topic)>) -> Option<(u32, String)> {
        self.on_their_way -= 1;
        let early = note.and_then(|(id, topic)| {
            self.shown.insert(id, topic);
            self.early_actions.remove_entry(&id)
        });
        if self.on_their_way == 0 {
            self.early_actions.clear();
        }
        early
    }

    pub fn closed(&mut self, id: u32) {
        self.shown.remove(&id);
    }

    pub fn answered(&mut self, transfer_id: &str) {
        let is_it = |topic: &Topic| matches!(topic, Topic::Request(id) if id == transfer_id);
        let ids: Vec<u32> = self.shown.iter().filter(|(_, it)| is_it(it)).map(|(id, _)| *id).collect();
        for id in ids {
            self.shown.remove(&id);
            let proxy = self.proxy.clone();
            tokio::spawn(async move { timeout(ANSWER_TIMEOUT, proxy.close_notification(id)).await });
        }
    }

    /// Does what the chosen button says, or returns the request that it stands for.
    pub fn act(&mut self, id: u32, action: &str) -> Option<Request> {
        let Some(topic) = self.shown.get(&id) else {
            if self.on_their_way > 0 {
                self.early_actions.insert(id, action.into());
            }
            return None;
        };
        match (topic, action) {
            (Topic::Request(id), "accept") => return Some(Request::Accept { id: id.clone() }),
            (Topic::Request(id), "decline") => return Some(Request::Reject { id: id.clone() }),
            (Topic::Received(transfer), "folder") => {
                let file = transfer.files.first()?;
                open(std::path::Path::new(file).parent()?.as_os_str());
            }
            (Topic::Received(transfer), "link") => open(transfer.text.as_ref()),
            (Topic::Received(transfer), "copy") => copy(transfer.text.clone()),
            _ => {}
        }
        None
    }
}

fn open(target: &std::ffi::OsStr) {
    match Command::new("xdg-open").arg(target).stdin(Stdio::null()).spawn() {
        Ok(mut child) => drop(tokio::spawn(async move { child.wait().await })),
        Err(e) => log::warn!("xdg-open: {e}"),
    }
}

fn copy(text: String) {
    tokio::spawn(async move {
        for command in [&["wl-copy"][..], &["xclip", "-selection", "clipboard"]] {
            if pipe_to(command, &text).await.is_ok_and(|it| it.success()) {
                return;
            }
        }
        log::warn!("Copying needs wl-copy or xclip");
    });
}

async fn pipe_to(command: &[&str], text: &str) -> std::io::Result<std::process::ExitStatus> {
    let mut child = Command::new(command[0]).args(&command[1..]).stdin(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin.write_all(text.as_bytes()).await?;
    drop(stdin);
    child.wait().await
}

pub fn describe(transfer: &Transfer) -> String {
    let what = match transfer.content {
        Content::Text => return "Text".into(),
        Content::Url => return "Link".into(),
        Content::Wifi => return format!("Wi-Fi network {}", transfer.ssid),
        Content::Files => match &transfer.files[..] {
            [file] => file.rsplit('/').next().unwrap_or(file).to_owned(),
            files => format!("{} files", files.len()),
        },
    };
    if transfer.total > 0 { format!("{what} · {}", bytes(transfer.total)) } else { what }
}

pub fn bytes(count: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (count as f64, 0);
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let decimals = if unit == 0 || value >= 100.0 { 0 } else { 1 };
    format!("{value:.decimals$} {}", UNITS[unit])
}

fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_well() {
        let sizes = [0, 999, 1000, 40_000_000, 999_000_000, 3_200_000_000].map(bytes);
        assert_eq!(sizes, ["0 B", "999 B", "1.0 KB", "40.0 MB", "999 MB", "3.2 GB"]);
    }
}
