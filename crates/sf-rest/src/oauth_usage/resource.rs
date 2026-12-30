//! [`OAuthUsageResource`].

use std::borrow::Cow;

use busbar_sf_types::record_id::RecordId;

use crate::BatchResource;

/// The names of the path of the apps, below the API version.
const APPS: [&str; 3] = ["apps", "oauth", "usage"];

/// The name after an app in the path of its users.
const USERS: &str = "users";

/// The address of a list of the OAuth usage resource.
///
/// The resource has other addresses, which revoke tokens. This type holds none of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthUsageResource(List);

/// A list of the OAuth usage resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    /// `apps/oauth/usage`.
    Apps,
    /// `apps/oauth/usage/<app>/users`, with the 15-character ID the org writes.
    UsersOf(RecordId),
}

impl OAuthUsageResource {
    /// Returns the address of the apps.
    pub(super) const fn apps() -> Self {
        Self(List::Apps)
    }

    /// Returns the address of the users of the app `app`.
    pub(super) const fn users_of(app: RecordId) -> Self {
        Self(List::UsersOf(app))
    }

    /// Whether `path`, below the API version, is that of this list. An app is the same in its
    /// 15-character and its 18-character form.
    pub(super) fn is_at(&self, path: &str) -> bool {
        let mut names = path.split('/');
        let is_below_apps = APPS.iter().all(|&name| names.next() == Some(name));
        let is_of_app = match &self.0 {
            List::Apps => true,
            List::UsersOf(app) => {
                names.next().and_then(|name| name.parse().ok()) == Some(*app)
                    && names.next() == Some(USERS)
            }
        };
        is_below_apps && is_of_app && names.next().is_none()
    }
}

impl BatchResource for OAuthUsageResource {
    fn segments(&self) -> impl IntoIterator<Item = Cow<'_, str>> {
        let of_app = match &self.0 {
            List::Apps => None,
            List::UsersOf(app) => Some([app.as_case_sensitive_str(), USERS]),
        };
        APPS.into_iter()
            .chain(of_app.into_iter().flatten())
            .map(Cow::Borrowed)
    }
}
