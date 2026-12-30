//! [`OAuthUsagePages`].

use std::fmt;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use futures::stream::{self, BoxStream, Stream, StreamExt};

use super::{NextOAuthUsagePage, OAuthUsagePage, OAuthUsageRequest, OAuthUsageRows};
use crate::error::Result;
use crate::{RequestWay, SalesforceRestClient, SentRequest};

/// The pages of an [`OAuthUsageRequest`], as a stream.
///
/// [`oauth_usage_pages`](SalesforceRestClient::oauth_usage_pages) returns it. Each request is a
/// `GET` of one page, sent when the stream is polled for that page, so a stream that is dropped
/// sends no further request. No page is kept once it is given. The stream ends after the
/// [last page](OAuthUsagePage#the-last-page) or the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct OAuthUsagePages<Q: OAuthUsageRequest> {
    /// The requests and the pages, each request sent when the page it brings is polled for.
    events: BoxStream<'static, Result<UsageEvent<Q>>>,
    /// The requests sent.
    requests: Vec<SentRequest>,
}

/// One thing a read of the OAuth usage gives.
enum UsageEvent<Q: OAuthUsageRequest> {
    /// A request is over. The page it brought follows.
    Request(SentRequest),
    /// A page.
    Page(OAuthUsagePage<Q>),
}

const _: () = {
    const fn is_spawnable_and_unpin<T: Send + Unpin>() {}
    is_spawnable_and_unpin::<OAuthUsagePages<super::OAuthAppsRequest>>();
};

impl<Q: OAuthUsageRequest> OAuthUsagePages<Q> {
    /// Returns the pages of `request` from the first on, read by `client`.
    pub(crate) fn of_request(client: SalesforceRestClient, request: Q) -> Self {
        Self::after(client, NextOAuthUsagePage::first(request))
    }

    /// Returns `next` and the pages after it, read by `client`.
    pub(crate) fn after(client: SalesforceRestClient, next: NextOAuthUsagePage<Q>) -> Self {
        let events = stream::unfold((client, Some(next)), |(client, asked)| async move {
            let asked = asked?;
            let (request, body) = client.send(RequestWay::Alone, &asked).await;
            let page = body.and_then(|body| body.into_page(&asked));
            let next = page.as_ref().ok().and_then(|page| page.next.clone());
            let events = [Ok(UsageEvent::Request(request)), page.map(UsageEvent::Page)];
            Some((stream::iter(events), (client, next)))
        });
        Self {
            events: events.flatten().fuse().boxed(),
            requests: Vec::new(),
        }
    }

    /// Returns the rows of the pages not yet given, as a stream.
    pub fn into_rows(self) -> OAuthUsageRows<Q> {
        OAuthUsageRows::new(self)
    }

    /// Returns the requests sent so far, the first sent first, each with the way it travelled and
    /// the API usage its answer states.
    ///
    /// A request the org refused or did not answer is among them, and they stay to be read after
    /// the stream has ended.
    #[must_use]
    pub fn requests(&self) -> &[SentRequest] {
        &self.requests
    }
}

impl<Q: OAuthUsageRequest> Stream for OAuthUsagePages<Q> {
    type Item = Result<OAuthUsagePage<Q>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match ready!(self.events.as_mut().poll_next(cx)) {
                Some(Ok(UsageEvent::Request(request))) => self.requests.push(request),
                Some(Ok(UsageEvent::Page(page))) => return Poll::Ready(Some(Ok(page))),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

impl<Q: OAuthUsageRequest> fmt::Debug for OAuthUsagePages<Q> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthUsagePages")
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}
