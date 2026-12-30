//! [`ResponseBody`].

use std::fmt;
use std::io;
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use async_compression::tokio::bufread::GzipDecoder;
use bytes::{Bytes, BytesMut};
use futures::stream::{self, BoxStream, Stream, StreamExt, TryStreamExt};
use sync_wrapper::SyncStream;
use tokio_util::io::{ReaderStream, StreamReader};

use crate::error::{Error, ErrorKind, Result};
use crate::transport::{transport_error, BoxError};

/// The most bytes one chunk of a decoded body has: twice the window of gzip.
const DECODED_CHUNK_BYTES: usize = 64 * 1024;

/// The body of an HTTP response: whole, or read as it arrives.
///
/// A transport service makes a whole one from [`Bytes`] with `From`, and one read as it arrives
/// with [`from_stream`](Self::from_stream). It is a [`Stream`] of the chunks of the body, each
/// taken from the transport when the stream is polled, and none kept once it is given. The
/// stream ends after the last chunk or after the first error.
///
/// It is `Send` and `Sync`, so a future that holds a response across an `await` is `Send`.
///
/// # Examples
///
/// ```
/// use busbar_sf_client::ResponseBody;
/// use bytes::Bytes;
///
/// let body = ResponseBody::from(Bytes::from_static(b"{}"));
/// ```
pub struct ResponseBody {
    /// The chunks still to be read.
    chunks: Chunks,
}

const _: () = {
    const fn is_shared_between_threads<T: Send + Sync + Unpin>() {}
    is_shared_between_threads::<ResponseBody>();
};

/// The two forms of a [`ResponseBody`].
enum Chunks {
    /// The whole body, or none of it once it is given.
    Whole(Bytes),
    /// The chunks, as the transport receives them.
    Arriving(SyncStream<BoxStream<'static, Result<Bytes>>>),
}

impl ResponseBody {
    /// Returns the body whose chunks `chunks` gives as they arrive.
    ///
    /// An error of `chunks` becomes the [`Error`] the client makes of the same error of a
    /// transport service, so one the client does not know is [`ErrorKind::Connection`]. An
    /// [`Error`] is given as it is.
    pub fn from_stream<S, E>(chunks: S) -> Self
    where
        S: Stream<Item = std::result::Result<Bytes, E>> + Send + 'static,
        E: Into<BoxError>,
    {
        let chunks = chunks.map_err(|error| transport_error(error.into()));
        Self {
            chunks: Chunks::Arriving(SyncStream::new(chunks.boxed())),
        }
    }

    /// Returns the whole body, once its last chunk has arrived.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::ResponseTooLarge`] when the body is longer than `limit` bytes,
    /// without reading the rest of it, and the error of a body that stopped before its end.
    pub async fn into_bytes(mut self, limit: usize) -> Result<Bytes> {
        if let Chunks::Whole(body) = self.chunks {
            return if body.len() > limit {
                Err(Error::new(ErrorKind::ResponseTooLarge { limit }))
            } else {
                Ok(body)
            };
        }
        let mut body = BytesMut::new();
        while let Some(chunk) = self.try_next().await? {
            if chunk.len() > limit.saturating_sub(body.len()) {
                return Err(Error::new(ErrorKind::ResponseTooLarge { limit }));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body.freeze())
    }

    /// Returns the body, ending with [`ErrorKind::BodyIdle`] when a chunk that is waited for
    /// takes longer than `limit`. The time a reader takes between two chunks does not count.
    pub(crate) fn idle_after(self, limit: Duration) -> Self {
        let Chunks::Arriving(chunks) = self.chunks else {
            return self;
        };
        Self::from_stream(stream::unfold(chunks, move |mut chunks| async move {
            let chunk = match tokio::time::timeout(limit, chunks.next()).await {
                Ok(chunk) => chunk?,
                Err(_) => Err(Error::new(ErrorKind::BodyIdle { after: limit })),
            };
            Some((chunk, chunks))
        }))
    }

    /// Returns the body, decoded from gzip as it is read.
    ///
    /// A body that ends inside its gzip data ends with [`ErrorKind::Connection`].
    pub(crate) fn decoded_from_gzip(self) -> Self {
        let mut decoder = GzipDecoder::new(StreamReader::new(self.map_err(io::Error::other)));
        decoder.multiple_members(true);
        let chunks = ReaderStream::with_capacity(decoder, DECODED_CHUNK_BYTES);
        Self::from_stream(chunks.map_err(|error| match error.downcast::<Error>() {
            Ok(stopped) => BoxError::from(stopped),
            Err(undecodable) => BoxError::from(undecodable),
        }))
    }
}

impl From<Bytes> for ResponseBody {
    fn from(body: Bytes) -> Self {
        Self {
            chunks: Chunks::Whole(body),
        }
    }
}

impl Stream for ResponseBody {
    type Item = Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let chunk = match &mut self.chunks {
            Chunks::Whole(body) => {
                let body = std::mem::take(body);
                return Poll::Ready((!body.is_empty()).then_some(Ok(body)));
            }
            Chunks::Arriving(chunks) => ready!(chunks.poll_next_unpin(cx)),
        };
        if !matches!(chunk, Some(Ok(_))) {
            self.chunks = Chunks::Whole(Bytes::new());
        }
        Poll::Ready(chunk)
    }
}

impl fmt::Debug for ResponseBody {
    /// Writes the form and the length of a whole body, never its content.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.chunks {
            Chunks::Whole(body) => write!(f, "ResponseBody({} bytes)", body.len()),
            Chunks::Arriving(_) => f.write_str("ResponseBody(arriving)"),
        }
    }
}
