//! [`CountedRead`]: the requests of a read by count, in their order.

use std::collections::VecDeque;
use std::{mem, vec};

use busbar_sf_client::SalesforceClient;
use busbar_sf_rest::{
    Page, Pages, PagesPerRequest, SalesforceRestClient, SelectedRecord, SemiJoinCount, SentRequest,
};
use busbar_sf_types::sobjects::Picklist;
use futures::stream::{self, BoxStream, StreamExt, TryStreamExt};

use crate::error::{Error, Result};
use crate::job_object::JobObject;
use crate::job_read::{JobRead, ReadEvent, ReadSettings};
use crate::job_threshold::JobThreshold;
use crate::query_job::{QueryJobId, QueryJobStatus};
use crate::read_by_count::{ReadByCount, UncountedWay};
use crate::read_steps::{JobFailure, ReadStep};
use crate::types::JobState;

/// The read of the records of one query by the way their number asks for.
pub(crate) struct CountedRead<R> {
    /// The client of the pages.
    client: SalesforceRestClient,
    /// The way when the org states no number of records.
    uncounted: UncountedWay,
    /// The fewest records read by a job.
    threshold: JobThreshold,
    /// The most pages of one composite request.
    pages: PagesPerRequest,
    /// The steps to give before `records`.
    ready: VecDeque<ReadStep<R>>,
    /// The records still to be given of the page last read.
    records: vec::IntoIter<R>,
    /// The part of the read that comes next.
    stage: Stage<R>,
}

/// The part of a read by count that comes next.
enum Stage<R> {
    /// The first page is read.
    First {
        /// The pages of the query, one request each. Only the first is read.
        pages: Pages<R>,
        /// The read by a job, for a query it suits; `None` when no job is known to read the
        /// object.
        job: Option<Box<JobRead<R>>>,
    },
    /// The job is read.
    Job {
        /// The read by the job.
        read: Box<JobRead<R>>,
        /// The job, once the org has stated it.
        job: Option<QueryJobId>,
        /// The first page, until the job has given a record.
        first: Option<Page<R>>,
    },
    /// The pages after the first are read.
    Pages {
        /// The pages.
        pages: Pages<R>,
        /// The requests of them that have been given as steps.
        given: usize,
    },
    /// The read fails.
    Fail(Error),
    /// Nothing: the read is over.
    End,
}

impl<R: SelectedRecord + Send + 'static> CountedRead<R> {
    /// Returns the read that `read` describes, whose requests are sent with `client`. `settings`
    /// are those of the job.
    pub(crate) fn new<N: SemiJoinCount>(
        client: SalesforceClient,
        settings: ReadSettings,
        read: ReadByCount<R, N>,
    ) -> Self {
        let job = JobObject::<R>::KNOWN
            .map(|object| Box::new(JobRead::new(object, client.clone(), settings, &read.query)));
        let client = SalesforceRestClient::from_client(client);
        Self {
            stage: Stage::First {
                pages: client.query_pages(read.query),
                job,
            },
            client,
            uncounted: read.uncounted,
            threshold: read.threshold,
            pages: read.pages,
            ready: VecDeque::new(),
            records: Vec::new().into_iter(),
        }
    }

    /// Returns the steps of the read, each request sent when the stream is polled for a step that
    /// needs it. The stream ends after the first error.
    pub(crate) fn into_steps(self) -> BoxStream<'static, Result<ReadStep<R>>> {
        stream::unfold(Box::new(self), |mut read| async move {
            read.next().await.map(|step| (step, read))
        })
        .fuse()
        .boxed()
    }

    /// Returns the next step; `None` when the read is over.
    async fn next(&mut self) -> Option<Result<ReadStep<R>>> {
        loop {
            if let Some(step) = self.ready.pop_front() {
                return Some(Ok(step));
            }
            if let Some(record) = self.records.next() {
                return Some(Ok(ReadStep::Record(record)));
            }
            self.stage = match mem::replace(&mut self.stage, Stage::End) {
                Stage::First { pages, job } => self.first_page(pages, job).await,
                Stage::Job { read, job, first } => self.job(read, job, first).await,
                Stage::Pages { pages, given } => self.further_page(pages, given).await,
                Stage::Fail(error) => return Some(Err(error)),
                Stage::End => return None,
            };
        }
    }

    /// Reads the first of `pages`, and chooses the way of the records after it.
    async fn first_page(&mut self, mut pages: Pages<R>, job: Option<Box<JobRead<R>>>) -> Stage<R> {
        let first = pages.try_next().await;
        self.give_requests(pages.requests());
        let first = match first {
            Ok(Some(first)) => first,
            Ok(None) => return Stage::End,
            Err(error) => return Stage::Fail(error.into()),
        };
        self.ready.extend(first.total_size.map(ReadStep::TotalSize));
        match job {
            Some(read) if self.is_for_job(&first) => Stage::Job {
                read,
                job: None,
                first: Some(first),
            },
            _ => self.pages_from(first),
        }
    }

    /// Returns whether a job reads the query whose first page is `first`.
    fn is_for_job(&self, first: &Page<R>) -> bool {
        first.next.is_some()
            && first
                .total_size
                .map_or(self.uncounted == UncountedWay::Job, |records| {
                    records >= self.threshold.records()
                })
    }

    /// Gives the records of `first`, and returns the stage of the pages after it.
    fn pages_from(&mut self, first: Page<R>) -> Stage<R> {
        self.records = first.records.into_iter();
        first.next.map_or(Stage::End, |next| Stage::Pages {
            pages: self.client.composite_pages_after(next, self.pages),
            given: 0,
        })
    }

    /// Reads the next of `pages`, of whose requests `given` have been given.
    async fn further_page(&mut self, mut pages: Pages<R>, given: usize) -> Stage<R> {
        let page = pages.try_next().await;
        self.give_requests(&pages.requests()[given..]);
        match page {
            Ok(Some(page)) => {
                self.records = page.records.into_iter();
                let given = pages.requests().len();
                Stage::Pages { pages, given }
            }
            Ok(None) => Stage::End,
            Err(error) => Stage::Fail(error.into()),
        }
    }

    /// Takes the next thing `read` gives. The read returns to `first` when the job fails before
    /// its first record, or completes short of the number `first` states.
    async fn job(
        &mut self,
        mut read: Box<JobRead<R>>,
        mut job: Option<QueryJobId>,
        mut first: Option<Page<R>>,
    ) -> Stage<R> {
        match read.next().await {
            Some(Ok(ReadEvent::Job { status, request })) => {
                job = Some(status.id);
                self.ready.push_back(ReadStep::Request(request));
                let counted = first.as_ref().and_then(|page| page.total_size);
                let failure = counted.and_then(|counted| fewer_than_counted(&status, counted));
                self.ready.push_back(ReadStep::Job(status));
                if let Some(failure) = failure {
                    if let Some(first) = first.take() {
                        return self.return_to_pages(first, failure);
                    }
                }
            }
            Some(Ok(ReadEvent::Page { request } | ReadEvent::RequestFailed { request })) => {
                self.ready.push_back(ReadStep::Request(request));
            }
            Some(Ok(ReadEvent::Record(record))) => {
                first = None;
                self.ready.push_back(ReadStep::Record(record));
            }
            Some(Err(error)) => {
                let Some(first) = first else {
                    return Stage::Fail(error);
                };
                let failure = JobFailure::new(job, error);
                return self.return_to_pages(first, failure);
            }
            None => return Stage::End,
        }
        Stage::Job { read, job, first }
    }

    /// Gives `failure` as a step, then the records of `first`, and returns the stage of the pages
    /// after it.
    fn return_to_pages(&mut self, first: Page<R>, failure: JobFailure) -> Stage<R> {
        self.ready.push_back(ReadStep::ReturnToPages(failure));
        self.pages_from(first)
    }

    /// Gives `requests` as steps.
    fn give_requests(&mut self, requests: &[SentRequest]) {
        let steps = requests.iter().cloned().map(ReadStep::Request);
        self.ready.extend(steps);
    }
}

/// Returns the failure of a job that `status` states as complete with fewer records processed than
/// `counted`; `None` for any other statement, and for one without a number.
fn fewer_than_counted(status: &QueryJobStatus, counted: u64) -> Option<JobFailure> {
    let processed = status.records_processed?;
    let is_complete = matches!(status.state, Picklist::Listed(JobState::JobComplete));
    (is_complete && processed < counted).then_some(JobFailure::FewerRecordsThanCounted {
        job: status.id,
        counted,
        processed,
    })
}
