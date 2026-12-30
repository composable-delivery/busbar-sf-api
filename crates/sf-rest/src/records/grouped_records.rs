//! [`GroupedRecords`].

use std::collections::VecDeque;
use std::fmt;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use futures::stream::{self, BoxStream, Stream, StreamExt};

use super::grouped_request::{GroupedRequest, Rest};
use super::GroupedRecord;
use crate::error::Result;
use crate::{RequestWay, SalesforceRestClient, SentRequest};

/// The records of a [`GroupedQuery`](super::GroupedQuery), one for each group, as a stream.
///
/// [`grouped_records`](crate::SalesforceRestClient::grouped_records) returns it. Each request is
/// sent when the stream is polled for a record it brings, so a stream that is dropped sends no
/// further request. It keeps the records of one answer at most, until they are given. The stream
/// ends after the last group or the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct GroupedRecords<G> {
    /// The requests and the records, each request sent when what it brings is polled for.
    events: BoxStream<'static, Result<GroupedEvent<G>>>,
    /// The requests sent.
    requests: Vec<SentRequest>,
}

/// One thing a read of groups gives.
enum GroupedEvent<G> {
    /// A request is over. The records it brought follow.
    Request(SentRequest),
    /// A record.
    Record(G),
}

/// The read of the groups of one query.
struct GroupsRead<G> {
    /// The client.
    client: SalesforceRestClient,
    /// The next request; `None` when the last group is read, or the read has failed.
    next: Option<GroupedRequest<G>>,
    /// What the last request has brought and is not given yet.
    ready: VecDeque<Result<GroupedEvent<G>>>,
}

impl<G: GroupedRecord> GroupsRead<G> {
    /// Returns the next thing the read gives; `None` when it is over.
    async fn next(&mut self) -> Option<Result<GroupedEvent<G>>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(event);
            }
            // A request that fails leaves the read over.
            let request = self.next.take()?;
            self.answer_to(&request).await;
        }
    }

    /// Sends `request` and keeps what it brings, with the request after it.
    async fn answer_to(&mut self, request: &GroupedRequest<G>) {
        let (sent, body) = self.client.send(RequestWay::Alone, request).await;
        self.ready.push_back(Ok(GroupedEvent::Request(sent)));
        let answered = match body {
            Ok(body) => request.read(body),
            Err(error) => return self.ready.push_back(Err(error)),
        };
        let records = answered.records.into_iter();
        self.ready
            .extend(records.map(|record| Ok(GroupedEvent::Record(record))));
        match answered.rest {
            Rest::Nothing => {}
            Rest::Next(next) => self.next = Some(next),
            Rest::Unread(error) => self.ready.push_back(Err(error)),
        }
    }
}

impl<G: GroupedRecord + Send + 'static> GroupedRecords<G> {
    /// Returns the groups from the answer to `first` on, read by `client`.
    pub(crate) fn new(client: SalesforceRestClient, first: GroupedRequest<G>) -> Self {
        let read = GroupsRead {
            client,
            next: Some(first),
            ready: VecDeque::new(),
        };
        let events = stream::unfold(read, |mut read| async move {
            read.next().await.map(|event| (event, read))
        });
        Self {
            events: events.fuse().boxed(),
            requests: Vec::new(),
        }
    }
}

impl<G> GroupedRecords<G> {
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

impl<G> Stream for GroupedRecords<G> {
    type Item = Result<G>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match ready!(self.events.as_mut().poll_next(cx)) {
                Some(Ok(GroupedEvent::Request(request))) => self.requests.push(request),
                Some(Ok(GroupedEvent::Record(record))) => return Poll::Ready(Some(Ok(record))),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

impl<G> fmt::Debug for GroupedRecords<G> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupedRecords")
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}
