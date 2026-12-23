use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rqs_lib::channel::{self, ChannelMessage, Message, MessageClient, TransferAction, TransferKind};
use rqs_lib::hdl::info::{TransferMetadata, TransferPayload, TransferPayloadKind};
use rqs_lib::{
    DeviceType, EndpointInfo, OutboundPayload, RQS, SendInfo, TextPayloadType, TransferState,
    Visibility,
};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::mpsc;

use super::devices::Devices;
use super::neighbours;
use super::packing::{self, Parcel};
use super::protocol::{
    Command, Content, DeviceKind, Direction, Event, Phase, Route, Transfer, WifiState,
};
use super::speed::Speed;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

pub struct Config {
    pub name: Option<String>,
    pub port: u16,
    pub download_dir: PathBuf,
    pub visible: bool,
    pub use_bluetooth: bool,
    /// Empty for all
    pub interfaces: Vec<String>,
}

struct Tracked {
    transfer: Transfer,
    last_sent: Instant,
    speed: Speed,
    packing: Option<Packing>,
}

/// Kept for as long as the transfer, because its files are sent from the parcel
struct Packing {
    parcel: Parcel,
    stop: Arc<AtomicBool>,
}

type Transfers = Arc<Mutex<HashMap<String, Tracked>>>;

pub struct Service {
    rqs: RQS,
    outgoing: mpsc::Sender<SendInfo>,
    transfers: Transfers,
    events: mpsc::UnboundedSender<Event>,
    discovering: bool,
    next_id: u64,
}

impl Service {
    pub async fn start(config: Config, events: mpsc::UnboundedSender<Event>) -> anyhow::Result<Self> {
        packing::delete_leftovers();
        let mut rqs = RQS::new(
            visibility(config.visible),
            Some(config.port.into()),
            Some(config.download_dir),
            config.name,
        );
        rqs_lib::hdl::interfaces::choose(config.interfaces);
        rqs.use_bluetooth = config.use_bluetooth;

        let messages = rqs.message_sender.subscribe();
        let (outgoing, _) = rqs
            .run()
            .await
            .with_context(|| format!("Couldn't listen on port {}", config.port))?;

        let transfers = Transfers::default();
        tokio::spawn(forward_transfers(messages, transfers.clone(), events.clone()));

        let _ = events.send(Event::Ready {
            name: rqs.get_device_name(),
            port: rqs.port_number.unwrap_or_default(),
        });

        Ok(Self {
            rqs,
            outgoing,
            transfers,
            events,
            discovering: false,
            next_id: 0,
        })
    }

    pub async fn stop(&mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.rqs.stop()).await;
        self.transfers.lock().unwrap().clear();
    }

    pub async fn handle(&mut self, command: Command) -> anyhow::Result<()> {
        match command {
            Command::SetVisible { value } => self.rqs.change_visibility(visibility(value)),
            Command::Discover { value } => self.set_discovering(value)?,
            Command::SendFiles { id, device, name, files } => {
                let files = readable_files(files)?;
                self.send(id, device, name, OutboundPayload::Files(files)).await?;
            }
            Command::SendText { id, device, name, text } => {
                if text.trim().is_empty() {
                    bail!("There is no text to send");
                }
                let text_type = if is_url(&text) { TextPayloadType::Url } else { TextPayloadType::Text };
                let text = if text_type == TextPayloadType::Url { text.trim().into() } else { text };
                self.send(id, device, name, OutboundPayload::Text { text, text_type }).await?;
            }
            Command::Accept { id } => self.act(id, TransferAction::ConsentAccept)?,
            Command::Reject { id } => self.act(id, TransferAction::ConsentDecline)?,
            Command::Cancel { id } => self.act(id, TransferAction::TransferCancel)?,
        }
        Ok(())
    }

    fn set_discovering(&mut self, value: bool) -> anyhow::Result<()> {
        if value == self.discovering {
            return Ok(());
        }
        if value {
            let (devices, found) = broadcast::channel(64);
            tokio::spawn(forward_devices(found, self.events.clone()));
            self.rqs.discovery(devices)?;
        } else {
            self.rqs.stop_discovery();
        }
        self.discovering = value;
        Ok(())
    }

    async fn send(
        &mut self,
        id: Option<String>,
        device: String,
        name: String,
        payload: OutboundPayload,
    ) -> anyhow::Result<()> {
        self.next_id += 1;
        let id = id.unwrap_or_else(|| format!("out-{}", self.next_id));

        let packing = match &payload {
            OutboundPayload::Files(files) if files.iter().any(|it| packing::is_folder(it)) => {
                Some(Packing { parcel: Parcel::new(self.next_id)?, stop: Arc::default() })
            }
            _ => None,
        };
        let (content, files, text) = match &payload {
            OutboundPayload::Files(files) => (Content::Files, files.iter().map(shown_path).collect(), String::new()),
            OutboundPayload::Text { text, text_type } => (
                if *text_type == TextPayloadType::Url { Content::Url } else { Content::Text },
                vec![],
                text.clone(),
            ),
        };
        let transfer = Transfer {
            id: id.clone(),
            direction: Direction::Out,
            phase: if packing.is_some() { Phase::Packing } else { Phase::Connecting },
            route: Route::Network,
            device: name.clone(),
            device_kind: DeviceKind::Unknown,
            pin: String::new(),
            content,
            files,
            text,
            ssid: String::new(),
            total: 0,
            done: 0,
            speed: 0,
            hardware: String::new(),
        };
        let place = packing.as_ref().map(|it| (it.parcel.path.clone(), it.stop.clone()));
        self.transfers.lock().unwrap().insert(
            id.clone(),
            Tracked { transfer: transfer.clone(), last_sent: Instant::now(), speed: Speed::default(), packing },
        );
        let _ = self.events.send(Event::Transfer(transfer));

        if let (Some((parcel, stop)), OutboundPayload::Files(files)) = (place, &payload) {
            let packer = Packer { id, transfers: self.transfers.clone(), events: self.events.clone() };
            let (files, outgoing) = (files.clone(), self.outgoing.clone());
            tokio::spawn(async move {
                let id = packer.id.clone();
                if let Some(files) = packer.pack(files, parcel, stop).await {
                    let ob = OutboundPayload::Files(files);
                    let _ = outgoing.send(SendInfo { id, name, addr: device, ob }).await;
                }
            });
            return Ok(());
        }

        self.outgoing
            .send(SendInfo { id, name, addr: device, ob: payload })
            .await
            .context("The sharing service has stopped")
    }

    fn act(&self, id: String, action: TransferAction) -> anyhow::Result<()> {
        match self.transfers.lock().unwrap().get(&id) {
            None => bail!("That transfer is already over"),
            Some(Tracked { transfer, packing: Some(packing), .. }) if transfer.phase == Phase::Packing => {
                packing.stop.store(true, Ordering::Relaxed);
                return Ok(());
            }
            Some(_) => {}
        }
        self.rqs
            .message_sender
            .send(ChannelMessage { id, msg: Message::Lib { action } })
            .context("The sharing service has stopped")?;
        Ok(())
    }
}

/// Turns the folders of one transfer into zip files, away from the threads that move data
struct Packer {
    id: String,
    transfers: Transfers,
    events: mpsc::UnboundedSender<Event>,
}

impl Packer {
    /// Returns what to send, or nothing when the transfer is over already.
    async fn pack(self, files: Vec<String>, parcel: PathBuf, stop: Arc<AtomicBool>) -> Option<Vec<String>> {
        let work = move || {
            let packed = packing::pack_folders(&files, &parcel, &stop, |done, total| self.show(done, total));
            self.settle(packed, &stop)
        };
        tokio::task::spawn_blocking(work).await.ok().flatten()
    }

    fn show(&self, done: u64, total: u64) {
        let mut transfers = self.transfers.lock().unwrap();
        let Some(tracked) = transfers.get_mut(&self.id) else { return };
        (tracked.transfer.done, tracked.transfer.total) = (done, total);
        if tracked.last_sent.elapsed() >= PROGRESS_INTERVAL {
            tracked.last_sent = Instant::now();
            let _ = self.events.send(Event::Transfer(tracked.transfer.clone()));
        }
    }

    fn settle(&self, packed: anyhow::Result<Vec<String>>, stop: &AtomicBool) -> Option<Vec<String>> {
        let mut transfers = self.transfers.lock().unwrap();
        let tracked = transfers.get_mut(&self.id)?;
        (tracked.transfer.done, tracked.transfer.total) = (0, 0);
        let result = if stop.load(Ordering::Relaxed) {
            tracked.transfer.phase = Phase::Cancelled;
            None
        } else {
            match packed {
                Ok(files) => {
                    tracked.transfer.phase = Phase::Connecting;
                    Some(files)
                }
                Err(e) => {
                    let _ = self.events.send(Event::Error { message: format!("{e:#}") });
                    tracked.transfer.phase = Phase::Failed;
                    None
                }
            }
        };
        let _ = self.events.send(Event::Transfer(tracked.transfer.clone()));
        if result.is_none() {
            transfers.remove(&self.id);
        }
        result
    }
}

fn shown_path(file: &String) -> String {
    if packing::is_folder(file) { format!("{}/", file.trim_end_matches('/')) } else { file.clone() }
}

fn visibility(visible: bool) -> Visibility {
    if visible { Visibility::Visible } else { Visibility::Invisible }
}

fn is_url(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with("http://") || text.starts_with("https://")) && !text.contains(char::is_whitespace)
}

pub fn readable_files(files: Vec<String>) -> anyhow::Result<Vec<String>> {
    if files.is_empty() {
        bail!("No files to send");
    }
    for file in &files {
        let path = Path::new(file);
        if path.is_dir() {
            std::fs::read_dir(path).with_context(|| format!("Can't read {file}"))?;
            if path.file_name().is_none() {
                bail!("{file} can't be sent. Pick a folder inside it.");
            }
            continue;
        }
        std::fs::File::open(path).with_context(|| format!("Can't read {file}"))?;
        if !path.is_file() {
            bail!("{file} is not a regular file");
        }
    }
    Ok(files)
}

pub fn device_kind(kind: &DeviceType) -> DeviceKind {
    match kind {
        DeviceType::Unknown => DeviceKind::Unknown,
        DeviceType::Phone => DeviceKind::Phone,
        DeviceType::Tablet => DeviceKind::Tablet,
        DeviceType::Laptop => DeviceKind::Laptop,
    }
}

async fn forward_devices(
    mut found: broadcast::Receiver<EndpointInfo>,
    events: mpsc::UnboundedSender<Event>,
) {
    let mut devices = Devices::default();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        let changes = tokio::select! {
            _ = tick.tick() => devices.show_bluetooth_only(Instant::now()),
            info = found.recv() => match info {
                Ok(info) => devices.apply(info, Instant::now()),
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            },
        };
        for event in changes {
            let _ = events.send(event);
        }
    }
}

async fn forward_transfers(
    mut messages: broadcast::Receiver<ChannelMessage>,
    transfers: Transfers,
    events: mpsc::UnboundedSender<Event>,
) {
    let mut network_owner = String::new();
    loop {
        match messages.recv().await {
            Ok(ChannelMessage { id, msg: Message::Client(message) }) => {
                let changed = apply_message(&mut transfers.lock().unwrap(), &id, message);
                if let Some(transfer) = changed {
                    let _ = events.send(Event::Transfer(transfer));
                }
            }
            Ok(ChannelMessage { id, msg: Message::Route(route) }) => {
                if let Some(tracked) = transfers.lock().unwrap().get_mut(&id) {
                    tracked.transfer.route = route_of(route);
                    let _ = events.send(Event::Transfer(tracked.transfer.clone()));
                }
            }
            Ok(ChannelMessage { id, msg: Message::Wifi(wifi) }) => {
                if let Some(tracked) = transfers.lock().unwrap().get(&id) {
                    network_owner = tracked.transfer.device.clone();
                }
                let _ = events.send(Event::Wifi {
                    state: wifi_state(wifi),
                    device: network_owner.clone(),
                });
            }
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => log::warn!("missed {missed} transfer updates"),
            Err(RecvError::Closed) => return,
        }
    }
}

/// Folds a library message into the tracked transfer and returns it when the UI should hear about it.
fn apply_message(
    transfers: &mut HashMap<String, Tracked>,
    id: &str,
    message: MessageClient,
) -> Option<Transfer> {
    let phase = phase_of(message.state.as_ref()?, &message.kind)?;

    // A peer that drops out before asking for anything was never shown, so there's nothing to update.
    if !transfers.contains_key(id) && (phase.is_final() || message.metadata.is_none()) {
        return None;
    }
    let tracked = transfers.entry(id.into()).or_insert_with(|| Tracked {
        transfer: Transfer {
            id: id.into(),
            direction: match message.kind {
                TransferKind::Inbound => Direction::In,
                TransferKind::Outbound => Direction::Out,
            },
            phase: Phase::Connecting,
            route: Route::Network,
            device: String::new(),
            device_kind: DeviceKind::Unknown,
            pin: String::new(),
            content: Content::Files,
            files: vec![],
            text: String::new(),
            ssid: String::new(),
            total: 0,
            done: 0,
            speed: 0,
            hardware: String::new(),
        },
        last_sent: Instant::now(),
        speed: Speed::default(),
        packing: None,
    });

    let phase_changed = tracked.transfer.phase != phase;
    tracked.transfer.phase = phase;
    if let Some(metadata) = message.metadata {
        let folders = tracked.packing.is_some().then(|| tracked.transfer.files.clone());
        apply_metadata(&mut tracked.transfer, metadata);
        if let Some(folders) = folders {
            tracked.transfer.files = folders;
        }
    }
    if phase_changed && phase == Phase::Waiting && tracked.transfer.direction == Direction::In {
        tracked.transfer.hardware = neighbours::hardware_of(id).unwrap_or_default();
    }
    if phase == Phase::Active {
        tracked.transfer.speed = tracked.speed.update(tracked.transfer.done, Instant::now());
    }

    if phase.is_final() {
        return transfers.remove(id).map(|it| it.transfer);
    }
    if !phase_changed && tracked.last_sent.elapsed() < PROGRESS_INTERVAL {
        return None;
    }
    tracked.last_sent = Instant::now();
    Some(tracked.transfer.clone())
}

fn route_of(route: channel::Route) -> Route {
    match route {
        channel::Route::Bluetooth => Route::Bluetooth,
        channel::Route::SharedNetwork => Route::Network,
        channel::Route::MakingNetwork => Route::MakingNetwork,
        channel::Route::AskingForNetwork => Route::AskingForNetwork,
        channel::Route::JoiningNetwork => Route::JoiningNetwork,
        channel::Route::JoiningSlowNetwork => Route::JoiningSlowNetwork,
        channel::Route::OwnNetwork => Route::OwnNetwork,
        channel::Route::BluetoothOnly => Route::BluetoothOnly,
    }
}

fn wifi_state(wifi: channel::Wifi) -> WifiState {
    match wifi {
        channel::Wifi::Away => WifiState::Away,
        channel::Wifi::Returning => WifiState::Returning,
        channel::Wifi::Back => WifiState::Back,
        channel::Wifi::Stuck => WifiState::Stuck,
    }
}

fn phase_of(state: &TransferState, kind: &TransferKind) -> Option<Phase> {
    Some(match (state, kind) {
        (TransferState::WaitingForUserConsent, _) => Phase::Waiting,
        (TransferState::SentIntroduction, TransferKind::Outbound) => Phase::Waiting,
        (TransferState::ReceivingFiles | TransferState::SendingFiles, _) => Phase::Active,
        (TransferState::Finished, _) => Phase::Finished,
        (TransferState::Rejected, _) => Phase::Rejected,
        (TransferState::Cancelled, _) => Phase::Cancelled,
        (TransferState::Disconnected, _) => Phase::Failed,
        _ => return None,
    })
}

fn apply_metadata(transfer: &mut Transfer, metadata: TransferMetadata) {
    if let Some(source) = metadata.source {
        transfer.device = source.name;
        if source.device_type != DeviceType::Unknown {
            transfer.device_kind = device_kind(&source.device_type);
        }
    }
    if let Some(pin) = metadata.pin_code {
        transfer.pin = pin;
    }
    transfer.content = match metadata.payload_kind {
        TransferPayloadKind::Files => Content::Files,
        TransferPayloadKind::Text => Content::Text,
        TransferPayloadKind::Url => Content::Url,
        TransferPayloadKind::WiFi => Content::Wifi,
    };
    match metadata.payload {
        Some(TransferPayload::Files(files)) => transfer.files = files,
        Some(TransferPayload::Text(text) | TransferPayload::Url(text)) => transfer.text = text,
        Some(TransferPayload::Wifi { ssid, password, .. }) => {
            transfer.ssid = ssid;
            transfer.text = password;
        }
        None => match metadata.payload_kind {
            TransferPayloadKind::WiFi => transfer.ssid = metadata.payload_preview.unwrap_or_default(),
            _ => transfer.text = metadata.payload_preview.unwrap_or_default(),
        },
    }
    transfer.total = metadata.total_bytes;
    transfer.done = metadata.ack_bytes;
}
