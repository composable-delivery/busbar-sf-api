use tracing::instrument;

use crate::error::Result;
use crate::types::{
    RunTestsAsyncRequest, RunTestsRequest, RunTestsResponse, RunTestsSyncRequest,
    RunTestsSyncResult, TestDiscoveryResult,
};

impl super::ToolingClient {
    /// Run tests asynchronously.
    ///
    /// Returns the AsyncApexJob ID as a plain string.
    #[instrument(skip(self, request))]
    pub async fn run_tests_async(&self, request: &RunTestsAsyncRequest) -> Result<String> {
        let url = format!(
            "{}/services/data/v{}/tooling/runTestsAsynchronous/",
            self.client.instance_url(),
            self.client.api_version()
        );

        // Salesforce returns the job ID as a plain quoted JSON string, not an object
        let job_id: String = self.client.post_json(&url, request).await?;
        Ok(job_id)
    }

    /// Run tests synchronously.
    ///
    /// Blocks until completion. Returns full results including successes and failures.
    #[instrument(skip(self, request))]
    pub async fn run_tests_sync(
        &self,
        request: &RunTestsSyncRequest,
    ) -> Result<RunTestsSyncResult> {
        let url = format!(
            "{}/services/data/v{}/tooling/runTestsSynchronous/",
            self.client.instance_url(),
            self.client.api_version()
        );

        self.client
            .post_json(&url, request)
            .await
            .map_err(Into::into)
    }

    /// Discover available tests (Apex and Flow tests).
    ///
    /// **Requires API v65.0 or later.**
    #[instrument(skip(self))]
    pub async fn discover_tests(&self, category: Option<&str>) -> Result<TestDiscoveryResult> {
        let mut url = format!(
            "{}/services/data/v{}/tooling/tests/",
            self.client.instance_url(),
            self.client.api_version()
        );

        if let Some(cat) = category {
            url = format!("{}?category={}", url, cat);
        }

        self.client.get_json(&url).await.map_err(Into::into)
    }

    /// Run tests using the unified Test Runner API (v65.0+).
    #[instrument(skip(self, request))]
    pub async fn run_tests(&self, request: &RunTestsRequest) -> Result<String> {
        let url = format!(
            "{}/services/data/v{}/tooling/tests/",
            self.client.instance_url(),
            self.client.api_version()
        );

        let response: RunTestsResponse = self.client.post_json(&url, request).await?;
        Ok(response.test_run_id)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use busbar_sf_client::API_VERSION;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::super::ToolingClient;
    use crate::types::{RunTestsAsyncRequest, RunTestsRequest};

    #[tokio::test]
    async fn test_run_tests_async_goes_to_the_constant_api_version() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(format!(
                "/services/data/v{API_VERSION}/tooling/runTestsAsynchronous/"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json("707xx0000000001"))
            .expect(1)
            .mount(&server)
            .await;
        let client = ToolingClient::new(server.uri(), "token").unwrap();

        let job_id = client
            .run_tests_async(&RunTestsAsyncRequest::default())
            .await
            .unwrap();

        assert_eq!(job_id, "707xx0000000001");
    }

    #[tokio::test]
    async fn test_test_runner_goes_to_the_constant_api_version() {
        let server = MockServer::start().await;
        let tests_path = format!("/services/data/v{API_VERSION}/tooling/tests/");
        Mock::given(method("GET"))
            .and(path(tests_path.clone()))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "tests": [] })),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path(tests_path))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "testRunId": "707xx0000000002" })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = ToolingClient::new(server.uri(), "token").unwrap();

        let discovered = client.discover_tests(None).await.unwrap();
        let run_id = client.run_tests(&RunTestsRequest::default()).await.unwrap();

        assert!(discovered.tests.is_empty());
        assert_eq!(run_id, "707xx0000000002");
    }
}
