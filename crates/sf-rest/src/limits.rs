//! [`OrgLimits`], [`LimitName`] and [`Limit`].

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The limits of an org, each by its name.
///
/// [`limits`](crate::SalesforceRestClient::limits) reads it. It holds every entry the org sends:
/// one that has not the form of a [`Limit`] leaves the others readable, and
/// [`unread`](Self::unread) gives its name. It serializes as the org writes it.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_rest::{LimitName, SalesforceRestClient};
///
/// const DAILY_API_REQUESTS: LimitName = LimitName::new("DailyApiRequests");
///
/// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
/// let limits = client.limits().await.reply?;
/// if let Some(limit) = limits.get(&DAILY_API_REQUESTS) {
///     println!("{} of {} requests left", limit.remaining, limit.max);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OrgLimits {
    /// The entries of the answer.
    entries: Entries,
}

impl OrgLimits {
    /// Returns the limit named `name`; `None` when the org sent no [`Limit`] of that name.
    #[must_use]
    pub fn get(&self, name: &LimitName) -> Option<&Limit> {
        self.entries.limit(name)
    }

    /// Returns every limit with its name, in the order of the names.
    pub fn iter(&self) -> impl Iterator<Item = (&LimitName, &Limit)> + '_ {
        self.entries.limits()
    }

    /// Returns the name of every entry that has not the form of a [`Limit`], in the order of the
    /// names.
    pub fn unread(&self) -> impl Iterator<Item = &LimitName> + '_ {
        self.entries.unread()
    }
}

/// The name of a limit of an org, such as `DailyApiRequests`, or of a limit nested in one.
///
/// It is any text, since `busbar-sf-types` lists no names of limits: a name the org does not
/// send is found by no [`OrgLimits::get`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LimitName(Cow<'static, str>);

impl LimitName {
    /// Returns the name `name`, written as the org writes it.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// Returns the text of the name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for LimitName {
    fn from(name: String) -> Self {
        Self(Cow::Owned(name))
    }
}

impl fmt::Display for LimitName {
    /// Writes the text of the name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One limit of an org, or one stated inside another, in the unit the limit counts.
///
/// It serializes as the org writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Limit {
    /// The most the org allows (`Max`).
    #[serde(rename = "Max")]
    pub max: u64,
    /// The part of [`max`](Self::max) that is left (`Remaining`). It is signed, so a limit the org
    /// states as exceeded can be read.
    #[serde(rename = "Remaining")]
    pub remaining: i64,
    /// The other members of the limit.
    #[serde(flatten)]
    entries: Entries,
}

impl Limit {
    /// Returns the limit named `name` stated inside this one, such as an app of
    /// `DailyApiRequests`; `None` when the org sent no [`Limit`] of that name there.
    #[must_use]
    pub fn nested(&self, name: &LimitName) -> Option<&Limit> {
        self.entries.limit(name)
    }

    /// Returns every limit stated inside this one with its name, in the order of the names.
    pub fn iter_nested(&self) -> impl Iterator<Item = (&LimitName, &Limit)> + '_ {
        self.entries.limits()
    }

    /// Returns the name of every other member that has not the form of a [`Limit`], in the order
    /// of the names.
    pub fn unread(&self) -> impl Iterator<Item = &LimitName> + '_ {
        self.entries.unread()
    }
}

/// The entries of an object of limits, each by its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct Entries(BTreeMap<LimitName, Entry>);

impl Entries {
    /// Returns the limit named `name`.
    fn limit(&self, name: &LimitName) -> Option<&Limit> {
        self.0.get(name).and_then(Entry::limit)
    }

    /// Returns every limit with its name.
    fn limits(&self) -> impl Iterator<Item = (&LimitName, &Limit)> + '_ {
        self.0
            .iter()
            .filter_map(|(name, entry)| Some((name, entry.limit()?)))
    }

    /// Returns the name of every entry that is no limit.
    fn unread(&self) -> impl Iterator<Item = &LimitName> + '_ {
        self.0
            .iter()
            .filter(|(_, entry)| entry.limit().is_none())
            .map(|(name, _)| name)
    }
}

/// One entry of an object of limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum Entry {
    /// A limit.
    Limit(Limit),
    /// JSON of another form, as the org sent it.
    Other(Value),
}

impl Entry {
    /// Returns the limit this entry is.
    fn limit(&self) -> Option<&Limit> {
        match self {
            Self::Limit(limit) => Some(limit),
            Self::Other(_) => None,
        }
    }
}
