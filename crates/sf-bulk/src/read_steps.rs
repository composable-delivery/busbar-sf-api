//! [`ReadStep`], [`ReadSteps`] and [`JobFailure`].

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use busbar_sf_rest::SentRequest;
use busbar_sf_types::sobjects::{ListedValue, Picklist};
use futures::stream::{BoxStream, Stream};

use crate::error::{Error, ErrorKind, Result};
use crate::query_job::{QueryJobId, QueryJobStatus};
use crate::types::JobState;

/// One step of a read by count.
#[derive(Debug)]
#[non_exhaustive]
pub enum ReadStep<R> {
    /// A request was sent and is over: answered, refused or without an answer. What it brought
    /// follows, up to the next request.
    Request(SentRequest),
    /// The org stated the number of records of the whole query with the first page
    /// ([`Page::total_size`](busbar_sf_rest::Page::total_size)).
    ///
    /// It is given once, after the request of the first page and before every record and every
    /// [`Job`](Self::Job), so it is the number to expect of a job. It is not given when the org
    /// states no number, as for a big object with more than one page. The records given can be more
    /// or fewer, as the org's records may change during the read.
    TotalSize(u64),
    /// The org stated the query job of the read, in the answer to its creation or to a read of
    /// its state.
    Job(QueryJobStatus),
    /// The query job gave no record, and the read goes on with pages from the first one, which it
    /// has kept. No record was given before this step.
    ReturnToPages(JobFailure),
    /// A record.
    Record(R),
}

/// The reason a query job gave a read by count no record.
///
/// The read goes on with pages, and leaves a job that was made as it is in the org:
/// [`job`](Self::job) is its ID.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum JobFailure {
    /// The org made no job: it refused to, or the creation was not sent.
    #[error("no query job was made")]
    NotCreated {
        /// The error of the creation. [`Error::api_errors`] holds the org's errors when it
        /// refused.
        #[source]
        error: Error,
    },
    /// The creation had no answer that says whether the org made a job, so one may be running.
    #[error("it is not known whether the org made the query job")]
    CreationUnknown {
        /// The error of the creation, of the kind [`ErrorKind::JobCreationUnknown`].
        #[source]
        error: Error,
    },
    /// The job failed or was aborted.
    #[error(
        "query job {job} ended as {}{}",
        state.as_str(),
        message.as_ref().map(|message| format!(": {message}")).unwrap_or_default()
    )]
    NotCompleted {
        /// The job.
        job: QueryJobId,
        /// The state it ended in, [`JobState::Failed`] or [`JobState::Aborted`].
        state: JobState,
        /// The org's message (`errorMessage`), with access tokens redacted and long text
        /// truncated; `None` when the org gives none.
        message: Option<String>,
    },
    /// The job outlasted the longest wait, and the org may still complete it.
    #[error("query job {job} is {} after {max_wait:?}", state.as_str())]
    WaitEnded {
        /// The job.
        job: QueryJobId,
        /// The last state the org answered.
        state: Picklist<JobState>,
        /// The longest wait, as [`with_max_wait`](crate::BulkApiClient::with_max_wait) set it.
        max_wait: Duration,
    },
    /// The job completed with fewer records processed than the number the org stated with the
    /// first page.
    #[error("query job {job} processed {processed} of the {counted} records the org counted")]
    FewerRecordsThanCounted {
        /// The job.
        job: QueryJobId,
        /// The number of records the org stated with the first page (`totalSize`).
        counted: u64,
        /// The number of records the job processed (`numberRecordsProcessed`).
        processed: u64,
    },
    /// The state or the results of the job cannot be read.
    #[error("query job {job} cannot be read")]
    Unreadable {
        /// The job.
        job: QueryJobId,
        /// The error of the request or of its answer.
        #[source]
        error: Error,
    },
}

impl JobFailure {
    /// Returns the failure of a read by a job that ended with `error`, where `job` is the job the
    /// org has stated.
    pub(crate) fn new(job: Option<QueryJobId>, error: Error) -> Self {
        match (error.kind, job) {
            (
                ErrorKind::JobNotCompleted {
                    job,
                    state,
                    message,
                },
                _,
            ) => Self::NotCompleted {
                job,
                state,
                message,
            },
            (
                ErrorKind::JobWaitEnded {
                    job,
                    state,
                    max_wait,
                },
                _,
            ) => Self::WaitEnded {
                job,
                state,
                max_wait,
            },
            (kind, Some(job)) => Self::Unreadable {
                job,
                error: Error {
                    kind,
                    source: error.source,
                },
            },
            (kind @ ErrorKind::JobCreationUnknown, None) => Self::CreationUnknown {
                error: Error {
                    kind,
                    source: error.source,
                },
            },
            (kind, None) => Self::NotCreated {
                error: Error {
                    kind,
                    source: error.source,
                },
            },
        }
    }

    /// Returns the job, which is still in the org; `None` when the org made none, and when it is
    /// not known whether it did.
    #[must_use]
    pub fn job(&self) -> Option<QueryJobId> {
        match self {
            Self::NotCreated { .. } | Self::CreationUnknown { .. } => None,
            Self::NotCompleted { job, .. }
            | Self::WaitEnded { job, .. }
            | Self::FewerRecordsThanCounted { job, .. }
            | Self::Unreadable { job, .. } => Some(*job),
        }
    }
}

/// The steps of a read by count, as a stream.
///
/// [`BulkApiClient::read_steps`](crate::BulkApiClient::read_steps) returns it. Each request is
/// sent when the stream is polled for a step that needs it. The stream ends after the last record
/// or after the first error.
#[must_use = "a stream sends no request until it is polled"]
pub struct ReadSteps<R> {
    /// The steps.
    steps: BoxStream<'static, Result<ReadStep<R>>>,
}

const _: () = {
    const fn is_spawnable_and_unpin<T: Send + Unpin>() {}
    is_spawnable_and_unpin::<ReadSteps<()>>();
};

impl<R> ReadSteps<R> {
    /// Returns the steps `steps` gives.
    pub(crate) fn new(steps: BoxStream<'static, Result<ReadStep<R>>>) -> Self {
        Self { steps }
    }
}

impl<R> Stream for ReadSteps<R> {
    type Item = Result<ReadStep<R>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.steps.as_mut().poll_next(cx)
    }
}

impl<R> fmt::Debug for ReadSteps<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadSteps").finish_non_exhaustive()
    }
}
