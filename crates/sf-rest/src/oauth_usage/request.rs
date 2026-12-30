//! [`OAuthUsageRequest`], [`OAuthAppsRequest`] and [`OAuthAppUsersRequest`].

use std::fmt;

use busbar_sf_types::record_id::RecordId;
use serde::de::DeserializeOwned;

use super::oauth_usage_page::OAuthUsageBody;
use super::resource::OAuthUsageResource;
use super::{NextOAuthUsagePage, OAuthAppUsage, OAuthUsagePage, OAuthUserUsage};
use crate::error::{Error, Result};
use crate::BatchPart;

/// A request of the OAuth usage of an org, with the type of its rows: [`OAuthAppsRequest`] or
/// [`OAuthAppUsersRequest`].
///
/// [`oauth_usage_pages`](crate::SalesforceRestClient::oauth_usage_pages) takes one. Each is a
/// [`BatchPart`] too, whose reply is its first [`OAuthUsagePage`], so code generic over this trait
/// can send it in a composite batch. No other type can implement it, and every request is a `GET`.
///
/// # Examples
///
/// The first page of each of several requests of one type, in composite batches:
///
/// ```no_run
/// use busbar_sf_rest::{OAuthUsageRequest, SalesforceRestClient};
/// use futures::StreamExt;
///
/// async fn print_first_pages<Q: OAuthUsageRequest>(client: &SalesforceRestClient, requests: Vec<Q>) {
///     let mut first_pages = client.batch_each(requests);
///     while let Some(reply) = first_pages.next().await {
///         match reply {
///             Ok(page) => println!("{} rows", page.rows.len()),
///             Err(refused) => println!("not read: {refused}"),
///         }
///     }
/// }
/// ```
///
/// An address is no request:
///
/// ```compile_fail,E0277
/// # fn example(client: busbar_sf_rest::SalesforceRestClient) {
/// client.oauth_usage_pages("/services/data/v68.0/apps/oauth/usage");
/// # }
/// ```
pub trait OAuthUsageRequest:
    sealed::Request + Clone + fmt::Debug + Eq + Send + Sync + 'static
{
    /// A row of the reply.
    type Row: DeserializeOwned + Clone + fmt::Debug + Eq + Send + Sync + 'static;
}

pub(super) mod sealed {
    use super::OAuthUsageResource;

    /// The seal of [`OAuthUsageRequest`](super::OAuthUsageRequest).
    pub trait Request {
        /// Returns the address of the list the request asks for.
        fn usage_resource(&self) -> OAuthUsageResource;
    }
}

/// The request of the apps the users of an org have authorized: `GET apps/oauth/usage`.
///
/// Its rows are [`OAuthAppUsage`]s.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_rest::{OAuthAppsRequest, SalesforceRestClient};
/// use futures::TryStreamExt;
///
/// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
/// let mut apps = client.oauth_usage_pages(OAuthAppsRequest).into_rows();
/// while let Some(app) = apps.try_next().await? {
///     println!("{}: {:?}", app.app, app.developer_name);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct OAuthAppsRequest;

/// The request of the users of one app: `GET apps/oauth/usage/<app>/users`.
///
/// Its rows are [`OAuthUserUsage`]s.
///
/// # Examples
///
/// The number of users of many apps, with the first page of each asked for in composite batches:
///
/// ```no_run
/// use busbar_sf_rest::{OAuthAppUsage, OAuthAppUsersRequest, SalesforceRestClient};
/// use futures::{stream, StreamExt, TryStreamExt};
///
/// # async fn example(client: SalesforceRestClient, apps: Vec<OAuthAppUsage>) -> busbar_sf_rest::Result<()> {
/// let requests: Vec<_> = apps.iter().map(|app| OAuthAppUsersRequest::new(app.app)).collect();
/// // The replies come in the order of the requests, so each goes with its app.
/// let mut first_pages = stream::iter(apps).zip(client.batch_each(requests));
/// while let Some((app, reply)) = first_pages.next().await {
///     let page = match reply {
///         Ok(page) => page,
///         Err(refused) => {
///             println!("{}: not read: {refused}", app.app);
///             continue;
///         }
///     };
///     let mut users = page.rows.len();
///     if let Some(next) = page.next {
///         let mut after = client.oauth_usage_pages_after(next).into_rows();
///         while after.try_next().await?.is_some() {
///             users += 1;
///         }
///     }
///     println!("{}: {users} users", app.app);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OAuthAppUsersRequest {
    /// The app.
    app: RecordId,
}

impl OAuthAppUsersRequest {
    /// Returns the request of the users of the app `app`, the ID of an
    /// [`OAuthAppUsage`](OAuthAppUsage::app).
    #[must_use]
    pub const fn new(app: RecordId) -> Self {
        Self { app }
    }

    /// Returns the ID of the app.
    #[must_use]
    pub const fn app(&self) -> RecordId {
        self.app
    }
}

impl sealed::Request for OAuthAppsRequest {
    fn usage_resource(&self) -> OAuthUsageResource {
        OAuthUsageResource::apps()
    }
}

impl OAuthUsageRequest for OAuthAppsRequest {
    type Row = OAuthAppUsage;
}

impl sealed::Request for OAuthAppUsersRequest {
    fn usage_resource(&self) -> OAuthUsageResource {
        OAuthUsageResource::users_of(self.app)
    }
}

impl OAuthUsageRequest for OAuthAppUsersRequest {
    type Row = OAuthUserUsage;
}

/// The reply is the first page of the request.
impl<Q: OAuthUsageRequest> BatchPart for Q {
    type Resource = OAuthUsageResource;
    type Answer = OAuthUsageBody<Q::Row>;
    type Reply = OAuthUsagePage<Q>;
    type Error = Error;

    fn resource(&self) -> Self::Resource {
        self.usage_resource()
    }

    fn read(&self, answer: Self::Answer) -> Result<Self::Reply> {
        answer.into_page(&NextOAuthUsagePage::first(self.clone()))
    }
}
