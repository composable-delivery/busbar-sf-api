use crate::oauth_usage::{NextOAuthUsagePage, OAuthUsagePages, OAuthUsageRequest};

impl super::SalesforceRestClient {
    /// Returns the pages of the OAuth usage `request` asks for, as a stream: the apps the users of
    /// the org have authorized ([`OAuthAppsRequest`](crate::OAuthAppsRequest)) or the users of one app
    /// ([`OAuthAppUsersRequest`](crate::OAuthAppUsersRequest)).
    ///
    /// Each page takes one request of its own, and none is sent until the stream is polled.
    /// [`OAuthUsagePages::into_rows`] gives the rows. The first pages of several requests can be sent
    /// together with [`batch_each`](Self::batch_each), and
    /// [`oauth_usage_pages_after`](Self::oauth_usage_pages_after) reads on from each.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`](crate::Error) when a request fails, after the pages before
    /// it. When the org answered with errors, [`Error::api_errors`](crate::Error::api_errors) holds
    /// them and the HTTP status.
    ///
    /// It ends with one too in place of a page that is not the last and whose next page cannot be
    /// asked for:
    ///
    /// | Kind | Address the org gave for the next page |
    /// |---|---|
    /// | [`MissingNextPage`](crate::ErrorKind::MissingNextPage) | none |
    /// | [`UnexpectedNextPage`](crate::ErrorKind::UnexpectedNextPage) | one of anything but the list asked for |
    /// | [`RepeatedNextPage`](crate::ErrorKind::RepeatedNextPage) | that of the page itself or of a page before it |
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{SalesforceRestClient, OAuthAppsRequest};
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
    /// let mut pages = client.oauth_usage_pages(OAuthAppsRequest);
    /// while let Some(page) = pages.try_next().await? {
    ///     println!("{} apps", page.rows.len());
    /// }
    /// println!("{} requests", pages.requests().len());
    /// # Ok(())
    /// # }
    /// ```
    pub fn oauth_usage_pages<Q: OAuthUsageRequest>(&self, request: Q) -> OAuthUsagePages<Q> {
        OAuthUsagePages::of_request(self.clone(), request)
    }

    /// Returns the pages after one already read, as a stream, with one request for each.
    ///
    /// `next` is the [`OAuthUsagePage::next`](crate::OAuthUsagePage::next) of the page before
    /// them, which may have come as a part of a composite batch.
    ///
    /// # Errors
    ///
    /// The stream ends with an error as that of [`oauth_usage_pages`](Self::oauth_usage_pages)
    /// does.
    pub fn oauth_usage_pages_after<Q: OAuthUsageRequest>(
        &self,
        next: NextOAuthUsagePage<Q>,
    ) -> OAuthUsagePages<Q> {
        OAuthUsagePages::after(self.clone(), next)
    }
}
