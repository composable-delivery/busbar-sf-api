//! [`CompositePages`]: several pages of one query in one composite request.

use std::fmt;

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use serde::{Serialize, Serializer};

use super::operation::{NextPage, Operation, PageSize};
use crate::part::{PartAnswers, PartMethod};

/// The request of a page at a known address and of the pages after it, each at the address the
/// part before it answers with.
#[derive(Debug)]
pub(super) struct CompositePages<'p, R> {
    /// The first of the pages.
    first: &'p NextPage<R>,
    /// The number of pages.
    pages: usize,
}

/// The body of the request.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompositeBody<'p> {
    /// Whether one refused part undoes the others.
    all_or_none: bool,
    /// The parts.
    composite_request: Vec<PagePart<'p>>,
}

/// The part that asks for one page.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PagePart<'p> {
    /// The HTTP method.
    method: PartMethod,
    /// The address of the page.
    url: PageAddress<'p>,
    /// The name a later part refers to.
    reference_id: PartName,
    /// The headers of the part.
    http_headers: PartHeaders,
}

/// The headers of a part.
#[derive(Serialize)]
struct PartHeaders {
    /// The page size, when one is asked for.
    #[serde(
        rename = "Sforce-Query-Options",
        skip_serializing_if = "Option::is_none"
    )]
    query_options: Option<PageSize>,
}

/// The name of a part: its place in the request, the first being 1.
#[derive(Debug, Clone, Copy)]
struct PartName(usize);

/// The address of the page a part asks for.
enum PageAddress<'p> {
    /// The address the org gave with an earlier answer.
    Given(&'p str),
    /// The address in the answer to an earlier part.
    After(PartName),
}

impl<'p, R> CompositePages<'p, R> {
    /// Returns the request of `pages` pages from `first` on.
    pub(super) fn new(first: &'p NextPage<R>, pages: usize) -> Self {
        Self { first, pages }
    }

    /// Returns the part at `place`, the first being 1.
    fn part(&self, place: usize) -> PagePart<'p> {
        PagePart {
            method: PartMethod::Get,
            url: match place {
                1 => PageAddress::Given(self.first.address()),
                _ => PageAddress::After(PartName(place - 1)),
            },
            reference_id: PartName(place),
            http_headers: PartHeaders {
                query_options: self.first.page_size(),
            },
        }
    }
}

impl<R> Operation for CompositePages<'_, R> {
    type Reply = PartAnswers;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        client
            .post(&client.rest_url("composite"))
            .header("Accept", "application/json")
            .json(&CompositeBody {
                all_or_none: false,
                composite_request: (1..=self.pages).map(|place| self.part(place)).collect(),
            })
    }
}

impl fmt::Display for PartName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "p{}", self.0)
    }
}

impl fmt::Display for PageAddress<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Given(address) => f.write_str(address),
            Self::After(part) => write!(f, "@{{{part}.nextRecordsUrl}}"),
        }
    }
}

impl Serialize for PartName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl Serialize for PageAddress<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
