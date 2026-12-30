//! [`OAuthUsagePage`] and the body of an answer that holds one.

use serde::Deserialize;

use super::page_address::PageAddress;
use super::{NextOAuthUsagePage, OAuthUsageRequest};
use crate::error::{Error, ErrorKind, Result};

/// One page of the rows of an [`OAuthUsageRequest`].
///
/// # The last page
///
/// An org gives the address of a next page with every page, the last too, so the rows tell the end.
/// A page is the last when it has fewer rows than the page size its own address states. When its
/// address states no page size, it is the last when it has no rows. No request is sent for a page
/// after the last.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OAuthUsagePage<Q: OAuthUsageRequest> {
    /// Every row the org sent, in its order.
    pub rows: Vec<Q::Row>,
    /// The page after this one; `None` when this one is the last.
    pub next: Option<NextOAuthUsagePage<Q>>,
}

/// The body of an answer that holds one page.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthUsageBody<T> {
    /// The rows: `apps` or `users`.
    #[serde(rename = "apps", alias = "users")]
    rows: Vec<T>,
    /// The address of this page, which states the page size.
    current_page_url: Option<PageAddress>,
    /// The address of the page after this one, given with the last page too.
    next_page_url: Option<PageAddress>,
}

impl<T> OAuthUsageBody<T> {
    /// Returns the page the body holds, the answer for the page `asked`.
    ///
    /// # Errors
    ///
    /// For a page that is not the last:
    ///
    /// | Kind | Next address |
    /// |---|---|
    /// | [`MissingNextPage`](crate::ErrorKind::MissingNextPage) | none |
    /// | [`UnexpectedNextPage`](crate::ErrorKind::UnexpectedNextPage) | not of a page of the request |
    /// | [`RepeatedNextPage`](crate::ErrorKind::RepeatedNextPage) | that of this page or of a page before it |
    pub(super) fn into_page<Q>(self, asked: &NextOAuthUsagePage<Q>) -> Result<OAuthUsagePage<Q>>
    where
        Q: OAuthUsageRequest<Row = T>,
    {
        let current = self.current_page_url.as_ref();
        let is_last = current
            .and_then(PageAddress::page_size)
            .map_or(self.rows.is_empty(), |size| self.rows.len() < size.get());
        let next = if is_last {
            None
        } else {
            let address = self
                .next_page_url
                .ok_or_else(|| Error::new(ErrorKind::MissingNextPage))?;
            Some(asked.following(address, current)?)
        };
        Ok(OAuthUsagePage {
            rows: self.rows,
            next,
        })
    }
}
