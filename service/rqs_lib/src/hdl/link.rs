use std::fmt::Debug;

use tokio::io::{AsyncRead, AsyncWrite};

/// Whatever a transfer runs over: a network socket or a Bluetooth one.
pub trait Link: AsyncRead + AsyncWrite + Debug + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Debug + Send + Unpin> Link for T {}

pub type BoxedLink = Box<dyn Link>;
