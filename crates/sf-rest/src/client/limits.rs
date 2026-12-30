use busbar_sf_client::{RequestBuilder, SalesforceClient};
use tracing::{info_span, Instrument};

use crate::error::Result;
use crate::records::Operation;
use crate::{OrgLimits, Replied, RequestWay};

/// The request of the limits of an org.
struct LimitsOfOrg;

impl Operation for LimitsOfOrg {
    type Reply = OrgLimits;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        let request = client.get(&client.rest_url("limits"));
        Ok(request.header("Accept", "application/json"))
    }
}

impl super::SalesforceRestClient {
    /// Asks for the limits of the org, each with its maximum and what remains of it.
    ///
    /// An entry of the answer that is not of that form does not fail the read:
    /// [`OrgLimits::unread`] gives its name.
    ///
    /// A failure is the [`reply`](Replied::reply), so the [`request`](Replied::request) is stated
    /// either way. When the org answered with errors,
    /// [`Error::api_errors`](crate::Error::api_errors) holds them and the HTTP status.
    pub async fn limits(&self) -> Replied<OrgLimits> {
        let span = self.client.config().span(|| info_span!("limits"));
        let (request, reply) = self
            .send(RequestWay::Alone, &LimitsOfOrg)
            .instrument(span)
            .await;
        Replied::new(reply, request)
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
