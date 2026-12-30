use tracing::{info_span, Instrument};

use crate::error::Result;

impl super::SalesforceRestClient {
    /// Get API limits for the org.
    pub async fn limits(&self) -> Result<serde_json::Value> {
        let span = self.client.config().span(|| info_span!("limits"));
        async move { self.client.rest_get("limits").await.map_err(Into::into) }
            .instrument(span)
            .await
    }

    /// Get available API versions.
    pub async fn versions(&self) -> Result<Vec<super::ApiVersion>> {
        let span = self.client.config().span(|| info_span!("versions"));
        async move {
            let url = format!("{}/services/data", self.client.instance_url());
            self.client.get_json(&url).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }
}
