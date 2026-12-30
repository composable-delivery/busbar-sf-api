//! [`CountQuery`].

use std::convert::Infallible;
use std::fmt;

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use serde::Deserialize;

use super::operation::Operation;
use super::query::QueryResource;
use super::{NoSemiJoin, Query, SelectedRecord};
use crate::batch::BatchPart;

/// The request of the number of records of a [`Query`].
///
/// [`Query::count`] returns it. [`count`](crate::SalesforceRestClient::count) sends it alone, and
/// [`batch`](crate::SalesforceRestClient::batch) and
/// [`batch_each`](crate::SalesforceRestClient::batch_each) as a part of a composite batch. Its
/// reply is a `u64`.
///
/// An org refuses to count the records of a big object, such as stored login events, with the
/// code `BIG_OBJECT_UNSUPPORTED_OPERATION`.
#[must_use]
pub struct CountQuery<R: SelectedRecord, N = NoSemiJoin> {
    /// The query whose records are counted.
    query: Query<R, N>,
}

impl<R: SelectedRecord, N> CountQuery<R, N> {
    /// Returns the request of the number of records of `query`.
    pub(super) fn new(query: Query<R, N>) -> Self {
        Self { query }
    }
}

/// The body of an answer to a `SELECT COUNT()`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CountBody {
    /// The number of records.
    total_size: u64,
}

impl CountBody {
    /// Returns the number of records.
    pub(crate) fn total_size(self) -> u64 {
        self.total_size
    }
}

impl<R: SelectedRecord, N> Operation for CountQuery<R, N> {
    type Reply = CountBody;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        Ok(self.query.counted_resource().request(client, None))
    }
}

impl<R: SelectedRecord, N> BatchPart for CountQuery<R, N> {
    type Resource = QueryResource;
    type Answer = CountBody;
    type Reply = u64;
    type Error = Infallible;

    fn resource(&self) -> Self::Resource {
        self.query.counted_resource()
    }

    fn read(&self, answer: Self::Answer) -> Result<Self::Reply, Self::Error> {
        Ok(answer.total_size())
    }
}

impl<R: SelectedRecord, N> Clone for CountQuery<R, N> {
    fn clone(&self) -> Self {
        Self::new(self.query.clone())
    }
}

impl<R: SelectedRecord, N> fmt::Debug for CountQuery<R, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CountQuery")
            .field("query", &self.query)
            .finish()
    }
}
