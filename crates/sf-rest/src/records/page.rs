//! [`Page`] and [`Pages`].

use std::fmt;
use std::num::NonZeroU64;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use busbar_sf_client::ApiUsage;
use futures::stream::{BoxStream, Stream};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::operation::{NextPage, PageSize};
use super::pages_read::{PageEvent, PagesRead};
use super::{SelectedRecord, SemiJoinCount};
use crate::error::{Error, ErrorKind, Result};
use crate::SentRequest;

/// One page of the records of a [`Query`](super::Query).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Page<R> {
    /// The records of the page, in the org's order.
    pub records: Vec<R>,
    /// The number of records of the whole query (`totalSize`); `None` when the org does not
    /// state it, as for a big object with more than one page.
    pub total_size: Option<u64>,
    /// The API requests the org counts, from the `Sforce-Limit-Info` header of this page;
    /// `None` when the answer has no such header, and for a page that came as a part of a
    /// composite request or a composite batch, whose usage is in the
    /// [`SentRequest`](crate::SentRequest) that carried it.
    pub api_usage: Option<ApiUsage>,
    /// The page after this one; `None` when the org says this one is the last.
    pub next: Option<NextPage<R>>,
}

/// The body of an answer that holds one page.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "R: DeserializeOwned"))]
pub struct Body<R> {
    /// The number of records of the whole query; -1 when the org does not state it.
    total_size: i64,
    /// Whether this page is the last.
    done: bool,
    /// The address of the next page; absent on the last.
    next_records_url: Option<String>,
    /// The records.
    records: Vec<R>,
}

impl<R> Body<R> {
    /// Returns the first page of a query that asked for pages of `page_size`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::MissingNextPage`] when the org says another page follows and gives no
    /// address for it, so that a part of the records is never taken for all of them.
    pub(super) fn into_first_page(
        self,
        page_size: Option<PageSize>,
        api_usage: Option<ApiUsage>,
    ) -> Result<Page<R>> {
        let records = u64::try_from(self.total_size).ok();
        self.into_page(records, page_size, api_usage)
    }

    /// Returns the page that `asked` is the address of.
    ///
    /// # Errors
    ///
    /// Returns an error as [`into_first_page`](Self::into_first_page) does.
    pub(super) fn into_page_at(
        self,
        asked: &NextPage<R>,
        api_usage: Option<ApiUsage>,
    ) -> Result<Page<R>> {
        self.into_page(asked.records_left(), asked.page_size(), api_usage)
    }

    /// Returns the page, with `records_from_it` records from its first on when they are stated.
    fn into_page(
        self,
        records_from_it: Option<u64>,
        page_size: Option<PageSize>,
        api_usage: Option<ApiUsage>,
    ) -> Result<Page<R>> {
        let next = match (self.done, self.next_records_url) {
            (true, _) => None,
            (false, None) => return Err(Error::new(ErrorKind::MissingNextPage)),
            (false, Some(address)) => {
                let given = self.records.len();
                let left = records_from_it
                    .zip(u64::try_from(given).ok())
                    .and_then(|(records, given)| records.checked_sub(given))
                    .and_then(NonZeroU64::new);
                Some(NextPage::new(address, page_size, left, given))
            }
        };
        Ok(Page {
            records: self.records,
            total_size: u64::try_from(self.total_size).ok(),
            api_usage,
            next,
        })
    }
}

/// The pages of the records of a [`Query`](super::Query), as a stream.
///
/// [`query_pages`](crate::SalesforceRestClient::query_pages) returns it with one request a page,
/// and [`composite_pages`](crate::SalesforceRestClient::composite_pages) with one request for up
/// to five pages after the first. Each request is sent when the stream is polled for a page it
/// brings, so a stream that is dropped sends no further request. No page is kept once it is
/// given. The stream ends after the page the org says is the last, or after the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct Pages<R> {
    /// The requests and the pages, each request sent when what it brings is polled for.
    events: BoxStream<'static, Result<PageEvent<R>>>,
    /// The requests sent.
    requests: Vec<SentRequest>,
}

impl<R: SelectedRecord + Send + 'static> Pages<R> {
    /// Returns the pages `read` gives.
    pub(crate) fn new<N: SemiJoinCount>(read: PagesRead<R, N>) -> Self {
        Self {
            events: read.into_events(),
            requests: Vec::new(),
        }
    }
}

impl<R> Pages<R> {
    /// Returns the requests sent so far, the first sent first, each with the way it travelled and
    /// the API usage its answer states.
    ///
    /// A request the org refused or did not answer is among them. It stays to be read after the
    /// stream has ended, so `pages.requests().len()` is the number of requests of the read.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{PagesPerRequest, Query, RequestWay, SalesforceRestClient};
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
    /// let query = Query::<PermissionSetAssignment>::new();
    /// let mut pages = client.composite_pages(query, PagesPerRequest::Five);
    /// while let Some(page) = pages.try_next().await? {
    ///     println!("{} records", page.records.len());
    /// }
    /// let composite = pages
    ///     .requests()
    ///     .iter()
    ///     .filter(|request| request.way == RequestWay::CompositeRequest)
    ///     .count();
    /// println!("{composite} composite requests");
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn requests(&self) -> &[SentRequest] {
        &self.requests
    }
}

impl<R> Stream for Pages<R> {
    type Item = Result<Page<R>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match ready!(self.events.as_mut().poll_next(cx)) {
                Some(Ok(PageEvent::Request(request))) => self.requests.push(request),
                Some(Ok(PageEvent::Page(page))) => return Poll::Ready(Some(Ok(page))),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

impl<R> fmt::Debug for Pages<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pages")
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}
