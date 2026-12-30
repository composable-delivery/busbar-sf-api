//! [`PageAddress`].

use std::num::NonZeroUsize;

use busbar_sf_client::API_VERSION;
use serde::Deserialize;

use super::resource::OAuthUsageResource;

/// What the address of every resource of the REST API begins with, before the API version.
pub(super) const DATA: &str = "/services/data/";

/// The parameter that states the number of a page.
const PAGE: &str = "page";

/// The parameter that states the most rows of a page.
const PAGE_SIZE: &str = "pageSize";

/// The address of a page of the OAuth usage, with what its parameters state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub(super) struct PageAddress {
    /// The path and the parameters, as the org or the request wrote them.
    text: String,
    /// The number of the page, 0 for the first; `None` when the address states no number.
    page: Option<u64>,
    /// The most rows of the page; `None` when the address states no page size.
    page_size: Option<NonZeroUsize>,
}

impl PageAddress {
    /// Returns the path and the parameters.
    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    /// Returns the number of the page.
    pub(super) const fn page(&self) -> Option<u64> {
        self.page
    }

    /// Returns the most rows of the page.
    pub(super) const fn page_size(&self) -> Option<NonZeroUsize> {
        self.page_size
    }

    /// Whether this is a path of the org, at [`API_VERSION`], to the list `resource`.
    pub(super) fn is_of(&self, resource: OAuthUsageResource) -> bool {
        let path = self.text.split('?').next().unwrap_or_default();
        path.strip_prefix(DATA)
            .and_then(|path| path.strip_prefix('v'))
            .and_then(|path| path.strip_prefix(API_VERSION))
            .and_then(|path| path.strip_prefix('/'))
            .is_some_and(|below| resource.is_at(below))
    }
}

impl From<String> for PageAddress {
    fn from(text: String) -> Self {
        let (mut page, mut page_size) = (None, None);
        let parameters = text
            .split_once('?')
            .map_or("", |(_, parameters)| parameters);
        for (name, value) in url::form_urlencoded::parse(parameters.as_bytes()) {
            match &*name {
                PAGE => page = value.parse().ok(),
                PAGE_SIZE => page_size = value.parse().ok(),
                _ => {}
            }
        }
        Self {
            text,
            page,
            page_size,
        }
    }
}
