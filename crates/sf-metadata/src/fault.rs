//! The SOAP fault of a Metadata API reply.

use std::fmt;

use serde::Deserialize;

use crate::redact::redact_session_ids;

/// The SOAP fault an org answers with when it refuses a call.
///
/// The text is the org's, with anything of the form of a session id replaced.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SoapFault {
    /// The `faultcode` element, such as `sf:INVALID_SESSION_ID`.
    #[serde(rename = "faultcode")]
    pub fault_code: String,
    /// The `faultstring` element: the org's message.
    #[serde(rename = "faultstring", default)]
    pub fault_string: String,
}

impl SoapFault {
    /// Returns the fault with every session id in its text replaced.
    pub(crate) fn redacted(self) -> Self {
        Self {
            fault_code: redact_session_ids(&self.fault_code),
            fault_string: redact_session_ids(&self.fault_string),
        }
    }
}

impl fmt::Display for SoapFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SOAP Fault: {} - {}", self.fault_code, self.fault_string)
    }
}

impl std::error::Error for SoapFault {}
