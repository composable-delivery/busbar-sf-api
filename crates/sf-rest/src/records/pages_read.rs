//! [`PagesRead`]: the requests of the pages of one query, in their order.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::mem;

use busbar_sf_types::sobjects::SObjectApi;
use futures::stream::{self, BoxStream, StreamExt};

use super::composite_pages::CompositePages;
use super::operation::NextPage;
use super::page::Body;
use super::{Page, PagesPerRequest, Query, SelectedRecord, SemiJoinCount};
use crate::error::{Error, Result};
use crate::{RequestWay, SalesforceRestClient, SentRequest};

/// One thing a read of pages gives.
pub(super) enum PageEvent<R> {
    /// A request is over. The pages it brought follow.
    Request(SentRequest),
    /// A page.
    Page(Page<R>),
}

/// The read of the pages of one query.
pub(crate) struct PagesRead<R: SelectedRecord, N> {
    /// The client.
    client: SalesforceRestClient,
    /// The most pages of one composite request; `None` for one request a page, as for every object
    /// of the Tooling API.
    most: Option<PagesPerRequest>,
    /// The next request.
    step: Step<R, N>,
    /// What the requests sent have brought and is not given yet.
    ready: VecDeque<Result<PageEvent<R>>>,
}

/// The request a read of pages sends next.
enum Step<R: SelectedRecord, N> {
    /// The query, for its first page.
    First(Query<R, N>),
    /// The page after the last one read, and the pages after it.
    Next(NextPage<R>),
    /// None: the last page is read, or the read has failed.
    End,
}

impl<R: SelectedRecord + Send + 'static, N: SemiJoinCount> PagesRead<R, N> {
    /// Returns the read of the pages of `query`, up to `most` of them in one request after the
    /// first.
    pub(crate) fn of_query(
        client: SalesforceRestClient,
        query: Query<R, N>,
        most: Option<PagesPerRequest>,
    ) -> Self {
        Self::from_step(client, Step::First(query), most)
    }

    /// Returns the read of `next` and the pages after it, up to `most` of them in one request.
    pub(crate) fn after(
        client: SalesforceRestClient,
        next: NextPage<R>,
        most: Option<PagesPerRequest>,
    ) -> Self {
        Self::from_step(client, Step::Next(next), most)
    }

    /// Returns the read that begins with `step`.
    fn from_step(
        client: SalesforceRestClient,
        step: Step<R, N>,
        most: Option<PagesPerRequest>,
    ) -> Self {
        // No org has been asked for the pages of a Tooling object as parts.
        let most = most.filter(|_| matches!(R::OBJECT.api, SObjectApi::Rest));
        Self {
            client,
            most,
            step,
            ready: VecDeque::new(),
        }
    }

    /// Returns what the read gives, each request sent when the stream is polled for what it
    /// brings. The stream ends after the first error.
    pub(super) fn into_events(self) -> BoxStream<'static, Result<PageEvent<R>>> {
        stream::unfold(self, |mut read| async move {
            read.next().await.map(|event| (event, read))
        })
        .fuse()
        .boxed()
    }

    /// Returns the next thing the read gives; `None` when it is over.
    async fn next(&mut self) -> Option<Result<PageEvent<R>>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(event);
            }
            // A request that fails leaves the read over.
            match mem::replace(&mut self.step, Step::End) {
                Step::First(query) => self.first_page(&query).await,
                Step::Next(next) => {
                    let pages = self.most.map_or(1, |most| next.pages_of_request(most));
                    if pages > 1 {
                        self.composite_request(next, pages).await;
                    } else {
                        self.page_alone(&next).await;
                    }
                }
                Step::End => return None,
            }
        }
    }

    /// Reads the first page of `query`.
    async fn first_page(&mut self, query: &Query<R, N>) {
        let (request, body) = self.client.send(RequestWay::Alone, query).await;
        let api_usage = request.api_usage;
        self.sent(request);
        self.step =
            self.give(body.and_then(|body| body.into_first_page(query.asked_page(), api_usage)));
    }

    /// Reads the page `next` with a request of its own.
    async fn page_alone(&mut self, next: &NextPage<R>) {
        let (request, body) = self.client.send(RequestWay::Alone, next).await;
        let api_usage = request.api_usage;
        self.sent(request);
        self.step = self.give(body.and_then(|body| body.into_page_at(next, api_usage)));
    }

    /// Reads `pages` pages from `next` on with one composite request.
    ///
    /// The parts after the last page are refused, as they refer to an address the last page does
    /// not have. That page says that it is the last, so they are not looked at.
    async fn composite_request(&mut self, next: NextPage<R>, pages: usize) {
        let composite = CompositePages::new(&next, pages);
        let (request, answer) = self
            .client
            .send(RequestWay::CompositeRequest, &composite)
            .await;
        self.sent(request);
        let parts = match answer.and_then(|answers| answers.of_parts(pages)) {
            Ok(parts) => parts,
            Err(error) => return self.ready.push_back(Err(error)),
        };

        let mut step = Step::Next(next);
        for part in parts {
            let Step::Next(next) = &step else { break };
            let body = part.read::<Body<R>, Infallible>().map_err(Error::from);
            step = self.give(body.and_then(|body| body.into_page_at(next, None)));
        }
        self.step = step;
    }

    /// Gives `request`, before what it brought.
    fn sent(&mut self, request: SentRequest) {
        self.ready.push_back(Ok(PageEvent::Request(request)));
    }

    /// Gives `page`, or the error in its place, and returns the step after it.
    fn give(&mut self, page: Result<Page<R>>) -> Step<R, N> {
        let next = page.as_ref().ok().and_then(|page| page.next.clone());
        self.ready.push_back(page.map(PageEvent::Page));
        next.map_or(Step::End, Step::Next)
    }
}
