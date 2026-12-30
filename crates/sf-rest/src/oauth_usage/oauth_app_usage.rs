//! [`OAuthAppUsage`].

use busbar_sf_types::record_id::RecordId;
use serde::Deserialize;

use super::{AccessTokenFormat, OAuthAppAction};

/// One app the users of an org have authorized, a row of
/// [`OAuthAppsRequest`](super::OAuthAppsRequest).
///
/// A member the org leaves out or sends as null is `None`; only the ID is required. The addresses
/// the org sends with an app are not kept:
/// [`OAuthAppUsersRequest`](super::OAuthAppUsersRequest) asks for its users by its ID.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct OAuthAppUsage {
    /// The ID of the app (`identifier`).
    #[serde(rename = "identifier")]
    pub app: RecordId,
    /// The API name of the app (`developerName`).
    pub developer_name: Option<String>,
    /// Whether the app was installed with a package (`isFromPackage`).
    pub is_from_package: Option<bool>,
    /// The form of the access tokens the org issues for the app (`accessTokenFormat`).
    pub access_token_format: Option<AccessTokenFormat>,
    /// The actions the org states for the app, in its order (`availableActions`).
    pub available_actions: Option<Vec<OAuthAppAction>>,
}
