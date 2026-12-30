//! [`OAuthAppAction`].

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

/// An action an org states for an app, one of its `availableActions`, such as `disable`.
///
/// It is any text, since `busbar-sf-types` lists no such actions. This crate carries out none of
/// them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OAuthAppAction(Cow<'static, str>);

impl OAuthAppAction {
    /// Returns the action `action`, written as the org writes it.
    #[must_use]
    pub const fn new(action: &'static str) -> Self {
        Self(Cow::Borrowed(action))
    }

    /// Returns the text of the action.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for OAuthAppAction {
    fn from(action: String) -> Self {
        Self(Cow::Owned(action))
    }
}

impl fmt::Display for OAuthAppAction {
    /// Writes the text of the action.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
