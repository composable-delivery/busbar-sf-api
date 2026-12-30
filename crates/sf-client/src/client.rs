//! Core HTTP client with retry, compression, and Salesforce-specific handling.

use http::header::{HeaderValue, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH};
use tower::ServiceExt;
use tracing::{debug, info, info_span, Instrument};

use crate::address::Address;
use crate::answer::FromAnswer;
use crate::config::ClientConfig;
use crate::error::{Error, ErrorKind, Result};
use crate::request::{RequestBuilder, RequestMethod};
use crate::response::{Response, ResponseExt};
use crate::response_body::ResponseBody;
use crate::retry::Attempts;
use crate::sends::Sends;
use crate::transport::{
    transport_error, BoxError, HttpRequest, HttpResponse, HttpService, StreamedBody,
};

/// The content coding a body read as it arrives is asked for in.
const GZIP: &str = "gzip";

/// HTTP client for Salesforce APIs with built-in retry, compression, and error handling.
///
/// Requests are sent by an [`HttpService`]. [`SfHttpClient::new`] uses
/// [`ReqwestService`](crate::ReqwestService); [`SfHttpClient::with_service`]
/// accepts any other [`tower::Service`] over `http` types.
#[derive(Debug, Clone)]
pub struct SfHttpClient {
    service: HttpService,
    config: ClientConfig,
}

impl SfHttpClient {
    /// Create a new HTTP client that sends with a [`ReqwestService`](crate::ReqwestService)
    /// built from `config`.
    #[cfg(feature = "reqwest")]
    pub fn new(config: ClientConfig) -> Result<Self> {
        let service = crate::transport::ReqwestService::new(&config)?;
        Ok(Self::with_service(service, config))
    }

    /// Create a new HTTP client with default configuration.
    #[cfg(feature = "reqwest")]
    pub fn default_client() -> Result<Self> {
        Self::new(ClientConfig::default())
    }

    /// Create a new HTTP client that sends with the given service.
    ///
    /// `service` is the whole stack: each request goes to it as built, and
    /// the client adds no layer around or inside it. A request built with
    /// [`RequestBuilder::credential`] carries a [`Placement`](crate::Placement)
    /// in its extensions and no credential. [`Authorize`](crate::Authorize)
    /// in the stack writes the credential and removes the `Placement`, so it
    /// must sit between this client and the service that sends the request,
    /// as in `with_service(Authorize::new(inner, token, instance_url)?, config)`.
    ///
    /// The client cannot check that a credential was applied: it hands the
    /// request to the outermost layer, before any `Authorize` in the stack
    /// has run. The service that sends a request to the network must do it:
    /// it refuses, without sending, every request that still carries a
    /// `Placement`, by returning a boxed
    /// [`AuthorizeError::PlacementNotApplied`](crate::AuthorizeError::PlacementNotApplied).
    /// The client returns that refusal as
    /// [`ErrorKind::RequestRefused`](crate::ErrorKind::RequestRefused) and
    /// does not retry it. [`ReqwestService`](crate::ReqwestService) does this;
    /// a service that does not sends such a request without a credential.
    ///
    /// The client refuses every response whose buffered body is longer than
    /// [`ClientConfig::max_response_bytes`] with
    /// [`ErrorKind::ResponseTooLarge`](crate::ErrorKind::ResponseTooLarge),
    /// and does not retry it. It sees the body only once the service has
    /// buffered all of it, so the service bounds the memory a response takes:
    /// it stops reading a body once it exceeds `max_response_bytes` and
    /// returns a boxed [`BodyLimitExceeded`](crate::BodyLimitExceeded), which
    /// the client returns as the same `ResponseTooLarge`.
    /// [`ReqwestService`](crate::ReqwestService) does this.
    ///
    /// The body `B` of the service's response is whole
    /// ([`Bytes`](bytes::Bytes)) or a [`ResponseBody`], which may also be
    /// read as it arrives. A service whose bodies are whole answers every
    /// request, and holds in memory the body of one sent with
    /// [`execute_streamed`](Self::execute_streamed); one that follows the mark
    /// [`StreamedBody`](crate::StreamedBody) does not.
    pub fn with_service<S, B>(service: S, config: ClientConfig) -> Self
    where
        S: tower::Service<HttpRequest, Response = HttpResponse<B>> + Clone + Send + Sync + 'static,
        S::Error: Into<BoxError>,
        S::Future: Send + 'static,
        B: Into<ResponseBody> + 'static,
    {
        let service = service
            .map_response(|response: HttpResponse<B>| response.map(Into::into))
            .map_err(Into::into);
        Self {
            service: HttpService::new(service),
            config,
        }
    }

    /// Get the client configuration.
    pub fn config(&self) -> &ClientConfig {
        &self.config
    }

    /// Create a GET request builder.
    pub fn get(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Get, url)
    }

    /// Create a POST request builder.
    pub fn post(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Post, url)
    }

    /// Create a PATCH request builder.
    pub fn patch(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Patch, url)
    }

    /// Create a PUT request builder.
    pub fn put(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Put, url)
    }

    /// Create a DELETE request builder.
    pub fn delete(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Delete, url)
    }

    /// Create a HEAD request builder.
    pub fn head(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Head, url)
    }

    /// Execute a request with automatic retry handling.
    ///
    /// The faults after which the request is sent again are those of its
    /// [`RetryCondition`](crate::RetryCondition).
    pub async fn execute(&self, request: RequestBuilder) -> Result<Response> {
        let span = self
            .config
            .span(|| info_span!("execute", method = ?request.method, url = %Address(&request.url)));
        async {
            let sends = Sends::none();
            let mut attempts = self.attempts(&request);
            loop {
                match self.execute_once(&request, &sends).await {
                    Ok(response) => return response.check_salesforce_error().await,
                    Err(error) => attempts.next_after(error).await?,
                }
            }
        }
        .instrument(span)
        .await
    }

    /// Execute a request with automatic retry handling, and return the last answer whatever its
    /// HTTP status.
    ///
    /// The request is sent again as [`execute`](Self::execute) sends it, after the faults of its
    /// [`RetryCondition`](crate::RetryCondition). An answer of the org is never converted to an
    /// error: one the request is not sent again after is returned, and so is that of the last
    /// attempt. It is for an API whose refusals are read from the body, such as a SOAP fault.
    ///
    /// The default condition, [`RetryCondition::AnyFault`](crate::RetryCondition::AnyFault), also
    /// repeats after HTTP 500. Set [`RetryCondition::Unavailable`](crate::RetryCondition::Unavailable)
    /// for a SOAP API, whose faults have that status.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`send_once`](Self::send_once), and [`ErrorKind::RetriesExhausted`]
    /// when the last attempt had no answer.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_client::{RetryCondition, SfHttpClient};
    ///
    /// # async fn example(client: SfHttpClient, address: &str) -> busbar_sf_client::Result<()> {
    /// let read = client.get(address).retry(RetryCondition::Unavailable);
    /// let answer = client.execute_any_status(read).await?;
    /// println!("HTTP {} after {} sends", answer.status(), answer.sends());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute_any_status(&self, request: RequestBuilder) -> Result<Response> {
        let sends = Sends::none();
        let mut attempts = self.attempts(&request);
        loop {
            match self.transport(&request, &sends).await {
                Ok(response) => {
                    let Some(fault) = response.retryable_fault() else {
                        return Ok(response);
                    };
                    if attempts.next_after(Error::new(fault)).await.is_err() {
                        return Ok(response);
                    }
                }
                Err(error) => attempts.next_after(error).await?,
            }
        }
    }

    /// Returns the attempts of `request`.
    fn attempts(&self, request: &RequestBuilder) -> Attempts {
        Attempts::new(request.retry, &self.config)
    }

    /// Execute a request and return the response with its body still to arrive.
    ///
    /// The request is marked [`StreamedBody`](crate::StreamedBody) and is sent again as
    /// [`execute`](Self::execute) does, until the org answers with a success. A body that has
    /// begun is not asked for again: its fault is an item of the [`ResponseBody`].
    ///
    /// The body has no limit on its length: [`ClientConfig::max_response_bytes`] is a limit on
    /// what the client holds, and it holds none of this body. One that sends nothing for
    /// [`ClientConfig::body_idle_timeout`] ends with [`ErrorKind::BodyIdle`], and an answer whose
    /// status and headers take longer than [`ClientConfig::timeout`] is [`ErrorKind::Timeout`].
    ///
    /// Unless [`CompressionConfig::accept_compressed`](crate::CompressionConfig::accept_compressed)
    /// is false, the request asks for gzip, and a response that still states
    /// `Content-Encoding: gzip` when the service returns it is decoded as it is read.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be built or sent, and the error
    /// [`execute`](Self::execute) returns for an answer that is not a success, whose body is
    /// read whole.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_client::SfHttpClient;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SfHttpClient, address: &str) -> busbar_sf_client::Result<()> {
    /// let response = client.execute_streamed(client.get(address)).await?;
    /// let mut body = response.into_body();
    /// let mut length = 0;
    /// while let Some(chunk) = body.try_next().await? {
    ///     length += chunk.len();
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute_streamed(
        &self,
        request: RequestBuilder,
    ) -> Result<Response<ResponseBody>> {
        let sends = Sends::none();
        let mut attempts = self.attempts(&request);
        loop {
            match self.execute_streamed_once(&request, &sends).await {
                Ok(response) => return Ok(response),
                Err(error) => {
                    let error = error.after_sends(sends.count());
                    attempts.next_after(error).await?;
                }
            }
        }
    }

    /// Execute a single request for a body still to arrive, without retry logic.
    ///
    /// The body of an answer that is not a success is read whole, for its errors.
    async fn execute_streamed_once(
        &self,
        request: &RequestBuilder,
        sends: &Sends,
    ) -> Result<Response<ResponseBody>> {
        let mut http_request = request.to_http()?;
        http_request.extensions_mut().insert(StreamedBody);
        if self.config.compression.accept_compressed {
            http_request
                .headers_mut()
                .entry(ACCEPT_ENCODING)
                .or_insert(HeaderValue::from_static(GZIP));
        }

        let sent = self.send_http(request, http_request, sends);
        let response = tokio::time::timeout(self.config.timeout, sent)
            .await
            .map_err(|elapsed| Error::with_source(ErrorKind::Timeout, elapsed))??;

        let (mut parts, body) = response.into_parts();
        let mut body = body.idle_after(self.config.body_idle_timeout);
        let is_gzip = parts
            .headers
            .get(CONTENT_ENCODING)
            .is_some_and(|coding| coding.as_bytes().eq_ignore_ascii_case(GZIP.as_bytes()));
        if is_gzip {
            parts.headers.remove(CONTENT_ENCODING);
            parts.headers.remove(CONTENT_LENGTH);
            body = body.decoded_from_gzip();
        }
        if parts.status.is_success() {
            let response = HttpResponse::from_parts(parts, body);
            return Ok(Response::after_sends(response, sends.count()));
        }

        let body = body.into_bytes(self.config.max_response_bytes).await?;
        let refusal = Response::after_sends(HttpResponse::from_parts(parts, body), sends.count());
        let answer = refusal
            .check_retryable_status()
            .await?
            .check_salesforce_error()
            .await?;
        Ok(Response::after_sends(
            answer.into_inner().map(ResponseBody::from),
            sends.count(),
        ))
    }

    /// Send a request exactly once and return the response whatever its HTTP
    /// status.
    ///
    /// There is no retry, and a 429 or 5xx status is not converted to an
    /// error: the caller reads the status and the body.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be built or sent,
    /// [`ErrorKind::ResponseTooLarge`] when the response body is longer than
    /// [`ClientConfig::max_response_bytes`], and [`ErrorKind::BodyIdle`] when a
    /// body the service gives as it arrives sends nothing for
    /// [`ClientConfig::body_idle_timeout`].
    pub async fn send_once(&self, request: RequestBuilder) -> Result<Response> {
        self.transport(&request, &Sends::none()).await
    }

    /// Execute a single request without retry logic.
    async fn execute_once(&self, request: &RequestBuilder, sends: &Sends) -> Result<Response> {
        self.transport(request, sends)
            .await?
            .check_retryable_status()
            .await
    }

    /// Build the HTTP request, send it through the service and wrap the reply.
    ///
    /// The response and the error state the count of `sends`, to which this send is added.
    async fn transport(&self, request: &RequestBuilder, sends: &Sends) -> Result<Response> {
        let received = async {
            let http_request = request.to_http()?;
            let response = self.send_http(request, http_request, sends).await?;
            let (parts, body) = response.into_parts();
            let body = body
                .idle_after(self.config.body_idle_timeout)
                .into_bytes(self.config.max_response_bytes)
                .await?;
            Ok(HttpResponse::from_parts(parts, body))
        };
        match received.await {
            Ok(response) => Ok(Response::after_sends(response, sends.count())),
            Err(error) => Err(Error::after_sends(error, sends.count())),
        }
    }

    /// Send `http_request`, built from `request`, through the service, and add one to `sends`
    /// unless the service refuses to send it.
    async fn send_http(
        &self,
        request: &RequestBuilder,
        mut http_request: HttpRequest,
        sends: &Sends,
    ) -> Result<HttpResponse<ResponseBody>> {
        if self.config.enable_tracing {
            Self::trace_sending(request);
        }

        http_request.extensions_mut().insert(sends.clone());
        sends.add_one();
        let answered = self.service.clone().oneshot(http_request).await;
        let response = answered.map_err(|error| {
            let error = transport_error(error);
            if matches!(error.kind, ErrorKind::RequestRefused(_)) {
                sends.remove_one();
            }
            error
        })?;

        if self.config.enable_tracing {
            Self::trace_received(&response);
        }

        Ok(response)
    }

    /// Makes the event of `request` before it is sent.
    fn trace_sending(request: &RequestBuilder) {
        debug!(
            method = ?request.method,
            url = %Address(&request.url),
            "Sending request"
        );
    }

    /// Makes the event of `response`, whose body is still to be read.
    fn trace_received(response: &HttpResponse<ResponseBody>) {
        let status = response.status().as_u16();
        let content_length = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|length| length.to_str().ok());

        if response.status().is_success() {
            debug!(status, content_length, "Response received");
        } else {
            info!(status, content_length, "Non-success response");
        }
    }

    /// Execute a request and return the response, checking for errors.
    /// This is a convenience method that combines execute and error checking.
    pub async fn send(&self, request: RequestBuilder) -> Result<Response> {
        self.execute(request).await
    }

    /// Execute a request and deserialize the JSON response.
    ///
    /// An [`Answer`](crate::Answer) as `T` also states the number of times the request was sent.
    pub async fn send_json<T: FromAnswer>(&self, request: RequestBuilder) -> Result<T> {
        T::read(self.execute(request).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_long_message_in_any_script_is_part_of_the_refusal() {
        // Byte 500 of the message is inside a character of three bytes.
        let message = "\u{8a9e}".repeat(200);
        let body = serde_json::json!([{"message": message, "errorCode": "INVALID_FIELD"}]);
        let service = tower::service_fn(move |_request: HttpRequest| {
            let response = http::Response::builder()
                .status(400)
                .header("content-type", "application/json;charset=UTF-8")
                .body(bytes::Bytes::from(body.to_string()));
            async move { response }
        });
        let client =
            SfHttpClient::with_service(service, ClientConfig::builder().without_retry().build());
        let request = client.get("https://example.my.salesforce.com/services/data/v68.0/query");

        let error = client
            .send_json::<serde_json::Value>(request)
            .await
            .expect_err("the org refused the request");

        let answer = error.api_errors().expect("the org's errors");
        assert_eq!(
            answer.errors[0].code.listed(),
            Some(crate::StatusCode::INVALIDFIELD)
        );
        assert!(message.starts_with(answer.errors[0].message.trim_end_matches("...[truncated]")));
    }

    #[tokio::test]
    async fn test_with_service_sends_http_request_and_decodes_reply() {
        use std::sync::{Arc, Mutex};

        let recorded: Arc<Mutex<Vec<HttpRequest>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = recorded.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(request);
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "application/json")
                    .body(bytes::Bytes::from_static(br#"{"id":"001","ok":true}"#))
                    .unwrap();
                Ok::<_, std::convert::Infallible>(response)
            }
        });

        let service = crate::Authorize::new(
            service,
            crate::AccessToken::new("token"),
            "https://example.my.salesforce.com",
        )
        .unwrap();
        let client =
            SfHttpClient::with_service(service, ClientConfig::builder().without_retry().build());
        let reply: serde_json::Value = client
            .send_json(
                client
                    .post("https://example.my.salesforce.com/services/data/v62.0/sobjects/Account")
                    .query("fields", "Name")
                    .header("X-Custom", "value")
                    .credential(crate::Placement::BearerHeader)
                    .text("hello"),
            )
            .await
            .unwrap();

        assert_eq!(reply, serde_json::json!({"id": "001", "ok": true}));

        let recorded = recorded.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        let request = &recorded[0];
        assert_eq!(request.method(), http::Method::POST);
        assert_eq!(
            request.uri().to_string(),
            "https://example.my.salesforce.com/services/data/v62.0/sobjects/Account?fields=Name"
        );
        assert_eq!(request.headers()["x-custom"], "value");
        assert_eq!(request.headers()["authorization"], "Bearer token");
        assert_eq!(request.body().as_ref(), b"hello");
    }

    #[tokio::test]
    async fn test_send_once_returns_a_500_with_its_body_after_one_call() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let service = tower::service_fn(move |_request: HttpRequest| {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let response = http::Response::builder()
                    .status(500)
                    .body(bytes::Bytes::from_static(b"fault body"))
                    .unwrap();
                Ok::<_, std::convert::Infallible>(response)
            }
        });
        let client = SfHttpClient::with_service(service, ClientConfig::default());

        let response = client
            .send_once(client.get("https://example.my.salesforce.com/x"))
            .await
            .unwrap();

        assert_eq!(response.status(), 500);
        assert_eq!(response.text().await.unwrap(), "fault body");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    /// A client over a caller-supplied service that answers every request
    /// with `reply`, with retry on and a 16-byte response limit, and the
    /// number of requests that reached the service.
    fn limited_client_over<F>(
        reply: F,
    ) -> (SfHttpClient, std::sync::Arc<std::sync::atomic::AtomicUsize>)
    where
        F: Fn() -> std::result::Result<HttpResponse, BoxError> + Clone + Send + Sync + 'static,
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let service = tower::service_fn(move |_request: HttpRequest| {
            counter.fetch_add(1, Ordering::SeqCst);
            std::future::ready(reply())
        });
        let config = ClientConfig::builder()
            .with_retry(
                crate::RetryConfig::default()
                    .with_max_attempts(3)
                    .with_initial_delay(Duration::from_millis(10)),
            )
            .with_max_response_bytes(16)
            .build();
        (SfHttpClient::with_service(service, config), calls)
    }

    #[tokio::test]
    async fn a_caller_service_body_over_the_limit_is_refused_once() {
        use std::sync::atomic::Ordering;

        let (client, calls) = limited_client_over(|| {
            Ok(http::Response::builder()
                .status(200)
                .body(bytes::Bytes::from_static(b"ZZZZZZZZZZZZZZZZZ"))
                .expect("a status and a body make a response"))
        });

        let err = client
            .send(client.get("https://example.my.salesforce.com/x"))
            .await
            .expect_err("the body is one byte over the limit");

        assert!(
            matches!(err.kind, ErrorKind::ResponseTooLarge { limit: 16 }),
            "{err:?}"
        );
        assert!(!err.is_retryable());
        assert!(!format!("{err} {err:?}").contains("ZZZZ"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_caller_service_body_at_the_limit_is_returned() {
        let (client, _calls) = limited_client_over(|| {
            Ok(http::Response::builder()
                .status(200)
                .body(bytes::Bytes::from_static(b"ZZZZZZZZZZZZZZZZ"))
                .expect("a status and a body make a response"))
        });

        let response = client
            .send_once(client.get("https://example.my.salesforce.com/x"))
            .await
            .unwrap();

        assert_eq!(response.bytes().await.unwrap().len(), 16);
    }

    #[tokio::test]
    async fn a_caller_service_that_stops_reading_is_refused_once() {
        use std::sync::atomic::Ordering;

        let (client, calls) =
            limited_client_over(|| Err(Box::new(crate::BodyLimitExceeded::new(16)) as BoxError));

        let err = client
            .send(client.get("https://example.my.salesforce.com/x"))
            .await
            .expect_err("the service refused the body");

        assert!(
            matches!(err.kind, ErrorKind::ResponseTooLarge { limit: 16 }),
            "{err:?}"
        );
        assert!(!err.is_retryable());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod reqwest_tests {
    use std::time::Duration;

    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn test_client_creation() {
        let client = SfHttpClient::default_client().unwrap();
        assert!(client.config().compression.enabled);
    }

    #[tokio::test]
    async fn test_successful_request() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/test"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true
            })))
            .mount(&mock_server)
            .await;

        let config = ClientConfig::builder().without_retry().build();
        let service = crate::Authorize::new(
            crate::ReqwestService::new(&config).unwrap(),
            crate::AccessToken::new("test-token"),
            &mock_server.uri(),
        )
        .unwrap();
        let client = SfHttpClient::with_service(service, config);

        let response = client
            .send(
                client
                    .get(format!("{}/test", mock_server.uri()))
                    .credential(crate::Placement::BearerHeader),
            )
            .await
            .unwrap();

        assert!(response.is_success());
    }

    #[tokio::test]
    async fn test_salesforce_error_response() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/error"))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(serde_json::json!([{
                    "errorCode": "INVALID_FIELD",
                    "message": "No such column 'foo' on entity 'Account'",
                    "fields": ["foo"]
                }])),
            )
            .mount(&mock_server)
            .await;

        let client = SfHttpClient::new(ClientConfig::builder().without_retry().build()).unwrap();

        let result = client
            .send(client.get(format!("{}/error", mock_server.uri())))
            .await;

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(matches!(err.kind, ErrorKind::SalesforceApi { .. }));
    }

    #[tokio::test]
    async fn test_rate_limiting() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/limited"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "30"))
            .mount(&mock_server)
            .await;

        let client = SfHttpClient::new(ClientConfig::builder().without_retry().build()).unwrap();

        let result = client
            .send(client.get(format!("{}/limited", mock_server.uri())))
            .await;

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.is_rate_limited());
        assert_eq!(err.retry_after(), Some(Duration::from_secs(30)));
    }

    #[tokio::test]
    async fn test_retry_on_503() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;

        let mock_server = MockServer::start().await;
        let call_count = Arc::new(AtomicU32::new(0));
        let call_count_clone = call_count.clone();

        // Use a respond_with_fn to control responses based on call count
        Mock::given(method("GET"))
            .and(path("/retry"))
            .respond_with(move |_: &wiremock::Request| {
                let count = call_count_clone.fetch_add(1, Ordering::SeqCst);
                if count < 2 {
                    ResponseTemplate::new(503)
                } else {
                    ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "success": true
                    }))
                }
            })
            .mount(&mock_server)
            .await;

        let client = SfHttpClient::new(
            ClientConfig::builder()
                .with_retry(
                    crate::RetryConfig::default()
                        .with_max_attempts(3)
                        .with_initial_delay(Duration::from_millis(10)),
                )
                .build(),
        )
        .unwrap();

        let response = client
            .send(client.get(format!("{}/retry", mock_server.uri())))
            .await
            .unwrap();

        assert!(response.is_success());
        assert_eq!(call_count.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn test_conditional_request_304() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/cached"))
            .and(header("If-None-Match", "\"abc123\""))
            .respond_with(ResponseTemplate::new(304))
            .mount(&mock_server)
            .await;

        let client = SfHttpClient::new(ClientConfig::builder().without_retry().build()).unwrap();

        let response = client
            .send(
                client
                    .get(format!("{}/cached", mock_server.uri()))
                    .if_none_match("\"abc123\""),
            )
            .await
            .unwrap();

        assert!(response.is_not_modified());
    }
}
