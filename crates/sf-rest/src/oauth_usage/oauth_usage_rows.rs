//! [`OAuthUsageRows`].

use std::fmt;
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use std::vec;

use futures::stream::{Stream, StreamExt};

use super::{OAuthUsagePages, OAuthUsageRequest};
use crate::error::Result;
use crate::SentRequest;

/// The rows of the pages of an [`OAuthUsageRequest`], as a stream in the org's order.
///
/// [`OAuthUsagePages::into_rows`] returns it. It keeps the rows of one page at most, until they are
/// given, and sends the request of a page when it is polled for the first row of that page. The
/// stream ends after the last row or the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct OAuthUsageRows<Q: OAuthUsageRequest> {
    /// The pages still to be read.
    pages: OAuthUsagePages<Q>,
    /// The rows of the last page read that are still to be given.
    rows: vec::IntoIter<Q::Row>,
}

const _: () = {
    const fn is_spawnable_and_unpin<T: Send + Unpin>() {}
    is_spawnable_and_unpin::<OAuthUsageRows<super::OAuthAppsRequest>>();
};

// No row is pinned: each is moved out of the stream.
impl<Q: OAuthUsageRequest> Unpin for OAuthUsageRows<Q> {}

impl<Q: OAuthUsageRequest> OAuthUsageRows<Q> {
    /// Returns the rows of `pages`.
    pub(super) fn new(pages: OAuthUsagePages<Q>) -> Self {
        Self {
            pages,
            rows: Vec::new().into_iter(),
        }
    }

    /// Returns the requests sent so far, as [`OAuthUsagePages::requests`] does, those sent before
    /// [`OAuthUsagePages::into_rows`] among them.
    #[must_use]
    pub fn requests(&self) -> &[SentRequest] {
        self.pages.requests()
    }
}

impl<Q: OAuthUsageRequest> Stream for OAuthUsageRows<Q> {
    type Item = Result<Q::Row>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(row) = self.rows.next() {
                return Poll::Ready(Some(Ok(row)));
            }
            match ready!(self.pages.poll_next_unpin(cx)) {
                Some(Ok(page)) => self.rows = page.rows.into_iter(),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

impl<Q: OAuthUsageRequest> fmt::Debug for OAuthUsageRows<Q> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthUsageRows")
            .field("requests", &self.requests())
            .finish_non_exhaustive()
    }
}
