use crate::{TransferState, hdl::info::TransferMetadata};

#[derive(Debug, Clone, PartialEq)]
pub enum TransferAction {
    ConsentAccept,
    ConsentDecline,
    TransferCancel,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransferKind {
    Inbound,
    Outbound,
}

#[derive(Debug, Clone)]
pub struct MessageClient {
    pub kind: TransferKind,
    pub state: Option<TransferState>,
    pub metadata: Option<TransferMetadata>,
}

/// How a transfer that started over Bluetooth is getting its data across
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Bluetooth,
    /// Moved to a network that both devices were on already
    SharedNetwork,
    /// Waiting for the other device to make a network
    AskingForNetwork,
    JoiningNetwork,
    /// The same, but it's on the band that Bluetooth uses too
    JoiningSlowNetwork,
    /// This computer is making a network for the other device to join
    MakingNetwork,
    OwnNetwork,
    /// No network could be used, so files go over Bluetooth
    BluetoothOnly,
}

/// What a transfer is doing to this computer's own Wi-Fi connection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wifi {
    Away,
    Returning,
    Back,
    Stuck,
}

// TODO: This should be separate structs
#[derive(Debug, Clone)]
pub enum Message {
    Lib { action: TransferAction },
    Client(MessageClient),
    Route(Route),
    Wifi(Wifi),
}

impl Message {
    pub fn as_client(&self) -> Option<&MessageClient> {
        match self {
            Message::Client(message_client) => Some(message_client),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelMessage {
    pub id: String,
    pub msg: Message,
}
