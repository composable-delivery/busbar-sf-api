//! [`BatchPart`].

use serde::de::DeserializeOwned;

use super::BatchResource;

/// A `GET` request that can be a part of a composite batch, with the type of its reply.
///
/// A [`Query`](crate::Query) is one, whose reply is its first [`Page`](crate::Page), and so is a
/// [`CountQuery`](crate::CountQuery), whose reply is a number, and a
/// [`GroupedQuery`](crate::GroupedQuery) or its [`NextGroups`](crate::NextGroups), whose reply is a
/// [`GroupedPage`](crate::GroupedPage). An [`OAuthUsageRequest`](crate::OAuthUsageRequest) is one,
/// whose reply is its first [`OAuthUsagePage`](crate::OAuthUsagePage). A crate built on this one
/// implements it for a resource of its own.
///
/// # Examples
///
/// The limits of the org, as a crate that depends on this one declares them, in one request with
/// the number of its users:
///
/// ```no_run
/// use std::borrow::Cow;
/// use std::convert::Infallible;
///
/// use busbar_sf_rest::{BatchPart, BatchResource, Query, SalesforceRestClient};
/// use busbar_sf_types::sobjects::user::User;
/// use serde::Deserialize;
///
/// /// The request of the limits of the org.
/// struct GetLimits;
///
/// /// The address of the limits.
/// struct LimitsResource;
///
/// impl BatchResource for LimitsResource {
///     fn segments(&self) -> impl IntoIterator<Item = Cow<'_, str>> {
///         [Cow::Borrowed("limits")]
///     }
/// }
///
/// /// The limits of the org.
/// #[derive(Debug, Deserialize)]
/// struct Limits {
///     /// `DailyApiRequests`.
///     #[serde(rename = "DailyApiRequests")]
///     daily_api_requests: Limit,
/// }
///
/// /// One limit.
/// #[derive(Debug, Deserialize)]
/// struct Limit {
///     /// `Max`.
///     #[serde(rename = "Max")]
///     max: u64,
/// }
///
/// impl BatchPart for GetLimits {
///     type Resource = LimitsResource;
///     type Answer = Limits;
///     type Reply = Limits;
///     type Error = Infallible;
///
///     fn resource(&self) -> LimitsResource {
///         LimitsResource
///     }
///
///     fn read(&self, answer: Limits) -> Result<Limits, Infallible> {
///         Ok(answer)
///     }
/// }
///
/// # async fn example(client: SalesforceRestClient) {
/// let batched = client
///     .batch((GetLimits, Query::<User>::new().count()))
///     .await;
/// let (limits, users) = batched.replies;
/// if let (Ok(limits), Ok(users)) = (limits, users) {
///     println!("{users} users, {} requests a day", limits.daily_api_requests.max);
/// }
/// # }
/// ```
pub trait BatchPart {
    /// The address of the resource, a type of the crate that implements the part.
    type Resource: BatchResource;

    /// The body of the org's answer to the part.
    type Answer: DeserializeOwned;

    /// The reply [`read`](Self::read) makes of the answer.
    type Reply;

    /// The error of an answer that has the form of its type and is no reply:
    /// [`Infallible`](std::convert::Infallible) when every answer is one.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Returns the address of the resource.
    fn resource(&self) -> Self::Resource;

    /// Returns the reply `answer` holds.
    ///
    /// # Errors
    ///
    /// Returns an error when the answer has the form of its type and is no reply. It is given
    /// for this part alone, in [`PartError::NotAReply`](crate::PartError::NotAReply).
    fn read(&self, answer: Self::Answer) -> Result<Self::Reply, Self::Error>;
}
