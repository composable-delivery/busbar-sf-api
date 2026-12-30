//! [`RecordsByCount`].

use std::fmt;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use busbar_sf_rest::SentRequest;
use futures::stream::Stream;

use crate::error::Result;
use crate::query_job::QueryJobStatus;
use crate::read_steps::{JobFailure, ReadStep, ReadSteps};

/// The records of a read by count, as a stream.
///
/// [`BulkApiClient::read_by_count`](crate::BulkApiClient::read_by_count) returns it. Each record
/// of the query is given once, whichever way it is read. Each request is sent when the stream is
/// polled for a record that needs it, so a stream that is dropped sends no further request. The
/// read holds one composite answer at the most. While it waits for a job it holds the first page,
/// and it holds no page of the job's results. The stream ends after the last record or after the
/// first error.
///
/// The read never deletes its job. One that was made stays in the org, also when the stream is
/// dropped; delete it with [`delete_query`](crate::BulkApiClient::delete_query) and the ID of
/// [`job`](Self::job). Collect through a borrow to keep it at hand:
/// `(&mut records).try_collect()` leaves [`job`](Self::job), [`job_failure`](Self::job_failure)
/// and [`requests`](Self::requests) to be read, after an error too.
///
/// [`BulkApiClient::read_steps`](crate::BulkApiClient::read_steps) gives the same among the records,
/// as it happens.
#[must_use = "a stream sends no request until it is polled"]
pub struct RecordsByCount<R> {
    /// The steps the records are among.
    steps: ReadSteps<R>,
    /// The requests sent.
    requests: Vec<SentRequest>,
    /// The job as the org last stated it.
    job: Option<QueryJobStatus>,
    /// The reason the job gave no record.
    job_failure: Option<JobFailure>,
}

impl<R> RecordsByCount<R> {
    /// Returns the records among `steps`.
    pub(crate) fn new(steps: ReadSteps<R>) -> Self {
        Self {
            steps,
            requests: Vec::new(),
            job: None,
            job_failure: None,
        }
    }

    /// Returns the requests sent so far, the first sent first, each with the way it travelled and
    /// the API usage its answer states.
    ///
    /// A request the org refused or did not answer is among them.
    #[must_use]
    pub fn requests(&self) -> &[SentRequest] {
        &self.requests
    }

    /// Returns the query job of the read as the org last stated it; `None` when the read has made
    /// none.
    #[must_use]
    pub fn job(&self) -> Option<&QueryJobStatus> {
        self.job.as_ref()
    }

    /// Returns the reason the query job gave no record, when the read has gone back to pages.
    #[must_use]
    pub fn job_failure(&self) -> Option<&JobFailure> {
        self.job_failure.as_ref()
    }
}

impl<R> Stream for RecordsByCount<R> {
    type Item = Result<R>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match ready!(Pin::new(&mut self.steps).poll_next(cx)) {
                Some(Ok(ReadStep::Record(record))) => return Poll::Ready(Some(Ok(record))),
                Some(Ok(ReadStep::Request(request))) => self.requests.push(request),
                Some(Ok(ReadStep::Job(status))) => self.job = Some(status),
                Some(Ok(ReadStep::ReturnToPages(failure))) => self.job_failure = Some(failure),
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            }
        }
    }
}

impl<R> fmt::Debug for RecordsByCount<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordsByCount")
            .field("requests", &self.requests)
            .field("job", &self.job)
            .field("job_failure", &self.job_failure)
            .finish_non_exhaustive()
    }
}
