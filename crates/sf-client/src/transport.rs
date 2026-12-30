//! The transport that sends requests: a [`tower::Service`] over [`http`] types.
//!
//! [`SfHttpClient`](crate::SfHttpClient) builds an [`HttpRequest`], hands it to
//! an [`HttpService`], and wraps the [`HttpResponse`] that comes back. The body
//! of a response is a [`ResponseBody`]: whole, or read as it arrives. The
//! default implementation is [`ReqwestService`] (cargo feature `reqwest`); any
//! other service can be supplied with
//! [`SfHttpClient::with_service`](crate::SfHttpClient::with_service).

use crate::authorize::AuthorizeError;
use crate::error::{Error, ErrorKind};
use crate::response_body::ResponseBody;

/// An HTTP request with a fully buffered body.
pub type HttpRequest = http::Request<bytes::Bytes>;

/// An HTTP response, with a fully buffered body unless `B` names another.
///
/// `HttpResponse<ResponseBody>` is a response whose body may be read as it arrives.
pub type HttpResponse<B = bytes::Bytes> = http::Response<B>;

/// The boxed error type a transport service returns.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// A cloneable, type-erased transport service.
pub type HttpService =
    tower::util::BoxCloneSyncService<HttpRequest, HttpResponse<ResponseBody>, BoxError>;

/// The mark, in the extensions of an [`HttpRequest`], that the response body is read as it
/// arrives.
///
/// [`SfHttpClient::execute_streamed`](crate::SfHttpClient::execute_streamed) sets it. For a
/// request that carries it, a transport service:
///
/// - returns as soon as it has the status and the headers, with a body made by
///   [`ResponseBody::from_stream`];
/// - puts no limit on the length of the body or on the time the whole of it takes. The client
///   stops an answer that has not begun after
///   [`ClientConfig::timeout`](crate::ClientConfig::timeout) and a body that is silent for
///   [`ClientConfig::body_idle_timeout`](crate::ClientConfig::body_idle_timeout).
///
/// A service that ignores the mark and returns a whole body still answers the request; its body
/// is then as long in memory as the service made it, and has `ClientConfig::timeout` to arrive.
/// [`ReqwestService`] follows the mark.
///
/// A service may answer a request without the mark with a body made by
/// [`ResponseBody::from_stream`] too. The client collects that body, up to
/// [`ClientConfig::max_response_bytes`](crate::ClientConfig::max_response_bytes), and stops it
/// when it is silent for `ClientConfig::body_idle_timeout`.
///
/// # Examples
///
/// A service that keeps small bodies whole and hands over a marked one as it arrives:
///
/// ```
/// use busbar_sf_client::{BoxError, HttpRequest, HttpResponse, ResponseBody, StreamedBody};
/// use bytes::Bytes;
/// use futures::stream;
///
/// async fn answer(request: HttpRequest) -> Result<HttpResponse<ResponseBody>, BoxError> {
///     let chunks = [Bytes::from_static(b"\"Id\"\n"), Bytes::from_static(b"\"example\"\n")];
///     let body = if request.extensions().get::<StreamedBody>().is_some() {
///         ResponseBody::from_stream(stream::iter(chunks.map(Ok::<_, BoxError>)))
///     } else {
///         ResponseBody::from(Bytes::from(chunks.concat()))
///     };
///     Ok(http::Response::new(body))
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StreamedBody;

/// The error a transport service returns when it stops reading a response
/// body that is longer than its limit.
///
/// [`SfHttpClient`](crate::SfHttpClient) returns it as
/// [`ErrorKind::ResponseTooLarge`], which is not retried. It holds the limit
/// and none of the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the response body exceeds {limit} bytes")]
pub struct BodyLimitExceeded {
    limit: usize,
}

impl BodyLimitExceeded {
    /// Creates the error for a body longer than `limit` bytes.
    pub fn new(limit: usize) -> Self {
        Self { limit }
    }

    /// Returns the limit the body exceeded, in bytes.
    pub fn limit(&self) -> usize {
        self.limit
    }
}

/// Maps an error returned by a transport service to an [`Error`].
///
/// - A boxed [`Error`] of this crate, as a [`ResponseBody`] gives, is returned
///   as it is.
/// - A boxed [`AuthorizeError`], from [`Authorize`](crate::Authorize) or from
///   a service that refuses a request whose [`Placement`](crate::Placement)
///   no service applied, maps to [`ErrorKind::RequestRefused`], which is not
///   retryable, because the request was refused before it was sent and
///   sending it again is refused the same way. The `AuthorizeError` is the
///   error's `source()`.
/// - A boxed [`BodyLimitExceeded`] maps to [`ErrorKind::ResponseTooLarge`],
///   which is not retryable, with the `BodyLimitExceeded` as its `source()`.
/// - A boxed `reqwest::Error` maps exactly as `From<reqwest::Error>` does
///   (when the `reqwest` feature is enabled).
/// - Any other error maps to [`ErrorKind::Connection`], which is retryable.
pub(crate) fn transport_error(err: BoxError) -> Error {
    let err = match err.downcast::<Error>() {
        Ok(err) => return *err,
        Err(err) => err,
    };
    let err = match err.downcast::<AuthorizeError>() {
        Ok(refusal) => {
            return Error {
                kind: ErrorKind::RequestRefused(refusal.to_string()),
                source: Some(refusal),
                sends: None,
            };
        }
        Err(err) => err,
    };
    let err = match err.downcast::<BodyLimitExceeded>() {
        Ok(exceeded) => {
            return Error {
                kind: ErrorKind::ResponseTooLarge {
                    limit: exceeded.limit(),
                },
                source: Some(exceeded),
                sends: None,
            };
        }
        Err(err) => err,
    };

    #[cfg(feature = "reqwest")]
    let err = match err.downcast::<reqwest::Error>() {
        Ok(err) => return Error::from(*err),
        Err(err) => err,
    };

    let message = err.to_string();
    Error {
        kind: ErrorKind::Connection(message),
        source: Some(err),
        sends: None,
    }
}

#[cfg(feature = "reqwest")]
pub use self::reqwest_service::ReqwestService;

#[cfg(feature = "reqwest")]
mod reqwest_service {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;

    use futures::stream;

    use super::{
        BodyLimitExceeded, BoxError, HttpRequest, HttpResponse, ResponseBody, StreamedBody,
    };
    use crate::authorize::{AuthorizeError, Placement};
    use crate::config::ClientConfig;
    use crate::error::{Error, ErrorKind, Result};

    /// The most redirects [`ReqwestService::new`] follows for one request.
    const MAX_REDIRECTS: usize = 10;

    /// A transport service backed by a `reqwest::Client`.
    ///
    /// Each call converts the request to a reqwest request, sends it, and
    /// buffers the whole response body, keeping the status, version and headers.
    ///
    /// The body of a request marked [`StreamedBody`](crate::StreamedBody) is not buffered: the
    /// response is returned with its body still to arrive, without the limit below and without
    /// the request timeout of the reqwest client.
    ///
    /// The body is read up to the service's limit, which is
    /// [`ClientConfig::max_response_bytes`] for a service built from a
    /// [`ClientConfig`]. A response whose known length exceeds the limit is
    /// refused before its body is read, and a body of unknown or understated
    /// length is refused once the bytes received exceed the limit, so no more
    /// than the limit plus one chunk is read. The refusal is a boxed
    /// [`BodyLimitExceeded`], which [`SfHttpClient`](crate::SfHttpClient)
    /// returns as the non-retryable [`ErrorKind::ResponseTooLarge`].
    ///
    /// A request that still carries a [`Placement`] in its extensions asked
    /// for a credential that no service, such as
    /// [`Authorize`](crate::Authorize), applied. It is refused before any
    /// network I/O with a boxed [`AuthorizeError::PlacementNotApplied`], which
    /// [`SfHttpClient`](crate::SfHttpClient) returns as the non-retryable
    /// [`ErrorKind::RequestRefused`]. Every other error is a boxed
    /// `reqwest::Error`.
    #[derive(Debug, Clone)]
    pub struct ReqwestService {
        client: reqwest::Client,
        max_response_bytes: usize,
    }

    impl ReqwestService {
        /// Builds the reqwest client from the timeouts, pool settings, user
        /// agent and compression settings of `config`, and reads each
        /// response body up to `config.max_response_bytes`.
        ///
        /// The client follows a redirect only to the scheme, host and port of
        /// the request it answers, so a request body or header that carries a
        /// credential is never sent to another origin. A redirect to another
        /// origin is returned as the response.
        pub fn new(config: &ClientConfig) -> Result<Self> {
            Self::build(config, same_origin_redirects())
        }

        /// Builds the reqwest client as [`new`](Self::new) does, except that it
        /// follows no redirect: every redirect is returned as the response.
        ///
        /// With this service, each request a caller sends is the only request
        /// that reaches the network.
        pub fn without_redirects(config: &ClientConfig) -> Result<Self> {
            Self::build(config, reqwest::redirect::Policy::none())
        }

        fn build(config: &ClientConfig, redirects: reqwest::redirect::Policy) -> Result<Self> {
            let mut builder = reqwest::Client::builder()
                .timeout(config.timeout)
                .connect_timeout(config.connect_timeout)
                .pool_idle_timeout(config.pool_idle_timeout)
                .pool_max_idle_per_host(config.pool_max_idle_per_host)
                .user_agent(&config.user_agent)
                .redirect(redirects);

            if config.compression.accept_compressed {
                builder = builder.gzip(true).deflate(true);
            } else {
                builder = builder.gzip(false).deflate(false);
            }

            let client = builder
                .build()
                .map_err(|e| Error::with_source(ErrorKind::Config(e.to_string()), e))?;

            Ok(Self {
                client,
                max_response_bytes: config.max_response_bytes,
            })
        }

        /// Builds the reqwest client from a caller-configured
        /// `reqwest::ClientBuilder`, such as one with a proxy, root
        /// certificates or a connector of the caller's choice.
        ///
        /// The service sets the redirect policy of `builder` to the one
        /// [`new`](Self::new) uses, replacing any policy the caller set: a
        /// redirect is followed only to the scheme, host and port of the
        /// request it answers, so a request body or header that carries a
        /// credential is never sent to another origin.
        ///
        /// Each response body is read up to
        /// [`ClientConfig::DEFAULT_MAX_RESPONSE_BYTES`];
        /// [`with_max_response_bytes`](Self::with_max_response_bytes) sets
        /// another limit.
        ///
        /// # Errors
        ///
        /// Returns [`ErrorKind::Config`] when reqwest cannot build the client.
        pub fn from_builder(builder: reqwest::ClientBuilder) -> Result<Self> {
            let client = builder
                .redirect(same_origin_redirects())
                .build()
                .map_err(|e| Error::with_source(ErrorKind::Config(e.to_string()), e))?;
            Ok(Self {
                client,
                max_response_bytes: ClientConfig::DEFAULT_MAX_RESPONSE_BYTES,
            })
        }

        /// Reads each response body up to `limit` bytes.
        ///
        /// An [`SfHttpClient`](crate::SfHttpClient) also refuses a body longer
        /// than its own [`ClientConfig::max_response_bytes`], so the smaller
        /// of the two limits applies.
        #[must_use]
        pub fn with_max_response_bytes(mut self, limit: usize) -> Self {
            self.max_response_bytes = limit;
            self
        }
    }

    /// Reads the body of `response`, refusing it with [`BodyLimitExceeded`]
    /// once it is known to be longer than `limit` bytes.
    async fn read_body(
        mut response: reqwest::Response,
        limit: usize,
    ) -> std::result::Result<bytes::Bytes, BoxError> {
        // `content_length` is the exact length of the body as it will be
        // delivered: none when it is decoded from a `Content-Encoding`, zero
        // for a response that has no body, such as the answer to a HEAD.
        let known = response.content_length();
        if known.is_some_and(|len| !usize::try_from(len).is_ok_and(|len| len <= limit)) {
            return Err(BodyLimitExceeded::new(limit).into());
        }
        let capacity = known.and_then(|len| usize::try_from(len).ok()).unwrap_or(0);
        let mut body = bytes::BytesMut::with_capacity(capacity);
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > limit.saturating_sub(body.len()) {
                return Err(BodyLimitExceeded::new(limit).into());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body.freeze())
    }

    /// Returns the body of `response`, each chunk read when it is asked for.
    fn arriving_body(response: reqwest::Response) -> ResponseBody {
        ResponseBody::from_stream(stream::try_unfold(response, |mut response| async move {
            let chunk = response.chunk().await.map_err(lost_connection)?;
            Ok::<_, Error>(chunk.map(|chunk| (chunk, response)))
        }))
    }

    /// Returns the error of an answer that is read as it arrives, or of its request.
    ///
    /// An answer that stopped part-way is a failed connection, which reqwest states as an error
    /// of the request, of the body or of its decoding.
    fn lost_connection(error: reqwest::Error) -> Error {
        let is_lost = error.is_request() || error.is_body() || error.is_decode();
        if is_lost && !error.is_timeout() {
            Error::with_source(ErrorKind::Connection(error.to_string()), error)
        } else {
            Error::from(error)
        }
    }

    /// Follows a redirect to the origin of the request it answers, at most
    /// [`MAX_REDIRECTS`] times, and stops at any other redirect.
    fn same_origin_redirects() -> reqwest::redirect::Policy {
        reqwest::redirect::Policy::custom(|attempt| {
            let same_origin = attempt
                .previous()
                .last()
                .is_some_and(|from| from.origin() == attempt.url().origin());
            if same_origin && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                attempt.stop()
            }
        })
    }

    impl tower::Service<HttpRequest> for ReqwestService {
        type Response = HttpResponse<ResponseBody>;
        type Error = BoxError;
        type Future =
            Pin<Box<dyn Future<Output = std::result::Result<Self::Response, Self::Error>> + Send>>;

        fn poll_ready(
            &mut self,
            _cx: &mut Context<'_>,
        ) -> Poll<std::result::Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: HttpRequest) -> Self::Future {
            if request.extensions().get::<Placement>().is_some() {
                return Box::pin(std::future::ready(Err(BoxError::from(
                    AuthorizeError::PlacementNotApplied,
                ))));
            }
            let client = self.client.clone();
            let limit = self.max_response_bytes;
            let is_streamed = request.extensions().get::<StreamedBody>().is_some();
            Box::pin(async move {
                let mut request = reqwest::Request::try_from(request)?;
                if is_streamed {
                    // The client's own timeout would also end a long body.
                    *request.timeout_mut() = Some(Duration::MAX);
                }
                let sent = client.execute(request).await;
                let response = if is_streamed {
                    sent.map_err(lost_connection)?
                } else {
                    sent?
                };

                let status = response.status();
                let version = response.version();
                let headers = response.headers().clone();
                let body = if is_streamed {
                    arriving_body(response)
                } else {
                    ResponseBody::from(read_body(response, limit).await?)
                };

                let mut out = http::Response::new(body);
                *out.status_mut() = status;
                *out.version_mut() = version;
                *out.headers_mut() = headers;
                Ok(out)
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use tower::{Service, ServiceExt};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        /// Mounts a `POST /start` on `server` that redirects, keeping the
        /// method and body, to `location`.
        async fn redirect_from_start(server: &MockServer, location: &str) {
            Mock::given(method("POST"))
                .and(path("/start"))
                .respond_with(ResponseTemplate::new(307).insert_header("Location", location))
                .mount(server)
                .await;
        }

        /// Mounts a `POST /end` on `server` that answers 200.
        async fn end_at(server: &MockServer) {
            Mock::given(method("POST"))
                .and(path("/end"))
                .respond_with(ResponseTemplate::new(200))
                .mount(server)
                .await;
        }

        async fn post_start(mut service: ReqwestService, server: &MockServer) -> http::StatusCode {
            let request = http::Request::builder()
                .method("POST")
                .uri(format!("{}/start", server.uri()))
                .body(bytes::Bytes::from_static(b"credential"))
                .unwrap();
            let response = service.ready().await.unwrap().call(request).await.unwrap();
            response.status()
        }

        #[tokio::test]
        async fn a_redirect_to_another_origin_is_not_followed() {
            let first = MockServer::start().await;
            let other = MockServer::start().await;
            redirect_from_start(&first, &format!("{}/end", other.uri())).await;
            end_at(&other).await;

            let service = ReqwestService::new(&ClientConfig::default()).unwrap();
            let status = post_start(service, &first).await;

            assert_eq!(status, http::StatusCode::TEMPORARY_REDIRECT);
            assert!(other.received_requests().await.unwrap().is_empty());
        }

        #[tokio::test]
        async fn a_redirect_to_the_same_origin_is_followed() {
            let server = MockServer::start().await;
            redirect_from_start(&server, "/end").await;
            end_at(&server).await;

            let service = ReqwestService::new(&ClientConfig::default()).unwrap();
            let status = post_start(service, &server).await;

            assert_eq!(status, http::StatusCode::OK);
            assert_eq!(server.received_requests().await.unwrap().len(), 2);
        }

        #[tokio::test]
        async fn without_redirects_follows_no_redirect() {
            let server = MockServer::start().await;
            redirect_from_start(&server, "/end").await;
            end_at(&server).await;

            let service = ReqwestService::without_redirects(&ClientConfig::default()).unwrap();
            let status = post_start(service, &server).await;

            assert_eq!(status, http::StatusCode::TEMPORARY_REDIRECT);
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }

        #[tokio::test]
        async fn from_builder_overrides_a_following_redirect_policy() {
            let first = MockServer::start().await;
            let other = MockServer::start().await;
            redirect_from_start(&first, &format!("{}/end", other.uri())).await;
            end_at(&other).await;

            let service = ReqwestService::from_builder(
                reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(10)),
            )
            .unwrap();
            let status = post_start(service, &first).await;

            assert_eq!(status, http::StatusCode::TEMPORARY_REDIRECT);
            assert!(other.received_requests().await.unwrap().is_empty());
        }

        #[tokio::test]
        async fn a_soap_session_id_is_not_delivered_to_another_origin_by_a_redirect() {
            let first = MockServer::start().await;
            let other = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/services/Soap/m/68.0"))
                .respond_with(
                    ResponseTemplate::new(307)
                        .insert_header("Location", format!("{}/end", other.uri()).as_str()),
                )
                .mount(&first)
                .await;
            end_at(&other).await;

            let reqwest = ReqwestService::from_builder(
                reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(10)),
            )
            .unwrap();
            let service = crate::Authorize::new(
                reqwest,
                crate::AccessToken::new("soap-secret"),
                &first.uri(),
            )
            .unwrap();
            let client = crate::SfHttpClient::with_service(service, ClientConfig::default());

            let err = client
                .send(
                    client
                        .post(format!("{}/services/Soap/m/68.0", first.uri()))
                        .text(
                            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>"#,
                        )
                        .credential(Placement::SoapSessionHeader(crate::SoapApi::Metadata)),
                )
                .await
                .expect_err("the redirect is returned, not followed");

            assert!(
                matches!(err.kind, ErrorKind::Http { status: 307, .. }),
                "{err:?}"
            );
            let sent = first.received_requests().await.unwrap();
            assert_eq!(sent.len(), 1);
            assert!(String::from_utf8_lossy(&sent[0].body).contains("soap-secret"));
            assert!(other.received_requests().await.unwrap().is_empty());
        }

        /// A configuration that retries up to three times, quickly.
        fn retrying() -> ClientConfig {
            ClientConfig::builder()
                .with_retry(
                    crate::RetryConfig::default()
                        .with_max_attempts(3)
                        .with_initial_delay(std::time::Duration::from_millis(10)),
                )
                .build()
        }

        /// The response limit of the body-limit tests.
        const LIMIT: usize = 1024;

        /// A client over a `ReqwestService` that retries and holds at most
        /// [`LIMIT`] bytes of a body.
        fn capped() -> crate::SfHttpClient {
            let config = ClientConfig {
                max_response_bytes: LIMIT,
                ..retrying()
            };
            crate::SfHttpClient::new(config).unwrap()
        }

        /// Mounts a `GET /body` on `server` that answers 200 with `body`.
        async fn body_at(server: &MockServer, body: Vec<u8>) {
            Mock::given(method("GET"))
                .and(path("/body"))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
                .mount(server)
                .await;
        }

        fn assert_too_large(err: &Error) {
            assert!(
                matches!(err.kind, ErrorKind::ResponseTooLarge { limit: LIMIT }),
                "{err:?}"
            );
            assert!(!err.is_retryable());
            let rendered = format!("{err} {err:?}");
            assert!(!rendered.contains("ZZZZ"), "{rendered}");
        }

        #[tokio::test]
        async fn a_body_one_byte_over_the_limit_is_refused_once() {
            let server = MockServer::start().await;
            body_at(&server, vec![b'Z'; LIMIT + 1]).await;
            let client = capped();

            let err = client
                .send(client.get(format!("{}/body", server.uri())))
                .await
                .expect_err("the body exceeds the limit");

            assert_too_large(&err);
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }

        #[tokio::test]
        async fn a_body_exactly_at_the_limit_is_returned() {
            let server = MockServer::start().await;
            body_at(&server, vec![b'Z'; LIMIT]).await;
            let client = capped();

            let response = client
                .send(client.get(format!("{}/body", server.uri())))
                .await
                .unwrap();

            assert_eq!(response.bytes().await.unwrap().len(), LIMIT);
        }

        /// Serves every connection a chunked 200 response with no
        /// `Content-Length` that sends 512-byte chunks until the client stops
        /// reading, and returns the base URL and the number of connections.
        async fn endless_chunked_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>)
        {
            use std::sync::atomic::{AtomicUsize, Ordering};
            use std::sync::Arc;
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let connections = Arc::new(AtomicUsize::new(0));
            let counter = connections.clone();
            tokio::spawn(async move {
                while let Ok((mut socket, _)) = listener.accept().await {
                    counter.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let mut request = Vec::new();
                        let mut buf = [0u8; 1024];
                        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                            match socket.read(&mut buf).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => request.extend_from_slice(&buf[..n]),
                            }
                        }
                        let head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
                        if socket.write_all(head).await.is_err() {
                            return;
                        }
                        let mut chunk = b"200\r\n".to_vec();
                        chunk.extend_from_slice(&[b'Z'; 512]);
                        chunk.extend_from_slice(b"\r\n");
                        while socket.write_all(&chunk).await.is_ok() {}
                    });
                }
            });
            (format!("http://{address}"), connections)
        }

        #[tokio::test]
        async fn an_endless_chunked_body_without_a_length_is_refused_once() {
            let (base, connections) = endless_chunked_server().await;
            let client = capped();

            let err = client
                .send(client.get(format!("{base}/body")))
                .await
                .expect_err("the body exceeds the limit");

            assert_too_large(&err);
            assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1);
        }

        #[tokio::test]
        async fn from_builder_reads_up_to_the_limit_it_is_given() {
            let server = MockServer::start().await;
            body_at(&server, vec![b'Z'; LIMIT + 1]).await;
            let service = ReqwestService::from_builder(reqwest::Client::builder())
                .unwrap()
                .with_max_response_bytes(LIMIT);
            let client = crate::SfHttpClient::with_service(service, retrying());

            let err = client
                .send(client.get(format!("{}/body", server.uri())))
                .await
                .expect_err("the body exceeds the service's limit");

            assert_too_large(&err);
            assert!(err
                .source
                .as_deref()
                .is_some_and(|source| source.is::<BodyLimitExceeded>()));
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }

        #[tokio::test]
        async fn a_placement_no_service_applied_is_refused_and_never_sent() {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200))
                .mount(&server)
                .await;
            let client = crate::SfHttpClient::new(retrying()).unwrap();

            let err = client
                .send(
                    client
                        .get(format!("{}/services/data", server.uri()))
                        .credential(Placement::BearerHeader),
                )
                .await
                .expect_err("no service applies the credential");

            assert!(server.received_requests().await.unwrap().is_empty());
            assert!(matches!(err.kind, ErrorKind::RequestRefused(_)), "{err:?}");
            assert!(!err.is_retryable());
            let refusal = err
                .source
                .as_deref()
                .and_then(|source| source.downcast_ref::<AuthorizeError>());
            assert_eq!(refusal, Some(&AuthorizeError::PlacementNotApplied));
        }

        #[tokio::test]
        async fn a_placement_authorize_applied_is_sent_once_with_the_header() {
            use std::sync::{Arc, Mutex};

            use wiremock::matchers::header;

            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(header("Authorization", "Bearer tok-1"))
                .respond_with(ResponseTemplate::new(200))
                .expect(1)
                .mount(&server)
                .await;
            let placements: Arc<Mutex<Vec<Option<Placement>>>> = Arc::default();
            let seen = placements.clone();
            let reqwest = ReqwestService::new(&ClientConfig::default()).unwrap();
            let inner = tower::service_fn(move |request: HttpRequest| {
                seen.lock()
                    .unwrap()
                    .push(request.extensions().get::<Placement>().copied());
                reqwest.clone().oneshot(request)
            });
            let service =
                crate::Authorize::new(inner, crate::AccessToken::new("tok-1"), &server.uri())
                    .unwrap();
            let client = crate::SfHttpClient::with_service(service, retrying());

            let response = client
                .send(
                    client
                        .get(format!("{}/services/data", server.uri()))
                        .credential(Placement::BearerHeader),
                )
                .await
                .unwrap();

            assert!(response.is_success());
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
            assert_eq!(*placements.lock().unwrap(), [None]);
        }
    }
}

#[cfg(test)]
mod transport_error_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::{AccessToken, Authorize, ClientConfig, Placement, SfHttpClient};

    const INSTANCE: &str = "https://example.my.salesforce.com";

    /// A client with retry on, over an `Authorize` layer, and the number of
    /// requests that reached the service inside it.
    fn client_with_counter() -> (SfHttpClient, Arc<AtomicUsize>) {
        let sent = Arc::new(AtomicUsize::new(0));
        let counter = sent.clone();
        let inner = tower::service_fn(move |_request: HttpRequest| {
            counter.fetch_add(1, Ordering::SeqCst);
            async {
                Ok::<_, BoxError>(
                    http::Response::builder()
                        .status(200)
                        .body(bytes::Bytes::new())
                        .expect("a status and an empty body make a response"),
                )
            }
        });
        let service = Authorize::new(inner, AccessToken::new("secret-token"), INSTANCE)
            .expect("the instance URL has an origin");
        let client = SfHttpClient::with_service(service, ClientConfig::default());
        (client, sent)
    }

    fn refusal_of(err: &Error) -> &AuthorizeError {
        err.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<AuthorizeError>())
            .expect("the source is the AuthorizeError")
    }

    #[tokio::test]
    async fn a_request_to_another_origin_is_refused_once_and_never_sent() {
        let (client, sent) = client_with_counter();

        let err = client
            .send(
                client
                    .get("https://other.example.com/services/data")
                    .credential(Placement::BearerHeader),
            )
            .await
            .expect_err("the request is for another origin");

        assert_eq!(sent.load(Ordering::SeqCst), 0);
        assert!(matches!(err.kind, ErrorKind::RequestRefused(_)), "{err:?}");
        assert!(!err.is_retryable());
        assert!(matches!(refusal_of(&err), AuthorizeError::OriginMismatch));
        assert!(!err.to_string().contains("secret-token"));
    }

    #[tokio::test]
    async fn a_request_with_an_authorization_header_is_refused_and_never_sent() {
        let (client, sent) = client_with_counter();

        let err = client
            .send(
                client
                    .get(format!("{INSTANCE}/services/data"))
                    .header("Authorization", "Bearer other")
                    .credential(Placement::BearerHeader),
            )
            .await
            .expect_err("the request already has an Authorization header");

        assert_eq!(sent.load(Ordering::SeqCst), 0);
        assert!(matches!(err.kind, ErrorKind::RequestRefused(_)), "{err:?}");
        assert!(!err.is_retryable());
        assert!(matches!(
            refusal_of(&err),
            AuthorizeError::AuthorizationPresent
        ));
    }

    #[test]
    fn another_boxed_error_is_a_retryable_connection_failure() {
        let err = transport_error(BoxError::from("the pipe broke"));

        assert!(matches!(&err.kind, ErrorKind::Connection(m) if m == "the pipe broke"));
        assert!(err.is_retryable());
    }
}
