//! Error types for sf-rest.

use busbar_sf_client::ApiErrors;
use busbar_sf_types::sobjects::SObjectDescriptor;

use crate::batch::PartError;
use crate::records::{Literal, SelectedField};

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
    /// For a refused part of a composite request or a composite batch the status and the errors are those of the part.
    ///
    /// It holds every error of the body, each with its typed code. It is `None` when no answer
    /// came and for an answer with any other body.
    ///
    /// # Examples
    ///
    /// ```
    /// use busbar_sf_rest::{Error, StatusCode};
    ///
    /// /// Whether the org lacks a field the query names.
    /// fn lacks_a_field(error: &Error) -> bool {
    ///     error.api_errors().is_some_and(|answer| {
    ///         answer
    ///             .errors
    ///             .iter()
    ///             .any(|error| error.code.listed() == Some(StatusCode::INVALIDFIELD))
    ///     })
    /// }
    /// ```
    #[must_use]
    pub fn api_errors(&self) -> Option<&ApiErrors> {
        let source = self.source.as_deref()?;
        match source.downcast_ref::<busbar_sf_client::Error>() {
            Some(error) => error.api_errors(),
            None => source.downcast_ref::<PartError>()?.api_errors(),
        }
    }

    /// Returns the number of times the request was sent, as
    /// [`busbar_sf_client::Error::sends`] states it.
    ///
    /// For a part whose composite batch failed it is the number of times the batch was sent. It is
    /// `None` for an error that states no request, such as that of a part the org answered.
    #[must_use]
    pub fn sends(&self) -> Option<u32> {
        let source = self.source.as_deref()?;
        match source.downcast_ref::<busbar_sf_client::Error>() {
            Some(error) => error.sends(),
            None => match source.downcast_ref::<PartError>()? {
                PartError::BatchFailed(error) => error.sends(),
                _ => None,
            },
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
    #[error("Salesforce error: {error_code} - {message}")]
    Salesforce { error_code: String, message: String },
    /// A page of a query, or of the OAuth usage of an org, that is not the last and has no address
    /// of the next page. The records after it cannot be read.
    #[error("the org says another page follows and gives no address for it")]
    MissingNextPage,
    /// A page of the OAuth usage of an org whose next page has an address of anything but the list
    /// asked for. No request is sent to it. The error does not hold the address, since some
    /// addresses of the resource revoke tokens.
    #[error("the address the org gives for the next page is not one of the list asked for")]
    UnexpectedNextPage,
    /// A page of the OAuth usage of an org whose next page has its own address or that of a page
    /// before it. The rows after it cannot be read.
    #[error("the address the org gives for the next page is that of a page already read")]
    RepeatedNextPage,
    /// A full answer to a [`GroupedQuery`](crate::GroupedQuery) whose groups all have one value of
    /// the group field the read goes on from, so any groups after them cannot be read.
    ///
    /// Exactly 2,000 groups give the error too: the org does not state whether others follow.
    #[error(
        "one answer is full with groups of {}.{field} = {}, so groups after it may be unread",
        object.api_name, key.as_ref().map_or_else(|| "null".to_owned(), Literal::soql)
    )]
    #[non_exhaustive]
    KeyFillsAnswer {
        /// The object whose records are grouped.
        object: &'static SObjectDescriptor,
        /// The group field the read goes on from.
        field: SelectedField,
        /// The value; `None` for the groups with none.
        key: Option<Literal>,
    },
    /// A full answer to a [`GroupedQuery`](crate::GroupedQuery) with no group field a read
    /// [goes on from](crate::GroupedRecord#more-than-one-answer), so any groups after them cannot
    /// be read.
    ///
    /// Exactly 2,000 groups give the error too: the org does not state whether others follow.
    #[error(
        "one answer is full and no read goes on from a group field of {} ({}), so groups after it \
         may be unread",
        object.api_name,
        fields.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    )]
    #[non_exhaustive]
    KeyNotContinued {
        /// The object whose records are grouped.
        object: &'static SObjectDescriptor,
        /// The group fields.
        fields: Vec<SelectedField>,
    },
    /// An answer to a composite request or a composite batch with another number of parts than
    /// were sent, so no part can be told to be the reply of another.
    #[error("the org answered {answered} parts of the {sent} sent")]
    UnexpectedPartCount {
        /// The parts sent.
        sent: usize,
        /// The parts answered.
        answered: usize,
    },
    /// An answer to a request for the records of given IDs with another number of records than IDs
    /// asked, so no record can be told to be that of an ID.
    #[error("the org answered {answered} records for the {asked} IDs asked")]
    UnexpectedRecordCount {
        /// The IDs asked.
        asked: usize,
        /// The records answered, those that are null included.
        answered: usize,
    },
    /// A part of a composite request or a composite batch that has no reply: the org refused it,
    /// its batch failed, or its answer cannot be read. A page [`composite_pages`] asked for is
    /// such a part.
    ///
    /// The error's `source()` is the [`PartError`], with its default type parameter, or for
    /// [`PartError::NotAReply`] the error that one holds. [`Error::api_errors`] holds the org's
    /// errors of the part.
    ///
    /// [`composite_pages`]: crate::SalesforceRestClient::composite_pages
    #[error("a part of a composite request or a composite batch has no reply")]
    Part,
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

impl<E> From<PartError<E>> for Error
where
    E: std::error::Error + Send + Sync + 'static,
{
    /// Returns the error of the kind [`ErrorKind::Part`].
    fn from(err: PartError<E>) -> Self {
        // One type for every `E`, so that `api_errors` finds it in the source.
        let part: PartError = match err {
            PartError::NotAReply(error) => {
                return Error {
                    kind: ErrorKind::Part,
                    source: Some(Box::new(error)),
                }
            }
            PartError::Refused(errors) => PartError::Refused(errors),
            PartError::RefusedWithoutErrors { status } => {
                PartError::RefusedWithoutErrors { status }
            }
            PartError::UnreadableBody(error) => PartError::UnreadableBody(error),
            PartError::BatchFailed(error) => PartError::BatchFailed(error),
        };
        Error {
            kind: ErrorKind::Part,
            source: Some(Box::new(part)),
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
