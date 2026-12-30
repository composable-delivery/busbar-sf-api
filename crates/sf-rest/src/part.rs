//! The method and the answers of the parts of a composite request or a composite batch.

use busbar_sf_client::ApiErrors;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::batch::{PartError, PartReply};
use crate::error::{Error, ErrorKind, Result};

/// The HTTP method of a part.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) enum PartMethod {
    /// `GET`.
    #[serde(rename = "GET")]
    Get,
}

/// The body of the answer to a composite request or a composite batch.
#[derive(Debug, Deserialize)]
pub(crate) struct PartAnswers {
    /// The answer to each part, in the order of the parts: `compositeResponse` in a composite
    /// request, `results` in a batch.
    #[serde(alias = "compositeResponse", alias = "results")]
    answers: Vec<PartAnswer>,
}

/// The answer to one part: its own HTTP status and its body, not yet read as a type.
#[derive(Debug, Deserialize)]
pub struct PartAnswer {
    /// The HTTP status: `httpStatusCode` in a composite request, `statusCode` in a batch.
    #[serde(alias = "httpStatusCode", alias = "statusCode")]
    status: u16,
    /// The JSON body: `body` in a composite request, `result` in a batch.
    #[serde(alias = "result")]
    body: Box<RawValue>,
}

impl PartAnswers {
    /// Returns the answers to the `sent` parts of the request.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::UnexpectedPartCount`] for another number of answers.
    pub(crate) fn of_parts(self, sent: usize) -> Result<Vec<PartAnswer>> {
        let answered = self.answers.len();
        if answered == sent {
            Ok(self.answers)
        } else {
            let kind = ErrorKind::UnexpectedPartCount { sent, answered };
            Err(Error::new(kind))
        }
    }
}

impl PartAnswer {
    /// Returns the body as `T`.
    ///
    /// # Errors
    ///
    /// Returns [`PartError::Refused`] or [`PartError::RefusedWithoutErrors`] for a status that is
    /// not 2xx, and [`PartError::UnreadableBody`] for a body that is no `T`.
    pub(crate) fn read<T: DeserializeOwned, E>(self) -> PartReply<T, E> {
        let Self { status, body } = self;
        if (200..300).contains(&status) {
            return serde_json::from_str(body.get()).map_err(PartError::UnreadableBody);
        }
        Err(ApiErrors::from_body(status, body.get()).map_or(
            PartError::RefusedWithoutErrors { status },
            PartError::Refused,
        ))
    }
}
