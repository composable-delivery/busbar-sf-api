//! [`NextGroups`].

use std::convert::Infallible;
use std::fmt;

use super::grouped_page::GroupedBody;
use super::grouped_request::GroupedRequest;
use super::query::QueryResource;
use super::{GroupedPage, GroupedRecord};
use crate::batch::BatchPart;

/// The groups of a [`GroupedQuery`](super::GroupedQuery) that follow those of a [`GroupedPage`].
///
/// [`GroupedPage::next`] holds it.
/// [`grouped_records_after`](crate::SalesforceRestClient::grouped_records_after) reads the groups
/// from it on, and [`batch`](crate::SalesforceRestClient::batch) sends it as a part of a composite
/// batch, whose reply is the [`GroupedPage`] after.
///
/// It is no query. It covers the records from one value of a group field on, so it takes no further
/// condition and is not read as another type:
///
/// ```compile_fail,E0599
/// use busbar_sf_rest::{GroupedRecord, NextGroups};
///
/// fn read_as<G: GroupedRecord, H: GroupedRecord<Field = G::Field>>(next: NextGroups<G>) {
///     let other = next.reading_as::<H>();
/// }
/// ```
#[must_use]
pub struct NextGroups<G> {
    /// The request of the answer that begins with the groups.
    request: GroupedRequest<G>,
}

impl<G> NextGroups<G> {
    /// Returns the groups `request` begins with, and those after them.
    pub(super) fn new(request: GroupedRequest<G>) -> Self {
        Self { request }
    }

    /// Returns the request of the first of the groups.
    pub(crate) fn into_request(self) -> GroupedRequest<G> {
        self.request
    }
}

/// The groups of one answer, read as those of a part that is a
/// [`GroupedQuery`](super::GroupedQuery).
impl<G: GroupedRecord> BatchPart for NextGroups<G> {
    type Resource = QueryResource;
    type Answer = GroupedBody<G>;
    type Reply = GroupedPage<G>;
    type Error = Infallible;

    fn resource(&self) -> Self::Resource {
        self.request.resource()
    }

    fn read(&self, answer: Self::Answer) -> Result<Self::Reply, Infallible> {
        Ok(self.request.read(answer).into_page())
    }
}

impl<G> Clone for NextGroups<G> {
    fn clone(&self) -> Self {
        Self::new(self.request.clone())
    }
}

impl<G> fmt::Debug for NextGroups<G> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NextGroups")
            .field("request", &self.request)
            .finish()
    }
}
