//! [`Counted`].

use crate::Replied;

/// The reply to a [`CountQuery`](super::CountQuery) that
/// [`count`](crate::SalesforceRestClient::count) sent alone: the number of records, with the
/// request that carried it.
pub type Counted = Replied<u64>;
