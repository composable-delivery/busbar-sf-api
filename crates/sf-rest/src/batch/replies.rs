//! [`BatchReplies`].

use std::convert::Infallible;
use std::fmt;
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use std::vec;

use futures::stream::{BoxStream, Stream};

use super::PartReply;
use crate::SentRequest;

/// The replies to any number of requests of one type, as a stream in the order of the requests.
///
/// [`batch_each`](crate::SalesforceRestClient::batch_each) returns it. Each item is the reply to
/// one request or the error in its place, so there are as many items as requests. An error does
/// not end the stream: a combinator that stops at the first error, such as `try_next` with `?`,
/// leaves out the replies after it. `E` is the [`BatchPart::Error`](super::BatchPart::Error) of the
/// requests.
#[must_use = "a stream sends no request until it is polled"]
pub struct BatchReplies<T, E = Infallible> {
    /// The batches still to be given, each sent when it is polled for.
    batches: BoxStream<'static, AnsweredBatch<PartReply<T, E>>>,
    /// The replies of the last batch given that are still to be given.
    replies: vec::IntoIter<PartReply<T, E>>,
    /// The batches given.
    requests: Vec<SentRequest>,
}

/// One composite batch that is over.
pub(crate) struct AnsweredBatch<A> {
    /// The request.
    pub(crate) request: SentRequest,
    /// What each part brought, in the order of the parts.
    pub(crate) parts: Vec<A>,
}

const _: () = {
    const fn is_spawnable_and_unpin<T: Send + Unpin>() {}
    is_spawnable_and_unpin::<BatchReplies<()>>();
};

// No reply is pinned: each is moved out of the stream.
impl<T, E> Unpin for BatchReplies<T, E> {}

impl<T, E> BatchReplies<T, E> {
    /// Returns the replies of `batches`.
    pub(crate) fn new(batches: BoxStream<'static, AnsweredBatch<PartReply<T, E>>>) -> Self {
        Self {
            batches,
            replies: Vec::new().into_iter(),
            requests: Vec::new(),
        }
    }

    /// Returns the composite batches whose replies the stream has reached, in the order of the
    /// requests, each with the API usage its answer states.
    ///
    /// A batch that failed is among them. It stays to be read after the stream has ended, and is
    /// then every batch sent.
    #[must_use]
    pub fn requests(&self) -> &[SentRequest] {
        &self.requests
    }
}

impl<T, E> Stream for BatchReplies<T, E> {
    type Item = PartReply<T, E>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(reply) = self.replies.next() {
                return Poll::Ready(Some(reply));
            }
            let Some(batch) = ready!(self.batches.as_mut().poll_next(cx)) else {
                return Poll::Ready(None);
            };
            self.requests.push(batch.request);
            self.replies = batch.parts.into_iter();
        }
    }
}

impl<T, E> fmt::Debug for BatchReplies<T, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BatchReplies")
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}
