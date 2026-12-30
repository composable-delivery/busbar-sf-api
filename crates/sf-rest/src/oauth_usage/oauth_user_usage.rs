//! [`OAuthUserUsage`].

use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::DateTime;
use serde::Deserialize;

use super::AccessTokenFormat;

/// The use one user makes of one app, a row of
/// [`OAuthAppUsersRequest`](super::OAuthAppUsersRequest).
///
/// A member the org leaves out or sends as null is `None`; only the ID of the user is required.
///
/// The org sends with each row an address that revokes the user's tokens when it is sent a
/// `DELETE`. It is dropped as the answer is read: no member, no `Debug` text and no error of this
/// crate holds it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct OAuthUserUsage {
    /// The ID of the app (`appIdentifier`).
    #[serde(rename = "appIdentifier")]
    pub app: Option<RecordId>,
    /// The ID of the user (`userIdentifier`).
    #[serde(rename = "userIdentifier")]
    pub user: RecordId,
    /// The username of the user (`username`).
    pub username: Option<String>,
    /// The time the user first connected with the app (`initialConnectionAt`).
    pub initial_connection_at: Option<DateTime>,
    /// The time the user last used the app (`lastUsedAt`).
    pub last_used_at: Option<DateTime>,
    /// The number of uses the org counts (`useCount`).
    pub use_count: Option<u64>,
    /// The form of the user's access tokens (`accessTokenFormat`).
    pub access_token_format: Option<AccessTokenFormat>,
}
