//! [`Answer`] and [`FromAnswer`].

use serde::de::DeserializeOwned;

use crate::error::Result;
use crate::response::Response;

/// The value of an answer, with the number of times its request was sent.
///
/// A JSON method, such as [`SalesforceClient::get_json`](crate::SalesforceClient::get_json),
/// returns it when it is the type asked for. A method whose answer has no value returns an
/// `Answer<()>`.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_client::{Answer, SalesforceClient};
///
/// # async fn example(client: SalesforceClient) -> busbar_sf_client::Result<()> {
/// let limits: Answer<serde_json::Value> = client.rest_get("limits").await?;
/// println!("{} sends", limits.sends);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Answer<T> {
    /// The value.
    pub value: T,
    /// The number of times the request was sent, as [`Response::sends`] states it.
    pub sends: u32,
}

/// A type a JSON method returns: any [`DeserializeOwned`] type, or an [`Answer`] of one.
///
/// A type is one by its `Deserialize` implementation. The trait is sealed.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be read from a JSON answer",
    note = "implement `serde::Deserialize` for it, without a borrow of the input"
)]
pub trait FromAnswer: sealed::Read {}

impl<T: DeserializeOwned> FromAnswer for T {}

impl<T: DeserializeOwned> FromAnswer for Answer<T> {}

pub(crate) mod sealed {
    use super::{Answer, DeserializeOwned, Response, Result};

    /// The read of a value from an answer.
    pub trait Read: Sized {
        /// Returns the value of the JSON body of `response`.
        fn read(response: Response) -> Result<Self>;
    }

    impl<T: DeserializeOwned> Read for T {
        fn read(response: Response) -> Result<Self> {
            response.read_json()
        }
    }

    impl<T: DeserializeOwned> Read for Answer<T> {
        fn read(response: Response) -> Result<Self> {
            Ok(Self {
                value: response.read_json()?,
                sends: response.sends(),
            })
        }
    }
}
