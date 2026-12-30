//! [`QueryJobId`] and [`QueryJobStatus`].

use std::fmt;

use busbar_sf_client::security::message;
use busbar_sf_types::record_id::{KeyPrefix, RecordId};
use busbar_sf_types::sobjects::Picklist;
use serde::{Deserialize, Deserializer, Serialize};

use crate::types::JobState;

/// The ID of a query job.
///
/// [`JobRecords::status`](crate::JobRecords::status) gives that of a job this crate created. One
/// kept elsewhere is made from its [`RecordId`], which must have the key prefix `750`. The ID of
/// an ingest job has the same prefix, so this type cannot tell the two apart; the org refuses
/// the ID of an ingest job as that of a query job.
///
/// # Examples
///
/// ```
/// use busbar_sf_bulk::QueryJobId;
/// use busbar_sf_types::record_id::RecordId;
///
/// let id: RecordId = "750000000000001".parse()?;
/// let job = QueryJobId::try_from(id)?;
///
/// let user: RecordId = "005000000000001".parse()?;
/// assert!(QueryJobId::try_from(user).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "RecordId", into = "RecordId")]
pub struct QueryJobId(RecordId);

impl QueryJobId {
    /// The key prefix of a Bulk API job, as in every job ID an org has answered.
    const KEY_PREFIX: KeyPrefix = KeyPrefix::from_static("750");
}

/// An error returned when the ID of a record that is no Bulk API job is taken as a
/// [`QueryJobId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("an ID with the key prefix {key_prefix} is not that of a Bulk API job")]
pub struct NotJobIdError {
    /// The key prefix of the ID.
    key_prefix: KeyPrefix,
}

impl NotJobIdError {
    /// Returns the key prefix of the ID.
    #[must_use]
    pub fn key_prefix(&self) -> KeyPrefix {
        self.key_prefix
    }
}

impl TryFrom<RecordId> for QueryJobId {
    type Error = NotJobIdError;

    /// Returns the job with the ID `id`.
    ///
    /// # Errors
    ///
    /// Returns [`NotJobIdError`] when the key prefix of `id` is not `750`.
    fn try_from(id: RecordId) -> Result<Self, Self::Error> {
        let key_prefix = id.key_prefix();
        if key_prefix == Self::KEY_PREFIX {
            Ok(Self(id))
        } else {
            Err(NotJobIdError { key_prefix })
        }
    }
}

impl From<QueryJobId> for RecordId {
    fn from(job: QueryJobId) -> Self {
        job.0
    }
}

impl fmt::Display for QueryJobId {
    /// Writes the 18-character form of the ID.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A query job as the org last stated it, in the answer to its creation or to a read of its
/// state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct QueryJobStatus {
    /// The job (`id`).
    pub id: QueryJobId,
    /// The state of the job (`state`): a listed [`JobState`], or the text of a state that is not
    /// listed. A job in a state that is not listed is taken to be running still.
    pub state: Picklist<JobState>,
    /// The records the job has processed (`numberRecordsProcessed`); `None` in the answer to the
    /// creation, which does not state it.
    #[serde(rename = "numberRecordsProcessed", default)]
    pub records_processed: Option<u64>,
    /// The org's message of a job that failed (`errorMessage`), with access tokens redacted and
    /// long text truncated; `None` when the org gives none.
    #[serde(default, deserialize_with = "redacted")]
    pub error_message: Option<String>,
}

/// Reads a message of the org, redacted.
fn redacted<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    Ok(text.as_deref().map(message::redact))
}
