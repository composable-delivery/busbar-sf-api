//! [`SentRequest`] and [`RequestWay`].

use busbar_sf_client::ApiUsage;

/// One request a read or a batch sent, with the way it travelled.
///
/// It stands for one request however many times the client sent it again, as the client's
/// [`RetryConfig`](busbar_sf_client::RetryConfig) says.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SentRequest {
    /// The way it travelled.
    pub way: RequestWay,
    /// The API requests the org counts, from the `Sforce-Limit-Info` header of the answer; `None`
    /// for an answer without the header, a refusal and a request with no answer.
    pub api_usage: Option<ApiUsage>,
}

impl SentRequest {
    /// Returns the request that travelled as `way` says, whose answer states `api_usage`.
    #[must_use]
    pub fn new(way: RequestWay, api_usage: Option<ApiUsage>) -> Self {
        Self { way, api_usage }
    }
}

/// The way a request to an org travelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum RequestWay {
    /// Alone: one page of one query.
    Alone,
    /// A composite request (`/composite`), of up to five pages of one query.
    CompositeRequest,
    /// A composite batch (`/composite/batch`), of up to 25 independent requests.
    CompositeBatch,
    /// A request of a query job: its creation, a read of its state or a page of its results.
    QueryJob,
}
