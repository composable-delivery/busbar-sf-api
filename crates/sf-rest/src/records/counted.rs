//! [`Counted`].

use crate::error::Result;
use crate::SentRequest;

/// The reply to a [`CountQuery`](super::CountQuery) that
/// [`count`](crate::SalesforceRestClient::count) sent alone, with the request that carried it.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the reply may be an error"]
pub struct Counted {
    /// The number of records, or the error in its place.
    pub reply: Result<u64>,
    /// The request. One the org refused or did not answer is stated too.
    pub request: SentRequest,
}
