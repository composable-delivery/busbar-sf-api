//! High-level Salesforce client with typed HTTP methods.
//!
//! This module provides `SalesforceClient`, which combines credentials with
//! an HTTP client and provides typed JSON methods for API interactions.
//!
//! ## Security
//!
//! - Access tokens are redacted in Debug output
//! - Sensitive parameters are skipped in tracing spans

use serde::{de::DeserializeOwned, Serialize};
use tracing::{info_span, Instrument};

use crate::address::Address;
use crate::answer::{Answer, FromAnswer};
#[cfg(feature = "reqwest")]
use crate::authorize::AccessToken;
#[cfg(feature = "reqwest")]
use crate::authorize::Authorize;
use crate::authorize::Placement;
use crate::client::SfHttpClient;
use crate::config::ClientConfig;
use crate::error::Result;
#[cfg(feature = "reqwest")]
use crate::error::{Error, ErrorKind};
use crate::request::RequestBuilder;
use crate::API_VERSION;

/// High-level Salesforce API client.
///
/// This client combines credentials with HTTP infrastructure and provides
/// typed methods for making API requests. It's designed to be used by
/// higher-level API-specific crates (sf-rest, sf-bulk, etc.).
///
/// ## Security
///
/// The client holds no access token: requests are marked with a
/// [`Placement`] and the transport service applies the credential.
///
/// # Example
///
/// ```rust,ignore
/// use sf_client::SalesforceClient;
/// use sf_auth::SalesforceCredentials;
///
/// let creds = SalesforceCredentials::from_env()?;
/// let client = SalesforceClient::new(creds)?;
///
/// // GET with typed response
/// let user: UserInfo = client.get_json("/services/oauth2/userinfo").await?;
///
/// // POST with body and typed response
/// let result: CreateResult = client
///     .post_json("/services/data/v68.0/sobjects/Account", &account)
///     .await?;
/// ```
#[derive(Clone)]
pub struct SalesforceClient {
    http: SfHttpClient,
    instance_url: String,
}

impl std::fmt::Debug for SalesforceClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SalesforceClient")
            .field("instance_url", &self.instance_url)
            .field("api_version", &API_VERSION)
            .finish_non_exhaustive()
    }
}

impl SalesforceClient {
    /// Create a new Salesforce client with the given instance URL and access token.
    #[cfg(feature = "reqwest")]
    pub fn new(instance_url: impl Into<String>, access_token: impl Into<String>) -> Result<Self> {
        Self::with_config(instance_url, access_token, ClientConfig::default())
    }

    /// Create a new Salesforce client with custom configuration.
    #[cfg(feature = "reqwest")]
    pub fn with_config(
        instance_url: impl Into<String>,
        access_token: impl Into<String>,
        config: ClientConfig,
    ) -> Result<Self> {
        let instance_url = instance_url.into();
        let service = Authorize::new(
            crate::transport::ReqwestService::new(&config)?,
            AccessToken::new(access_token),
            &instance_url,
        )
        .map_err(|e| Error::with_source(ErrorKind::InvalidUrl(instance_url.clone()), e))?;
        let http = SfHttpClient::with_service(service, config);
        Ok(Self::with_http_client(instance_url, http))
    }

    /// Create a new Salesforce client that sends with the given HTTP client.
    ///
    /// Every request the client builds is marked [`Placement::BearerHeader`].
    /// The supplied client's service is responsible for applying the
    /// credential, for example by wrapping it in [`Authorize`](crate::Authorize).
    pub fn with_http_client(instance_url: impl Into<String>, http: SfHttpClient) -> Self {
        Self {
            http,
            instance_url: instance_url.into().trim_end_matches('/').to_string(),
        }
    }

    /// Get the configuration of the HTTP client.
    pub fn config(&self) -> &ClientConfig {
        self.http.config()
    }

    /// Get the instance URL.
    pub fn instance_url(&self) -> &str {
        &self.instance_url
    }

    /// The API version of the endpoints this client calls: always [`API_VERSION`].
    pub fn api_version(&self) -> &'static str {
        API_VERSION
    }

    /// Build the full URL for a path.
    ///
    /// If the path starts with `/`, it's appended to the instance URL.
    /// Otherwise, it's assumed to be a full URL.
    pub fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else if path.starts_with('/') {
            format!("{}{}", self.instance_url, path)
        } else {
            format!("{}/{}", self.instance_url, path)
        }
    }

    /// Build the REST API URL for a path.
    ///
    /// Example: `rest_url("sobjects/Account")` -> `/services/data/v68.0/sobjects/Account`
    pub fn rest_url(&self, path: &str) -> String {
        let path = path.trim_start_matches('/');
        format!(
            "{}/services/data/v{}/{}",
            self.instance_url, API_VERSION, path
        )
    }

    /// Build the Tooling API URL for a path.
    ///
    /// Example: `tooling_url("sobjects/ApexClass")` -> `/services/data/v68.0/tooling/sobjects/ApexClass`
    pub fn tooling_url(&self, path: &str) -> String {
        let path = path.trim_start_matches('/');
        format!(
            "{}/services/data/v{}/tooling/{}",
            self.instance_url, API_VERSION, path
        )
    }

    /// Build the Metadata API URL (SOAP endpoint).
    pub fn metadata_url(&self) -> String {
        format!("{}/services/Soap/m/{}", self.instance_url, API_VERSION)
    }

    /// Build the Bulk API 2.0 URL for a path.
    pub fn bulk_url(&self, path: &str) -> String {
        let path = path.trim_start_matches('/');
        format!(
            "{}/services/data/v{}/jobs/{}",
            self.instance_url, API_VERSION, path
        )
    }

    // =========================================================================
    // Base HTTP Methods (with authentication)
    // =========================================================================

    /// Create a GET request builder with authentication.
    pub fn get(&self, url: &str) -> RequestBuilder {
        self.http.get(url).credential(Placement::BearerHeader)
    }

    /// Create a POST request builder with authentication.
    pub fn post(&self, url: &str) -> RequestBuilder {
        self.http.post(url).credential(Placement::BearerHeader)
    }

    /// Create a PATCH request builder with authentication.
    pub fn patch(&self, url: &str) -> RequestBuilder {
        self.http.patch(url).credential(Placement::BearerHeader)
    }

    /// Create a PUT request builder with authentication.
    pub fn put(&self, url: &str) -> RequestBuilder {
        self.http.put(url).credential(Placement::BearerHeader)
    }

    /// Create a DELETE request builder with authentication.
    pub fn delete(&self, url: &str) -> RequestBuilder {
        self.http.delete(url).credential(Placement::BearerHeader)
    }

    /// Execute a request and return the raw response.
    pub async fn execute(&self, request: RequestBuilder) -> Result<crate::Response> {
        self.http.execute(request).await
    }

    /// Execute a request and return the response with its body still to arrive, as
    /// [`SfHttpClient::execute_streamed`] does.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`SfHttpClient::execute_streamed`].
    pub async fn execute_streamed(
        &self,
        request: RequestBuilder,
    ) -> Result<crate::Response<crate::ResponseBody>> {
        self.http.execute_streamed(request).await
    }

    /// Execute a request and return the last answer whatever its HTTP status, as
    /// [`SfHttpClient::execute_any_status`] does.
    ///
    /// The default condition, [`RetryCondition::AnyFault`](crate::RetryCondition::AnyFault), also
    /// repeats after HTTP 500. Set [`RetryCondition::Unavailable`](crate::RetryCondition::Unavailable)
    /// for a SOAP API, whose faults have that status.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`SfHttpClient::execute_any_status`].
    pub async fn execute_any_status(&self, request: RequestBuilder) -> Result<crate::Response> {
        self.http.execute_any_status(request).await
    }

    /// Send a request exactly once and return the response whatever its HTTP
    /// status: no retry, and no conversion of a 429 or 5xx status to an error.
    pub async fn send_once(&self, request: RequestBuilder) -> Result<crate::Response> {
        self.http.send_once(request).await
    }

    // =========================================================================
    // Typed JSON Methods
    //
    // An `Answer` as the type of the reply also states the number of times the
    // request was sent.
    // =========================================================================

    /// GET request with JSON response deserialization.
    ///
    /// An [`Answer`] as `T` also states the number of times the request was sent, here and in every
    /// method whose `T` is a [`FromAnswer`]. For a query, which [`query`](Self::query) returns
    /// without it, ask for an `Answer<QueryResult<T>>` here.
    pub async fn get_json<T: FromAnswer>(&self, url: &str) -> Result<T> {
        let span = self
            .config()
            .span(|| info_span!("get_json", url = %Address(url)));
        async move {
            let full_url = self.url(url);
            let request = self.get(&full_url).header("Accept", "application/json");
            self.http.send_json(request).await
        }
        .instrument(span)
        .await
    }

    /// GET request to REST API with JSON response.
    pub async fn rest_get<T: FromAnswer>(&self, path: &str) -> Result<T> {
        self.get_json(&self.rest_url(path)).await
    }

    /// GET request to Tooling API with JSON response.
    pub async fn tooling_get<T: FromAnswer>(&self, path: &str) -> Result<T> {
        self.get_json(&self.tooling_url(path)).await
    }

    /// POST request with JSON body and response.
    pub async fn post_json<T: FromAnswer, B: Serialize>(&self, url: &str, body: &B) -> Result<T> {
        let span = self
            .config()
            .span(|| info_span!("post_json", url = %Address(url)));
        async move {
            let full_url = self.url(url);
            let request = self
                .post(&full_url)
                .header("Accept", "application/json")
                .json(body)?;
            self.http.send_json(request).await
        }
        .instrument(span)
        .await
    }

    /// POST request to REST API with JSON body and response.
    pub async fn rest_post<T: FromAnswer, B: Serialize>(&self, path: &str, body: &B) -> Result<T> {
        self.post_json(&self.rest_url(path), body).await
    }

    /// POST request to Tooling API with JSON body and response.
    pub async fn tooling_post<T: FromAnswer, B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        self.post_json(&self.tooling_url(path), body).await
    }

    /// PATCH request with JSON body. The body of the answer is not read.
    pub async fn patch_json<B: Serialize>(&self, url: &str, body: &B) -> Result<Answer<()>> {
        let span = self
            .config()
            .span(|| info_span!("patch_json", url = %Address(url)));
        async move {
            let full_url = self.url(url);
            let request = self.patch(&full_url).json(body)?;
            let response = self.http.execute(request).await?;
            response.without_value("PATCH request failed")
        }
        .instrument(span)
        .await
    }

    /// PATCH request to REST API with JSON body.
    pub async fn rest_patch<B: Serialize>(&self, path: &str, body: &B) -> Result<Answer<()>> {
        self.patch_json(&self.rest_url(path), body).await
    }

    /// DELETE request.
    pub async fn delete_request(&self, url: &str) -> Result<Answer<()>> {
        let span = self
            .config()
            .span(|| info_span!("delete_request", url = %Address(url)));
        async move {
            let full_url = self.url(url);
            let request = self.delete(&full_url);
            let response = self.http.execute(request).await?;
            response.without_value("DELETE request failed")
        }
        .instrument(span)
        .await
    }

    /// DELETE request to REST API.
    pub async fn rest_delete(&self, path: &str) -> Result<Answer<()>> {
        self.delete_request(&self.rest_url(path)).await
    }

    // =========================================================================
    // Conditional Request Methods (ETags, If-Modified-Since)
    // =========================================================================

    /// GET request with If-None-Match header (ETag caching).
    /// Returns None if the resource hasn't changed (304 response).
    ///
    /// An [`Answer`] as `T` also states the number of times the request was sent. `None` states no
    /// number: [`execute`](Self::execute) of a request with the header returns the 304 as a
    /// [`Response`](crate::Response), whose `sends` does.
    pub async fn get_json_if_changed<T: FromAnswer>(
        &self,
        url: &str,
        etag: &str,
    ) -> Result<Option<(T, Option<String>)>> {
        let full_url = self.url(url);
        let request = self.get(&full_url).if_none_match(etag);
        let response = self.http.execute(request).await?;

        if response.is_not_modified() {
            return Ok(None);
        }

        let new_etag = response.etag().map(|s| s.to_string());
        let data = T::read(response)?;
        Ok(Some((data, new_etag)))
    }

    /// GET request with If-Modified-Since header.
    /// Returns None if the resource hasn't changed (304 response).
    ///
    /// An [`Answer`] as `T` also states the number of times the request was sent. `None` states no
    /// number: [`execute`](Self::execute) of a request with the header returns the 304 as a
    /// [`Response`](crate::Response), whose `sends` does.
    pub async fn get_json_if_modified<T: FromAnswer>(
        &self,
        url: &str,
        since: &str,
    ) -> Result<Option<(T, Option<String>)>> {
        let full_url = self.url(url);
        let request = self.get(&full_url).if_modified_since(since);
        let response = self.http.execute(request).await?;

        if response.is_not_modified() {
            return Ok(None);
        }

        let last_modified = response.last_modified().map(|s| s.to_string());
        let data = T::read(response)?;
        Ok(Some((data, last_modified)))
    }

    // =========================================================================
    // Query Helpers
    // =========================================================================

    /// Execute a SOQL query via REST API.
    pub async fn query<T: DeserializeOwned>(&self, soql: &str) -> Result<QueryResult<T>> {
        let encoded = urlencoding::encode(soql);
        let url = format!(
            "{}/services/data/v{}/query?q={}",
            self.instance_url, API_VERSION, encoded
        );
        self.get_json(&url).await
    }

    /// Execute a SOQL query via Tooling API.
    pub async fn tooling_query<T: DeserializeOwned>(&self, soql: &str) -> Result<QueryResult<T>> {
        let encoded = urlencoding::encode(soql);
        let url = format!(
            "{}/services/data/v{}/tooling/query?q={}",
            self.instance_url, API_VERSION, encoded
        );
        self.get_json(&url).await
    }

    /// Execute a SOQL query and automatically fetch all pages.
    pub async fn query_all<T: DeserializeOwned + Clone>(&self, soql: &str) -> Result<Vec<T>> {
        let mut all_records = Vec::new();
        let mut result: QueryResult<T> = self.query(soql).await?;

        all_records.extend(result.records);

        while let Some(ref next_url) = result.next_records_url {
            result = self.get_json(next_url).await?;
            all_records.extend(result.records);
        }

        Ok(all_records)
    }

    /// Execute a Tooling API query and automatically fetch all pages.
    pub async fn tooling_query_all<T: DeserializeOwned + Clone>(
        &self,
        soql: &str,
    ) -> Result<Vec<T>> {
        let mut all_records = Vec::new();
        let mut result: QueryResult<T> = self.tooling_query(soql).await?;

        all_records.extend(result.records);

        while let Some(ref next_url) = result.next_records_url {
            result = self.get_json(next_url).await?;
            all_records.extend(result.records);
        }

        Ok(all_records)
    }
}

/// Result of a SOQL query.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct QueryResult<T> {
    /// Total number of records matching the query.
    #[serde(rename = "totalSize")]
    pub total_size: u64,

    /// Whether all records are returned (no more pages).
    pub done: bool,

    /// URL to fetch next batch of results.
    #[serde(rename = "nextRecordsUrl")]
    pub next_records_url: Option<String>,

    /// The records.
    pub records: Vec<T>,
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::*;

    #[test]
    fn test_url_building() {
        let client = SalesforceClient::new("https://na1.salesforce.com", "token123").unwrap();

        // Absolute paths
        assert_eq!(
            client.url("/services/oauth2/userinfo"),
            "https://na1.salesforce.com/services/oauth2/userinfo"
        );

        // Relative paths
        assert_eq!(
            client.url("services/oauth2/userinfo"),
            "https://na1.salesforce.com/services/oauth2/userinfo"
        );

        // Full URLs
        assert_eq!(
            client.url("https://other.com/path"),
            "https://other.com/path"
        );

        // REST API URL
        assert_eq!(
            client.rest_url("sobjects/Account"),
            format!("https://na1.salesforce.com/services/data/v{API_VERSION}/sobjects/Account")
        );

        // Tooling API URL
        assert_eq!(
            client.tooling_url("sobjects/ApexClass"),
            format!("https://na1.salesforce.com/services/data/v{API_VERSION}/tooling/sobjects/ApexClass")
        );

        // Bulk API URL
        assert_eq!(
            client.bulk_url("ingest"),
            format!("https://na1.salesforce.com/services/data/v{API_VERSION}/jobs/ingest")
        );
    }

    #[test]
    fn test_api_version_is_the_constant() {
        let client = SalesforceClient::new("https://na1.salesforce.com", "token").unwrap();

        assert_eq!(client.api_version(), API_VERSION);
        assert_eq!(
            client.metadata_url(),
            format!("https://na1.salesforce.com/services/Soap/m/{API_VERSION}")
        );
    }

    #[tokio::test]
    async fn test_requests_go_to_the_constant_api_version() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        for endpoint in ["limits", "tooling/sobjects", "query", "tooling/query"] {
            Mock::given(method("GET"))
                .and(path(format!("/services/data/v{API_VERSION}/{endpoint}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "totalSize": 0,
                    "done": true,
                    "records": []
                })))
                .expect(1)
                .mount(&server)
                .await;
        }
        let client = SalesforceClient::new(server.uri(), "token").unwrap();

        let _: serde_json::Value = client.rest_get("limits").await.unwrap();
        let _: serde_json::Value = client.tooling_get("sobjects").await.unwrap();
        let _: QueryResult<serde_json::Value> =
            client.query("SELECT Id FROM Account").await.unwrap();
        let _: QueryResult<serde_json::Value> = client
            .tooling_query("SELECT Id FROM ApexClass")
            .await
            .unwrap();
    }

    #[test]
    fn test_trailing_slash_handling() {
        let client = SalesforceClient::new(
            "https://na1.salesforce.com/", // Trailing slash
            "token",
        )
        .unwrap();

        assert_eq!(client.instance_url(), "https://na1.salesforce.com");
        assert_eq!(
            client.rest_url("limits"),
            format!("https://na1.salesforce.com/services/data/v{API_VERSION}/limits")
        );
    }
}
