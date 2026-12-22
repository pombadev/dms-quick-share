//! Finds and reaches devices over Bluetooth, for when there is no network in common.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use bluer::l2cap::{self, Security, SecurityLevel, SeqPacket};
use bluer::{
    AdapterEvent, Address, AddressType, DiscoveryFilter, DiscoveryTransport, UuidExt, rfcomm,
};
use futures::StreamExt;
use once_cell::sync::Lazy;
use tokio::sync::{broadcast, watch};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::{Uuid, uuid};

use super::nearby_socket::{Framed, Messages, PIPE_SIZE, carry};
use super::{BoxedLink, EndpointInfo};
use crate::DeviceType;
use crate::utils::parse_endpoint_info;

/// Marks an address in `SendInfo::addr` as a Bluetooth one
pub const ADDRESS_PREFIX: &str = "bt:";

pub(super) const ADVERTISEMENT_UUID: u16 = 0xFEF3;
pub(super) const SERVICE_ID_HASH: [u8; 3] = [0xFC, 0x9F, 0x5E];
/// Name-based UUID of "NearbySharing"
const SERVICE_UUID: Uuid = uuid!("a82efa21-ae5c-3dde-9bbc-f16da7b16c5a");
const LOW_ENERGY_PREFIX: &str = "le:";
const SDP_PSM: u16 = 1;
const MAX_SDP_RESPONSE: usize = 64 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const LOW_ENERGY_ATTEMPTS: usize = 3;
/// Connecting while the search winds down gives a connection that never works
const SETTLE_TIME: Duration = Duration::from_millis(500);
const FORGET_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
struct Peer {
    endpoint_id: String,
    name: String,
    device_type: DeviceType,
    way: Way,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Classic(Address),
    /// The address belongs to the advertisement, which doesn't say it itself
    LowEnergy { channel: u16 },
}

impl Peer {
    fn id(&self) -> String {
        match self.way {
            Way::Classic(address) => format!("{ADDRESS_PREFIX}{address}"),
            // These addresses change every few minutes
            Way::LowEnergy { .. } => {
                format!("{ADDRESS_PREFIX}{LOW_ENERGY_PREFIX}{}", self.endpoint_id)
            }
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|it| it[0])
    }
}

/// Only the full format is understood: the short one doesn't say how to connect.
fn parse_advertisement(bytes: &[u8]) -> Option<Peer> {
    let mut outer = Reader(bytes);
    let flags = outer.byte()?;
    let is_short = flags & 0b10 != 0;
    if flags >> 5 != 2 || is_short || outer.take(3)? != SERVICE_ID_HASH {
        return None;
    }
    let size = u32::from_be_bytes(outer.take(4)?.try_into().ok()?);
    let mut inner = Reader(outer.take(size as usize)?);

    if inner.byte()? >> 5 != 1 || inner.take(3)? != SERVICE_ID_HASH {
        return None;
    }
    let endpoint_id = String::from_utf8(inner.take(4)?.to_vec()).ok()?;
    let info_size = inner.byte()?;
    let (device_type, name) = parse_endpoint_info(inner.take(info_size as usize)?).ok()?;
    let address = Address::new(inner.take(6)?.try_into().ok()?);
    let way = if address == Address::any() {
        Way::LowEnergy {
            channel: low_energy_channel(outer)?,
        }
    } else {
        Way::Classic(address)
    };
    if name.is_empty() {
        return None;
    }
    Some(Peer {
        endpoint_id,
        name,
        device_type,
        way,
    })
}

fn low_energy_channel(mut rest: Reader) -> Option<u16> {
    const HAS_CHANNEL: u8 = 1;
    rest.take(2)?;
    if rest.byte()? & HAS_CHANNEL == 0 {
        return None;
    }
    let channel = u16::from_be_bytes(rest.take(2)?.try_into().ok()?);
    (channel != 0).then_some(channel)
}

pub async fn discover(
    sender: broadcast::Sender<EndpointInfo>,
    ctk: CancellationToken,
) -> Result<(), anyhow::Error> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    if !adapter.is_powered().await? {
        bail!("Bluetooth is off");
    }
    adapter
        .set_discovery_filter(DiscoveryFilter {
            transport: DiscoveryTransport::Le,
            duplicate_data: true,
            ..Default::default()
        })
        .await?;
    let mut events = Some(Box::pin(adapter.discover_devices_with_changes().await?));
    let mut open_links = QuietAir::watch();

    let service = Uuid::from_u16(ADVERTISEMENT_UUID);
    let mut seen: HashMap<String, (Peer, Instant)> = HashMap::new();
    let mut cleanup = tokio::time::interval(Duration::from_secs(5));

    loop {
        tokio::select! {
            _ = ctk.cancelled() => return Ok(()),
            Ok(()) = open_links.changed() => {
                let should_search = *open_links.borrow_and_update() == 0;
                if should_search && events.is_none() {
                    seen.values_mut().for_each(|(_, last_seen)| *last_seen = Instant::now());
                    events = Some(Box::pin(adapter.discover_devices_with_changes().await?));
                } else if !should_search {
                    events = None;
                }
            }
            _ = cleanup.tick(), if events.is_some() => {
                seen.retain(|id, (_, last_seen)| {
                    let is_near = last_seen.elapsed() < FORGET_AFTER;
                    if !is_near {
                        let _ = sender.send(EndpointInfo {
                            id: id.clone(),
                            ..Default::default()
                        });
                    }
                    is_near
                });
            }
            event = next_event(&mut events) => {
                let Some(event) = event else { bail!("The Bluetooth adapter went away") };
                let AdapterEvent::DeviceAdded(address) = event else { continue };
                let Ok(device) = adapter.device(address) else { continue };
                // Without a signal strength it's only remembered from an earlier scan
                if !matches!(device.rssi().await, Ok(Some(_))) {
                    continue;
                }
                let Ok(Some(data)) = device.service_data().await else { continue };
                let Some(peer) = data.get(&service).and_then(|it| parse_advertisement(it)) else {
                    continue;
                };
                let id = peer.id();
                if let Way::LowEnergy { channel } = peer.way {
                    let kind = device.address_type().await.unwrap_or(AddressType::LeRandom);
                    let target = l2cap::SocketAddr::new(address, kind, channel);
                    LOW_ENERGY_TARGETS.lock().unwrap().insert(id.clone(), target);
                }
                let previous = seen.insert(id.clone(), (peer.clone(), Instant::now()));
                if previous.is_some_and(|(it, _)| it == peer) {
                    continue;
                }
                info!("Found {} over Bluetooth", peer.name);
                let _ = sender.send(EndpointInfo {
                    id,
                    endpoint_id: Some(peer.endpoint_id),
                    name: Some(peer.name),
                    rtype: Some(peer.device_type),
                    present: Some(true),
                    ..Default::default()
                });
            }
        }
    }
}

async fn next_event<S: futures::Stream<Item = AdapterEvent> + Unpin>(
    events: &mut Option<S>,
) -> Option<AdapterEvent> {
    match events {
        Some(events) => events.next().await,
        None => std::future::pending().await,
    }
}

/// Where the low-energy devices that were found can be reached at the moment
static LOW_ENERGY_TARGETS: Lazy<Mutex<HashMap<String, l2cap::SocketAddr>>> =
    Lazy::new(Default::default);

static OPEN_LINKS: Lazy<watch::Sender<usize>> = Lazy::new(|| watch::Sender::new(0));

/// Keeps this program from scanning while it exists. Scanning shares its airwaves with the transfer
/// and with 2.4 GHz Wi-Fi.
pub struct QuietAir;

impl QuietAir {
    pub fn new() -> Self {
        OPEN_LINKS.send_modify(|it| *it += 1);
        Self
    }

    pub fn watch() -> watch::Receiver<usize> {
        OPEN_LINKS.subscribe()
    }
}

impl Drop for QuietAir {
    fn drop(&mut self) {
        OPEN_LINKS.send_modify(|it| *it -= 1);
    }
}

/// The socket reports being connected too early; the first message only goes out once it's true.
async fn send_once_connected(socket: &SeqPacket, message: &[u8]) -> std::io::Result<()> {
    loop {
        match socket.send(message).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotConnected => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            result => return result.map(|_| ()),
        }
    }
}

pub fn is_low_energy(address: &str) -> bool {
    address.starts_with(LOW_ENERGY_PREFIX)
}

/// Neither side has to be paired for this.
pub async fn connect(address: &str) -> Result<BoxedLink, anyhow::Error> {
    if is_low_energy(address) {
        return connect_low_energy(&format!("{ADDRESS_PREFIX}{address}")).await;
    }
    let address: Address = address.parse()?;
    let channel = timeout(CONNECT_TIMEOUT, find_channel(address))
        .await
        .context("The device didn't answer over Bluetooth")??;
    let stream = timeout(
        CONNECT_TIMEOUT,
        rfcomm::Stream::connect(rfcomm::SocketAddr::new(address, channel)),
    )
    .await
    .context("The device didn't answer over Bluetooth")??;
    Ok(Box::new(stream))
}

/// For phones that keep their usual Bluetooth address to themselves. The transfer talks to one end of
/// a pipe, and what comes out at the other is wrapped the way these phones expect.
async fn connect_low_energy(id: &str) -> Result<BoxedLink, anyhow::Error> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    let own_address = adapter.address().await?;
    let mut problem = anyhow!("The device is no longer there");
    for attempt in 1..=LOW_ENERGY_ATTEMPTS {
        let target = LOW_ENERGY_TARGETS.lock().unwrap().get(id).copied();
        let target = target.context("The device is no longer there")?;
        if let Ok(device) = adapter.device(target.addr) {
            let _ = device.disconnect().await;
        }
        tokio::time::sleep(SETTLE_TIME).await;
        match open_low_energy_channel(own_address, target).await {
            Ok(messages) => {
                let (transfer, pipe) = tokio::io::duplex(PIPE_SIZE);
                tokio::spawn(async move {
                    if let Err(e) = carry(messages, None, pipe).await {
                        debug!("A Bluetooth connection ended: {e:#}");
                    }
                });
                return Ok(Box::new(transfer));
            }
            Err(e) => {
                debug!("Attempt {attempt} over low-energy Bluetooth: {e:#}");
                problem = e;
            }
        }
    }
    Err(problem.context("The device didn't answer over Bluetooth"))
}

async fn open_low_energy_channel(
    own_address: Address,
    target: l2cap::SocketAddr,
) -> Result<Framed<l2cap::Stream>, anyhow::Error> {
    let socket = l2cap::Socket::<l2cap::Stream>::new_stream()?;
    socket.set_security(Security {
        level: SecurityLevel::Low,
        key_size: 0,
    })?;
    socket.set_recv_mtu(4096)?;
    socket.bind(l2cap::SocketAddr::new(own_address, AddressType::LePublic, 0))?;
    let stream = timeout(CONNECT_TIMEOUT, socket.connect(target)).await??;
    timeout(HANDSHAKE_TIMEOUT, ask_to_start(Framed::new(stream))).await?
}

async fn ask_to_start<M: Messages>(mut messages: M) -> Result<M, anyhow::Error> {
    const ASK_TO_START: u8 = 3;
    const GO_AHEAD: u8 = 23;
    // The same early "connected" as in `send_once_connected`
    while let Err(e) = messages.send(&[ASK_TO_START]).await {
        let is_too_early = e
            .downcast_ref::<std::io::Error>()
            .is_some_and(|it| it.kind() == std::io::ErrorKind::NotConnected);
        if !is_too_early {
            return Err(e);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    while let Some(answer) = messages.receive().await? {
        if answer == [GO_AHEAD] {
            return Ok(messages);
        }
    }
    bail!("The device hung up")
}

/// Asks the device which RFCOMM channel Quick Share listens on.
async fn find_channel(address: Address) -> Result<u8, anyhow::Error> {
    let socket =
        SeqPacket::connect(l2cap::SocketAddr::new(address, AddressType::BrEdr, SDP_PSM)).await?;
    let mut records = vec![];
    let mut continuation = vec![0];
    loop {
        send_once_connected(&socket, &sdp_request(&continuation)).await?;
        let mut buffer = vec![0; 4096];
        let length = socket.recv(&mut buffer).await?;
        let (part, next) = parse_sdp_response(&buffer[..length])?;
        records.extend_from_slice(part);
        if next == [0] {
            break;
        }
        if records.len() > MAX_SDP_RESPONSE {
            bail!("The device's list of services is too long");
        }
        continuation = next.to_vec();
    }
    rfcomm_channel(&records).ok_or_else(|| anyhow!("Quick Share isn't open on that device"))
}

fn sdp_request(continuation: &[u8]) -> Vec<u8> {
    const SEARCH_ATTRIBUTE_REQUEST: u8 = 6;
    let mut body = vec![0x35, 0x11, 0x1C];
    body.extend_from_slice(SERVICE_UUID.as_bytes());
    body.extend_from_slice(&[0xFF, 0xFF]);
    let all_attributes = [0x35, 0x05, 0x0A, 0x00, 0x00, 0xFF, 0xFF];
    body.extend_from_slice(&all_attributes);
    body.extend_from_slice(continuation);

    let mut request = vec![SEARCH_ATTRIBUTE_REQUEST, 0, 1];
    request.extend_from_slice(&(body.len() as u16).to_be_bytes());
    request.extend_from_slice(&body);
    request
}

fn parse_sdp_response(response: &[u8]) -> Result<(&[u8], &[u8]), anyhow::Error> {
    const SEARCH_ATTRIBUTE_RESPONSE: u8 = 7;
    let parse = || {
        let mut reader = Reader(response);
        if reader.byte()? != SEARCH_ATTRIBUTE_RESPONSE {
            return None;
        }
        reader.take(4)?;
        let count = u16::from_be_bytes(reader.take(2)?.try_into().ok()?);
        let records = reader.take(count as usize)?;
        let next = reader.0;
        (next.len() == 1 + *next.first()? as usize).then_some((records, next))
    };
    parse().ok_or_else(|| anyhow!("The device's list of services can't be read"))
}

fn rfcomm_channel(records: &[u8]) -> Option<u8> {
    // UUID 0x0003 (RFCOMM) followed by an 8-bit number
    const RFCOMM: [u8; 4] = [0x19, 0x00, 0x03, 0x08];
    let start = records.windows(RFCOMM.len()).position(|it| it == RFCOMM)?;
    records.get(start + RFCOMM.len()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advertisement(name: &str) -> Vec<u8> {
        let mut info = vec![(DeviceType::Tablet as u8) << 1];
        info.extend_from_slice(&[7; 16]);
        info.push(name.len() as u8);
        info.extend_from_slice(name.as_bytes());

        let mut inner = vec![0x23, 0xFC, 0x9F, 0x5E];
        inner.extend_from_slice(b"AB12");
        inner.push(info.len() as u8);
        inner.extend_from_slice(&info);
        inner.extend_from_slice(&[0x02, 0x11, 0x22, 0x33, 0x44, 0x55, 0, 0]);

        let mut bytes = vec![0x48, 0xFC, 0x9F, 0x5E];
        bytes.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&inner);
        bytes.extend_from_slice(&[0x8D, 0xA8, 0x01, 0x00, 0x87]);
        bytes
    }

    #[test]
    fn reads_a_full_advertisement() {
        let peer = parse_advertisement(&advertisement("Télé")).unwrap();
        assert_eq!(peer.endpoint_id, "AB12");
        assert_eq!(peer.name, "Télé");
        assert_eq!(peer.device_type, DeviceType::Tablet);
        assert_eq!(peer.id(), "bt:02:11:22:33:44:55");
    }

    #[test]
    fn devices_without_a_classic_address_need_a_channel() {
        let mut bytes = advertisement("Phone");
        let end = bytes.len() - 5;
        bytes[end - 8..end - 2].fill(0);
        let peer = parse_advertisement(&bytes).unwrap();
        assert_eq!(peer.way, Way::LowEnergy { channel: 0x87 });
        assert_eq!(peer.id(), "bt:le:AB12");
        bytes[end + 2] = 0;
        assert_eq!(parse_advertisement(&bytes), None);
        assert_eq!(parse_advertisement(&bytes[..end + 3]), None);
    }

    #[test]
    fn understands_what_this_computer_advertises_itself() {
        let info = crate::utils::gen_endpoint_info(DeviceType::Laptop as u8, "My laptop");
        let bytes = super::super::nearby_advertisement::full_advertisement(*b"AB12", &info, Some(0x91));
        let peer = parse_advertisement(&bytes).unwrap();
        assert_eq!((peer.name.as_str(), peer.device_type), ("My laptop", DeviceType::Laptop));
        assert_eq!(peer.way, Way::LowEnergy { channel: 0x91 });
    }

    #[tokio::test]
    async fn asks_before_it_starts() {
        let (computer, phone) = tokio::io::duplex(256);
        let asking = tokio::spawn(ask_to_start(Framed::new(computer)));
        let mut phone = Framed::new(phone);
        assert_eq!(phone.receive().await.unwrap().unwrap(), [3]);
        phone.send(&[23]).await.unwrap();
        assert!(asking.await.unwrap().is_ok());
    }

    #[test]
    fn damaged_advertisements_are_ignored() {
        let good = advertisement("Tablet");
        let meaningful = good.len() - 7;
        for end in 0..meaningful {
            assert_eq!(parse_advertisement(&good[..end]), None, "{end} bytes");
        }
        for (index, value) in [(0, 0x4A), (1, 0), (4, 0xFF), (9, 0), (16, 0xFF)] {
            let mut bad = good.clone();
            bad[index] = value;
            assert_eq!(parse_advertisement(&bad), None, "byte {index}");
        }
        assert_eq!(parse_advertisement(&advertisement("")), None);
    }

    #[test]
    fn reads_the_channel_from_a_split_response() {
        let first = [7, 0, 1, 0, 8, 0, 3, 0x35, 0x19, 0x00, 2, 9, 9];
        let last = [7, 0, 1, 0, 6, 0, 3, 0x03, 0x08, 0x06, 0];
        let (a, next) = parse_sdp_response(&first).unwrap();
        assert_eq!(next, [2, 9, 9]);
        let (b, next) = parse_sdp_response(&last).unwrap();
        assert_eq!(next, [0]);
        assert_eq!(rfcomm_channel(&[a, b].concat()), Some(6));
        assert_eq!(rfcomm_channel(&[0x19, 0x00, 0x03, 0x08]), None);
        assert!(parse_sdp_response(&[1, 0, 1, 0, 2, 0, 3]).is_err());
        assert!(parse_sdp_response(&first[..12]).is_err());
    }
}
