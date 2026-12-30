//! Error types for sf-rest.

use busbar_sf_client::ApiErrors;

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
        self.source
            .as_deref()?
            .downcast_ref::<busbar_sf_client::Error>()?
            .api_errors()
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
    /// A page of a query that is not the last and has no address of the next page. The records
    /// after it cannot be read.
    #[error("the org says another page follows and gives no address for it")]
    MissingNextPage,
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

impl From<busbar_sf_auth::Error> for Error {
    fn from(err: busbar_sf_auth::Error) -> Self {
        Error {
            kind: ErrorKind::Auth(err.to_string()),
            source: Some(Box::new(err)),
        }
    }
}
