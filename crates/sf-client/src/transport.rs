//! The transport that sends requests: a [`tower::Service`] over [`http`] types.
//!
//! [`SfHttpClient`](crate::SfHttpClient) builds an [`HttpRequest`], hands it to
//! an [`HttpService`], and wraps the [`HttpResponse`] that comes back. The
//! default implementation is [`ReqwestService`] (cargo feature `reqwest`); any
//! other service can be supplied with
//! [`SfHttpClient::with_service`](crate::SfHttpClient::with_service).

use crate::authorize::AuthorizeError;
use crate::error::{Error, ErrorKind};

/// An HTTP request with a fully buffered body.
pub type HttpRequest = http::Request<bytes::Bytes>;

/// An HTTP response with a fully buffered body.
pub type HttpResponse = http::Response<bytes::Bytes>;

/// The boxed error type a transport service returns.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// A cloneable, type-erased transport service.
pub type HttpService = tower::util::BoxCloneSyncService<HttpRequest, HttpResponse, BoxError>;

/// Maps an error returned by a transport service to an [`Error`].
///
/// - A boxed [`AuthorizeError`], from [`Authorize`](crate::Authorize) or from
///   a service that refuses a request whose [`Placement`](crate::Placement)
///   no service applied, maps to [`ErrorKind::RequestRefused`], which is not
///   retryable, because the request was refused before it was sent and
///   sending it again is refused the same way. The `AuthorizeError` is the
///   error's `source()`.
/// - A boxed `reqwest::Error` maps exactly as `From<reqwest::Error>` does
///   (when the `reqwest` feature is enabled).
/// - Any other error maps to [`ErrorKind::Connection`], which is retryable.
pub(crate) fn transport_error(err: BoxError) -> Error {
    let err = match err.downcast::<AuthorizeError>() {
        Ok(refusal) => {
            return Error {
                kind: ErrorKind::RequestRefused(refusal.to_string()),
                source: Some(refusal),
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
    }
}

#[cfg(feature = "reqwest")]
pub use self::reqwest_service::ReqwestService;

#[cfg(feature = "reqwest")]
mod reqwest_service {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use super::{BoxError, HttpRequest, HttpResponse};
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
    }

    impl ReqwestService {
        /// Builds the reqwest client from the timeouts, pool settings, user
        /// agent and compression settings of `config`.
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

            Ok(Self { client })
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
        /// # Errors
        ///
        /// Returns [`ErrorKind::Config`] when reqwest cannot build the client.
        pub fn from_builder(builder: reqwest::ClientBuilder) -> Result<Self> {
            let client = builder
                .redirect(same_origin_redirects())
                .build()
                .map_err(|e| Error::with_source(ErrorKind::Config(e.to_string()), e))?;
            Ok(Self { client })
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
        type Response = HttpResponse;
        type Error = BoxError;
        type Future =
            Pin<Box<dyn Future<Output = std::result::Result<HttpResponse, BoxError>> + Send>>;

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
            Box::pin(async move {
                let request = reqwest::Request::try_from(request)?;
                let response = client.execute(request).await?;

                let status = response.status();
                let version = response.version();
                let headers = response.headers().clone();
                let body = response.bytes().await?;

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
                        .text(format!(
                            "{}<soap:Body/></soap:Envelope>",
                            crate::authorize::SOAP_ENVELOPE_OPEN
                        ))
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
