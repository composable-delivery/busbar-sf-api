//! [`AccessTokenFormat`].

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The form of the access tokens an org issues for an app (`accessTokenFormat`).
///
/// It is any text, since `busbar-sf-types` lists no formats of access tokens.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccessTokenFormat(Cow<'static, str>);

impl AccessTokenFormat {
    /// Returns the format `format`, written as the org writes it.
    #[must_use]
    pub const fn new(format: &'static str) -> Self {
        Self(Cow::Borrowed(format))
    }

    /// Returns the text of the format.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for AccessTokenFormat {
    fn from(format: String) -> Self {
        Self(Cow::Owned(format))
    }
}

impl fmt::Display for AccessTokenFormat {
    /// Writes the text of the format.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
