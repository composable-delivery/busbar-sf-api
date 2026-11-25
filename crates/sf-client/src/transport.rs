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

        /// Wraps an existing `reqwest::Client`, whose own redirect policy
        /// applies.
        pub fn from_client(client: reqwest::Client) -> Self {
            Self { client }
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
    }
}
