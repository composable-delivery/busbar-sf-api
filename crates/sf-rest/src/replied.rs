//! [`Replied`].

use crate::error::Error;
use crate::SentRequest;

/// The reply to one request sent alone, with the request that carried it.
///
/// `E` is the error type of the crate whose client sent the request.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_rest::SalesforceRestClient;
///
/// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
/// let replied = client.limits().await;
/// println!("sent {} times", replied.request.sends);
/// for (name, limit) in replied.reply?.iter() {
///     println!("{name}: {} of {} left", limit.remaining, limit.max);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the reply may be an error"]
pub struct Replied<T, E = Error> {
    /// The reply, or the error in its place.
    pub reply: Result<T, E>,
    /// The request. One the org refused or did not answer is stated too.
    pub request: SentRequest,
}

impl<T, E> Replied<T, E> {
    /// Returns the reply `reply` to `request`.
    pub fn new(reply: Result<T, E>, request: SentRequest) -> Self {
        Self { reply, request }
    }
}
