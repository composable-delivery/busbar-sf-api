//! The errors an org answers a request with, and the HTTP status of the answer.

use std::fmt;

use busbar_sf_types::declared_enum::DeclaredEnum;
use busbar_sf_types::metadata::metadata_api::StatusCode;

use crate::response::{sanitize_error_message, SalesforceErrorResponse};

/// The errors of an org's answer to a request it did not carry out, with the answer's HTTP
/// status.
///
/// [`Error::api_errors`](crate::Error::api_errors) returns it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the org answered with HTTP status {status} and its errors")]
#[non_exhaustive]
pub struct ApiErrors {
    /// The HTTP status of the answer, such as 400.
    pub status: u16,
    /// Every error of the body, in the body's order. There is at least one.
    pub errors: Vec<ApiError>,
}

/// One error of an [`ApiErrors`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ApiError {
    /// The error code (`errorCode`).
    pub code: ApiErrorCode,
    /// The org's message (`message`), with access tokens redacted and long text truncated.
    pub message: String,
    /// The API names of the fields the error is about (`fields`); empty when the org names none.
    pub fields: Vec<String>,
}

/// The code of an [`ApiError`]: a listed [`StatusCode`], or the text of a code that is not
/// listed.
///
/// # Examples
///
/// ```
/// use busbar_sf_client::{ApiErrorCode, StatusCode};
///
/// let code = ApiErrorCode::from_wire("INVALID_FIELD");
/// assert_eq!(code.listed(), Some(StatusCode::INVALIDFIELD));
///
/// let newer = ApiErrorCode::from_wire("NOT_LISTED_YET");
/// assert_eq!(newer.listed(), None);
/// assert_eq!(newer.as_str(), "NOT_LISTED_YET");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ApiErrorCode {
    /// The code; a listed one is always [`Code::Listed`].
    code: Code,
}

/// The two forms of an [`ApiErrorCode`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Code {
    /// A code `StatusCode` lists.
    Listed(StatusCode),
    /// The text of any other code.
    Unlisted(String),
}

impl ApiErrorCode {
    /// Returns the code whose wire text is `text`.
    #[must_use]
    pub fn from_wire(text: &str) -> Self {
        let code = StatusCode::declared(text)
            .map_or_else(|| Code::Unlisted(text.to_owned()), Code::Listed);
        Self { code }
    }

    /// Returns the listed code, or `None` for a code `StatusCode` does not list.
    #[must_use]
    pub fn listed(&self) -> Option<StatusCode> {
        match self.code {
            Code::Listed(code) => Some(code),
            Code::Unlisted(_) => None,
        }
    }

    /// Returns the code's wire text, such as `INVALID_FIELD`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.code {
            Code::Listed(code) => code.as_str(),
            Code::Unlisted(text) => text,
        }
    }
}

impl fmt::Display for ApiErrorCode {
    /// Writes the code's wire text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The body of an answer with errors: a list of them, or one alone.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ErrorBody {
    /// The form of the REST and Tooling APIs.
    List(Vec<SalesforceErrorResponse>),
    /// One error outside a list.
    One(SalesforceErrorResponse),
}

impl From<SalesforceErrorResponse> for ApiError {
    fn from(error: SalesforceErrorResponse) -> Self {
        Self {
            code: ApiErrorCode::from_wire(&error.error_code),
            message: sanitize_error_message(&error.message),
            fields: error.fields.unwrap_or_default(),
        }
    }
}

impl ApiErrors {
    /// Returns the errors of `body`, the JSON body of an answer with the HTTP status `status`,
    /// or `None` when it is not a body of at least one error.
    ///
    /// A part of a composite request has a status and such a body of its own.
    ///
    /// # Examples
    ///
    /// ```
    /// use busbar_sf_client::ApiErrors;
    ///
    /// let body = r#"[{"errorCode": "NOT_FOUND", "message": "example"}]"#;
    /// let answer = ApiErrors::from_body(404, body);
    /// assert_eq!(answer.map(|answer| answer.errors.len()), Some(1));
    /// ```
    #[must_use]
    pub fn from_body(status: u16, body: &str) -> Option<Self> {
        let errors: Vec<ApiError> = match serde_json::from_str(body).ok()? {
            ErrorBody::List(errors) => errors.into_iter().map(ApiError::from).collect(),
            ErrorBody::One(error) => vec![error.into()],
        };
        (!errors.is_empty()).then_some(Self { status, errors })
    }
}
