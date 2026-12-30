//! [`Page`] and [`Pages`].

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use busbar_sf_client::ApiUsage;
use futures::stream::{self, BoxStream, Stream};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::operation::{NextPage, PageSize};
use super::{Query, SelectedRecord, SemiJoinCount};
use crate::error::{Error, ErrorKind, Result};
use crate::SalesforceRestClient;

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
    /// `None` when the answer has no such header.
    pub api_usage: Option<ApiUsage>,
}

/// The body of an answer that holds one page.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "R: DeserializeOwned"))]
pub(crate) struct Body<R> {
    /// The number of records of the whole query; -1 when the org does not state it.
    total_size: i64,
    /// Whether this page is the last.
    done: bool,
    /// The address of the next page; absent on the last.
    next_records_url: Option<String>,
    /// The records.
    records: Vec<R>,
}

/// The request a stream of pages sends when it is polled next.
enum Step<R: SelectedRecord, N> {
    /// The query, for its first page.
    First(Query<R, N>),
    /// The page after the one given.
    Next(NextPage<R>),
    /// None: the page given was the last.
    End,
}

impl<R: SelectedRecord, N> Step<R, N> {
    /// Returns the step after the page `body`, whose query asked for pages of `page_size`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::MissingNextPage`] when the org says another page follows and gives no
    /// address for it, so that a part of the records is never taken for all of them.
    fn after(body: &mut Body<R>, page_size: Option<PageSize>) -> Result<Self> {
        if body.done {
            return Ok(Self::End);
        }
        match body.next_records_url.take() {
            Some(address) => Ok(Self::Next(NextPage::new(address, page_size))),
            None => Err(Error::new(ErrorKind::MissingNextPage)),
        }
    }
}

/// The pages of the records of a [`Query`](super::Query), as a stream.
///
/// [`SalesforceRestClient::query_pages`](crate::SalesforceRestClient::query_pages) returns it.
/// Each page is requested when the stream is polled for it, so a stream that is dropped sends
/// no further request, and no page is kept once it is given. The stream ends after the page the
/// org says is the last, or after the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct Pages<R> {
    /// The pages, each requested when it is polled for.
    pages: BoxStream<'static, Result<Page<R>>>,
}

impl<R: SelectedRecord + Send + 'static> Pages<R> {
    /// Returns the pages of `query`, each requested with `client`.
    pub(crate) fn new<N: SemiJoinCount>(client: SalesforceRestClient, query: Query<R, N>) -> Self {
        let page_size = query.asked_page_size().map(PageSize);
        let pages = stream::try_unfold(Step::First(query), move |step| {
            let client = client.clone();
            async move {
                let (mut body, api_usage) = match step {
                    Step::First(query) => client.send(&query).await?,
                    Step::Next(page) => client.send(&page).await?,
                    Step::End => return Ok(None),
                };
                let next = Step::after(&mut body, page_size)?;
                let page = Page {
                    records: body.records,
                    total_size: u64::try_from(body.total_size).ok(),
                    api_usage,
                };
                Ok(Some((page, next)))
            }
        });
        Self {
            pages: Box::pin(pages),
        }
    }
}

impl<R> Stream for Pages<R> {
    type Item = Result<Page<R>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.pages.as_mut().poll_next(cx)
    }
}

impl<R> fmt::Debug for Pages<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pages").finish_non_exhaustive()
    }
}
