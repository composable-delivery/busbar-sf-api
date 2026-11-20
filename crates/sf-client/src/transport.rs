//! The transport that sends requests: a [`tower::Service`] over [`http`] types.
//!
//! [`SfHttpClient`](crate::SfHttpClient) builds an [`HttpRequest`], hands it to
//! an [`HttpService`], and wraps the [`HttpResponse`] that comes back. The
//! default implementation is [`ReqwestService`] (cargo feature `reqwest`); any
//! other service can be supplied with
//! [`SfHttpClient::with_service`](crate::SfHttpClient::with_service).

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
/// A boxed `reqwest::Error` maps exactly as `From<reqwest::Error>` does
/// (when the `reqwest` feature is enabled); any other error maps to
/// [`ErrorKind::Connection`].
pub(crate) fn transport_error(err: BoxError) -> Error {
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

    use super::{HttpRequest, HttpResponse};
    use crate::config::ClientConfig;
    use crate::error::{Error, ErrorKind, Result};

    /// A transport service backed by a `reqwest::Client`.
    ///
    /// Each call converts the request to a reqwest request, sends it, and
    /// buffers the whole response body, keeping the status, version and headers.
    #[derive(Debug, Clone)]
    pub struct ReqwestService {
        client: reqwest::Client,
    }

    impl ReqwestService {
        /// Builds the reqwest client from the timeouts, pool settings, user
        /// agent and compression settings of `config`.
        pub fn new(config: &ClientConfig) -> Result<Self> {
            let mut builder = reqwest::Client::builder()
                .timeout(config.timeout)
                .connect_timeout(config.connect_timeout)
                .pool_idle_timeout(config.pool_idle_timeout)
                .pool_max_idle_per_host(config.pool_max_idle_per_host)
                .user_agent(&config.user_agent);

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

        /// Wraps an existing `reqwest::Client`.
        pub fn from_client(client: reqwest::Client) -> Self {
            Self { client }
        }
    }

    impl tower::Service<HttpRequest> for ReqwestService {
        type Response = HttpResponse;
        type Error = reqwest::Error;
        type Future =
            Pin<Box<dyn Future<Output = std::result::Result<HttpResponse, reqwest::Error>> + Send>>;

        fn poll_ready(
            &mut self,
            _cx: &mut Context<'_>,
        ) -> Poll<std::result::Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: HttpRequest) -> Self::Future {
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
}
