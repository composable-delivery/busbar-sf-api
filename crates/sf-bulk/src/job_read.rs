//! [`JobRead`]: the requests of the read of one query, in their order.

use std::marker::PhantomData;
use std::mem;
use std::num::NonZeroU32;
use std::time::Duration;

use busbar_sf_client::{
    RequestBuilder, Response, ResponseBody, RetryCondition, RetryPolicy, SalesforceClient,
};
use busbar_sf_rest::{Query, RequestWay, SelectedRecord, SemiJoinCount, SentRequest};
use busbar_sf_types::sobjects::Picklist;
use futures::stream::{self, BoxStream, StreamExt};

use crate::columns::Columns;
use crate::error::{Error, ErrorKind, Result};
use crate::job_object::JobObject;
use crate::job_wait::{JobWait, Paused};
use crate::query_job::QueryJobStatus;
use crate::results_page::{ArrivingPage, ResultsPage};
use crate::types::{CreateQueryJobRequest, JobState};

/// The settings of a read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadSettings {
    /// The longest time between two reads of the state.
    pub(crate) poll_interval: Duration,
    /// The longest wait for the end of the job.
    pub(crate) max_wait: Duration,
    /// The most records of a page of results; `None` for the org's own number.
    pub(crate) page_size: Option<NonZeroU32>,
}

/// One thing a read gives.
pub(crate) enum ReadEvent<R> {
    /// The org stated the job.
    Job {
        /// The job.
        status: QueryJobStatus,
        /// The request it answered.
        request: SentRequest,
    },
    /// The org answered with a page of results, whose records follow.
    Page {
        /// The request it answered.
        request: SentRequest,
    },
    /// A request failed: the org refused it, did not answer it, or gave an answer that is not a
    /// job. The error follows.
    RequestFailed {
        /// The request.
        request: SentRequest,
    },
    /// A record.
    Record(R),
}

/// The read of the records of one query by one query job.
pub(crate) struct JobRead<R> {
    /// The client.
    client: SalesforceClient,
    /// The settings.
    settings: ReadSettings,
    /// The columns of the results.
    columns: Columns,
    /// The next step.
    step: Step,
    /// The record type.
    record: PhantomData<fn() -> R>,
}

/// One step of a read.
enum Step {
    /// Creates the job.
    Create(CreateQueryJobRequest),
    /// Waits, then reads the state of the job.
    Wait {
        /// The job as the org last stated it.
        job: QueryJobStatus,
        /// The wait.
        wait: JobWait,
    },
    /// Asks for a page of the results.
    AskPage(ResultsPage),
    /// Reads the headers and the header line of the answer to the request for a page.
    BeginPage(ResultsPage, Box<Response<ResponseBody>>),
    /// Reads the next record of a page.
    ReadPage(Box<ArrivingPage>),
    /// Fails, as a request failed or the job ended without results.
    Fail(Error),
    /// Nothing: the read is over.
    End,
}

impl<R: SelectedRecord + Send + 'static> JobRead<R> {
    /// Returns the read of `query`, whose requests are sent with `client`. `_object` proves that
    /// a query job reads the object.
    pub(crate) fn new<N: SemiJoinCount>(
        _object: JobObject<R>,
        client: SalesforceClient,
        settings: ReadSettings,
        query: &Query<R, N>,
    ) -> Self {
        Self {
            client,
            settings,
            columns: Columns::of::<R>(),
            step: Step::Create(CreateQueryJobRequest::of_query(query)),
            record: PhantomData,
        }
    }

    /// Returns what the read gives, each request sent when the stream is polled for what needs
    /// it. The stream ends after the first error.
    pub(crate) fn into_events(self) -> BoxStream<'static, Result<ReadEvent<R>>> {
        stream::unfold(Box::new(self), |mut read| async move {
            read.next().await.map(|event| (event, read))
        })
        .fuse()
        .boxed()
    }

    /// Takes the steps to the next thing the read gives; `None` when it is over.
    pub(crate) async fn next(&mut self) -> Option<Result<ReadEvent<R>>> {
        loop {
            // A step that fails leaves the read over.
            let taken = match mem::replace(&mut self.step, Step::End) {
                Step::Create(request) => self.create(&request).await,
                Step::Wait { job, wait } => self.wait(job, wait).await,
                Step::AskPage(page) => self.ask_page(page).await,
                Step::BeginPage(page, response) => self.begin_page(page, *response).await,
                Step::ReadPage(page) => self.read_page(page).await,
                Step::Fail(error) => Err(error),
                Step::End => return None,
            };
            if let Some(event) = taken.transpose() {
                return Some(event);
            }
        }
    }

    /// Creates the job.
    async fn create(&mut self, request: &CreateQueryJobRequest) -> Result<Option<ReadEvent<R>>> {
        let creation = self
            .client
            .post(&self.client.bulk_url("query"))
            .header("Accept", "application/json")
            .json(request)?
            .retry(RetryCondition::RateLimited);
        let (job, request) = match self.job_answered(creation).await {
            Ok(answer) => answer,
            Err(error) => {
                let sends = error.sends().unwrap_or(0);
                return Ok(Some(self.request_failed(sends, Error::of_creation(error))));
            }
        };
        let wait = JobWait::begin(self.settings.poll_interval, self.settings.max_wait);
        Ok(Some(self.job_stated(job, wait, request)))
    }

    /// Sets the step after a request that was sent `sends` times failed with `error`, and returns
    /// the failure.
    fn request_failed(&mut self, sends: u32, error: Error) -> ReadEvent<R> {
        self.step = Step::Fail(error);
        ReadEvent::RequestFailed {
            request: SentRequest::new(RequestWay::QueryJob, sends, None),
        }
    }

    /// Waits, then reads the state of the job.
    async fn wait(
        &mut self,
        job: QueryJobStatus,
        mut wait: JobWait,
    ) -> Result<Option<ReadEvent<R>>> {
        if wait.pause().await == Paused::WaitEnded {
            return Err(Error::new(ErrorKind::JobWaitEnded {
                job: job.id,
                state: job.state,
                max_wait: self.settings.max_wait,
            }));
        }
        let url = self.client.bulk_url(&format!("query/{}", job.id));
        let request = self.client.get(&url).header("Accept", "application/json");
        let (job, request) = match self.job_answered(request).await {
            Ok(answer) => answer,
            Err(error) => {
                return Ok(Some(
                    self.request_failed(error.sends().unwrap_or(0), error.into()),
                ))
            }
        };
        Ok(Some(self.job_stated(job, wait, request)))
    }

    /// Sends `request` and returns the job of its answer, with the request as it was sent.
    async fn job_answered(
        &self,
        request: RequestBuilder,
    ) -> busbar_sf_client::Result<(QueryJobStatus, SentRequest)> {
        let response: Response = self.client.execute(request).await?;
        let sent = SentRequest::new(RequestWay::QueryJob, response.sends(), response.api_usage());
        Ok((response.json().await?, sent))
    }

    /// Sets the step after the org stated `status`, and returns the statement.
    fn job_stated(
        &mut self,
        status: QueryJobStatus,
        wait: JobWait,
        request: SentRequest,
    ) -> ReadEvent<R> {
        self.step = match status.state {
            Picklist::Listed(JobState::JobComplete) => {
                let retry = self.client.config().retry.clone();
                Step::AskPage(ResultsPage::first(status.id, retry.map(RetryPolicy::new)))
            }
            Picklist::Listed(state @ (JobState::Failed | JobState::Aborted)) => {
                Step::Fail(Error::new(ErrorKind::JobNotCompleted {
                    job: status.id,
                    state,
                    message: status.error_message.clone(),
                }))
            }
            Picklist::Listed(JobState::Open | JobState::UploadComplete | JobState::InProgress)
            | Picklist::Unrecognized(_) => Step::Wait {
                job: status.clone(),
                wait,
            },
        };
        ReadEvent::Job { status, request }
    }

    /// Asks for `page`.
    async fn ask_page(&mut self, page: ResultsPage) -> Result<Option<ReadEvent<R>>> {
        let request = page.request(&self.client, self.settings.page_size);
        let response = match self.client.execute_streamed(request).await {
            Ok(response) => response,
            Err(error) => {
                return Ok(Some(
                    self.request_failed(error.sends().unwrap_or(0), error.into()),
                ))
            }
        };
        let request =
            SentRequest::new(RequestWay::QueryJob, response.sends(), response.api_usage());
        // The answer is given before it is checked, so one that cannot be read states its usage.
        self.step = Step::BeginPage(page, Box::new(response));
        Ok(Some(ReadEvent::Page { request }))
    }

    /// Begins to read `page` from `response`, up to its first record.
    async fn begin_page(
        &mut self,
        page: ResultsPage,
        response: Response<ResponseBody>,
    ) -> Result<Option<ReadEvent<R>>> {
        let mut page = page.arriving(response)?;
        match page.header().await {
            Ok(header) => {
                self.columns.check_header(header)?;
                self.step = Step::ReadPage(Box::new(page));
            }
            Err(stopped) => {
                self.step = Step::AskPage(page.into_page().next_after(stopped).await?);
            }
        }
        Ok(None)
    }

    /// Reads the next record of `page`.
    async fn read_page(&mut self, mut page: Box<ArrivingPage>) -> Result<Option<ReadEvent<R>>> {
        match page.next_record().await {
            Ok(Some((position, row))) => {
                let record = self.columns.read(row, position)?;
                self.step = Step::ReadPage(page);
                Ok(Some(ReadEvent::Record(record)))
            }
            Ok(None) => {
                if let Some(next) = page.into_next()? {
                    self.step = Step::AskPage(next);
                }
                Ok(None)
            }
            Err(stopped) => {
                self.step = Step::AskPage(page.into_page().next_after(stopped).await?);
                Ok(None)
            }
        }
    }
}
