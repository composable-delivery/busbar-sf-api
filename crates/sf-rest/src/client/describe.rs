use tracing::{info_span, Instrument};

use busbar_sf_client::security::soql;

use crate::describe::{DescribeGlobalResult, DescribeSObjectResult};
use crate::error::{Error, ErrorKind, Result};

impl super::SalesforceRestClient {
    /// Get a list of all SObjects available in the org.
    ///
    /// This is equivalent to calling `/services/data/vXX.0/sobjects/`.
    pub async fn describe_global(&self) -> Result<DescribeGlobalResult> {
        let span = self.client.config().span(|| info_span!("describe_global"));
        async move { self.client.rest_get("sobjects").await.map_err(Into::into) }
            .instrument(span)
            .await
    }

    /// Get detailed metadata for a specific SObject.
    ///
    /// This is equivalent to calling `/services/data/vXX.0/sobjects/{sobject}/describe`.
    pub async fn describe_sobject(&self, sobject: &str) -> Result<DescribeSObjectResult> {
        let span = self
            .client
            .config()
            .span(|| info_span!("describe_sobject", sobject));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            let path = format!("sobjects/{}/describe", sobject);
            self.client.rest_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }
}
