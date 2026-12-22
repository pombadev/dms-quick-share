//! Carries a transfer inside the messages that phones exchange over Bluetooth Low Energy.
//!
//! The formats were worked out by open-quickshare (GPL-3.0), which this follows.

use std::collections::VecDeque;

use anyhow::bail;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};

use super::bluetooth::SERVICE_ID_HASH;

const CONTROL: [u8; 3] = [0; 3];
const MAX_MESSAGE: usize = 1024 * 1024;
pub(super) const PIPE_SIZE: usize = 64 * 1024;

/// A way to pass whole messages between two devices
pub(super) trait Messages {
    /// `None` once the other side is gone. Safe to drop and call again.
    async fn receive(&mut self) -> Result<Option<Vec<u8>>, anyhow::Error>;
    async fn send(&mut self, message: &[u8]) -> Result<(), anyhow::Error>;
    /// Whether the other side stops sending until it hears what arrived
    const NEEDS_RECEIPTS: bool;
}

/// Passes everything on between `messages` and the transfer at the other end of `pipe`.
pub(super) async fn carry(
    mut messages: impl Messages,
    first: Option<Vec<u8>>,
    mut pipe: DuplexStream,
) -> Result<(), anyhow::Error> {
    // Without this a phone waits four seconds before it goes on
    messages.send(&introduction()).await?;

    let mut outgoing = Vec::new();
    let mut buffer = vec![0; 16 * 1024];
    let mut next = first;
    loop {
        if let Some(message) = next.take() {
            match read_message(&message) {
                Received::Data(data) => {
                    if pipe.write_all(data).await.is_err() {
                        break;
                    }
                    if needs_receipts(&messages) && !data.is_empty() {
                        messages.send(&receipt(data.len())).await?;
                    }
                }
                Received::Goodbye => return Ok(()),
                Received::Other => {}
            }
        }
        tokio::select! {
            message = messages.receive() => match message? {
                Some(message) => next = Some(message),
                None => return Ok(()),
            },
            count = pipe.read(&mut buffer) => {
                let count = count?;
                if count == 0 {
                    break;
                }
                outgoing.extend_from_slice(&buffer[..count]);
                while let Some(frame) = take_frame(&mut outgoing)? {
                    messages.send(&[&SERVICE_ID_HASH, frame.as_slice()].concat()).await?;
                }
            }
        }
    }
    messages.send(&goodbye()).await
}

fn needs_receipts<M: Messages>(_: &M) -> bool {
    M::NEEDS_RECEIPTS
}

#[derive(Debug, PartialEq)]
enum Received<'a> {
    Data(&'a [u8]),
    Goodbye,
    Other,
}

fn read_message(message: &[u8]) -> Received<'_> {
    const GOODBYE: [u8; 2] = [8, 2];
    match message.split_at_checked(3) {
        Some((kind, data)) if kind == SERVICE_ID_HASH => Received::Data(data),
        Some((kind, control)) if kind == CONTROL && control.starts_with(&GOODBYE) => Received::Goodbye,
        _ => Received::Other,
    }
}

fn introduction() -> Vec<u8> {
    const SOCKET_VERSION: [u8; 2] = [0x10, 2];
    control(1, 0x12, &SOCKET_VERSION)
}

fn goodbye() -> Vec<u8> {
    control(2, 0x1a, &[])
}

fn receipt(mut size: usize) -> Vec<u8> {
    let mut field = vec![0x10];
    while size > 0x7f {
        field.push(size as u8 | 0x80);
        size >>= 7;
    }
    field.push(size as u8);
    control(3, 0x22, &field)
}

/// A small protobuf message, written by hand: its kind, and the details of that kind.
fn control(kind: u8, details_tag: u8, extra: &[u8]) -> Vec<u8> {
    let mut details = vec![0x0a, SERVICE_ID_HASH.len() as u8];
    details.extend_from_slice(&SERVICE_ID_HASH);
    details.extend_from_slice(extra);
    let mut message = CONTROL.to_vec();
    message.extend_from_slice(&[8, kind, details_tag, details.len() as u8]);
    message.extend_from_slice(&details);
    message
}

/// Takes a complete frame off the front, its length included.
fn take_frame(buffer: &mut Vec<u8>) -> Result<Option<Vec<u8>>, anyhow::Error> {
    let Some(length) = buffer.first_chunk::<4>() else {
        return Ok(None);
    };
    let length = u32::from_be_bytes(*length) as usize;
    if length > MAX_MESSAGE {
        bail!("A message of {length} bytes is too long");
    }
    let end = 4 + length;
    Ok((buffer.len() >= end).then(|| buffer.drain(..end).collect()))
}

/// Messages over a plain stream, each with its length in front
#[derive(Debug)]
pub(super) struct Framed<S> {
    stream: S,
    received: Vec<u8>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Framed<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            received: vec![],
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Messages for Framed<S> {
    const NEEDS_RECEIPTS: bool = true;

    async fn receive(&mut self) -> Result<Option<Vec<u8>>, anyhow::Error> {
        loop {
            if let Some(frame) = take_frame(&mut self.received)? {
                return Ok(Some(frame[4..].to_vec()));
            }
            if self.stream.read_buf(&mut self.received).await? == 0 {
                return Ok(None);
            }
        }
    }

    async fn send(&mut self, message: &[u8]) -> Result<(), anyhow::Error> {
        let frame = [&(message.len() as u32).to_be_bytes(), message].concat();
        self.stream.write_all(&frame).await?;
        Ok(())
    }
}

const PACKET_CONTROL: u8 = 0x80;
const PACKET_FIRST: u8 = 0x08;
const PACKET_LAST: u8 = 0x04;
const PACKET_VERSION: u16 = 1;

/// Cuts messages into the small numbered packets that fit in a Bluetooth attribute, and back
#[derive(Debug)]
pub(super) struct Packets {
    max_size: usize,
    next_number: u8,
    partial: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Packet {
    Message(Vec<u8>),
    Incomplete,
    Goodbye,
}

impl Packets {
    /// Answers a request to connect. Anything else isn't the start of a conversation.
    pub fn accept(request: &[u8]) -> Option<(Self, Vec<u8>)> {
        const SMALLEST: u16 = 20;
        const LARGEST: u16 = 509;
        const WITHOUT_SIZE: u16 = 100;
        if *request.first()? & (PACKET_CONTROL | 0x0f) != PACKET_CONTROL {
            return None;
        }
        let wanted = request
            .get(5..7)
            .map_or(WITHOUT_SIZE, |it| u16::from_be_bytes([it[0], it[1]]));
        let size = wanted.clamp(SMALLEST, LARGEST);
        let mut answer = vec![PACKET_CONTROL | 1];
        answer.extend_from_slice(&PACKET_VERSION.to_be_bytes());
        answer.extend_from_slice(&size.to_be_bytes());
        let packets = Self {
            max_size: size as usize,
            next_number: 1,
            partial: vec![],
        };
        Some((packets, answer))
    }

    pub fn split(&mut self, message: &[u8]) -> VecDeque<Vec<u8>> {
        let mut packets: VecDeque<Vec<u8>> = message
            .chunks(self.max_size - 1)
            .map(|chunk| {
                let number = self.next_number;
                self.next_number = (number + 1) % 8;
                [&[number << 4], chunk].concat()
            })
            .collect();
        if let Some(first) = packets.front_mut() {
            first[0] |= PACKET_FIRST;
        }
        if let Some(last) = packets.back_mut() {
            last[0] |= PACKET_LAST;
        }
        packets
    }

    pub fn join(&mut self, packet: &[u8]) -> Result<Packet, anyhow::Error> {
        const ERROR: u8 = 2;
        let Some((&header, data)) = packet.split_first() else {
            return Ok(Packet::Incomplete);
        };
        if header & PACKET_CONTROL != 0 {
            let is_error = header & 0x0f == ERROR;
            return Ok(if is_error { Packet::Goodbye } else { Packet::Incomplete });
        }
        if header & PACKET_FIRST != 0 {
            self.partial.clear();
        }
        self.partial.extend_from_slice(data);
        if self.partial.len() > MAX_MESSAGE {
            bail!("A message in packets is too long");
        }
        Ok(if header & PACKET_LAST != 0 {
            Packet::Message(std::mem::take(&mut self.partial))
        } else {
            Packet::Incomplete
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_messages_match_what_phones_send() {
        assert_eq!(introduction(), [0, 0, 0, 8, 1, 0x12, 7, 0x0a, 3, 0xfc, 0x9f, 0x5e, 0x10, 2]);
        let of_300 = [0, 0, 0, 8, 3, 0x22, 8, 0x0a, 3, 0xfc, 0x9f, 0x5e, 0x10, 0xac, 2];
        assert_eq!(receipt(300), of_300);
        assert_eq!(read_message(&goodbye()), Received::Goodbye);
        assert_eq!(read_message(&introduction()), Received::Other);
        assert_eq!(read_message(&[0xfc, 0x9f, 0x5e, 5]), Received::Data(&[5]));
        assert_eq!(read_message(&[0xfc]), Received::Other);
    }

    #[test]
    fn messages_survive_being_cut_into_packets() {
        let (mut sender, answer) = Packets::accept(&[0x80, 0, 1, 0, 1, 0, 50]).unwrap();
        assert_eq!(answer, [0x81, 0, 1, 0, 50]);
        let (mut receiver, _) = Packets::accept(&[0x80]).unwrap();
        for size in [1, 49, 50, 1000] {
            let message: Vec<u8> = (0..size).map(|it| it as u8).collect();
            let packets = sender.split(&message);
            assert!(packets.iter().all(|it| it.len() <= 50));
            let last = packets.len() - 1;
            for (index, packet) in packets.iter().enumerate() {
                let joined = receiver.join(packet).unwrap();
                let expected = if index == last { Packet::Message(message.clone()) } else { Packet::Incomplete };
                assert_eq!(joined, expected);
            }
        }
        assert_eq!(receiver.join(&[0x82]).unwrap(), Packet::Goodbye);
        assert!(Packets::accept(&[0x0c, 1]).is_none());
        assert!(Packets::accept(&[]).is_none());
    }

    #[test]
    fn endless_messages_are_refused() {
        assert!(take_frame(&mut vec![0xff; 8]).is_err());
        let (mut packets, _) = Packets::accept(&[0x80]).unwrap();
        let mut result = Ok(Packet::Incomplete);
        for _ in 0..=MAX_MESSAGE / 500 + 1 {
            result = packets.join(&[0; 501]);
        }
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn a_transfer_passes_through_unchanged() {
        let (phone, computer) = tokio::io::duplex(1024);
        let (mut transfer, pipe) = tokio::io::duplex(PIPE_SIZE);
        let carrying = tokio::spawn(carry(Framed::new(computer), None, pipe));
        let mut phone = Framed::new(phone);
        assert_eq!(phone.receive().await.unwrap().unwrap(), introduction());

        let frame = [&5u32.to_be_bytes(), b"hello".as_slice()].concat();
        let message = [&SERVICE_ID_HASH, frame.as_slice()].concat();
        phone.send(&message).await.unwrap();
        assert_eq!(phone.receive().await.unwrap().unwrap(), receipt(frame.len()));
        let mut arrived = vec![0; frame.len()];
        transfer.read_exact(&mut arrived).await.unwrap();
        assert_eq!(arrived, frame);

        transfer.write_all(&frame[..3]).await.unwrap();
        transfer.write_all(&frame[3..]).await.unwrap();
        assert_eq!(phone.receive().await.unwrap().unwrap(), message);
        drop(transfer);
        assert_eq!(phone.receive().await.unwrap().unwrap(), goodbye());
        carrying.await.unwrap().unwrap();
    }
}
