//! One typed request of the query resources, with the type of its reply.

use std::fmt;
use std::marker::PhantomData;
use std::num::{NonZeroU32, NonZeroU64};

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use serde::de::DeserializeOwned;
use serde::{Serialize, Serializer};

use super::page::Body;
use super::{PagesPerRequest, SelectedRecord};

/// A request with the type its reply deserializes into.
///
/// [`Query`](super::Query) is the operation of a first page, [`NextPage`] that of each page after
/// it and [`CountQuery`](super::CountQuery) that of a number of records.
pub(crate) trait Operation {
    /// The body of the org's answer.
    type Reply: DeserializeOwned;

    /// Returns the request, addressed to the org of `client`.
    ///
    /// # Errors
    ///
    /// Returns an error when the body cannot be written.
    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder>;
}

/// The page of a [`Query`](super::Query) that follows a [`Page`](super::Page), at the address the
/// org gave with that page.
///
/// [`Page::next`](super::Page::next) holds it. It keeps the page size the query asked for and, when
/// the org states the number of records, how many are left.
/// [`pages_after`](crate::SalesforceRestClient::pages_after) and
/// [`composite_pages_after`](crate::SalesforceRestClient::composite_pages_after) read the pages
/// from it on. No other value makes one, so no address is written as text.
#[derive(Debug, PartialEq, Eq)]
pub struct NextPage<R> {
    /// The address, as the org wrote it in `nextRecordsUrl`.
    address: String,
    /// The page size asked for with the first page; `None` for the org's own.
    page_size: Option<PageSize>,
    /// The records from this page on; `None` when the org states no number of records, or has
    /// given as many as it stated.
    records_left: Option<NonZeroU64>,
    /// The number of records of the page before it.
    records_before: usize,
    /// The record type.
    record: PhantomData<fn() -> R>,
}

impl<R> Clone for NextPage<R> {
    fn clone(&self) -> Self {
        Self {
            address: self.address.clone(),
            page_size: self.page_size,
            records_left: self.records_left,
            records_before: self.records_before,
            record: PhantomData,
        }
    }
}

impl<R> NextPage<R> {
    /// Returns the page at `address`, after one of `records_before` records.
    pub(super) fn new(
        address: String,
        page_size: Option<PageSize>,
        records_left: Option<NonZeroU64>,
        records_before: usize,
    ) -> Self {
        Self {
            address,
            page_size,
            records_left,
            records_before,
            record: PhantomData,
        }
    }

    /// Returns the address.
    pub(super) fn address(&self) -> &str {
        &self.address
    }

    /// Returns the page size asked for.
    pub(super) fn page_size(&self) -> Option<PageSize> {
        self.page_size
    }

    /// Returns the records from this page on, when the org states their number.
    pub(super) fn records_left(&self) -> Option<u64> {
        self.records_left.map(NonZeroU64::get)
    }

    /// Returns the pages the next request asks for, from one to `most`: those the records left
    /// fill at the size of the page before, or `most` when their number is not known.
    pub(super) fn pages_of_request(&self, most: PagesPerRequest) -> usize {
        let Some(records) = self.records_left() else {
            return most.count();
        };
        let page = u64::try_from(self.records_before.max(1)).unwrap_or(u64::MAX);
        usize::try_from(records.div_ceil(page))
            .unwrap_or(usize::MAX)
            .clamp(1, most.count())
    }
}

impl<R: SelectedRecord> Operation for NextPage<R> {
    type Reply = Body<R>;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        let request = client.get(&client.url(&self.address));
        Ok(PageSize::ask(self.page_size, request))
    }
}

/// The number of records of a page a query asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PageSize(pub(super) NonZeroU32);

impl PageSize {
    /// Returns `request` for a page of JSON, of the size `page_size` when one is asked for.
    pub(super) fn ask(page_size: Option<Self>, request: RequestBuilder) -> RequestBuilder {
        let request = request.header("Accept", "application/json");
        match page_size {
            Some(Self(records)) => request.sforce_query_options(records.get()),
            None => request,
        }
    }
}

impl fmt::Display for PageSize {
    /// Writes the value of the `Sforce-Query-Options` header.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "batchSize={}", self.0)
    }
}

impl Serialize for PageSize {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
