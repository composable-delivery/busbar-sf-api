//! Client configuration.

use crate::retry::RetryConfig;
use std::num::NonZeroUsize;
use std::time::Duration;

/// Configuration for the HTTP client.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Retry configuration.
    pub retry: Option<RetryConfig>,
    /// Compression configuration.
    pub compression: CompressionConfig,
    /// Request timeout.
    ///
    /// For a response whose body is read as it arrives, with
    /// [`SfHttpClient::execute_streamed`](crate::SfHttpClient::execute_streamed), it is the
    /// longest time until the status and the headers, and
    /// [`body_idle_timeout`](Self::body_idle_timeout) limits the body.
    pub timeout: Duration,
    /// Connection timeout.
    pub connect_timeout: Duration,
    /// Pool idle timeout.
    pub pool_idle_timeout: Duration,
    /// Maximum idle connections per host.
    pub pool_max_idle_per_host: usize,
    /// User-Agent header value.
    pub user_agent: String,
    /// Whether the clients make spans and events for their requests.
    ///
    /// When it is false, the client and the REST, Tooling, Bulk and Metadata clients built on it
    /// make none: no address, no status, no error and no warning for a repeat. What the transport
    /// service and the libraries under it record is their own.
    ///
    /// When it is true, the address of a request is recorded without its query string. A message of
    /// an org, the text of a query and an access token are recorded at neither setting. The default
    /// is true.
    pub enable_tracing: bool,
    /// The most bytes of one response body the client holds in memory.
    ///
    /// The limit counts the body as delivered to the client, after any
    /// `Content-Encoding` is decoded. A response whose body is longer is
    /// refused with [`ErrorKind::ResponseTooLarge`](crate::ErrorKind::ResponseTooLarge),
    /// which is not retried. The default is
    /// [`DEFAULT_MAX_RESPONSE_BYTES`](Self::DEFAULT_MAX_RESPONSE_BYTES).
    ///
    /// It is no limit on a body read as it arrives, with
    /// [`SfHttpClient::execute_streamed`](crate::SfHttpClient::execute_streamed).
    pub max_response_bytes: usize,
    /// The longest time a response body read as it arrives may send nothing.
    ///
    /// It holds for every body a transport service makes with
    /// [`ResponseBody::from_stream`](crate::ResponseBody::from_stream), also when the client
    /// collects that body into a whole one. A service that returns a whole body limits the time
    /// it takes itself.
    ///
    /// Each chunk of the body starts it again, so it limits a body that has stalled and never a
    /// long one. A body silent for longer ends with
    /// [`ErrorKind::BodyIdle`](crate::ErrorKind::BodyIdle). The default is
    /// [`DEFAULT_BODY_IDLE_TIMEOUT`](Self::DEFAULT_BODY_IDLE_TIMEOUT).
    pub body_idle_timeout: Duration,
    /// The most requests one call that sends several has in flight at the same time.
    ///
    /// It holds for each such call alone, such as `SalesforceRestClient::batch_each` of
    /// `busbar-sf-rest`, and not for the requests of several calls together: a
    /// `tower::limit::ConcurrencyLimit` in the service given to
    /// [`SfHttpClient::with_service`](crate::SfHttpClient::with_service) limits those. The
    /// default is
    /// [`DEFAULT_MAX_REQUESTS_IN_FLIGHT`](Self::DEFAULT_MAX_REQUESTS_IN_FLIGHT).
    pub max_requests_in_flight: NonZeroUsize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            retry: Some(RetryConfig::default()),
            compression: CompressionConfig::default(),
            timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            pool_idle_timeout: Duration::from_secs(90),
            pool_max_idle_per_host: 10,
            user_agent: crate::USER_AGENT.to_string(),
            enable_tracing: true,
            max_response_bytes: Self::DEFAULT_MAX_RESPONSE_BYTES,
            body_idle_timeout: Self::DEFAULT_BODY_IDLE_TIMEOUT,
            max_requests_in_flight: Self::DEFAULT_MAX_REQUESTS_IN_FLIGHT,
        }
    }
}

impl ClientConfig {
    /// The default [`max_response_bytes`](Self::max_response_bytes): 256 MiB.
    ///
    /// Every response is buffered whole, except one asked for with
    /// [`SfHttpClient::execute_streamed`](crate::SfHttpClient::execute_streamed),
    /// so this is the memory one response may take. It holds a Metadata API
    /// `retrieve` result, whose zip file arrives base64-encoded, and
    /// therefore about a third larger than the zip, inside a SOAP envelope,
    /// and a page of REST, Tooling or Bulk API results. A Bulk API 2.0 results page grows with the `maxRecords` the
    /// caller requests, and a file or attachment body grows with the file: a
    /// caller that reads larger bodies raises the limit with
    /// [`ClientConfigBuilder::with_max_response_bytes`].
    pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 256 * 1024 * 1024;

    /// The default [`body_idle_timeout`](Self::body_idle_timeout): one minute.
    pub const DEFAULT_BODY_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

    /// The default [`max_requests_in_flight`](Self::max_requests_in_flight): four requests.
    pub const DEFAULT_MAX_REQUESTS_IN_FLIGHT: NonZeroUsize = NonZeroUsize::new(4).unwrap();

    /// Returns the span `make` makes, or a disabled span when
    /// [`enable_tracing`](Self::enable_tracing) is false.
    ///
    /// A client built on this crate takes the span of each of its methods from here, so that the
    /// setting holds for them too. `make` is not called when tracing is off.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_client::{Result, SalesforceClient};
    /// use tracing::{info_span, Instrument};
    ///
    /// /// Returns the limits of the org.
    /// async fn limits(client: &SalesforceClient) -> Result<serde_json::Value> {
    ///     let span = client.config().span(|| info_span!("limits"));
    ///     client.rest_get("limits").instrument(span).await
    /// }
    /// ```
    #[must_use]
    pub fn span(&self, make: impl FnOnce() -> tracing::Span) -> tracing::Span {
        if self.enable_tracing {
            make()
        } else {
            tracing::Span::none()
        }
    }

    /// Create a new client config builder.
    pub fn builder() -> ClientConfigBuilder {
        ClientConfigBuilder::default()
    }
}

/// Builder for ClientConfig.
#[derive(Debug, Default)]
pub struct ClientConfigBuilder {
    config: ClientConfig,
}

impl ClientConfigBuilder {
    /// Set the retry configuration.
    pub fn with_retry(mut self, retry: RetryConfig) -> Self {
        self.config.retry = Some(retry);
        self
    }

    /// Disable retries.
    pub fn without_retry(mut self) -> Self {
        self.config.retry = None;
        self
    }

    /// Enable compression for requests and responses.
    pub fn with_compression(mut self, enabled: bool) -> Self {
        self.config.compression.enabled = enabled;
        self
    }

    /// Set compression configuration.
    pub fn with_compression_config(mut self, config: CompressionConfig) -> Self {
        self.config.compression = config;
        self
    }

    /// Set request timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.config.timeout = timeout;
        self
    }

    /// Set connection timeout.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.config.connect_timeout = timeout;
        self
    }

    /// Set pool idle timeout.
    pub fn with_pool_idle_timeout(mut self, timeout: Duration) -> Self {
        self.config.pool_idle_timeout = timeout;
        self
    }

    /// Set maximum idle connections per host.
    pub fn with_pool_max_idle(mut self, max: usize) -> Self {
        self.config.pool_max_idle_per_host = max;
        self
    }

    /// Set custom User-Agent.
    pub fn with_user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.config.user_agent = user_agent.into();
        self
    }

    /// Set whether the clients make spans and events for their requests.
    ///
    /// See [`ClientConfig::enable_tracing`].
    pub fn with_tracing(mut self, enabled: bool) -> Self {
        self.config.enable_tracing = enabled;
        self
    }

    /// Set the most bytes of one response body the client holds in memory.
    ///
    /// See [`ClientConfig::max_response_bytes`].
    pub fn with_max_response_bytes(mut self, limit: usize) -> Self {
        self.config.max_response_bytes = limit;
        self
    }

    /// Set the longest time a response body read as it arrives may send nothing.
    ///
    /// See [`ClientConfig::body_idle_timeout`].
    pub fn with_body_idle_timeout(mut self, timeout: Duration) -> Self {
        self.config.body_idle_timeout = timeout;
        self
    }

    /// Set the most requests one call that sends several has in flight at the same time.
    ///
    /// See [`ClientConfig::max_requests_in_flight`].
    pub fn with_max_requests_in_flight(mut self, requests: NonZeroUsize) -> Self {
        self.config.max_requests_in_flight = requests;
        self
    }

    /// Build the client configuration.
    pub fn build(self) -> ClientConfig {
        self.config
    }
}

/// Configuration for request/response compression.
#[derive(Debug, Clone)]
pub struct CompressionConfig {
    /// Whether compression is enabled.
    pub enabled: bool,
    /// Whether to compress request bodies.
    pub compress_requests: bool,
    /// Accept compressed responses.
    pub accept_compressed: bool,
    /// Minimum body size to compress (bytes).
    pub min_size: usize,
}

impl Default for CompressionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            compress_requests: false, // Generally not worth it for small API payloads
            accept_compressed: true,  // Always accept compressed responses
            min_size: 1024,           // Only compress bodies > 1KB
        }
    }
}

impl CompressionConfig {
    /// Disable all compression.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            compress_requests: false,
            accept_compressed: false,
            min_size: 0,
        }
    }

    /// Full compression (both requests and responses).
    pub fn full() -> Self {
        Self {
            enabled: true,
            compress_requests: true,
            accept_compressed: true,
            min_size: 512,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = ClientConfig::default();
        assert!(config.retry.is_some());
        assert!(config.compression.enabled);
        assert_eq!(config.timeout, Duration::from_secs(30));
        assert!(config.user_agent.contains("busbar-sf-api"));
        assert_eq!(config.max_response_bytes, 256 * 1024 * 1024);
    }

    #[test]
    fn test_builder() {
        let config = ClientConfig::builder()
            .with_timeout(Duration::from_secs(60))
            .without_retry()
            .with_compression(false)
            .with_user_agent("custom-agent/1.0")
            .with_max_response_bytes(1 << 30)
            .build();

        assert_eq!(config.max_response_bytes, 1 << 30);
        assert!(config.retry.is_none());
        assert!(!config.compression.enabled);
        assert_eq!(config.timeout, Duration::from_secs(60));
        assert_eq!(config.user_agent, "custom-agent/1.0");
    }

    #[test]
    fn test_compression_config() {
        let disabled = CompressionConfig::disabled();
        assert!(!disabled.enabled);
        assert!(!disabled.compress_requests);
        assert!(!disabled.accept_compressed);

        let full = CompressionConfig::full();
        assert!(full.enabled);
        assert!(full.compress_requests);
        assert!(full.accept_compressed);
    }
}
