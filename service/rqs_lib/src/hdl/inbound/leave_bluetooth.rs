//! Moves a transfer that arrives over Bluetooth to Wi-Fi.
//!
//! A network both devices are on is tried first, since that disturbs nothing. Anything that takes this
//! computer off its own network waits until the user accepted the transfer.

use std::future::pending;
use std::net::Ipv4Addr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout};

use super::InboundRequest;
use crate::TransferState;
use crate::channel::{self, ChannelMessage, Route, Wifi};
use crate::hdl::borrowed_network::BorrowedNetwork;
use crate::hdl::network_change::{self, ExpectedDevice, NewLink, Offer};
use crate::location_nearby_connections::bandwidth_upgrade_negotiation_frame::{
    EventType, UpgradePathInfo,
};
use crate::location_nearby_connections::{
    BandwidthUpgradeNegotiationFrame, ConnectionRequestFrame,
};
use crate::manager::is_only_connection;

/// Sent over Bluetooth sooner than a network could be made for it
const SMALL_TRANSFER: u64 = 1024 * 1024;
/// A phone can take a while to get back on its network after it looked for devices
const SHARED_NETWORK_TIMEOUT: Duration = Duration::from_secs(30);
const SHARED_NETWORK_TIMEOUT_ONCE_ACCEPTED: Duration = Duration::from_secs(8);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(4);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const ARRIVAL_TIMEOUT: Duration = Duration::from_secs(45);
/// The other device first finishes what it was sending
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(25);
const GOODBYE_TIMEOUT: Duration = Duration::from_secs(2);

/// What is needed to continue a transfer elsewhere when it starts over Bluetooth
#[derive(Debug, Clone, Copy)]
pub struct BluetoothOrigin {
    pub endpoint_id: [u8; 4],
    /// Where this computer accepts connections
    pub port: u16,
}

#[derive(Debug)]
struct Attempt<T>(JoinHandle<Result<T, anyhow::Error>>);

impl<T> Attempt<T> {
    async fn result(&mut self) -> Result<T, anyhow::Error> {
        (&mut self.0).await?
    }
}

impl<T> Drop for Attempt<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Debug, Default)]
enum Step {
    #[default]
    Settled,
    NextAt(Instant),
    WaitingForAnswer,
    Offered {
        attempt: Attempt<NewLink>,
        until: Instant,
        is_shared: bool,
    },
    /// Waiting for the other device to make a network
    Asked {
        until: Instant,
    },
    Joining(Attempt<NewLink>),
    Making(Attempt<UpgradePathInfo>),
    Leaving {
        link: NewLink,
        until: Instant,
        is_free_to_go: bool,
    },
}

#[derive(Debug)]
pub(super) enum StepEvent {
    Due,
    TimedOut,
    NetworkMade(UpgradePathInfo),
    Connected(NewLink),
    Failed(anyhow::Error),
}

#[derive(Debug)]
pub(super) struct LeavingBluetooth {
    origin: BluetoothOrigin,
    their_endpoint_id: String,
    their_address: Option<Ipv4Addr>,
    they_can_make_a_network: bool,
    was_offered_shared_once_accepted: bool,
    was_asked: bool,
    did_make_network: bool,
    /// The other device already said it sent its last message over Bluetooth
    they_are_done: bool,
    network: Option<BorrowedNetwork>,
    route: Route,
    step: Step,
}

impl LeavingBluetooth {
    pub fn new(origin: BluetoothOrigin) -> Self {
        Self {
            origin,
            their_endpoint_id: String::new(),
            their_address: None,
            they_can_make_a_network: false,
            was_offered_shared_once_accepted: false,
            was_asked: false,
            did_make_network: false,
            they_are_done: false,
            network: None,
            route: Route::Bluetooth,
            step: Step::Settled,
        }
    }

    pub fn learn(&mut self, request: &ConnectionRequestFrame) {
        self.their_endpoint_id = request.endpoint_id().into();
        let Some(metadata) = &request.medium_metadata else {
            return;
        };
        self.their_address = <[u8; 4]>::try_from(metadata.ip_address())
            .ok()
            .map(Ipv4Addr::from)
            .filter(|it| !it.is_unspecified());
        self.they_can_make_a_network = metadata.medium_role.as_ref().is_some_and(|it| {
            it.support_wifi_direct_group_owner() || it.support_wifi_hotspot_host()
        });
    }

    /// Safe to drop and call again; nothing is lost.
    pub async fn next_event(&mut self) -> StepEvent {
        let connected = |result| match result {
            Ok(link) => StepEvent::Connected(link),
            Err(e) => StepEvent::Failed(e),
        };
        match &mut self.step {
            Step::Settled | Step::WaitingForAnswer => pending().await,
            Step::NextAt(at) => {
                sleep_until(*at).await;
                StepEvent::Due
            }
            Step::Asked { until } | Step::Leaving { until, .. } => {
                sleep_until(*until).await;
                StepEvent::TimedOut
            }
            Step::Offered { attempt, until, .. } => tokio::select! {
                result = attempt.result() => connected(result),
                _ = sleep_until(*until) => StepEvent::TimedOut,
            },
            Step::Joining(attempt) => connected(attempt.result().await),
            Step::Making(attempt) => match attempt.result().await {
                Ok(offer) => StepEvent::NetworkMade(offer),
                Err(e) => StepEvent::Failed(e),
            },
        }
    }
}

impl InboundRequest {
    pub(super) fn started_over_bluetooth(&self) -> bool {
        self.leaving.is_some()
    }

    pub(super) fn start_leaving_bluetooth(&mut self) {
        if let Some(leaving) = &mut self.leaving {
            leaving.step = Step::NextAt(Instant::now());
        }
    }

    pub(super) fn show_route(&mut self) {
        if let Some(route) = self.leaving.as_ref().map(|it| it.route) {
            self.announce(channel::Message::Route(route));
        }
    }

    fn set_route(&mut self, route: Route) {
        if let Some(leaving) = &mut self.leaving {
            leaving.route = route;
        }
        // Nothing is shown before the user is asked
        if self.state.transfer_metadata.is_some() {
            self.show_route();
        }
    }

    fn announce(&self, msg: channel::Message) {
        let _ = self.sender.send(ChannelMessage {
            id: self.state.id.clone(),
            msg,
        });
    }

    pub(super) fn leave_bluetooth_once_accepted(&mut self) {
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        match &mut leaving.step {
            Step::WaitingForAnswer | Step::NextAt(_) => {
                leaving.step = Step::NextAt(Instant::now());
            }
            Step::Offered { until, .. } => {
                *until = (*until).min(Instant::now() + SHARED_NETWORK_TIMEOUT_ONCE_ACCEPTED);
            }
            _ => {}
        }
    }

    pub(super) async fn process_step(&mut self, event: StepEvent) -> Result<(), anyhow::Error> {
        match event {
            StepEvent::Due => self.try_next_way().await,
            StepEvent::NetworkMade(offer) => self.offer(offer, ARRIVAL_TIMEOUT, false).await,
            StepEvent::Connected(link) => self.start_handover(link).await,
            StepEvent::Failed(e) => {
                info!("That way to Wi-Fi didn't work: {e:#}");
                self.way_failed();
                Ok(())
            }
            StepEvent::TimedOut => {
                let leaving = self.leaving.as_ref().map(|it| (&it.step, it.they_are_done));
                match leaving {
                    Some((Step::Leaving { .. }, true)) => self.finish_handover().await,
                    Some((Step::Leaving { .. }, false)) => {
                        Err(anyhow::anyhow!("The other device didn't finish changing networks"))
                    }
                    _ => {
                        info!("That way to Wi-Fi took too long");
                        self.way_failed();
                        Ok(())
                    }
                }
            }
        }
    }

    fn way_failed(&mut self) {
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        let is_accepted = self.state.state == TransferState::ReceivingFiles;
        let pause = match leaving.step {
            Step::Offered { is_shared: true, .. } if !is_accepted => TRY_AGAIN_AFTER,
            _ => Duration::ZERO,
        };
        leaving.step = Step::NextAt(Instant::now() + pause);
    }

    async fn try_next_way(&mut self) -> Result<(), anyhow::Error> {
        let is_accepted = self.state.state == TransferState::ReceivingFiles;
        let total = self
            .state
            .transfer_metadata
            .as_ref()
            .map_or(0, |it| it.total_bytes);
        let Some(leaving) = &mut self.leaving else {
            return Ok(());
        };

        let shared_address = network_change::address_shared_with(leaving.their_address)
            .filter(|_| !leaving.was_offered_shared_once_accepted)
            .filter(|_| !leaving.their_endpoint_id.is_empty());
        if let Some(address) = shared_address {
            leaving.was_offered_shared_once_accepted = is_accepted;
            let offer = network_change::shared_network_offer(address, leaving.origin.port);
            let time = if is_accepted {
                SHARED_NETWORK_TIMEOUT_ONCE_ACCEPTED
            } else {
                SHARED_NETWORK_TIMEOUT
            };
            return self.offer(offer, time, true).await;
        }
        if !is_accepted {
            leaving.step = Step::WaitingForAnswer;
            return Ok(());
        }
        if total <= SMALL_TRANSFER || !is_only_connection() || !BorrowedNetwork::is_possible().await
        {
            self.stay_on_bluetooth();
            return Ok(());
        }
        if leaving.they_can_make_a_network && !leaving.was_asked {
            leaving.was_asked = true;
            leaving.step = Step::Asked {
                until: Instant::now() + REQUEST_TIMEOUT,
            };
            self.set_route(Route::AskingForNetwork);
            return self
                .send_network_change(
                    EventType::UpgradePathRequest,
                    Some(network_change::network_request()),
                )
                .await;
        }
        if !leaving.did_make_network {
            leaving.did_make_network = true;
            self.make_network().await;
            return Ok(());
        }
        self.stay_on_bluetooth();
        Ok(())
    }

    fn stay_on_bluetooth(&mut self) {
        self.set_route(Route::BluetoothOnly);
        let network = self.leaving.as_mut().and_then(|it| {
            it.step = Step::Settled;
            it.network.take()
        });
        if let Some(network) = network {
            let (id, sender) = (self.state.id.clone(), self.sender.clone());
            tokio::spawn(return_home(network, id, sender));
        }
    }

    async fn offer(
        &mut self,
        offer: UpgradePathInfo,
        time: Duration,
        is_shared: bool,
    ) -> Result<(), anyhow::Error> {
        let Some(leaving) = &mut self.leaving else {
            return Ok(());
        };
        let device = ExpectedDevice::new(leaving.their_endpoint_id.clone());
        leaving.step = Step::Offered {
            attempt: Attempt(tokio::spawn(device.arrives())),
            until: Instant::now() + time,
            is_shared,
        };
        self.send_network_change(EventType::UpgradePathAvailable, Some(offer))
            .await
    }

    /// From here on, this computer goes back to its own network whatever happens.
    async fn prepare_network(&mut self) -> Result<(), anyhow::Error> {
        if self.leaving.as_ref().is_some_and(|it| it.network.is_none()) {
            let network = BorrowedNetwork::prepare().await?;
            if let Some(leaving) = &mut self.leaving {
                leaving.network = Some(network);
            }
            self.announce(channel::Message::Wifi(Wifi::Away));
        }
        Ok(())
    }

    async fn make_network(&mut self) {
        self.set_route(Route::MakingNetwork);
        if let Err(e) = self.prepare_network().await {
            warn!("Can't leave the current network: {e:#}");
            return self.stay_on_bluetooth();
        }
        if let Some(leaving) = &mut self.leaving
            && let Some(network) = &leaving.network
        {
            let (joiner, port) = (network.joiner(), leaving.origin.port);
            leaving.step = Step::Making(Attempt(tokio::spawn(async move {
                let network = joiner.host().await?;
                Ok(network_change::hosted_network_offer(&network, port))
            })));
        }
    }

    async fn join_network(&mut self, offer: UpgradePathInfo) -> Result<(), anyhow::Error> {
        let credentials = match network_change::read_offer(&offer) {
            Ok(Offer::ItsNetwork(credentials)) => credentials,
            Ok(Offer::SharedNetwork(_)) | Err(_) => {
                self.way_failed();
                return self
                    .send_network_change(EventType::UpgradeFailure, Some(offer))
                    .await;
            }
        };
        self.set_route(if credentials.is_on_slow_band() {
            Route::JoiningSlowNetwork
        } else {
            Route::JoiningNetwork
        });
        if let Err(e) = self.prepare_network().await {
            warn!("Can't leave the current network: {e:#}");
            self.stay_on_bluetooth();
            return self
                .send_network_change(EventType::UpgradeFailure, Some(offer))
                .await;
        }
        if let Some(leaving) = &mut self.leaving
            && let Some(network) = &leaving.network
        {
            let join = network_change::join(
                network.joiner(),
                credentials,
                offer,
                leaving.origin.endpoint_id,
            );
            leaving.step = Step::Joining(Attempt(tokio::spawn(join)));
        }
        Ok(())
    }

    pub(super) async fn process_network_change(
        &mut self,
        negotiation: BandwidthUpgradeNegotiationFrame,
    ) -> Result<(), anyhow::Error> {
        let Some(leaving) = &mut self.leaving else {
            return Ok(());
        };
        match (negotiation.event_type(), &mut leaving.step) {
            (EventType::UpgradePathAvailable, Step::Asked { .. }) => {
                self.join_network(negotiation.upgrade_path_info.unwrap_or_default())
                    .await
            }
            (EventType::UpgradePathAvailable, _) => {
                self.send_network_change(EventType::UpgradeFailure, negotiation.upgrade_path_info)
                    .await
            }
            (EventType::UpgradeFailure, Step::Asked { .. } | Step::Offered { .. }) => {
                info!("The other device can't get to Wi-Fi that way");
                self.way_failed();
                Ok(())
            }
            (EventType::LastWriteToPriorChannel, step) => {
                leaving.they_are_done = true;
                let Step::Leaving { is_free_to_go, .. } = step else {
                    return Ok(());
                };
                let is_free_to_go = *is_free_to_go;
                self.send_network_change(EventType::SafeToClosePriorChannel, None)
                    .await?;
                if is_free_to_go {
                    self.finish_handover().await?;
                }
                Ok(())
            }
            (EventType::SafeToClosePriorChannel, Step::Leaving { is_free_to_go, .. }) => {
                *is_free_to_go = true;
                if leaving.they_are_done {
                    self.finish_handover().await?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    async fn start_handover(&mut self, link: NewLink) -> Result<(), anyhow::Error> {
        let Some(leaving) = &mut self.leaving else {
            return Ok(());
        };
        leaving.step = Step::Leaving {
            link,
            until: Instant::now() + HANDOVER_TIMEOUT,
            is_free_to_go: false,
        };
        let they_are_done = leaving.they_are_done;
        self.send_network_change(EventType::LastWriteToPriorChannel, None)
            .await?;
        if they_are_done {
            self.send_network_change(EventType::SafeToClosePriorChannel, None)
                .await?;
        }
        Ok(())
    }

    async fn finish_handover(&mut self) -> Result<(), anyhow::Error> {
        let Some(leaving) = &mut self.leaving else {
            return Ok(());
        };
        let Step::Leaving { link, .. } = std::mem::take(&mut leaving.step) else {
            return Ok(());
        };
        let route = if leaving.network.is_some() {
            Route::OwnNetwork
        } else {
            Route::SharedNetwork
        };
        self.state.encryption_done = false;
        // The other device may have hung up on Bluetooth already
        let _ = self.disconnection().await;
        self.state.encryption_done = true;

        let mut old_link = std::mem::replace(&mut self.socket, link.link);
        tokio::spawn(async move {
            let _ = timeout(GOODBYE_TIMEOUT, old_link.read(&mut [0; 64])).await;
        });
        self.is_plain = link.is_plain;
        info!("The transfer continues over Wi-Fi ({route:?})");
        self.set_route(route);
        self.send_keepalive(false).await
    }

    async fn send_network_change(
        &mut self,
        event: EventType,
        upgrade_path_info: Option<UpgradePathInfo>,
    ) -> Result<(), anyhow::Error> {
        let frame = network_change::network_change_frame(BandwidthUpgradeNegotiationFrame {
            event_type: Some(event.into()),
            upgrade_path_info,
            ..Default::default()
        });
        self.encrypt_and_send(&frame).await
    }

    /// Does nothing unless the transfer moved this computer to another network.
    pub async fn return_to_own_network(&mut self) {
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        leaving.step = Step::Settled;
        let Some(network) = leaving.network.take() else {
            return;
        };
        // Leaving at once would lose the goodbye that is still on its way
        let _ = self.socket.shutdown().await;
        let _ = timeout(GOODBYE_TIMEOUT, tokio::io::copy(&mut self.socket, &mut tokio::io::sink()))
            .await;
        return_home(network, self.state.id.clone(), self.sender.clone()).await;
    }
}

async fn return_home(
    network: BorrowedNetwork,
    id: String,
    sender: tokio::sync::broadcast::Sender<ChannelMessage>,
) {
    let announce = |wifi| {
        let _ = sender.send(ChannelMessage {
            id: id.clone(),
            msg: channel::Message::Wifi(wifi),
        });
    };
    announce(Wifi::Returning);
    let is_back = network.leave().await;
    announce(if is_back { Wifi::Back } else { Wifi::Stuck });
}
