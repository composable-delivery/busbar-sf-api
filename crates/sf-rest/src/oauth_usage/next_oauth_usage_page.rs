//! [`NextOAuthUsagePage`].

use busbar_sf_client::{RequestBuilder, SalesforceClient};

use super::oauth_usage_page::OAuthUsageBody;
use super::page_address::{PageAddress, DATA};
use super::OAuthUsageRequest;
use crate::batch::PartRequest;
use crate::error::{Error, ErrorKind, Result};
use crate::records::Operation;

/// The page of an [`OAuthUsageRequest`] that follows an
/// [`OAuthUsagePage`](super::OAuthUsagePage), at the address the org gave with that page.
///
/// [`OAuthUsagePage::next`](super::OAuthUsagePage::next) holds it, and
/// [`oauth_usage_pages_after`](crate::SalesforceRestClient::oauth_usage_pages_after) reads the
/// pages from it on. No other value makes one. Its address is a path of the org to the list the
/// request asks for, of the same app for
/// [`OAuthAppUsersRequest`](super::OAuthAppUsersRequest): any other address the org gives is an
/// error in place of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextOAuthUsagePage<Q> {
    /// The request of the first page.
    request: Q,
    /// The path and the parameters, as the org wrote them in `nextPageUrl`; for the first page,
    /// those the request states.
    address: PageAddress,
    /// The greatest number stated for this page or one before it; `None` when none is.
    reached: Option<u64>,
}

impl<Q: OAuthUsageRequest> NextOAuthUsagePage<Q> {
    /// Returns the first page of `request`.
    pub(super) fn first(request: Q) -> Self {
        let address = format!("{DATA}{}", PartRequest::of(&request).url());
        Self {
            request,
            address: PageAddress::from(address),
            reached: None,
        }
    }

    /// Returns the page at `next`, which the answer for this page gives, with `current` as its
    /// own address of this page.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::UnexpectedNextPage`] when `next` is not of a page of the request, and
    /// [`ErrorKind::RepeatedNextPage`] when its number is not greater than that of this page. When
    /// one of the two has no number, `next` is repeated when it is the address of this page.
    pub(super) fn following(
        &self,
        next: PageAddress,
        current: Option<&PageAddress>,
    ) -> Result<Self> {
        if !next.is_of(self.request.usage_resource()) {
            return Err(Error::new(ErrorKind::UnexpectedNextPage));
        }
        // The greater of the two, since an org could state a lower number than the one asked for.
        let reached = self.reached.max(current.and_then(PageAddress::page));
        let is_repeated = match (next.page(), reached) {
            (Some(page), Some(reached)) => page <= reached,
            _ => next == self.address || current == Some(&next),
        };
        if is_repeated {
            return Err(Error::new(ErrorKind::RepeatedNextPage));
        }
        Ok(Self {
            request: self.request.clone(),
            reached: next.page().or(reached),
            address: next,
        })
    }
}

impl<Q: OAuthUsageRequest> Operation for NextOAuthUsagePage<Q> {
    type Reply = OAuthUsageBody<Q::Row>;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        Ok(client
            .get(&client.url(self.address.as_str()))
            .header("Accept", "application/json"))
    }
}
