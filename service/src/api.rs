//! What the service and everything that talks to it share.

use serde::{Deserialize, Serialize};
use zbus::proxy;

use crate::engine::protocol::{DeviceKind, Transfer, Via, WifiState};

pub const BUS_NAME: &str = "io.github.pombadev.QShare";
pub const BUS_PATH: &str = "/io/github/pombadev/QShare";
pub const BUS_INTERFACE: &str = "io.github.pombadev.QShare1";

/// Everything a front end needs to draw itself
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub ready: bool,
    /// Why it isn't running, or empty
    pub problem: String,
    /// The name other devices see
    pub name: String,
    pub port: u32,
    /// Whether others can find this computer right now
    pub visible: bool,
    /// When receive mode ends, in seconds since 1970. 0 when it's off.
    pub receive_until: u64,
    /// Set while a transfer uses this computer's Wi-Fi for another network
    pub wifi: Option<BorrowedWifi>,
    /// Requests waiting for an answer here
    pub waiting: usize,
    /// Transfers under way, including those waiting for the other device
    pub active: usize,
    /// 0 to 1, over all active transfers
    pub progress: f64,
    /// Newest first
    pub transfers: Vec<Transfer>,
    /// Only filled while someone is looking for devices
    pub devices: Vec<Device>,
    pub settings: Settings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BorrowedWifi {
    pub state: WifiState,
    pub device: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub via: Via,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub visible: bool,
    /// Empty for the host name
    pub name: String,
    /// Empty for the Downloads folder
    pub download_dir: String,
    pub port: u16,
    pub bluetooth: bool,
    pub notifications: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            visible: true,
            name: String::new(),
            download_dir: String::new(),
            port: 9300,
            bluetooth: true,
            notifications: true,
        }
    }
}

/// A short note that is worth showing once
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub kind: MessageKind,
    pub device: String,
    /// In English, for those who don't translate `kind` themselves
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Sent,
    Declined,
    SendFailed,
    ReceiveFailed,
    WifiAway,
    WifiBack,
    WifiStuck,
    Error,
}

impl MessageKind {
    pub fn is_problem(self) -> bool {
        matches!(self, Self::SendFailed | Self::ReceiveFailed | Self::WifiStuck | Self::Error)
    }
}

/// What can be asked of the service. `qshare connect` reads these as JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    SendFiles { device: String, files: Vec<String> },
    SendText { device: String, text: String },
    Accept { id: String },
    Reject { id: String },
    Cancel { id: String },
    /// Take a finished transfer off the list
    Remove { id: String },
    ClearFinished,
    SetReceiving { value: bool },
    /// Look for devices for as long as the asking program runs, or until it says otherwise
    SetDiscovering { value: bool },
    /// The asking program shows messages itself, so they needn't be sent as notifications
    ShowsMessages { value: bool },
    ChangeSettings { settings: serde_json::Value },
    Retry,
}

#[proxy(
    interface = "io.github.pombadev.QShare1",
    default_service = "io.github.pombadev.QShare",
    default_path = "/io/github/pombadev/QShare"
)]
pub trait QShare {
    fn send_files(&self, device: &str, files: &[String]) -> zbus::fdo::Result<String>;
    fn send_text(&self, device: &str, text: &str) -> zbus::fdo::Result<String>;
    fn accept(&self, id: &str) -> zbus::fdo::Result<()>;
    fn reject(&self, id: &str) -> zbus::fdo::Result<()>;
    fn cancel(&self, id: &str) -> zbus::fdo::Result<()>;
    fn remove(&self, id: &str) -> zbus::fdo::Result<()>;
    fn clear_finished(&self) -> zbus::fdo::Result<()>;
    fn set_receiving(&self, value: bool) -> zbus::fdo::Result<()>;
    fn set_discovering(&self, value: bool) -> zbus::fdo::Result<()>;
    fn shows_messages(&self, value: bool) -> zbus::fdo::Result<()>;
    fn change_settings(&self, settings: &str) -> zbus::fdo::Result<()>;
    fn retry(&self) -> zbus::fdo::Result<()>;

    #[zbus(property)]
    fn state(&self) -> zbus::fdo::Result<String>;

    #[zbus(signal)]
    fn message_posted(&self, message: &str) -> zbus::fdo::Result<()>;
}

impl QShareProxy<'_> {
    pub async fn request(&self, request: Request) -> zbus::fdo::Result<()> {
        match request {
            Request::SendFiles { device, files } => self.send_files(&device, &files).await.map(drop),
            Request::SendText { device, text } => self.send_text(&device, &text).await.map(drop),
            Request::Accept { id } => self.accept(&id).await,
            Request::Reject { id } => self.reject(&id).await,
            Request::Cancel { id } => self.cancel(&id).await,
            Request::Remove { id } => self.remove(&id).await,
            Request::ClearFinished => self.clear_finished().await,
            Request::SetReceiving { value } => self.set_receiving(value).await,
            Request::SetDiscovering { value } => self.set_discovering(value).await,
            Request::ShowsMessages { value } => self.shows_messages(value).await,
            Request::ChangeSettings { settings } => self.change_settings(&settings.to_string()).await,
            Request::Retry => self.retry().await,
        }
    }
}
