//! [`JobRecords`].

use std::fmt;
use std::pin::Pin;
use std::task::{ready, Context, Poll};

use busbar_sf_client::ApiUsage;
use busbar_sf_rest::SelectedRecord;
use futures::stream::{BoxStream, Stream};

use crate::error::Result;
use crate::job_read::{JobRead, ReadEvent};
use crate::query_job::QueryJobStatus;

/// The records of a typed query, as a stream read by one query job.
///
/// [`BulkApiClient::query_records`](crate::BulkApiClient::query_records) returns it. Each request
/// is sent when the stream is polled for a record that needs it, so a stream that is dropped
/// sends no further request. A record is given as soon as its line has arrived, and no page of
/// results is held in memory. The stream ends after the last record or after the first error.
///
/// Collect through a borrow to keep the job at hand: `(&mut records).try_collect()` leaves
/// [`status`](Self::status) and [`api_usage`](Self::api_usage) to be read, after an error too.
#[must_use = "a stream sends no request until it is polled"]
pub struct JobRecords<R> {
    /// The answers and the records, each request sent when the stream is polled for it.
    events: BoxStream<'static, Result<ReadEvent<R>>>,
    /// The job as the org last stated it; `None` before its creation.
    status: Option<QueryJobStatus>,
    /// The API requests each answer states.
    api_usage: Vec<Option<ApiUsage>>,
}

const _: () = {
    const fn is_spawnable_and_unpin<T: Send + Unpin>() {}
    is_spawnable_and_unpin::<JobRecords<()>>();
};

impl<R: SelectedRecord + Send + 'static> JobRecords<R> {
    /// Returns the records `read` gives.
    pub(crate) fn new(read: JobRead<R>) -> Self {
        Self {
            events: read.into_events(),
            status: None,
            api_usage: Vec::new(),
        }
    }
}

impl<R> JobRecords<R> {
    /// Returns the job as the org last stated it, or `None` before the org has created it.
    ///
    /// It stays after the stream has ended, so the job of a read that failed can be aborted or
    /// deleted by its ID.
    #[must_use]
    pub fn status(&self) -> Option<&QueryJobStatus> {
        self.status.as_ref()
    }

    /// Returns the API requests the org counts, as each answer to the read so far states them in
    /// its `Sforce-Limit-Info` header, the first answer first.
    ///
    /// There is one item for the creation, one for each read of the state and one for each
    /// answer with a page of results, also a page that cannot be read. An item is `None` when its
    /// answer has no such header. An answer with a status of 4xx or 5xx has no item, whether the
    /// client sent the request again or the read ended with it; nor has one that cannot be read
    /// as a job.
    #[must_use]
    pub fn api_usage(&self) -> &[Option<ApiUsage>] {
        &self.api_usage
    }
}

impl<R> Stream for JobRecords<R> {
    type Item = Result<R>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            let api_usage = match ready!(self.events.as_mut().poll_next(cx)) {
                Some(Ok(ReadEvent::Record(record))) => return Poll::Ready(Some(Ok(record))),
                Some(Ok(ReadEvent::Job { status, api_usage })) => {
                    self.status = Some(status);
                    api_usage
                }
                Some(Ok(ReadEvent::Page { api_usage })) => api_usage,
                Some(Err(error)) => return Poll::Ready(Some(Err(error))),
                None => return Poll::Ready(None),
            };
            self.api_usage.push(api_usage);
        }
    }
}

impl<R> fmt::Debug for JobRecords<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobRecords")
            .field("status", &self.status)
            .field("api_usage", &self.api_usage)
            .finish_non_exhaustive()
    }
}
