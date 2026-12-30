use busbar_sf_client::ApiUsage;

use crate::error::Result;
use crate::records::{Operation, Pages, Query, SelectedRecord, SemiJoinCount};

impl super::SalesforceRestClient {
    /// Returns the pages of the records `query` asks for, as a stream.
    ///
    /// The query goes to the query resource of the API that holds the object, the REST API or
    /// the Tooling API, as the object's descriptor states. No request is sent until the stream
    /// is polled.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`](crate::Error) when a request fails. When the org
    /// answered with errors, [`Error::api_errors`](crate::Error::api_errors) holds them and the
    /// HTTP status. When the org says another page follows and gives no address for it, the kind
    /// is [`ErrorKind::MissingNextPage`](crate::ErrorKind::MissingNextPage).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, SalesforceRestClient};
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SalesforceRestClient) -> Result<(), busbar_sf_rest::Error> {
    /// let mut pages = client.query_pages(Query::<PermissionSetAssignment>::new());
    /// while let Some(page) = pages.try_next().await? {
    ///     for assignment in &page.records {
    ///         println!("{:?}", assignment.assignee_id);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn query_pages<R, N>(&self, query: Query<R, N>) -> Pages<R>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        Pages::new(self.clone(), query)
    }

    /// Sends `operation` and returns its reply, with the API usage the answer's header states.
    pub(crate) async fn send<O: Operation>(
        &self,
        operation: &O,
    ) -> Result<(O::Reply, Option<ApiUsage>)> {
        let response = self.client.execute(operation.request(&self.client)).await?;
        let api_usage = response.api_usage();
        Ok((response.json().await?, api_usage))
    }
}
