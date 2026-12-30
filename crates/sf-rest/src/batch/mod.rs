//! Independent typed requests as parts of composite batches.
//!
//! | Item | |
//! |---|---|
//! | [`BatchPart`] | a request that can be a part, with the type of its reply |
//! | [`BatchResource`] | the address of the resource it asks for |
//! | [`BatchParts`] | several parts of different types, sent together |
//! | [`Batched`] | the replies to them |
//! | [`BatchReplies`] | the replies to any number of parts of one type, as a stream |
//! | [`PartError`] | the error in the place of the reply to one part |

mod batched;
mod error;
mod part;
mod parts;
mod replies;
mod request;
mod resource;

pub use batched::Batched;
pub use error::{PartError, PartReply};
pub use part::BatchPart;
pub(crate) use parts::BatchAnswer;
pub use parts::BatchParts;
pub(crate) use replies::AnsweredBatch;
pub use replies::BatchReplies;
pub(crate) use request::{BatchRequest, PartRequest};
pub use resource::BatchResource;
