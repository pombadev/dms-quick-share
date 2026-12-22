//! Moves a transfer that started over Bluetooth to Wi-Fi: the messages both sides exchange for it.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::anyhow;
use get_if_addrs::{IfAddr, get_if_addrs};
use once_cell::sync::Lazy;
use prost::Message;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::{BoxedLink, interfaces};
use super::borrowed_network::{Credentials, HostedNetwork, Joiner};
use crate::location_nearby_connections::bandwidth_upgrade_negotiation_frame::upgrade_path_info::{
    Medium, UpgradePathRequest, WifiHotspotCredentials, WifiLanSocket,
};
use crate::location_nearby_connections::bandwidth_upgrade_negotiation_frame::{
    ClientIntroduction, ClientIntroductionAck, EventType, UpgradePathInfo,
};
use crate::location_nearby_connections::{
    self, BandwidthUpgradeNegotiationFrame, MediumMetadata, MediumRole, OfflineFrame,
};

const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const WITH_PASSWORD: i32 = 1;

/// A connection that takes over from the Bluetooth one
#[derive(Debug)]
pub(super) struct NewLink {
    pub link: BoxedLink,
    /// The other device leaves encryption to the network it made, whose password it sent encrypted
    pub is_plain: bool,
}

#[derive(Debug, Clone)]
pub(super) enum Offer {
    /// The other device is already on a network that this computer is on too
    SharedNetwork(SocketAddrV4),
    /// The other device made a network for this
    ItsNetwork(Credentials),
}

pub(super) fn read_offer(offer: &UpgradePathInfo) -> Result<Offer, anyhow::Error> {
    let own_network = |ssid: &str, password: &str, gateway: &str, port: i32, frequency: i32| {
        let gateway: Ipv4Addr = gateway.parse()?;
        if !gateway.is_private() || ssid.is_empty() || password.is_empty() {
            return Err(anyhow!("The network's details are incomplete"));
        }
        Ok(Offer::ItsNetwork(Credentials {
            ssid: ssid.into(),
            password: password.into(),
            gateway: gateway.to_string(),
            port: port.try_into()?,
            frequency: frequency.try_into().ok(),
        }))
    };
    match offer.medium() {
        Medium::WifiLan => {
            let socket = offer.wifi_lan_socket.clone().unwrap_or_default();
            let address = <[u8; 4]>::try_from(socket.ip_address())
                .map(Ipv4Addr::from)
                .map_err(|_| anyhow!("Only IPv4 addresses can be used"))?;
            if !is_local(address) {
                return Err(anyhow!("{address} isn't on a local network"));
            }
            let port = socket.wifi_port().try_into()?;
            Ok(Offer::SharedNetwork(SocketAddrV4::new(address, port)))
        }
        Medium::WifiDirect => {
            let it = offer.wifi_direct_credentials.clone().unwrap_or_default();
            own_network(it.ssid(), it.password(), it.gateway(), it.port(), it.frequency())
        }
        Medium::WifiHotspot => {
            let it = offer.wifi_hotspot_credentials.clone().unwrap_or_default();
            own_network(it.ssid(), it.password(), it.gateway(), it.port(), it.frequency())
        }
        _ => Err(anyhow!("A kind of network that can't be used here")),
    }
}

fn is_local(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_link_local() || address.is_loopback()
}

pub(super) async fn connect(address: SocketAddrV4) -> Result<TcpStream, anyhow::Error> {
    Ok(timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await??)
}

/// Joins the other device's network and connects to it there.
pub(super) async fn join(
    joiner: Joiner,
    credentials: Credentials,
    offer: UpgradePathInfo,
    endpoint_id: [u8; 4],
) -> Result<NewLink, anyhow::Error> {
    introduce(joiner.join(&credentials).await?, &offer, endpoint_id).await
}

/// The first thing said on a new connection, before encryption carries over to it
pub(super) async fn introduce(
    mut socket: TcpStream,
    offer: &UpgradePathInfo,
    endpoint_id: [u8; 4],
) -> Result<NewLink, anyhow::Error> {
    let is_plain = offer.supports_disabling_encryption();
    let introduction = network_change_frame(BandwidthUpgradeNegotiationFrame {
        event_type: Some(EventType::ClientIntroduction.into()),
        client_introduction: Some(ClientIntroduction {
            endpoint_id: Some(String::from_utf8_lossy(&endpoint_id).into_owned()),
            supports_disabling_encryption: Some(is_plain),
        }),
        ..Default::default()
    });
    socket.write_all(&with_length(&introduction)).await?;
    if offer.supports_client_introduction_ack() {
        let reply = timeout(REPLY_TIMEOUT, read_short_frame(&mut socket)).await??;
        if event_of(&reply) != Some(EventType::ClientIntroductionAck) {
            return Err(anyhow!("Unexpected reply on the new network"));
        }
    }
    Ok(NewLink {
        link: Box::new(socket),
        is_plain,
    })
}

static EXPECTED: Lazy<Mutex<HashMap<String, oneshot::Sender<TcpStream>>>> =
    Lazy::new(Default::default);

/// A device that was told to come to this computer's usual port
#[derive(Debug)]
pub(super) struct ExpectedDevice {
    endpoint_id: String,
    arrival: oneshot::Receiver<TcpStream>,
}

impl ExpectedDevice {
    pub fn new(endpoint_id: String) -> Self {
        let (sender, arrival) = oneshot::channel();
        EXPECTED.lock().unwrap().insert(endpoint_id.clone(), sender);
        Self {
            endpoint_id,
            arrival,
        }
    }

    pub async fn arrives(mut self) -> Result<NewLink, anyhow::Error> {
        let mut socket = (&mut self.arrival).await?;
        let reply = network_change_frame(BandwidthUpgradeNegotiationFrame {
            event_type: Some(EventType::ClientIntroductionAck.into()),
            client_introduction_ack: Some(ClientIntroductionAck {}),
            ..Default::default()
        });
        socket.write_all(&with_length(&reply)).await?;
        socket.set_nodelay(true)?;
        Ok(NewLink {
            link: Box::new(socket),
            is_plain: false,
        })
    }
}

impl Drop for ExpectedDevice {
    fn drop(&mut self) {
        self.arrival.close();
        let mut expected = EXPECTED.lock().unwrap();
        if expected.get(&self.endpoint_id).is_some_and(|it| it.is_closed()) {
            expected.remove(&self.endpoint_id);
        }
    }
}

/// Whether this first frame of a connection continues a transfer that started over Bluetooth
pub(crate) fn introduced_endpoint(first_frame: &[u8]) -> Option<String> {
    let negotiation = OfflineFrame::decode(first_frame)
        .ok()?
        .v1?
        .bandwidth_upgrade_negotiation?;
    (negotiation.event_type() == EventType::ClientIntroduction)
        .then(|| negotiation.client_introduction?.endpoint_id)
        .flatten()
}

pub(crate) fn is_anyone_expected() -> bool {
    !EXPECTED.lock().unwrap().is_empty()
}

pub(crate) fn hand_over(endpoint_id: &str, socket: TcpStream) {
    let expected = EXPECTED.lock().unwrap().remove(endpoint_id);
    if expected.and_then(|it| it.send(socket).ok()).is_none() {
        warn!("A device came to continue a transfer that isn't waiting for it");
    }
}

pub(super) fn shared_network_offer(address: Ipv4Addr, port: u16) -> UpgradePathInfo {
    UpgradePathInfo {
        medium: Some(Medium::WifiLan.into()),
        wifi_lan_socket: Some(WifiLanSocket {
            ip_address: Some(address.octets().to_vec()),
            wifi_port: Some(port.into()),
        }),
        supports_client_introduction_ack: Some(true),
        ..Default::default()
    }
}

pub(super) fn hosted_network_offer(network: &HostedNetwork, port: u16) -> UpgradePathInfo {
    UpgradePathInfo {
        medium: Some(Medium::WifiHotspot.into()),
        wifi_hotspot_credentials: Some(WifiHotspotCredentials {
            ssid: Some(network.ssid.clone()),
            password: Some(network.password.clone()),
            port: Some(port.into()),
            gateway: Some(network.gateway.to_string()),
            frequency: Some(network.frequency),
        }),
        supports_client_introduction_ack: Some(true),
        ..Default::default()
    }
}

/// Asks the other device to make a network. A hotspot is asked for because that always comes with a
/// name and a password.
pub(super) fn network_request() -> UpgradePathInfo {
    UpgradePathInfo {
        medium: Some(Medium::WifiHotspot.into()),
        upgrade_path_request: Some(UpgradePathRequest {
            mediums: vec![Medium::WifiHotspot.into()],
            medium_meta_data: Some(MediumMetadata {
                supports_5_ghz: Some(true),
                ap_frequency: Some(-1),
                medium_role: Some(MediumRole {
                    support_wifi_direct_group_owner: Some(false),
                    support_wifi_direct_group_client: Some(true),
                    support_wifi_hotspot_host: Some(false),
                    support_wifi_hotspot_client: Some(true),
                }),
                supported_wifi_direct_auth_types: vec![WITH_PASSWORD],
                ..Default::default()
            }),
        }),
        ..Default::default()
    }
}

/// Tells the other device that it's the one that has to make a network.
pub(super) fn join_only_metadata(ap_frequency: Option<i32>) -> MediumMetadata {
    MediumMetadata {
        supports_5_ghz: Some(true),
        ap_frequency,
        medium_role: Some(MediumRole {
            support_wifi_direct_group_owner: Some(false),
            support_wifi_direct_group_client: Some(true),
            support_wifi_hotspot_host: Some(false),
            support_wifi_hotspot_client: Some(false),
        }),
        supported_wifi_direct_auth_types: vec![WITH_PASSWORD],
        ..Default::default()
    }
}

/// This computer's address on the network where `other` is. When that isn't known, the network it
/// normally uses is the best guess.
pub(crate) fn address_shared_with(other: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    let Some(other) = other else {
        return usual_address().filter(|it| interfaces::may_use((*it).into()));
    };
    let own = get_if_addrs().ok()?.into_iter().find_map(|it| {
        let IfAddr::V4(own) = it.addr else {
            return None;
        };
        is_same_network(own.ip, other, own.netmask).then_some(own.ip)
    });
    own.filter(|it| interfaces::may_use((*it).into()))
}

fn is_same_network(a: Ipv4Addr, b: Ipv4Addr, mask: Ipv4Addr) -> bool {
    let mask = u32::from(mask);
    mask != 0 && u32::from(a) & mask == u32::from(b) & mask
}

/// Connecting a UDP socket sends nothing; it only looks up the route.
fn usual_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()? {
        std::net::SocketAddr::V4(it) if is_local(*it.ip()) => Some(*it.ip()),
        _ => None,
    }
}

pub(super) fn network_change_frame(negotiation: BandwidthUpgradeNegotiationFrame) -> OfflineFrame {
    OfflineFrame {
        version: Some(location_nearby_connections::offline_frame::Version::V1.into()),
        v1: Some(location_nearby_connections::V1Frame {
            r#type: Some(
                location_nearby_connections::v1_frame::FrameType::BandwidthUpgradeNegotiation
                    .into(),
            ),
            bandwidth_upgrade_negotiation: Some(negotiation),
            ..Default::default()
        }),
    }
}

fn event_of(frame: &[u8]) -> Option<EventType> {
    let v1 = OfflineFrame::decode(frame).ok()?.v1?;
    Some(v1.bandwidth_upgrade_negotiation?.event_type())
}

fn with_length(frame: &OfflineFrame) -> Vec<u8> {
    let frame = frame.encode_to_vec();
    [&(frame.len() as u32).to_be_bytes(), frame.as_slice()].concat()
}

/// For what is said before encryption starts, which is never long
pub(crate) async fn read_short_frame(
    socket: &mut (impl AsyncRead + Unpin),
) -> Result<Vec<u8>, anyhow::Error> {
    const MAX_LENGTH: u32 = 64 * 1024;
    let length = socket.read_u32().await?;
    if length > MAX_LENGTH {
        return Err(anyhow!("The first message is too long"));
    }
    let mut frame = vec![0; length as usize];
    socket.read_exact(&mut frame).await?;
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_survive_the_trip() {
        let address = Ipv4Addr::new(192, 168, 1, 20);
        let offer = read_offer(&shared_network_offer(address, 4000)).unwrap();
        assert!(matches!(offer, Offer::SharedNetwork(it) if it == SocketAddrV4::new(address, 4000)));

        let network = HostedNetwork {
            ssid: "DIRECT-ab".into(),
            password: "secret-password".into(),
            gateway: Ipv4Addr::new(10, 42, 0, 1),
            frequency: 2437,
        };
        let Offer::ItsNetwork(it) = read_offer(&hosted_network_offer(&network, 4000)).unwrap()
        else {
            panic!("not a network of its own")
        };
        assert_eq!((it.ssid.as_str(), it.port), ("DIRECT-ab", 4000));
        assert_eq!((it.gateway.as_str(), it.frequency), ("10.42.0.1", Some(2437)));
    }

    #[test]
    fn nothing_outside_a_local_network_is_contacted() {
        assert!(read_offer(&shared_network_offer(Ipv4Addr::new(8, 8, 8, 8), 80)).is_err());
        assert!(read_offer(&shared_network_offer(Ipv4Addr::UNSPECIFIED, 80)).is_err());
        assert!(read_offer(&UpgradePathInfo::default()).is_err());
        let mut no_password = hosted_network_offer(
            &HostedNetwork {
                ssid: "a".into(),
                password: String::new(),
                gateway: Ipv4Addr::new(10, 0, 0, 1),
                frequency: 2437,
            },
            1,
        );
        assert!(read_offer(&no_password).is_err());
        no_password.wifi_hotspot_credentials = None;
        assert!(read_offer(&no_password).is_err());
    }

    #[test]
    fn networks_are_compared_by_their_mask() {
        let ip = |last, third| Ipv4Addr::new(192, 168, third, last);
        let mask = Ipv4Addr::new(255, 255, 255, 0);
        assert!(is_same_network(ip(2, 1), ip(9, 1), mask));
        assert!(!is_same_network(ip(2, 1), ip(9, 2), mask));
        assert!(!is_same_network(ip(2, 1), ip(9, 1), Ipv4Addr::UNSPECIFIED));
    }
}
