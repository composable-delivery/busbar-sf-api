//! [`RetrievedRecords`].

use std::collections::VecDeque;
use std::fmt;
use std::iter::Fuse;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::{Record, RecordField, SObjectApi};
use futures::stream::{self, BoxStream, Stream, StreamExt};
use serde::Serialize;

use super::selected_record::sealed::Selected;
use super::{Operation, RetrievedRecord};
use crate::error::{Error, ErrorKind, Result};
use crate::{RequestWay, SalesforceRestClient, SentRequest};

/// The most IDs one request of the sObject Collections retrieve takes.
const IDS_OF_REQUEST: usize = 2_000;

/// The records of given IDs, as a stream of one [`RetrievedRecord`] for each ID, in the order asked.
///
/// [`retrieve_records`](crate::SalesforceRestClient::retrieve_records) returns it. Each request is
/// sent when the stream is polled for a record it brings, so a stream that is dropped sends no
/// further request. It keeps the records of one answer at most, until they are given. The stream
/// ends after the last ID or the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct RetrievedRecords<R> {
    /// The requests and the records, each request sent when what it brings is polled for.
    events: BoxStream<'static, Result<RetrievedEvent<R>>>,
    /// The requests sent.
    requests: Vec<SentRequest>,
}

/// One thing a retrieve gives.
enum RetrievedEvent<R> {
    /// A request is over. The records it brought follow.
    Request(SentRequest),
    /// The record of one ID.
    Record(RetrievedRecord<R>),
}

/// The read of the records of given IDs.
struct IdsRead<R, I> {
    /// The client.
    client: SalesforceRestClient,
    /// The IDs not yet asked for; `None` when the read has failed.
    ids: Option<Fuse<I>>,
    /// What the last request has brought and is not given yet.
    ready: VecDeque<Result<RetrievedEvent<R>>>,
}

/// The request of the records of up to [`IDS_OF_REQUEST`] IDs.
struct IdsRequest<R> {
    /// The IDs, in the order asked.
    ids: Vec<RecordId>,
    /// The record type.
    record: PhantomData<fn() -> R>,
}

/// The body of an [`IdsRequest`].
#[derive(Serialize)]
struct IdsBody<'r> {
    /// The IDs asked.
    ids: &'r [RecordId],
    /// The API names of the fields asked of each record.
    fields: Vec<&'static str>,
}

impl<R: Record> Operation for IdsRequest<R> {
    type Reply = Vec<Option<R>>;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        let object = R::DESCRIPTOR.api_name;
        let url = client.rest_url(&format!("composite/sobjects/{object}"));
        let body = IdsBody {
            ids: &self.ids,
            fields: R::FIELDS.iter().map(|field| field.api_name()).collect(),
        };
        client
            .post(&url)
            .header("Accept", "application/json")
            .json(&body)
    }
}

impl<R, I> IdsRead<R, I>
where
    R: Record,
    I: Iterator<Item = RecordId>,
{
    /// Returns the next thing the read gives; `None` when it is over.
    async fn next(&mut self) -> Option<Result<RetrievedEvent<R>>> {
        if let Some(event) = self.ready.pop_front() {
            return Some(event);
        }
        let mut ids = self.ids.take()?;
        let asked: Vec<RecordId> = ids.by_ref().take(IDS_OF_REQUEST).collect();
        if asked.is_empty() {
            return None;
        }
        // A request that fails leaves the read over.
        if self.answer_to(asked).await {
            self.ids = Some(ids);
        }
        self.ready.pop_front()
    }

    /// Asks for the records of `asked` and keeps what the request brings. Returns whether the read
    /// goes on.
    async fn answer_to(&mut self, asked: Vec<RecordId>) -> bool {
        let request = IdsRequest::<R> {
            ids: asked,
            record: PhantomData,
        };
        let (sent, answer) = self.client.send(RequestWay::Alone, &request).await;
        self.ready.push_back(Ok(RetrievedEvent::Request(sent)));
        let asked = request.ids;
        let records = answer.and_then(|records| {
            if records.len() == asked.len() {
                Ok(records)
            } else {
                Err(Error::new(ErrorKind::UnexpectedRecordCount {
                    asked: asked.len(),
                    answered: records.len(),
                }))
            }
        });
        match records {
            Ok(records) => {
                let retrieved = asked.into_iter().zip(records);
                self.ready.extend(retrieved.map(|(id, record)| {
                    Ok(RetrievedEvent::Record(RetrievedRecord { id, record }))
                }));
                true
            }
            Err(error) => {
                self.ready.push_back(Err(error));
                false
            }
        }
    }
}

impl<R: Record> RetrievedRecords<R> {
    /// The rules of a record type a retrieve reads, which the compiler checks where this is named.
    pub(crate) const RECORD_TYPE_IS_RETRIEVABLE: () = {
        assert!(
            R::DESCRIPTOR.retrieveable,
            "the object of this record type is not retrieveable"
        );
        assert!(
            matches!(R::DESCRIPTOR.api, SObjectApi::Rest),
            "the object of this record type is not one of the REST API"
        );
        assert!(
            <R as Selected>::HAS_FIELDS,
            "this record type has no fields"
        );
        assert!(
            <R as Selected>::FIELDS_ARE_OF_OBJECT,
            "the descriptor and the field enum of this record type are of two objects"
        );
    };
}

impl<R: Record + Send + 'static> RetrievedRecords<R> {
    /// Returns the records of `ids`, read by `client`.
    pub(crate) fn new(
        client: SalesforceRestClient,
        ids: impl Iterator<Item = RecordId> + Send + 'static,
    ) -> Self {
        let read = IdsRead {
            client,
            ids: Some(ids.fuse()),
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

impl<R> RetrievedRecords<R> {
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

impl<R> Stream for RetrievedRecords<R> {
    type Item = Result<RetrievedRecord<R>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match ready!(self.events.as_mut().poll_next(cx)) {
                Some(Ok(RetrievedEvent::Request(request))) => self.requests.push(request),
                Some(Ok(RetrievedEvent::Record(record))) => return Poll::Ready(Some(Ok(record))),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

impl<R> fmt::Debug for RetrievedRecords<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RetrievedRecords")
            .field("requests", &self.requests)
            .finish_non_exhaustive()
    }
}
