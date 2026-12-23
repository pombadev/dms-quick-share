use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast::Sender;
use tokio::sync::mpsc::Receiver;
use tokio::sync::watch;
use tokio::time::{Instant, timeout, timeout_at};
use tokio_util::sync::CancellationToken;

use crate::channel::{self, ChannelMessage, MessageClient, Route, TransferKind};
use crate::errors::AppError;
use crate::hdl::network_change::{
    hand_over, introduced_endpoint, is_anyone_expected, read_short_frame,
};
use crate::hdl::interfaces;
use crate::hdl::{BluetoothOrigin, BoxedLink, bluetooth, InboundRequest, OutboundPayload, OutboundRequest, TransferState, Visibility};
use crate::utils::RemoteDeviceInfo;

const INNER_NAME: &str = "TcpServer";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Everything before the user is asked takes a few seconds at most, unless it's not a real transfer
const UNTIL_IT_ASKS: Duration = Duration::from_secs(60);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(15);

static OPEN_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

struct OpenConnection;

impl OpenConnection {
    fn new() -> Self {
        OPEN_CONNECTIONS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for OpenConnection {
    fn drop(&mut self) {
        OPEN_CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Changing networks would cut off any other transfer.
pub(crate) fn is_only_connection() -> bool {
    OPEN_CONNECTIONS.load(Ordering::SeqCst) <= 1
}

#[derive(Debug, Clone)]
pub struct SendInfo {
    pub id: String,
    pub name: String,
    pub addr: String,
    pub ob: OutboundPayload,
}

pub struct TcpServer {
    endpoint_id: [u8; 4],
    tcp_listener: TcpListener,
    sender: Sender<ChannelMessage>,
    connect_receiver: Receiver<SendInfo>,
    visibility: watch::Receiver<Visibility>,
}

impl TcpServer {
    pub fn new(
        endpoint_id: [u8; 4],
        tcp_listener: TcpListener,
        sender: Sender<ChannelMessage>,
        connect_receiver: Receiver<SendInfo>,
        visibility: watch::Receiver<Visibility>,
    ) -> Result<Self, anyhow::Error> {
        Ok(Self {
            endpoint_id,
            tcp_listener,
            sender,
            connect_receiver,
            visibility,
        })
    }

    pub async fn run(&mut self, ctk: CancellationToken) -> Result<(), anyhow::Error> {
        info!("{INNER_NAME}: service starting");

        loop {
            let cctk = ctk.clone();

            tokio::select! {
                _ = ctk.cancelled() => {
                    info!("{INNER_NAME}: tracker cancelled, breaking");
                    break;
                }
                Some(i) = self.connect_receiver.recv() => {
                    info!("{INNER_NAME}: connect_receiver: got {:?}", i);
                    let endpoint_id = self.endpoint_id;
                    let sender = self.sender.clone();
                    tokio::spawn(async move {
                        let id = i.id.clone();
                        if let Err(e) = Self::connect(endpoint_id, sender.clone(), cctk, i).await {
                            error!("{INNER_NAME}: error sending: {}", e);
                            let _ = sender.send(ChannelMessage {
                                id,
                                msg: channel::Message::Client(MessageClient {
                                    kind: TransferKind::Outbound,
                                    state: Some(TransferState::Disconnected),
                                    metadata: Default::default(),
                                }),
                            });
                        }
                    });
                }
                r = self.tcp_listener.accept() => {
                    match r {
                        Ok((socket, remote_addr)) => {
                            trace!("{INNER_NAME}: new client: {remote_addr}");
                            let is_open = is_open(*self.visibility.borrow());
                            tokio::spawn(receive_over_network(socket, remote_addr, self.sender.clone(), is_open));
                        }
                        Err(err) => {
                            error!("{INNER_NAME}: error accepting: {}", err);
                            break;
                        }
                    }
                }
            }
        }

        Ok(())
    }

    async fn connect(
        endpoint_id: [u8; 4],
        sender: Sender<ChannelMessage>,
        ctk: CancellationToken,
        si: SendInfo,
    ) -> Result<(), anyhow::Error> {
        debug!("{INNER_NAME}: Connecting to: {}", si.addr);
        let _open = OpenConnection::new();
        let id = si.id.clone();
        let bluetooth_address = si.addr.strip_prefix(bluetooth::ADDRESS_PREFIX);
        let _quiet = bluetooth_address.map(|_| bluetooth::QuietAir::new());
        let link: BoxedLink = match bluetooth_address {
            Some(address) => {
                let _ = sender.send(ChannelMessage {
                    id: id.clone(),
                    msg: channel::Message::Route(Route::Bluetooth),
                });
                bluetooth::connect(address).await?
            }
            None => Box::new(timeout(CONNECT_TIMEOUT, TcpStream::connect(si.addr.clone())).await??),
        };

        let mut or = OutboundRequest::new(
            endpoint_id,
            link,
            bluetooth_address.is_some(),
            si.id,
            sender.clone(),
            si.ob,
            RemoteDeviceInfo {
                device_type: crate::DeviceType::Unknown,
                name: si.name,
            },
        );

        if bluetooth_address.is_some_and(bluetooth::is_low_energy) {
            or.use_low_energy();
        }

        // Send connection request
        or.send_connection_request().await?;
        // Send UKEY init
        or.send_ukey2_client_init().await?;

        loop {
            tokio::select! {
                _ = ctk.cancelled() => {
                    info!("{INNER_NAME}: tracker cancelled, breaking");
                    break;
                },
                r = or.handle() => {
                    if let Err(e) = r {
                        match e.downcast_ref() {
                            Some(AppError::NotAnError) => break,
                            None => {
                                if or.state.state == TransferState::Initial {
                                    break;
                                }

                                if or.state.state != TransferState::Finished && or.state.state != TransferState::Cancelled {
                                    let _ = sender.send(ChannelMessage {
                                        id,
                                        msg: channel::Message::Client(MessageClient {
                                            kind: TransferKind::Outbound,
                                            state: Some(TransferState::Disconnected),
                                            metadata: Default::default()
                                        }),
                                    });
                                }
                                error!("{INNER_NAME}: error while handling client: {e} ({:?})", or.state.state);
                                break;
                            }
                        }
                    }
                }
            }
        }
        or.return_to_own_network().await;

        Ok(())
    }
}

/// While hidden, nobody gets to ask anything, even those who still know the address.
fn is_open(visibility: Visibility) -> bool {
    // Most tests stay hidden, so that they aren't announced on the real network
    let is_test = cfg!(debug_assertions) && std::env::var_os("QSHARE_OPEN_WHILE_HIDDEN").is_some();
    visibility != Visibility::Invisible || is_test
}

async fn receive_over_network(
    mut socket: TcpStream,
    address: SocketAddr,
    sender: Sender<ChannelMessage>,
    is_open: bool,
) {
    let is_welcome = is_open
        && socket
            .local_addr()
            .is_ok_and(|it| interfaces::may_use(it.ip()));
    // A transfer that began over Bluetooth may still continue here, also on a network made just for it
    if !is_welcome && !is_anyone_expected() {
        return;
    }
    let first_frame = match timeout(FIRST_FRAME_TIMEOUT, read_short_frame(&mut socket)).await {
        Ok(Ok(frame)) => frame,
        _ => {
            debug!("{INNER_NAME}: {address} connected but didn't say anything useful");
            return;
        }
    };
    match introduced_endpoint(&first_frame) {
        Some(endpoint_id) => hand_over(&endpoint_id, socket),
        None if !is_welcome => {}
        None => {
            receive(Box::new(socket), Some(first_frame), None, address.to_string(), sender).await;
        }
    }
}

/// Takes one incoming transfer from its first message to its last.
pub(crate) async fn receive(
    link: BoxedLink,
    first_frame: Option<Vec<u8>>,
    bluetooth: Option<BluetoothOrigin>,
    id: String,
    sender: Sender<ChannelMessage>,
) {
    let _open = OpenConnection::new();
    let mut request = InboundRequest::new(link, bluetooth, id.clone(), sender.clone());
    let mut result = match first_frame {
        Some(frame) => request.process_frame(frame).await,
        None => Ok(()),
    };
    let until = Instant::now() + UNTIL_IT_ASKS;
    while result.is_ok() {
        let has_asked = request.state.transfer_metadata.is_some();
        result = if has_asked {
            request.handle().await
        } else {
            let asking = timeout_at(until, request.handle()).await;
            asking.unwrap_or_else(|_| Err(anyhow::anyhow!("It never said what it wants to send")))
        };
    }
    if let Err(e) = result
        && e.downcast_ref::<AppError>().is_none()
        && request.state.state != TransferState::Initial
    {
        error!("{INNER_NAME}: error receiving: {e:#} ({:?})", request.state.state);
        if request.state.state != TransferState::Finished {
            let _ = sender.send(ChannelMessage {
                id,
                msg: channel::Message::Client(MessageClient {
                    kind: TransferKind::Inbound,
                    state: Some(TransferState::Disconnected),
                    metadata: Default::default(),
                }),
            });
        }
    }
    request.return_to_own_network().await;
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use tokio::sync::broadcast;

    use super::*;
    use crate::channel::TransferAction;
    use crate::hdl::info::TransferPayload;

    struct Outcome {
        routes: Vec<Route>,
        received: PathBuf,
    }

    fn test_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qshare-handover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        *crate::CUSTOM_DOWNLOAD.write().unwrap() = Some(dir.join("received"));
        dir
    }

    /// Sends a file over a pretend Bluetooth link to this same program.
    async fn send_over_bluetooth(file: &Path, sender_id: &[u8; 4], port: u16) -> Outcome {
        let (sender_side, receiver_side) = tokio::io::duplex(32 * 1024);
        let id = format!("bt:{}", String::from_utf8_lossy(sender_id));

        let (outgoing, _keep) = broadcast::channel(4096);
        let mut request = OutboundRequest::new(
            *sender_id,
            Box::new(sender_side),
            true,
            "out".into(),
            outgoing.clone(),
            OutboundPayload::Files(vec![file.to_string_lossy().into()]),
            RemoteDeviceInfo {
                name: "Receiver".into(),
                device_type: crate::DeviceType::Laptop,
            },
        );
        let sending = tokio::spawn(async move {
            request.send_connection_request().await.unwrap();
            request.send_ukey2_client_init().await.unwrap();
            while request.handle().await.is_ok() {}
            request.state.state.clone()
        });

        let (incoming, mut messages) = broadcast::channel(4096);
        let origin = BluetoothOrigin {
            endpoint_id: *b"RECV",
            port,
        };
        let link = Box::new(receiver_side);
        let receiving = tokio::spawn(receive(link, None, Some(origin), id, incoming.clone()));

        let mut routes = vec![];
        let received = loop {
            let ChannelMessage { id, msg } = messages.recv().await.unwrap();
            match msg {
                channel::Message::Route(route) => routes.push(route),
                channel::Message::Client(it) => match it.state.unwrap() {
                    TransferState::WaitingForUserConsent => {
                        // Long enough for an offer to arrive before the answer
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        let action = TransferAction::ConsentAccept;
                        let msg = channel::Message::Lib { action };
                        incoming.send(ChannelMessage { id, msg }).unwrap();
                    }
                    TransferState::Finished => match it.metadata.unwrap().payload {
                        Some(TransferPayload::Files(files)) => break PathBuf::from(&files[0]),
                        other => panic!("{other:?}"),
                    },
                    TransferState::Disconnected => panic!("receiving failed"),
                    _ => {}
                },
                _ => {}
            }
        };
        receiving.await.unwrap();
        assert_eq!(sending.await.unwrap(), TransferState::Finished);
        Outcome { routes, received }
    }

    fn sample_file(name: &str, size: usize) -> (PathBuf, Vec<u8>) {
        let content: Vec<u8> = (0..size).map(|it| (it * 31 % 251) as u8).collect();
        let path = test_dir().join(name);
        std::fs::write(&path, &content).unwrap();
        (path, content)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_transfer_moves_from_bluetooth_to_a_shared_network() {
        if crate::hdl::network_change::address_shared_with(None).is_none() {
            eprintln!("skipped: this computer isn't on a network");
            return;
        }
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, _) = broadcast::channel(16);
        tokio::spawn(async move {
            loop {
                let (socket, address) = listener.accept().await.unwrap();
                tokio::spawn(receive_over_network(socket, address, sender.clone(), true));
            }
        });

        let (file, content) = sample_file("moves.bin", 5_000_000);
        let outcome = send_over_bluetooth(&file, b"AAAA", port).await;
        assert_eq!(outcome.routes.last(), Some(&Route::SharedNetwork), "{:?}", outcome.routes);
        assert!(std::fs::read(outcome.received).unwrap() == content);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_transfer_stays_on_bluetooth_when_no_network_works() {
        let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = unused.local_addr().unwrap().port();
        drop(unused);

        let (file, content) = sample_file("stays.bin", 3_000_000);
        let outcome = send_over_bluetooth(&file, b"BBBB", port).await;
        assert!(!outcome.routes.contains(&Route::SharedNetwork), "{:?}", outcome.routes);
        assert!(std::fs::read(outcome.received).unwrap() == content);
    }
}
