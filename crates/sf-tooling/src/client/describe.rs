use busbar_sf_client::security::soql;
use tracing::{info_span, Instrument};

use busbar_sf_rest::{Replied, RequestWay, SentRequest, VersionResources};

use crate::error::{Error, ErrorKind, Result};

impl super::ToolingClient {
    /// Get a list of all Tooling API SObjects available in the org.
    pub async fn describe_global(&self) -> Result<busbar_sf_rest::DescribeGlobalResult> {
        let span = self.client.config().span(|| info_span!("describe_global"));
        async move {
            self.client
                .tooling_get("sobjects")
                .await
                .map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get detailed metadata for a specific Tooling API SObject.
    pub async fn describe_sobject(
        &self,
        sobject: &str,
    ) -> Result<busbar_sf_rest::DescribeSObjectResult> {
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
            self.client.tooling_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get basic information about a Tooling API SObject.
    pub async fn basic_info(&self, sobject: &str) -> Result<serde_json::Value> {
        let span = self
            .client
            .config()
            .span(|| info_span!("basic_info", sobject));
        async move {
            if !soql::is_safe_sobject_name(sobject) {
                return Err(Error::new(ErrorKind::Salesforce {
                    error_code: "INVALID_SOBJECT".to_string(),
                    message: "Invalid SObject name".to_string(),
                }));
            }
            let path = format!("sobjects/{}", sobject);
            self.client.tooling_get(&path).await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Asks for the resources the Tooling API offers at
    /// [`API_VERSION`](busbar_sf_client::API_VERSION): the names and addresses the root of the
    /// API lists.
    ///
    /// A failure is the [`reply`](Replied::reply), so the [`request`](Replied::request) is stated
    /// either way.
    pub async fn resources(&self) -> Replied<VersionResources, Error> {
        let span = self.client.config().span(|| info_span!("resources"));
        async move {
            let request = self
                .client
                .get(&self.client.tooling_url(""))
                .header("Accept", "application/json");
            let mut sent = SentRequest::new(RequestWay::Alone, 0, None);
            let answered = async {
                let response = self.client.execute(request).await?;
                sent.sends = response.sends();
                sent.api_usage = response.api_usage();
                response.json().await
            };
            let reply = answered.await;
            if let Err(error) = &reply {
                sent.sends = error.sends().unwrap_or(0);
            }
            Replied::new(reply.map_err(Error::from), sent)
        }
        .instrument(span)
        .await
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::super::ToolingClient;

    #[tokio::test]
    async fn test_describe_global_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;
        let body = serde_json::json!({
            "encoding": "UTF-8",
            "maxBatchSize": 200,
            "sobjects": [
                {
                    "name": "ApexClass",
                    "label": "Apex Class",
                    "labelPlural": "Apex Classes",
                    "keyPrefix": "01p",
                    "custom": false,
                    "queryable": true,
                    "createable": true,
                    "updateable": true,
                    "deletable": true,
                    "searchable": true,
                    "retrieveable": true
                }
            ]
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/tooling/sobjects$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = ToolingClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client.describe_global().await.expect("should succeed");
        assert_eq!(result.encoding, "UTF-8");
        assert_eq!(result.max_batch_size, 200);
        assert_eq!(result.sobjects.len(), 1);
        assert_eq!(result.sobjects[0].name, "ApexClass");
    }

    #[tokio::test]
    async fn test_describe_sobject_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;
        let body = serde_json::json!({
            "name": "ApexClass",
            "label": "Apex Class",
            "labelPlural": "Apex Classes",
            "keyPrefix": "01p",
            "custom": false,
            "createable": true,
            "updateable": true,
            "deletable": true,
            "queryable": true,
            "searchable": true,
            "retrieveable": true,
            "fields": [
                {
                    "name": "Id",
                    "label": "Apex Class ID",
                    "type": "id"
                }
            ]
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/tooling/sobjects/ApexClass/describe"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = ToolingClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .describe_sobject("ApexClass")
            .await
            .expect("should succeed");
        assert_eq!(result.name, "ApexClass");
        assert_eq!(result.label, "Apex Class");
        assert!(result.createable);
        assert!(!result.fields.is_empty());
        assert_eq!(result.fields[0].name, "Id");
    }

    #[tokio::test]
    async fn test_describe_sobject_invalid_name() {
        let client = ToolingClient::new("https://na1.salesforce.com", "token").unwrap();
        let result = client.describe_sobject("Robert'; DROP TABLE--").await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("INVALID_SOBJECT"),
            "Expected INVALID_SOBJECT, got: {err}"
        );
    }

    #[tokio::test]
    async fn test_basic_info_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;
        let body = serde_json::json!({
            "objectDescribe": {
                "name": "ApexClass",
                "label": "Apex Class",
                "keyPrefix": "01p"
            },
            "recentItems": []
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/tooling/sobjects/ApexClass$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&body))
            .mount(&mock_server)
            .await;

        let client = ToolingClient::new(mock_server.uri(), "test-token").unwrap();
        let result = client
            .basic_info("ApexClass")
            .await
            .expect("should succeed");
        let describe = result
            .get("objectDescribe")
            .expect("should have objectDescribe");
        assert_eq!(describe.get("name").unwrap().as_str().unwrap(), "ApexClass");
    }

    #[tokio::test]
    async fn test_basic_info_invalid_sobject() {
        let client = ToolingClient::new("https://na1.salesforce.com", "token").unwrap();
        let result = client.basic_info("Robert'; DROP TABLE--").await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("INVALID_SOBJECT"),
            "Expected INVALID_SOBJECT, got: {err}"
        );
    }

    #[tokio::test]
    async fn the_tooling_api_lists_its_resources_with_their_addresses() {
        use crate::{ApiUsage, RequestWay, ResourceName, SentRequest};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;
        let body = serde_json::json!({
            "tooling": "/services/data/v68.0/tooling",
            "query": "/services/data/v68.0/tooling/query",
            "search": "/services/data/v68.0/tooling/search",
            "sobjects": "/services/data/v68.0/tooling/sobjects"
        });
        Mock::given(method("GET"))
            .and(path("/services/data/v68.0/tooling/"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Sforce-Limit-Info", "api-usage=25/15000")
                    .set_body_json(&body),
            )
            .mount(&mock_server)
            .await;
        let client = ToolingClient::new(mock_server.uri(), "test-token").unwrap();

        let replied = client.resources().await;

        let usage = ApiUsage {
            used: 25,
            limit: 15_000,
        };
        assert_eq!(
            replied.request,
            SentRequest::new(RequestWay::Alone, 1, Some(usage))
        );
        let resources = replied.reply.expect("the org lists its resources");
        let query = resources.address(&ResourceName::new("query"));
        assert_eq!(
            query.map(|address| address.as_str()),
            Some("/services/data/v68.0/tooling/query")
        );
        assert_eq!(serde_json::to_value(&resources).unwrap(), body);
    }
}
