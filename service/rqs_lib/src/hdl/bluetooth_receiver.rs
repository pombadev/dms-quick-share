//! Lets phones that share no network with this computer find it and send to it over Bluetooth.
//!
//! How phones expect this to work was found out by open-quickshare (GPL-3.0). Unlike there, this never
//! turns Bluetooth on, and says nothing at all while this computer is hidden.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::bail;
use bluer::adv::{Advertisement, AdvertisementHandle};
use bluer::gatt::local::{
    Application, ApplicationHandle, Characteristic, CharacteristicNotifier, CharacteristicNotify,
    CharacteristicNotifyMethod, CharacteristicRead, CharacteristicReadRequest, CharacteristicWrite,
    CharacteristicWriteMethod, ReqError, Service,
};
use bluer::l2cap::{self, Security, SecurityLevel, StreamListener};
use bluer::{Adapter, AdapterEvent, AdapterProperty, Address, AddressType, UuidExt};
use futures::{FutureExt, StreamExt};
use tokio::sync::{Notify, Semaphore, broadcast, mpsc, watch};
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use uuid::{Uuid, uuid};

use super::bluetooth::{ADDRESS_PREFIX, ADVERTISEMENT_UUID, QuietAir, SERVICE_ID_HASH};
use super::nearby_advertisement::{full_advertisement, short_advertisement};
use super::nearby_socket::{Framed, Messages, PIPE_SIZE, Packet, Packets, carry};
use super::{BluetoothOrigin, Visibility};
use crate::channel::ChannelMessage;
use crate::manager;

const DETAILS: Uuid = uuid!("00000000-0000-3000-8000-000000000000");
const FROM_PHONE: Uuid = uuid!("00000100-0004-1000-8000-001a11000101");
const TO_PHONE: Uuid = uuid!("00000100-0004-1000-8000-001a11000102");

const MAX_CONVERSATIONS: usize = 4;
const LARGEST_PACKET: u16 = 4096;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const REGISTER_TIMEOUT: Duration = Duration::from_secs(15);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);
/// Bluetooth can silently stop advertising
const REFRESH_AFTER: Duration = Duration::from_secs(180);
/// Advertising again before the old one is really gone can leave neither of them on the air
const PAUSE_BETWEEN: Duration = Duration::from_millis(1500);
const HANG_UP_TIMEOUT: Duration = Duration::from_secs(15);
const HANG_UP_POLL: Duration = Duration::from_millis(500);

pub struct BluetoothReceiver {
    adapter: Adapter,
    shared: Arc<Shared>,
    listener: Option<StreamListener>,
    channel: Option<u16>,
}

struct Shared {
    origin: BluetoothOrigin,
    details: Vec<u8>,
    sender: broadcast::Sender<ChannelMessage>,
    visibility: watch::Receiver<Visibility>,
    conversations: Arc<Semaphore>,
    /// Each connection uses up the advertisement it came from
    needs_new_advertisement: Notify,
    hanging_up: Mutex<HashSet<Address>>,
}

impl Shared {
    fn is_visible(&self) -> bool {
        *self.visibility.borrow() != Visibility::Invisible
    }

    /// Hands a new conversation to the code that also takes transfers over a network.
    fn start_transfer(&self, address: Address) -> tokio::io::DuplexStream {
        let (transfer, pipe) = tokio::io::duplex(PIPE_SIZE);
        let id = format!("{ADDRESS_PREFIX}{address}#{:08x}", rand::random::<u32>());
        tokio::spawn(manager::receive(
            Box::new(transfer),
            None,
            Some(self.origin),
            id,
            self.sender.clone(),
        ));
        pipe
    }

    async fn renew_advertisement_after(self: Arc<Self>, adapter: Adapter, address: Address) {
        if !self.hanging_up.lock().unwrap().insert(address) {
            return;
        }
        let _ = timeout(HANG_UP_TIMEOUT, async {
            while let Ok(device) = adapter.device(address)
                && device.is_connected().await.unwrap_or(false)
            {
                sleep(HANG_UP_POLL).await;
            }
        })
        .await;
        self.hanging_up.lock().unwrap().remove(&address);
        self.needs_new_advertisement.notify_one();
    }
}

impl BluetoothReceiver {
    pub async fn new(
        origin: BluetoothOrigin,
        endpoint_info: &[u8],
        sender: broadcast::Sender<ChannelMessage>,
        visibility: watch::Receiver<Visibility>,
    ) -> Result<Self, anyhow::Error> {
        let session = bluer::Session::new().await?;
        let adapter = session.default_adapter().await?;
        let listener = listen(&adapter)
            .await
            .inspect_err(|e| warn!("Only the slower kind of Bluetooth connection is available: {e:#}"))
            .ok();
        let channel = match &listener {
            Some(listener) => Some(listener.as_ref().local_addr()?.psm),
            None => None,
        };
        Ok(Self {
            adapter,
            shared: Arc::new(Shared {
                origin,
                details: full_advertisement(origin.endpoint_id, endpoint_info, channel),
                sender,
                visibility,
                conversations: Arc::new(Semaphore::new(MAX_CONVERSATIONS)),
                needs_new_advertisement: Notify::new(),
                hanging_up: Default::default(),
            }),
            listener,
            channel,
        })
    }

    pub async fn run(self, ctk: CancellationToken) -> Result<(), anyhow::Error> {
        let _services = self.serve_attributes().await?;
        tokio::select! {
            _ = ctk.cancelled() => Ok(()),
            result = self.advertise_while_visible() => result,
            _ = self.accept_connections() => Ok(()),
        }
    }

    async fn advertise_while_visible(&self) -> Result<(), anyhow::Error> {
        let mut visibility = self.shared.visibility.clone();
        let mut events = self.adapter.events().await?;
        let mut is_on = self.adapter.is_powered().await?;
        loop {
            let is_visible = *visibility.borrow_and_update() != Visibility::Invisible;
            let advertisements = if is_on && is_visible {
                self.advertise().await
            } else {
                vec![]
            };
            let is_missing = is_on && is_visible && advertisements.is_empty();
            let pause = if is_missing { TRY_AGAIN_AFTER } else { REFRESH_AFTER };
            loop {
                tokio::select! {
                    _ = self.shared.needs_new_advertisement.notified() => break,
                    changed = visibility.changed() => {
                        changed?;
                        break;
                    }
                    event = events.next() => match event {
                        Some(AdapterEvent::PropertyChanged(AdapterProperty::Powered(value))) => {
                            is_on = value;
                            break;
                        }
                        Some(_) => {}
                        None => bail!("The Bluetooth adapter went away"),
                    },
                    _ = sleep(pause), if is_on && is_visible => {
                        let is_busy = self.shared.conversations.available_permits() < MAX_CONVERSATIONS;
                        if !is_busy {
                            break;
                        }
                    }
                }
            }
            if !advertisements.is_empty() {
                drop(advertisements);
                sleep(PAUSE_BETWEEN).await;
            }
        }
    }

    async fn advertise(&self) -> Vec<AdvertisementHandle> {
        let full = self.advertise_one(self.shared.details.clone()).await;
        let is_full_sent = full.is_some();
        let short = short_advertisement(&self.shared.details, is_full_sent, self.channel);
        let short = self.advertise_one(short).await;
        debug!("Advertising over Bluetooth: full {is_full_sent}, short {}", short.is_some());
        full.into_iter().chain(short).collect()
    }

    async fn advertise_one(&self, data: Vec<u8>) -> Option<AdvertisementHandle> {
        let advertisement = Advertisement {
            advertisement_type: bluer::adv::Type::Peripheral,
            service_data: [(Uuid::from_u16(ADVERTISEMENT_UUID), data)].into(),
            discoverable: Some(true),
            min_interval: Some(Duration::from_millis(100)),
            max_interval: Some(Duration::from_millis(150)),
            ..Default::default()
        };
        // Not every Bluetooth service lets the interval be chosen
        let at_any_interval = Advertisement {
            min_interval: None,
            max_interval: None,
            ..advertisement.clone()
        };
        for attempt in [advertisement, at_any_interval] {
            match timeout(REGISTER_TIMEOUT, self.adapter.advertise(attempt)).await {
                Ok(Ok(handle)) => return Some(handle),
                Ok(Err(e)) => debug!("Couldn't advertise: {e}"),
                Err(_) => warn!("The Bluetooth service doesn't answer"),
            }
        }
        None
    }

    async fn accept_connections(&self) {
        let Some(listener) = &self.listener else {
            return std::future::pending().await;
        };
        loop {
            let (stream, address) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(e) => {
                    warn!("Couldn't accept a Bluetooth connection: {e}");
                    sleep(TRY_AGAIN_AFTER).await;
                    continue;
                }
            };
            let permit = self.shared.conversations.clone().try_acquire_owned();
            let Ok(permit) = permit.map_err(|_| ()).and_then(|it| self.shared.is_visible().then_some(it).ok_or(()))
            else {
                continue;
            };
            info!("A device connected over Bluetooth");
            let (shared, adapter) = (self.shared.clone(), self.adapter.clone());
            tokio::spawn(async move {
                let quiet = QuietAir::new();
                if let Err(e) = talk(Framed::new(stream), &shared, address.addr).await {
                    debug!("A Bluetooth connection ended: {e:#}");
                }
                drop((quiet, permit));
                shared.renew_advertisement_after(adapter, address.addr).await;
            });
        }
    }

    /// The slower way in, for phones that can't open a direct channel
    async fn serve_attributes(&self) -> Result<ApplicationHandle, anyhow::Error> {
        type Incoming = Arc<Mutex<Option<mpsc::Sender<(Address, Vec<u8>)>>>>;
        let incoming = Incoming::default();

        let (shared, adapter) = (self.shared.clone(), self.adapter.clone());
        let read_details = move |request: CharacteristicReadRequest| {
            let (shared, adapter) = (shared.clone(), adapter.clone());
            async move {
                if !shared.is_visible() {
                    return Err(ReqError::NotPermitted);
                }
                let rest = shared.details.get(request.offset as usize..);
                let rest = rest.ok_or(ReqError::InvalidOffset)?.to_vec();
                tokio::spawn(shared.renew_advertisement_after(adapter, request.device_address));
                Ok(rest)
            }
            .boxed()
        };

        let packets = incoming.clone();
        let write = move |packet: Vec<u8>, request: bluer::gatt::local::CharacteristicWriteRequest| {
            let receiver = packets.lock().unwrap().clone();
            async move {
                let Some(receiver) = receiver else {
                    return Err(ReqError::NotPermitted);
                };
                let packet = (request.device_address, packet);
                receiver.send(packet).await.map_err(|_| ReqError::Failed)
            }
            .boxed()
        };

        let (shared, adapter) = (self.shared.clone(), self.adapter.clone());
        let notify = move |notifier: CharacteristicNotifier| {
            let (shared, adapter) = (shared.clone(), adapter.clone());
            let incoming = incoming.clone();
            async move {
                let Ok(_permit) = shared.conversations.clone().try_acquire_owned() else {
                    return;
                };
                if !shared.is_visible() {
                    return;
                }
                let (sender, receiver) = mpsc::channel(64);
                *incoming.lock().unwrap() = Some(sender);
                let _quiet = QuietAir::new();
                let address = talk_in_packets(notifier, receiver, &shared).await;
                *incoming.lock().unwrap() = None;
                if let Some(address) = address {
                    tokio::spawn(shared.renew_advertisement_after(adapter, address));
                }
            }
            .boxed()
        };

        let service = Service {
            uuid: Uuid::from_u16(ADVERTISEMENT_UUID),
            primary: true,
            characteristics: vec![
                Characteristic {
                    uuid: DETAILS,
                    read: Some(CharacteristicRead {
                        read: true,
                        fun: Box::new(read_details),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Characteristic {
                    uuid: FROM_PHONE,
                    write: Some(CharacteristicWrite {
                        // Only writes that are answered arrive in order
                        write: true,
                        method: CharacteristicWriteMethod::Fun(Box::new(write)),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Characteristic {
                    uuid: TO_PHONE,
                    notify: Some(CharacteristicNotify {
                        notify: true,
                        indicate: true,
                        method: CharacteristicNotifyMethod::Fun(Box::new(notify)),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let application = Application {
            services: vec![service],
            ..Default::default()
        };
        Ok(self.adapter.serve_gatt_application(application).await?)
    }
}

async fn listen(adapter: &Adapter) -> Result<StreamListener, anyhow::Error> {
    const ANY_CHANNEL: u16 = 0;
    let socket = l2cap::Socket::<l2cap::Stream>::new_stream()?;
    // Phones don't pair for this; the transfer brings its own encryption
    socket.set_security(Security {
        level: SecurityLevel::Low,
        key_size: 0,
    })?;
    socket.set_recv_mtu(LARGEST_PACKET)?;
    let address = adapter.address().await?;
    socket.bind(l2cap::SocketAddr::new(address, AddressType::LePublic, ANY_CHANNEL))?;
    Ok(socket.listen(2)?)
}

/// A phone may first ask who this is, then either asks to start or just starts.
async fn talk(
    mut messages: impl Messages,
    shared: &Shared,
    address: Address,
) -> Result<(), anyhow::Error> {
    const ASK_DETAILS: u8 = 1;
    const DETAILS_RECEIVED: u8 = 2;
    const ASK_TO_START: u8 = 3;
    const DETAILS_FOLLOW: u8 = 21;
    const UNKNOWN_SERVICE: u8 = 22;
    const GO_AHEAD: u8 = 23;
    let first = loop {
        let message = timeout(HANDSHAKE_TIMEOUT, messages.receive()).await??;
        let Some(message) = message else { return Ok(()) };
        match message.first() {
            _ if message.starts_with(&SERVICE_ID_HASH) || message.starts_with(&[0; 3]) => {
                break Some(message);
            }
            Some(&ASK_DETAILS) if message.get(3..6) == Some(&SERVICE_ID_HASH) => {
                let size = (shared.details.len() as u16).to_be_bytes();
                let answer = [&[DETAILS_FOLLOW], &size[..], &shared.details].concat();
                messages.send(&answer).await?;
            }
            Some(&ASK_DETAILS) => messages.send(&[UNKNOWN_SERVICE]).await?,
            Some(&DETAILS_RECEIVED) => {}
            Some(&ASK_TO_START) => {
                messages.send(&[GO_AHEAD]).await?;
                break None;
            }
            other => bail!("Unknown request {other:?}"),
        }
    };
    carry(messages, first, shared.start_transfer(address)).await
}

struct PacketMessages {
    notifier: CharacteristicNotifier,
    incoming: mpsc::Receiver<(Address, Vec<u8>)>,
    packets: Packets,
    address: Address,
}

impl Messages for PacketMessages {
    const NEEDS_RECEIPTS: bool = false;

    async fn receive(&mut self) -> Result<Option<Vec<u8>>, anyhow::Error> {
        loop {
            let received = tokio::select! {
                it = self.incoming.recv() => it,
                _ = self.notifier.stopped() => None,
            };
            let Some((address, packet)) = received else {
                return Ok(None);
            };
            if address != self.address {
                continue;
            }
            match self.packets.join(&packet)? {
                Packet::Message(message) => return Ok(Some(message)),
                Packet::Incomplete => {}
                Packet::Goodbye => return Ok(None),
            }
        }
    }

    async fn send(&mut self, message: &[u8]) -> Result<(), anyhow::Error> {
        for packet in self.packets.split(message) {
            self.notifier.notify(packet).await?;
        }
        Ok(())
    }
}

/// Returns who it was, once that's known.
async fn talk_in_packets(
    mut notifier: CharacteristicNotifier,
    mut incoming: mpsc::Receiver<(Address, Vec<u8>)>,
    shared: &Shared,
) -> Option<Address> {
    let request = timeout(HANDSHAKE_TIMEOUT, async {
        loop {
            let (address, packet) = incoming.recv().await?;
            if let Some((packets, answer)) = Packets::accept(&packet) {
                return Some((address, packets, answer));
            }
        }
    });
    let (address, packets, answer) = request.await.ok()??;
    info!("A device connected over Bluetooth, the slower way");
    if notifier.notify(answer).await.is_ok() {
        let messages = PacketMessages {
            notifier,
            incoming,
            packets,
            address,
        };
        if let Err(e) = carry(messages, None, shared.start_transfer(address)).await {
            debug!("A Bluetooth connection ended: {e:#}");
        }
    }
    Some(address)
}
