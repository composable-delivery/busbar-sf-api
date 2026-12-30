use serde::de::DeserializeOwned;
use tracing::{info_span, Instrument};

use crate::error::Result;
use crate::query::QueryResult;

impl super::SalesforceRestClient {
    /// Execute a SOQL query.
    ///
    /// Returns the first page of results. Use `query_all` for automatic pagination.
    ///
    /// # Security
    ///
    /// **IMPORTANT**: If you are including user-provided values in the WHERE clause,
    /// you MUST escape them to prevent SOQL injection attacks. Use the security utilities:
    ///
    /// ```rust,ignore
    /// use busbar_sf_client::security::soql;
    ///
    /// // WRONG - vulnerable to injection:
    /// let query = format!("SELECT Id FROM Account WHERE Name = '{}'", user_input);
    ///
    /// // CORRECT - properly escaped:
    /// let safe_value = soql::escape_string(user_input);
    /// let query = format!("SELECT Id FROM Account WHERE Name = '{}'", safe_value);
    /// ```
    pub async fn query<T: DeserializeOwned>(&self, soql: &str) -> Result<QueryResult<T>> {
        let span = self.client.config().span(|| info_span!("query"));
        async move { self.client.query(soql).await.map_err(Into::into) }
            .instrument(span)
            .await
    }

    /// Execute a SOQL query and return all results (automatic pagination).
    ///
    /// # Security
    ///
    /// **IMPORTANT**: Escape user-provided values with `busbar_sf_client::security::soql::escape_string()`
    /// to prevent SOQL injection attacks. See `query()` for examples.
    pub async fn query_all<T: DeserializeOwned + Clone>(&self, soql: &str) -> Result<Vec<T>> {
        let span = self.client.config().span(|| info_span!("query_all"));
        async move { self.client.query_all(soql).await.map_err(Into::into) }
            .instrument(span)
            .await
    }

    /// Execute a SOQL query including deleted/archived records.
    ///
    /// # Security
    ///
    /// **IMPORTANT**: Escape user-provided values with `busbar_sf_client::security::soql::escape_string()`
    /// to prevent SOQL injection attacks. See `query()` for examples.
    pub async fn query_all_including_deleted<T: DeserializeOwned>(
        &self,
        soql: &str,
    ) -> Result<QueryResult<T>> {
        let span = self
            .client
            .config()
            .span(|| info_span!("query_all_including_deleted"));
        async move {
            let encoded = urlencoding::encode(soql);
            let url = format!(
                "{}/services/data/v{}/queryAll?q={}",
                self.client.instance_url(),
                self.client.api_version(),
                encoded
            );
            self.client.get_json(&url).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Fetch the next page of query results.
    pub async fn query_more<T: DeserializeOwned>(
        &self,
        next_records_url: &str,
    ) -> Result<QueryResult<T>> {
        let span = self.client.config().span(|| info_span!("query_more"));
        async move {
            self.client
                .get_json(next_records_url)
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }
}
