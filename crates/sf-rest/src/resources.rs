//! [`VersionResources`], [`ResourceName`] and [`ResourceAddress`].

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The resources an API of an org offers at [`API_VERSION`](busbar_sf_client::API_VERSION), each
/// by its name.
///
/// [`resources`](crate::SalesforceRestClient::resources) reads those of the REST API, and the
/// method of the same name of `busbar-sf-tooling` those of the Tooling API. It holds every
/// resource the org lists. It serializes as the org writes it.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_rest::{ResourceName, SalesforceRestClient};
///
/// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
/// let resources = client.resources().await.reply?;
/// if resources.address(&ResourceName::new("jobs")).is_none() {
///     println!("the org offers no Bulk API jobs");
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VersionResources {
    /// The addresses.
    addresses: BTreeMap<ResourceName, ResourceAddress>,
}

impl VersionResources {
    /// Returns the address of the resource named `name`; `None` when the org lists none of that
    /// name.
    #[must_use]
    pub fn address(&self, name: &ResourceName) -> Option<&ResourceAddress> {
        self.addresses.get(name)
    }

    /// Returns every resource, its name with its address, in the order of the names.
    pub fn iter(&self) -> impl Iterator<Item = (&ResourceName, &ResourceAddress)> + '_ {
        self.addresses.iter()
    }
}

/// The name of a resource of an API, such as `sobjects`.
///
/// It is any text, since `busbar-sf-types` lists no names of resources.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceName(Cow<'static, str>);

impl ResourceName {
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

impl From<String> for ResourceName {
    fn from(name: String) -> Self {
        Self(Cow::Owned(name))
    }
}

impl fmt::Display for ResourceName {
    /// Writes the text of the name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The address of a resource, as the org writes it, such as `/services/data/v68.0/sobjects`.
///
/// Only an answer of an org makes one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceAddress(String);

impl ResourceAddress {
    /// Returns the text of the address.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ResourceAddress {
    /// Writes the text of the address.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
