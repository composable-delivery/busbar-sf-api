//! [`RetrievedRecord`].

use busbar_sf_types::record_id::RecordId;

/// The answer of an org for one ID of
/// [`retrieve_records`](crate::SalesforceRestClient::retrieve_records): the ID and its record, if
/// any.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RetrievedRecord<R> {
    /// The ID asked for.
    pub id: RecordId,
    /// The record of the ID; `None` when the org gave none. The org does not say why.
    pub record: Option<R>,
}
