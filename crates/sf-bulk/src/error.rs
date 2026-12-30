//! Error types for sf-bulk.

use std::time::Duration;

use busbar_sf_client::{ApiErrors, ErrorKind as ClientErrorKind};
use busbar_sf_rest::SelectedField;
use busbar_sf_types::sobjects::{ListedValue, Picklist};

use crate::query_job::QueryJobId;
use crate::types::JobState;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
#[error("{kind}")]
pub struct Error {
    pub kind: ErrorKind,
    #[source]
    pub source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl Error {
    pub fn new(kind: ErrorKind) -> Self {
        Self { kind, source: None }
    }

    /// Returns the errors the org answered with and the answer's HTTP status, when the org
    /// answered the request with a non-2xx status and a body of errors.
    ///
    /// For a page that was a part of a composite request they are those of the part.
    ///
    /// It holds every error of the body, each with its typed code. It is `None` when no answer
    /// came and for an answer with any other body.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_bulk::Error;
    ///
    /// /// The messages of an org that refused to create a query job.
    /// fn messages(error: &Error) -> Vec<&str> {
    ///     let errors = error.api_errors().map(|answer| answer.errors.as_slice());
    ///     errors
    ///         .unwrap_or_default()
    ///         .iter()
    ///         .map(|error| error.message.as_str())
    ///         .collect()
    /// }
    /// ```
    #[must_use]
    pub fn api_errors(&self) -> Option<&ApiErrors> {
        let source = self.source.as_deref()?;
        match source.downcast_ref::<busbar_sf_client::Error>() {
            Some(error) => error.api_errors(),
            None => source.downcast_ref::<busbar_sf_rest::Error>()?.api_errors(),
        }
    }

    /// Returns the number of times the request was sent, as
    /// [`busbar_sf_client::Error::sends`] states it.
    ///
    /// It is `None` for an error that states no request, such as [`ErrorKind::JobWaitEnded`].
    #[must_use]
    pub fn sends(&self) -> Option<u32> {
        let source = self.source.as_deref()?;
        match source.downcast_ref::<busbar_sf_client::Error>() {
            Some(error) => error.sends(),
            None => source.downcast_ref::<busbar_sf_rest::Error>()?.sends(),
        }
    }

    /// Returns the error of the creation of a query job that ended with `error`:
    /// [`ErrorKind::JobCreationUnknown`] unless `error` says that the org made no job.
    pub(crate) fn of_creation(error: busbar_sf_client::Error) -> Self {
        const SERVER_ERRORS: u16 = 500;

        let is_not_made = match &error.kind {
            // Not sent, or refused by the org. A creation is repeated after a 429 alone.
            ClientErrorKind::RequestRefused(_)
            | ClientErrorKind::InvalidUrl(_)
            | ClientErrorKind::Config(_)
            | ClientErrorKind::Serialization(_)
            | ClientErrorKind::RateLimited { .. }
            | ClientErrorKind::RetriesExhausted { .. }
            | ClientErrorKind::Authentication(_)
            | ClientErrorKind::Authorization(_)
            | ClientErrorKind::NotFound(_)
            | ClientErrorKind::PreconditionFailed(_) => true,
            ClientErrorKind::Http { status, .. } => *status < SERVER_ERRORS,
            ClientErrorKind::SalesforceApi { .. } => error
                .api_errors()
                .is_some_and(|answer| answer.status < SERVER_ERRORS),
            _ => false,
        };
        if is_not_made {
            error.into()
        } else {
            Self {
                kind: ErrorKind::JobCreationUnknown,
                source: Some(Box::new(error)),
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ErrorKind {
    #[error("Client error: {0}")]
    Client(String),
    #[error("Auth error: {0}")]
    Auth(String),
    /// A request of the pages of a query failed. The error's `source()` is the
    /// [`busbar_sf_rest::Error`], and [`Error::api_errors`] holds the org's errors.
    #[error("REST error: {0}")]
    Rest(String),
    #[error("Job error: {0}")]
    Job(String),
    #[error("CSV error: {0}")]
    Csv(String),
    #[error("Upload error: {0}")]
    Upload(String),
    #[error("API error: {0}")]
    Api(String),
    #[error("Timeout: {0}")]
    Timeout(String),
    /// The creation of a query job had no answer that says whether the org made the job: the
    /// connection was lost, the time ran out, or the answer was a server error or cannot be read
    /// as a job. The creation is not sent again, as the org might then run two jobs.
    ///
    /// The error's `source()` is the [`busbar_sf_client::Error`] of the request. A job the org
    /// refused, with a 4xx status, is never this kind: it is [`Client`](Self::Client), with the
    /// org's errors in [`Error::api_errors`]. A creation that was never sent is `Client` too.
    #[error("it is not known whether the org made the query job")]
    JobCreationUnknown,
    /// The longest wait ended before the query job was over. The job is left as it is, so the
    /// org may still complete it.
    #[error("query job {job} is {} after {max_wait:?}", state.as_str())]
    JobWaitEnded {
        /// The job.
        job: QueryJobId,
        /// The last state the org answered.
        state: Picklist<JobState>,
        /// The longest wait, as [`with_max_wait`](crate::BulkApiClient::with_max_wait) set it.
        max_wait: Duration,
    },
    /// The query job ended without results: it failed, or it was aborted.
    #[error(
        "query job {job} ended as {}{}",
        state.as_str(),
        message.as_ref().map(|message| format!(": {message}")).unwrap_or_default()
    )]
    JobNotCompleted {
        /// The job.
        job: QueryJobId,
        /// The state it ended in, [`JobState::Failed`] or [`JobState::Aborted`].
        state: JobState,
        /// The org's message (`errorMessage`), with access tokens redacted and long text
        /// truncated; `None` when the org gives none.
        message: Option<String>,
    },
    /// The header line of a page of results has another column than the query has a field at one
    /// place, so no record of the page is read.
    #[error(
        "the results have {} where the query has {}",
        found.as_deref().map_or_else(|| "no column".to_owned(), |name| format!("the column {name}")),
        expected.map_or_else(|| "no field".to_owned(), |field| field.to_string())
    )]
    UnexpectedColumn {
        /// The field of the query at that place; `None` for a column after the last field.
        expected: Option<SelectedField>,
        /// The name in the header line; `None` when the line ends before the field.
        found: Option<String>,
    },
    /// A record of the results has a value its field's type does not read, or lacks one the
    /// record type requires. The error holds none of the value.
    #[error(
        "record {position} of the results cannot be read{}",
        field.map(|field| format!(": the value of {field}")).unwrap_or_default()
    )]
    UnreadableRecord {
        /// The place of the record in the whole results, the first being 1.
        position: u64,
        /// The field of the value; `None` when the record as a whole cannot be read.
        field: Option<SelectedField>,
    },
    /// A page of results with fewer or more records than its header `Sforce-NumberOfRecords`
    /// states, so that a part of the records is never taken for all of them.
    #[error("a page of results has {read} records and states {stated}")]
    IncompletePage {
        /// The records the header states.
        stated: u64,
        /// The records the body has.
        read: u64,
    },
    /// A page of results without the header `Sforce-Locator`, which names the next page or says
    /// there is none. Records after it may be missing.
    #[error("the org does not say whether another page of results follows")]
    MissingLocator,
    #[error("{0}")]
    Other(String),
}

impl From<busbar_sf_client::Error> for Error {
    fn from(err: busbar_sf_client::Error) -> Self {
        Error {
            kind: ErrorKind::Client(err.to_string()),
            source: Some(Box::new(err)),
        }
    }
}

impl From<busbar_sf_rest::Error> for Error {
    fn from(err: busbar_sf_rest::Error) -> Self {
        Error {
            kind: ErrorKind::Rest(err.to_string()),
            source: Some(Box::new(err)),
        }
    }
}

impl From<busbar_sf_auth::Error> for Error {
    fn from(err: busbar_sf_auth::Error) -> Self {
        Error {
            kind: ErrorKind::Auth(err.to_string()),
            source: Some(Box::new(err)),
        }
    }
}

impl From<csv::Error> for Error {
    fn from(err: csv::Error) -> Self {
        Error {
            kind: ErrorKind::Csv(err.to_string()),
            source: Some(Box::new(err)),
        }
    }
}
