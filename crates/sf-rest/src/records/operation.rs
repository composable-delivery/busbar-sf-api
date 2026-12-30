//! One typed request of the query resources, with the type of its reply.

use std::marker::PhantomData;

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use serde::de::DeserializeOwned;

use super::page::Body;
use super::SelectedRecord;

/// A request with the type its reply deserializes into.
///
/// [`Query`](super::Query) is the operation of a first page and [`NextPage`] that of each page
/// after it.
pub(crate) trait Operation {
    /// The body of the org's answer.
    type Reply: DeserializeOwned;

    /// Returns the request, addressed to the org of `client`.
    fn request(&self, client: &SalesforceClient) -> RequestBuilder;
}

/// The page at the address the org gave with the page before it.
#[derive(Debug)]
pub(crate) struct NextPage<R> {
    /// The address, as the org wrote it in `nextRecordsUrl`.
    address: String,
    /// The page size asked for with the first page; `None` for the org's own.
    page_size: Option<PageSize>,
    /// The record type.
    record: PhantomData<fn() -> R>,
}

impl<R> NextPage<R> {
    /// Returns the request of the page at `address`.
    pub(super) fn new(address: String, page_size: Option<PageSize>) -> Self {
        Self {
            address,
            page_size,
            record: PhantomData,
        }
    }
}

impl<R: SelectedRecord> Operation for NextPage<R> {
    type Reply = Body<R>;

    fn request(&self, client: &SalesforceClient) -> RequestBuilder {
        PageSize::ask(self.page_size, client.get(&client.url(&self.address)))
    }
}

/// The number of records of a page a query asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PageSize(pub(super) u32);

impl PageSize {
    /// Returns `request` for a page of JSON, of the size `page_size` when one is asked for.
    pub(super) fn ask(page_size: Option<Self>, request: RequestBuilder) -> RequestBuilder {
        let request = request.header("Accept", "application/json");
        match page_size {
            Some(Self(records)) => request.sforce_query_options(records),
            None => request,
        }
    }
}
