use busbar_sf_client::{RequestBuilder, SalesforceClient};
use tracing::{info_span, Instrument};

use crate::records::Operation;
use crate::{Replied, RequestWay, VersionResources};

/// The request of the resources of the REST API.
struct ResourcesOfVersion;

impl Operation for ResourcesOfVersion {
    type Reply = VersionResources;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        let request = client.get(&client.rest_url(""));
        Ok(request.header("Accept", "application/json"))
    }
}

impl super::SalesforceRestClient {
    /// Asks for the resources the REST API offers at
    /// [`API_VERSION`](busbar_sf_client::API_VERSION): the names and addresses the root of the
    /// version lists.
    ///
    /// A failure is the [`reply`](Replied::reply), so the [`request`](Replied::request) is stated
    /// either way. When the org answered with errors,
    /// [`Error::api_errors`](crate::Error::api_errors) holds them and the HTTP status.
    pub async fn resources(&self) -> Replied<VersionResources> {
        let span = self.client.config().span(|| info_span!("resources"));
        let (request, reply) = self
            .send(RequestWay::Alone, &ResourcesOfVersion)
            .instrument(span)
            .await;
        Replied::new(reply, request)
    }
}
