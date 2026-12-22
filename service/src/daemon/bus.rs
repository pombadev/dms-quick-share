use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot};
use zbus::fdo::RequestNameFlags;
use zbus::message::Header;
use zbus::object_server::{InterfaceRef, SignalEmitter};
use zbus::{Connection, connection, fdo, interface};

use super::Input;
use crate::api::{BUS_NAME, BUS_PATH, Message, Request};

/// The id of the new transfer or the history, if that's what the request was about
pub type Answer = Result<String, String>;

struct Api {
    state: Arc<Mutex<String>>,
    inputs: mpsc::UnboundedSender<Input>,
}

impl Api {
    async fn ask(&self, header: Header<'_>, request: Request) -> fdo::Result<String> {
        let sender = header.sender().map(ToString::to_string).unwrap_or_default();
        let (reply, answer) = oneshot::channel();
        let stopping = || fdo::Error::Failed("The service is stopping".into());
        self.inputs.send(Input::Request { sender, request, reply }).map_err(|_| stopping())?;
        answer.await.map_err(|_| stopping())?.map_err(fdo::Error::Failed)
    }
}

/// In order, so that a program's requests aren't handled in a different order than it made them.
#[interface(name = "io.github.pombadev.QShare1", spawn = false)]
impl Api {
    async fn send_files(&self, #[zbus(header)] header: Header<'_>, device: String, files: Vec<String>) -> fdo::Result<String> {
        self.ask(header, Request::SendFiles { device, files }).await
    }

    async fn send_text(&self, #[zbus(header)] header: Header<'_>, device: String, text: String) -> fdo::Result<String> {
        self.ask(header, Request::SendText { device, text }).await
    }

    async fn accept(&self, #[zbus(header)] header: Header<'_>, id: String) -> fdo::Result<()> {
        self.ask(header, Request::Accept { id }).await.map(drop)
    }

    /// Accepts this request and later ones from the same device.
    async fn always_accept(&self, #[zbus(header)] header: Header<'_>, id: String) -> fdo::Result<()> {
        self.ask(header, Request::AlwaysAccept { id }).await.map(drop)
    }

    async fn reject(&self, #[zbus(header)] header: Header<'_>, id: String) -> fdo::Result<()> {
        self.ask(header, Request::Reject { id }).await.map(drop)
    }

    async fn cancel(&self, #[zbus(header)] header: Header<'_>, id: String) -> fdo::Result<()> {
        self.ask(header, Request::Cancel { id }).await.map(drop)
    }

    /// Takes a finished transfer off the list.
    async fn remove(&self, #[zbus(header)] header: Header<'_>, id: String) -> fdo::Result<()> {
        self.ask(header, Request::Remove { id }).await.map(drop)
    }

    async fn clear_finished(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.ask(header, Request::ClearFinished).await.map(drop)
    }

    /// Makes this computer visible for ten minutes.
    async fn set_receiving(&self, #[zbus(header)] header: Header<'_>, value: bool) -> fdo::Result<()> {
        self.ask(header, Request::SetReceiving { value }).await.map(drop)
    }

    /// Looks for devices until the caller says otherwise or leaves the bus.
    async fn set_discovering(&self, #[zbus(header)] header: Header<'_>, value: bool) -> fdo::Result<()> {
        self.ask(header, Request::SetDiscovering { value }).await.map(drop)
    }

    /// Says that the caller shows messages itself, so they aren't sent as notifications.
    async fn shows_messages(&self, #[zbus(header)] header: Header<'_>, value: bool) -> fdo::Result<()> {
        self.ask(header, Request::ShowsMessages { value }).await.map(drop)
    }

    /// Takes a JSON object with only the settings to change.
    async fn change_settings(&self, #[zbus(header)] header: Header<'_>, settings: String) -> fdo::Result<()> {
        let settings = serde_json::from_str(&settings).map_err(|e| fdo::Error::InvalidArgs(e.to_string()))?;
        self.ask(header, Request::ChangeSettings { settings }).await.map(drop)
    }

    /// Past transfers, newest first, as JSON.
    async fn history(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        self.ask(header, Request::History).await
    }

    async fn remove_from_history(&self, #[zbus(header)] header: Header<'_>, id: u64) -> fdo::Result<()> {
        self.ask(header, Request::RemoveFromHistory { id }).await.map(drop)
    }

    async fn clear_history(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.ask(header, Request::ClearHistory).await.map(drop)
    }

    /// Starts sharing again after a problem.
    async fn retry(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.ask(header, Request::Retry).await.map(drop)
    }

    /// Everything there is to show, as JSON.
    #[zbus(property)]
    fn state(&self) -> String {
        self.state.lock().unwrap().clone()
    }

    /// Something worth showing once, as JSON.
    #[zbus(signal)]
    async fn message_posted(emitter: &SignalEmitter<'_>, message: &str) -> zbus::Result<()>;
}

pub struct Bus {
    pub connection: Connection,
    state: Arc<Mutex<String>>,
    api: InterfaceRef<Api>,
}

impl Bus {
    pub async fn connect(first_state: String, inputs: mpsc::UnboundedSender<Input>) -> zbus::Result<Self> {
        let state = Arc::new(Mutex::new(first_state));
        let api = Api { state: state.clone(), inputs };
        let connection = connection::Builder::session().serve_at(BUS_PATH, api).build().await?;
        let api = connection.object_server().interface(BUS_PATH).await?;
        Ok(Self { connection, state, api })
    }

    pub async fn claim_name(&self) -> zbus::Result<()> {
        let flags = RequestNameFlags::DO_NOT_QUEUE;
        self.connection.request_name_with_flags(BUS_NAME, flags).await.map(drop)
    }

    pub async fn publish(&self, state: String) {
        {
            let mut known = self.state.lock().unwrap();
            if *known == state {
                return;
            }
            *known = state;
        }
        let emitter = self.api.signal_emitter();
        if let Err(e) = self.api.get().await.state_changed(emitter).await {
            log::warn!("couldn't announce a change: {e}");
        }
    }

    pub async fn say(&self, message: &Message) {
        let text = serde_json::to_string(message).expect("messages are plain data");
        if let Err(e) = Api::message_posted(self.api.signal_emitter(), &text).await {
            log::warn!("couldn't announce a message: {e}");
        }
    }
}
