//! Error types for sf-metadata.

use crate::deploy::DeployResult;
use crate::redact::redact_session_ids;
use crate::types::SoapFault;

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

    /// Creates the error of a reply with the non-2xx HTTP `status` and no SOAP fault.
    pub(crate) fn from_status(status: u16) -> Self {
        Self::with_source(
            ErrorKind::Http(format!("Metadata API returned HTTP status {status}")),
            HttpStatus(status),
        )
    }

    /// Returns the HTTP status of the reply, as a number, when the error is a non-2xx reply
    /// that held no SOAP fault.
    pub fn http_status(&self) -> Option<u16> {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<HttpStatus>())
            .map(|status| status.0)
    }

    /// Returns the SOAP fault of the reply, with its `faultcode` and `faultstring` as separate
    /// fields, when the error is an [`ErrorKind::SoapFault`] of a request this client sent.
    pub fn soap_fault(&self) -> Option<&SoapFault> {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<SoapFault>())
    }
}

/// The HTTP status of a reply, held as the source of the error it caused.
#[derive(Debug, thiserror::Error)]
#[error("HTTP status {0}")]
struct HttpStatus(u16);

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ErrorKind {
    #[error("Client error: {0}")]
    Client(String),
    #[error("Auth error: {0}")]
    Auth(String),
    #[error("Deploy error: {0}")]
    Deploy(String),
    /// A deploy that reached a terminal, unsuccessful state. Carries the
    /// FULL typed [`DeployResult`] Salesforce returned — not just a message
    /// string — so callers get programmatic access to status, every count
    /// (components/tests deployed/errored/total), and every
    /// [`crate::deploy::ComponentFailure`], not only whatever fit in a
    /// human-readable summary. `Display` renders a comprehensive message
    /// from all of it, falling back
    /// gracefully when Salesforce's own `errorMessage` is empty (which
    /// happens whenever the real errors are per-component, not top-level —
    /// previously this produced an unhelpful "Unknown error" with the actual
    /// component failures silently dropped).
    #[error("{}", fmt_deployment_failed(result))]
    DeploymentFailed { result: Box<DeployResult> },
    #[error("Retrieve error: {0}")]
    Retrieve(String),
    #[error("Retrieve failed: {0}")]
    RetrieveFailed(String),
    #[error("SOAP fault: {0}")]
    SoapFault(String),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("XML parse error: {0}")]
    Parse(String),
    #[error("Invalid response: {0}")]
    InvalidResponse(String),
    #[error("Timeout")]
    Timeout,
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
    #[error("{0}")]
    Other(String),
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

/// Build a comprehensive, human-readable summary of a failed deploy from the
/// full typed [`DeployResult`] — status, counts, and up to the first 10
/// component failures (each with its component type/name/problem), not just
/// whatever Salesforce put in the top-level `errorMessage` (which is often
/// empty when the real errors are per-component). Session ids/tokens are
/// redacted defensively (see [`crate::redact`]) — Salesforce-generated
/// problem text shouldn't contain one, but a malformed/faulted response
/// occasionally echoes request content back.
fn fmt_deployment_failed(result: &DeployResult) -> String {
    let mut msg = format!(
        "deployment {:?} ({}/{} component(s) failed",
        result.status, result.number_components_errors, result.number_components_total,
    );
    if result.number_tests_errors > 0 {
        msg.push_str(&format!(", {} test(s) failed", result.number_tests_errors));
    }
    msg.push(')');
    if let Some(m) = &result.error_message {
        if !m.is_empty() {
            msg.push_str(&format!(": {m}"));
        }
    }
    if !result.component_failures.is_empty() {
        msg.push_str(" — component failures: ");
        let shown = result.component_failures.iter().take(10);
        let lines: Vec<String> = shown
            .map(|f| {
                let name = f.full_name.as_deref().unwrap_or("<unknown>");
                format!("[{name}] {}: {}", f.problem_type, f.problem)
            })
            .collect();
        msg.push_str(&lines.join("; "));
        if result.component_failures.len() > 10 {
            msg.push_str(&format!(
                " (+{} more)",
                result.component_failures.len() - 10
            ));
        }
    }
    redact_session_ids(&msg)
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
