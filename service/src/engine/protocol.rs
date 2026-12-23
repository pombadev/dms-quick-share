use std::io::Write;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    SetVisible { value: bool },
    Discover { value: bool },
    SendFiles {
        /// Picked by the engine when missing
        #[serde(default)]
        id: Option<String>,
        device: String,
        name: String,
        files: Vec<String>,
    },
    SendText {
        #[serde(default)]
        id: Option<String>,
        device: String,
        name: String,
        text: String,
    },
    Accept { id: String },
    Reject { id: String },
    Cancel { id: String },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Ready { name: String, port: u32 },
    Device { id: String, name: String, kind: DeviceKind, via: Via },
    DeviceGone { id: String },
    Transfer(Transfer),
    /// A transfer is using this computer's Wi-Fi for another network
    Wifi { state: WifiState, device: String },
    Error { message: String },
    /// The helper is about to exit
    Fatal { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Network,
    Bluetooth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WifiState {
    Away,
    Returning,
    Back,
    /// Couldn't return to the network it was on before
    Stuck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Unknown,
    Phone,
    Tablet,
    Laptop,
}

/// How the data gets across
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Network,
    Bluetooth,
    AskingForNetwork,
    JoiningNetwork,
    JoiningSlowNetwork,
    /// This computer makes a network for the other device to join
    MakingNetwork,
    /// A network that is only there for this transfer
    OwnNetwork,
    /// Files over Bluetooth, because no network could be used
    BluetoothOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Putting folders in zip files, which is what `done` and `total` are about until it's over
    Packing,
    Connecting,
    /// Waiting for a person to accept: here when receiving, on the other device when sending
    Waiting,
    Active,
    Finished,
    Rejected,
    Cancelled,
    Failed,
}

impl Phase {
    pub fn is_final(self) -> bool {
        matches!(self, Self::Finished | Self::Rejected | Self::Cancelled | Self::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    Files,
    Text,
    Url,
    Wifi,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: String,
    pub direction: Direction,
    pub phase: Phase,
    pub route: Route,
    pub device: String,
    pub device_kind: DeviceKind,
    pub pin: String,
    pub content: Content,
    /// File names while waiting, full paths once saved; full paths when sending, where folders end with a slash
    pub files: Vec<String>,
    /// Preview until the transfer finishes, then the full text or Wi-Fi password
    pub text: String,
    /// Wi-Fi network name
    pub ssid: String,
    pub total: u64,
    pub done: u64,
    /// Bytes per second, 0 until it's known
    #[serde(default)]
    pub speed: u64,
    /// The sender's network card, only known when it's on the same network. Names can be faked by
    /// anyone, so this is what "always accept" goes by.
    #[serde(default)]
    pub hardware: String,
}

impl Event {
    pub fn print(&self) {
        let line = serde_json::to_string(self).expect("events are plain data");
        let mut stdout = std::io::stdout().lock();
        if writeln!(stdout, "{line}").and_then(|_| stdout.flush()).is_err() {
            std::process::exit(0);
        }
    }
}
