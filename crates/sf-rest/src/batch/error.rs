//! [`PartError`] and [`PartReply`].

use std::convert::Infallible;
use std::sync::Arc;

use busbar_sf_client::ApiErrors;

use crate::error::Error;

/// The reply to one part of a composite batch, or the error of that part.
///
/// `E` is the [`BatchPart::Error`](super::BatchPart::Error) of the part.
pub type PartReply<T, E = Infallible> = std::result::Result<T, PartError<E>>;

/// An error in the place of the reply to one part of a composite batch.
///
/// It leaves the replies to the other parts as they are. `E` is the
/// [`BatchPart::Error`](super::BatchPart::Error) of the part: that of a
/// [`Query`](crate::Query) is [`Error`](crate::Error), and a part whose every answer is a reply,
/// such as a [`CountQuery`](crate::CountQuery), has [`Infallible`].
///
/// `?` makes an [`Error`](crate::Error) of it, of the kind
/// [`ErrorKind::Part`](crate::ErrorKind::Part).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PartError<E = Infallible> {
    /// The org refused the part, with the part's own HTTP status and errors.
    #[error(transparent)]
    Refused(ApiErrors),
    /// The org refused the part with a body that is not one of errors.
    #[error("the org refused a part with HTTP status {status} and no errors")]
    RefusedWithoutErrors {
        /// The HTTP status of the part.
        status: u16,
    },
    /// The org carried out the part, and the body of its answer does not have the form of
    /// [`BatchPart::Answer`](super::BatchPart::Answer).
    #[error("the body of the answer to a part cannot be read")]
    UnreadableBody(#[source] serde_json::Error),
    /// The org carried out the part, and its answer has the form of its type and is no reply, as
    /// [`BatchPart::read`](super::BatchPart::read) says.
    #[error("the answer to a part is no reply")]
    NotAReply(#[source] E),
    /// The composite batch that carried the part failed as a whole. Each of its parts has the
    /// same error; the parts of other batches have their own replies.
    #[error("the composite batch of the part failed")]
    BatchFailed(#[source] Arc<Error>),
}

impl<E> PartError<E> {
    /// Returns the errors the org answered with and the HTTP status: those of the part, or those
    /// of the whole batch when it was refused.
    ///
    /// It is `None` when no answer came and for an answer with any other body.
    #[must_use]
    pub fn api_errors(&self) -> Option<&ApiErrors> {
        match self {
            Self::Refused(errors) => Some(errors),
            Self::BatchFailed(error) => error.api_errors(),
            Self::RefusedWithoutErrors { .. } | Self::UnreadableBody(_) | Self::NotAReply(_) => {
                None
            }
        }
    }
}
