//! [`GroupedPage`] and the body of a grouped answer.

use serde::de::{DeserializeSeed, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

use super::group_key::GroupKey;
use super::{GroupedRecord, Literal, NextGroups};
use crate::error::Result;

/// The groups of one answer to a [`GroupedQuery`](super::GroupedQuery), as a part of a composite
/// batch gives them.
///
/// # Examples
///
/// The groups after those of a part:
///
/// ```no_run
/// use busbar_sf_rest::{Error, GroupedPage, GroupedRecord, SalesforceRestClient};
/// use futures::TryStreamExt;
///
/// async fn every_group<G: GroupedRecord + Send + 'static>(
///     client: &SalesforceRestClient,
///     page: GroupedPage<G>,
/// ) -> Result<Vec<G>, Error> {
///     let mut groups = page.records;
///     if let Some(next) = page.next? {
///         let after: Vec<G> = client.grouped_records_after(next).try_collect().await?;
///         groups.extend(after);
///     }
///     Ok(groups)
/// }
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub struct GroupedPage<G> {
    /// The groups, each whole, in the org's order. The groups that [`next`](Self::next) reads are
    /// not among them.
    pub records: Vec<G>,
    /// The groups after these; `None` when these are the last.
    ///
    /// It is an error when the answer is full and no request asks for the groups after it, so
    /// [`records`](Self::records) may not be every group. The kind is
    /// [`ErrorKind::KeyFillsAnswer`](crate::ErrorKind::KeyFillsAnswer) or
    /// [`ErrorKind::KeyNotContinued`](crate::ErrorKind::KeyNotContinued).
    pub next: Result<Option<NextGroups<G>>>,
}

/// The body of an answer to a [`GroupedQuery`](super::GroupedQuery).
#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "G: GroupedRecord"))]
pub struct GroupedBody<G> {
    /// Whether the org says the answer holds every group. It said so of each one observed, also of
    /// one its `LIMIT` cut.
    pub(super) done: bool,
    /// The groups, in the org's order.
    pub(super) records: Vec<KeyedRecord<G>>,
}

/// One group with its value of the group field a read goes on from.
#[derive(Debug)]
pub(super) struct KeyedRecord<G> {
    /// The group.
    pub(super) record: G,
    /// The value of the field; `None` for no value and for a type with no such field.
    pub(super) key: Option<Literal>,
}

impl<'de, G: GroupedRecord> Deserialize<'de> for KeyedRecord<G> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        // Both the record and the key read the member of that field.
        let group = Box::<RawValue>::deserialize(deserializer)?;
        let record = serde_json::from_str(group.get()).map_err(D::Error::custom)?;
        let key = match GroupKey::of::<G>() {
            Some(key) => key
                .deserialize(&mut serde_json::Deserializer::from_str(group.get()))
                .map_err(D::Error::custom)?,
            None => None,
        };
        Ok(Self { record, key })
    }
}
