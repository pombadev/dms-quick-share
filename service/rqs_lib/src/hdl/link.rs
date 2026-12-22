use std::fmt::Debug;

use anyhow::anyhow;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

/// Whatever a transfer runs over: a network socket or a Bluetooth one.
pub trait Link: AsyncRead + AsyncWrite + Debug + Send + Sync + Unpin {}
impl<T: AsyncRead + AsyncWrite + Debug + Send + Sync + Unpin> Link for T {}

pub type BoxedLink = Box<dyn Link>;

/// Keeps what was read so far, so waiting for a frame can be interrupted without losing bytes
#[derive(Debug, Default)]
pub(super) struct PartialLength {
    bytes: [u8; 4],
    filled: usize,
}

impl PartialLength {
    pub async fn read(&mut self, link: &mut BoxedLink) -> Result<[u8; 4], anyhow::Error> {
        while self.filled < self.bytes.len() {
            let count = link.read(&mut self.bytes[self.filled..]).await?;
            if count == 0 {
                return Err(anyhow!("The other device hung up"));
            }
            self.filled += count;
        }
        self.filled = 0;
        Ok(self.bytes)
    }
}
