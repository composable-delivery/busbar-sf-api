//! [`Batched`].

use crate::SentRequest;

/// The replies to the parts [`batch`](crate::SalesforceRestClient::batch) sent, with the requests
/// that carried them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Batched<T> {
    /// The replies, in the shape of the parts: see
    /// [`BatchParts::Replies`](super::BatchParts::Replies).
    pub replies: T,
    /// The composite batches sent, one for every 25 parts or fewer, in the order of the
    /// parts. One that failed is among them.
    pub requests: Vec<SentRequest>,
}
