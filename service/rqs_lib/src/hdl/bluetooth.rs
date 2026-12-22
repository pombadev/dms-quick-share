//! Finds and reaches devices over Bluetooth, for when there is no network in common.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use bluer::l2cap::{self, SeqPacket};
use bluer::{
    AdapterEvent, Address, AddressType, DiscoveryFilter, DiscoveryTransport, UuidExt, rfcomm,
};
use futures::{StreamExt, pin_mut};
use once_cell::sync::Lazy;
use tokio::sync::{broadcast, watch};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use uuid::{Uuid, uuid};

use super::EndpointInfo;
use crate::DeviceType;
use crate::utils::parse_endpoint_info;

/// Marks an address in `SendInfo::addr` as a Bluetooth one
pub const ADDRESS_PREFIX: &str = "bt:";

pub(super) const ADVERTISEMENT_UUID: u16 = 0xFEF3;
pub(super) const SERVICE_ID_HASH: [u8; 3] = [0xFC, 0x9F, 0x5E];
/// Name-based UUID of "NearbySharing"
const SERVICE_UUID: Uuid = uuid!("a82efa21-ae5c-3dde-9bbc-f16da7b16c5a");
const SDP_PSM: u16 = 1;
const MAX_SDP_RESPONSE: usize = 64 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const FORGET_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
struct Peer {
    endpoint_id: String,
    name: String,
    device_type: DeviceType,
    address: Address,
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

/// Only the full format is understood: the short one leaves out the Bluetooth address.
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
    if name.is_empty() || address == Address::any() {
        return None;
    }
    Some(Peer {
        endpoint_id,
        name,
        device_type,
        address,
    })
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
    let events = adapter.discover_devices_with_changes().await?;
    pin_mut!(events);

    let service = Uuid::from_u16(ADVERTISEMENT_UUID);
    let mut seen: HashMap<Address, (Peer, Instant)> = HashMap::new();
    let mut cleanup = tokio::time::interval(Duration::from_secs(5));

    loop {
        tokio::select! {
            _ = ctk.cancelled() => return Ok(()),
            _ = cleanup.tick() => {
                seen.retain(|address, (_, last_seen)| {
                    let is_near = last_seen.elapsed() < FORGET_AFTER;
                    if !is_near {
                        let _ = sender.send(EndpointInfo {
                            id: format!("{ADDRESS_PREFIX}{address}"),
                            ..Default::default()
                        });
                    }
                    is_near
                });
            }
            event = events.next() => {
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
                let previous = seen.insert(peer.address, (peer.clone(), Instant::now()));
                if previous.is_some_and(|(it, _)| it == peer) {
                    continue;
                }
                info!("Found {} over Bluetooth", peer.name);
                let _ = sender.send(EndpointInfo {
                    id: format!("{ADDRESS_PREFIX}{}", peer.address),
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

/// Neither side has to be paired for this.
pub async fn connect(address: &str) -> Result<rfcomm::Stream, anyhow::Error> {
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
    Ok(stream)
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
        assert_eq!(peer.address.to_string(), "02:11:22:33:44:55");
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
