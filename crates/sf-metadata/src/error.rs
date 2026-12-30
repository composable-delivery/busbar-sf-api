//! Error types for sf-metadata.

use std::fmt::{self, Write as _};
use std::time::Duration;

use busbar_sf_types::declared_enum::DeclaredEnum as _;
use busbar_sf_types::metadata::metadata_api::{DeployResult, RetrieveResult};

use crate::fault::SoapFault;
use crate::redact::redact_session_ids;

/// The most components one `createMetadata`, `updateMetadata`, `upsertMetadata` or
/// `deleteMetadata` call takes, as the Metadata API documents it.
pub(crate) const MAX_COMPONENTS_PER_CALL: usize = 10;

/// The most bytes of a reply's body [`ErrorKind::Http`] holds.
pub(crate) const MAX_HTTP_BODY_BYTES: usize = 2048;

/// The most component failures the message of [`ErrorKind::DeploymentFailed`] names.
const SHOWN_COMPONENT_FAILURES: usize = 10;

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

    pub fn with_source(
        kind: ErrorKind,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            kind,
            source: Some(Box::new(source)),
        }
    }

    /// Creates the error of a reply with the non-2xx HTTP `status` whose body `text` holds no
    /// SOAP fault.
    ///
    /// The error holds the body with anything of the form of a session id replaced, cut to
    /// its first [`MAX_HTTP_BODY_BYTES`] bytes at a character boundary.
    pub(crate) fn http(status: u16, text: &str) -> Self {
        let mut body = redact_session_ids(text);
        let kept = (0..=body.len().min(MAX_HTTP_BODY_BYTES))
            .rev()
            .find(|&index| body.is_char_boundary(index))
            .unwrap_or(0);
        let omitted_bytes = body.len() - kept;
        body.truncate(kept);
        Self::new(ErrorKind::Http {
            status,
            body,
            omitted_bytes,
        })
    }

    /// Creates the error of a reply that does not deserialize.
    ///
    /// The message is the deserializer's, which can quote the reply, with anything of the
    /// form of a session id replaced. The deserializer's error is not kept as the source,
    /// because its text is not redacted.
    pub(crate) fn parse(error: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Parse(redact_session_ids(&error.to_string())))
    }

    /// Creates the error of a request of `operation` that does not serialize.
    pub(crate) fn request_not_serialized(
        operation: &'static str,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::with_source(ErrorKind::RequestNotSerialized { operation }, source)
    }

    /// Creates the error of the asynchronous process `async_process_id` that was not done
    /// after `timeout`. `failed_read` is the error of the last read of its state, when that
    /// read failed in the transport, and becomes the source.
    pub(crate) fn timeout(
        async_process_id: &str,
        timeout: Duration,
        failed_read: Option<Error>,
    ) -> Self {
        Self {
            kind: ErrorKind::Timeout {
                async_process_id: async_process_id.to_owned(),
                timeout,
            },
            source: failed_read.map(|error| Box::new(error) as _),
        }
    }

    /// Returns the error as one that names the asynchronous process `async_process_id`.
    ///
    /// An error that names an asynchronous process already is returned as it is. Any other
    /// error becomes the source of an error of the kind [`ErrorKind::StatusNotRead`].
    pub(crate) fn of_process(self, async_process_id: &str) -> Self {
        if self.async_process_id().is_some() {
            return self;
        }
        Self {
            kind: ErrorKind::StatusNotRead {
                async_process_id: async_process_id.to_owned(),
                cause: self.to_string(),
            },
            source: Some(Box::new(self)),
        }
    }

    /// Returns whether the error is of a request that was not sent or whose reply was not
    /// read, in a way that sending the request again may not repeat: a connection failure or
    /// a request timeout.
    pub(crate) fn is_transport_failure(&self) -> bool {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<busbar_sf_client::Error>())
            .is_some_and(busbar_sf_client::Error::is_retryable)
    }

    /// Returns the id of the deployment or retrieve the error is about, with which the
    /// caller reads its state again or cancels it.
    ///
    /// The id is present on an error of the kind [`ErrorKind::Timeout`],
    /// [`ErrorKind::StatusNotRead`], [`ErrorKind::DeploymentFailed`] and
    /// [`ErrorKind::RetrieveFailed`].
    pub fn async_process_id(&self) -> Option<&str> {
        match &self.kind {
            ErrorKind::Timeout {
                async_process_id, ..
            }
            | ErrorKind::StatusNotRead {
                async_process_id, ..
            } => Some(async_process_id),
            ErrorKind::DeploymentFailed { result } => Some(&result.id),
            ErrorKind::RetrieveFailed { result } => Some(&result.id),
            _ => None,
        }
    }

    /// Returns the number of times the request was sent, as
    /// [`busbar_sf_client::Error::sends`] states it.
    ///
    /// For an error of the kind [`ErrorKind::StatusNotRead`] or [`ErrorKind::Timeout`] it is that of
    /// the failed read of the state that is its source. It is `None` for an error of a reply, such as one of the
    /// kind [`ErrorKind::SoapFault`], [`ErrorKind::Http`] or [`ErrorKind::Parse`], and for one that
    /// states no request.
    #[must_use]
    pub fn sends(&self) -> Option<u32> {
        let source = self.source.as_deref()?;
        match source.downcast_ref::<busbar_sf_client::Error>() {
            Some(error) => error.sends(),
            None => source.downcast_ref::<Self>()?.sends(),
        }
    }

    /// Returns the HTTP status of the reply, as a number, when the error is a non-2xx reply
    /// that held no SOAP fault.
    pub fn http_status(&self) -> Option<u16> {
        match self.kind {
            ErrorKind::Http { status, .. } => Some(status),
            _ => None,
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
    /// A deployment finished without success. `result` is the org's whole [`DeployResult`].
    ///
    /// The message states the status, the counts, the org's `errorMessage` when it has one,
    /// and the first component failures and test failures, with anything of the form of a
    /// session id replaced.
    #[error("{}", fmt_deployment_failed(result))]
    DeploymentFailed { result: Box<DeployResult> },
    /// A retrieve finished without success. `result` is the org's whole [`RetrieveResult`].
    ///
    /// The message states the status and the org's `errorStatusCode` and `errorMessage`,
    /// with anything of the form of a session id replaced.
    #[error("{}", fmt_retrieve_failed(result))]
    RetrieveFailed { result: Box<RetrieveResult> },
    /// The reply held a SOAP fault. The fault's `faultcode` and `faultstring` are its fields.
    #[error("{0}")]
    SoapFault(SoapFault),
    /// A reply with a non-2xx status held no SOAP fault.
    ///
    /// The message states the status, the body, and how many bytes of the body were cut.
    #[error("{}", fmt_http(*status, body, *omitted_bytes))]
    Http {
        /// The HTTP status of the reply.
        status: u16,
        /// The reply's body with anything of the form of a session id replaced: all of it,
        /// or its first 2048 bytes, less the bytes of a character that crosses that length.
        body: String,
        /// How many bytes of the body follow the ones `body` holds; 0 when `body` is whole.
        omitted_bytes: usize,
    },
    /// A reply with a 2xx status is not a SOAP envelope whose body holds the operation's
    /// response with content valid for its type. The text is the deserializer's message.
    #[error("XML parse error: {0}")]
    Parse(String),
    /// The request of the named operation did not serialize; nothing was sent.
    #[error("the {operation} request does not serialize")]
    RequestNotSerialized {
        /// The name of the operation, such as `createMetadata`.
        operation: &'static str,
    },
    /// The API version given for a retrieve is not a number such as `62.0`.
    #[error("{0} is not an API version")]
    InvalidApiVersion(String),
    /// More components were given than one call takes; nothing was sent.
    #[error("{given} components were given and one call takes at most {MAX_COMPONENTS_PER_CALL}")]
    TooManyComponents {
        /// How many components were given.
        given: usize,
    },
    /// A deployment or retrieve was not done after the time given to wait for it. The org
    /// goes on with it.
    ///
    /// The source of the error is the error of the last read of the state, when that read
    /// failed in the transport.
    #[error("the asynchronous process {async_process_id} was not done after {timeout:?}")]
    Timeout {
        /// The id of the deployment or retrieve.
        async_process_id: String,
        /// The time that was given to wait.
        timeout: Duration,
    },
    /// A deployment or retrieve started, and its state was then not read. The org goes on
    /// with it.
    ///
    /// The source of the error is the [`Error`] of the read, such as one of the kind
    /// [`ErrorKind::SoapFault`].
    #[error("the status of the asynchronous process {async_process_id} was not read: {cause}")]
    StatusNotRead {
        /// The id of the deployment or retrieve.
        async_process_id: String,
        /// The message of the error of the read.
        cause: String,
    },
    #[error("IO error: {0}")]
    Io(String),
    /// An archive of typed components was asked for before any component was added to it.
    #[error("an archive of no components is not deployed")]
    NoComponents,
    /// A typed component has no `fullName`, so it has no file name and no manifest member.
    #[error("a {metadata_type} component has no full name")]
    MissingFullName {
        /// The Metadata API name of the component's type.
        metadata_type: &'static str,
    },
    /// The `fullName` of a typed component is not usable as a file name: it is `.` or `..`,
    /// or holds a path separator or a control character.
    #[error("the full name of a {metadata_type} component is not a file name")]
    InvalidFullName {
        /// The Metadata API name of the component's type.
        metadata_type: &'static str,
    },
    /// A typed component of a type whose components all have one name, such as
    /// `CustomLabels` or a type of org settings, states another `fullName`.
    #[error("a {metadata_type} component is named {expected}")]
    UnexpectedFullName {
        /// The Metadata API name of the component's type.
        metadata_type: &'static str,
        /// The name every component of the type has.
        expected: &'static str,
    },
    /// Two typed components of one type and one `fullName` were added to one archive.
    ///
    /// The names are compared exactly as they are given. Two spellings that an org may take
    /// for one component, such as a percent-encoded name and the same name unencoded, or two
    /// names that differ only in case, are not this error.
    #[error("two {metadata_type} components have the same full name")]
    DuplicateComponent {
        /// The Metadata API name of the components' type.
        metadata_type: &'static str,
    },
    /// A typed component, or the manifest that lists the components, was not written as XML.
    #[error("a {metadata_type} component does not serialize to XML")]
    ComponentNotSerialized {
        /// The Metadata API name of the component's type; `Package` for the manifest.
        metadata_type: &'static str,
    },
    /// A typed component is of a type that is not deployed from its typed value alone.
    #[error("{metadata_type} components are not deployed from typed values: {reason}")]
    UnsupportedComponent {
        /// The Metadata API name of the component's type.
        metadata_type: &'static str,
        /// Why the type is refused.
        reason: UnsupportedReason,
    },
}

/// Why a metadata type is refused by [`ErrorKind::UnsupportedComponent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum UnsupportedReason {
    /// The descriptor of the type names no type of the registry of metadata types, so the
    /// directory and the file suffix of the component are unknown.
    ///
    /// A type `busbar-sf-types` generates names its registry type when the registry lists
    /// one; a type of org settings, such as `SecuritySettings`, names the registry type
    /// `Settings` and is not refused.
    #[error("the type's descriptor names no type of the registry of metadata types")]
    Unregistered,
    /// A component of the type is a metadata file and one or more content files beside it,
    /// such as the body of an Apex class or the files of a Lightning web component.
    #[error("the type needs content files beside its metadata file")]
    ContentFile,
    /// A component of the type is an element of the file of its parent component, such as a
    /// custom field of a custom object.
    #[error("the type is written inside the file of its parent type {parent}")]
    Child {
        /// The Metadata API name of the parent type.
        parent: &'static str,
    },
    /// The file of a component of the type is in a subdirectory of the type's directory, named
    /// for a folder or for a component: a report is in the directory of its report folder, and
    /// a territory model is in a directory of its own name.
    #[error("the type's files are in subdirectories of its directory")]
    InSubdirectory,
    /// The type is a folder of other components, such as a report folder.
    #[error("the type is a folder")]
    Folder,
    /// The registry gives the type a way of finding its files that is none of the ones this
    /// crate knows, or no file suffix.
    #[error("the registry gives the type a file layout this crate does not know")]
    OtherFileLayout,
}

/// Writes the message of [`ErrorKind::Http`].
fn fmt_http(status: u16, body: &str, omitted_bytes: usize) -> String {
    // Writing to a `String` does not fail, so the results of `write!` are dropped.
    let mut message = format!("Metadata API returned HTTP status {status}");
    if body.is_empty() && omitted_bytes == 0 {
        message.push_str(" with an empty body");
    } else {
        let _ = write!(message, ": {body}");
    }
    if omitted_bytes > 0 {
        let _ = write!(
            message,
            " (the body is cut here; {omitted_bytes} more bytes are not shown)"
        );
    }
    message
}

/// Writes the message of [`ErrorKind::DeploymentFailed`]: the status, the counts, the org's
/// `errorMessage`, up to [`SHOWN_COMPONENT_FAILURES`] component failures and every test
/// failure, with anything of the form of a session id replaced.
fn fmt_deployment_failed(result: &DeployResult) -> String {
    // Writing to a `String` does not fail, so the results of `write!` are dropped.
    let mut message = String::new();
    let _ = write!(
        message,
        "deployment {} ({}/{} component(s) failed",
        result.status.as_str(),
        result.number_component_errors,
        result.number_components_total,
    );
    if result.number_test_errors > 0 {
        let _ = write!(message, ", {} test(s) failed", result.number_test_errors);
    }
    message.push(')');
    if let Some(text) = result.error_message.as_deref().filter(|m| !m.is_empty()) {
        let _ = write!(message, ": {text}");
    }

    let failures = &result.details.component_failures;
    for (index, failure) in failures.iter().take(SHOWN_COMPONENT_FAILURES).enumerate() {
        message.push_str(if index == 0 {
            " — component failures: "
        } else {
            "; "
        });
        let _ = write!(message, "[{}]", failure.full_name);
        if let Some(problem_type) = failure.problem_type {
            let _ = write!(message, " {}", problem_type.as_str());
        }
        if let Some(problem) = &failure.problem {
            let _ = write!(message, ": {problem}");
        }
    }
    if failures.len() > SHOWN_COMPONENT_FAILURES {
        let more = failures.len() - SHOWN_COMPONENT_FAILURES;
        let _ = write!(message, " (+{more} more)");
    }

    let test_failures = result
        .details
        .run_test_result
        .iter()
        .flat_map(|tests| &tests.failures);
    for (index, failure) in test_failures.enumerate() {
        message.push_str(if index == 0 {
            " — test failures: "
        } else {
            "; "
        });
        let _ = write!(message, "[{}", failure.name);
        if let Some(method) = &failure.method_name {
            let _ = write!(message, ".{method}");
        }
        let _ = write!(message, "] {}", failure.message);
    }
    redact_session_ids(&message)
}

/// Writes the message of [`ErrorKind::RetrieveFailed`].
fn fmt_retrieve_failed(result: &RetrieveResult) -> String {
    // Writing to a `String` does not fail, so the results of `write!` are dropped.
    let mut message = String::new();
    let _ = write!(message, "retrieve {}", result.status.as_str());
    if let Some(code) = result.error_status_code {
        let _ = write!(message, ": {}", code.as_str());
    }
    if let Some(text) = &result.error_message {
        let _ = write!(message, ": {text}");
    }
    redact_session_ids(&message)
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

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error {
            kind: ErrorKind::Io(err.to_string()),
            source: Some(Box::new(err)),
        }
    }
}
