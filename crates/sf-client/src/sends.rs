//! [`Sends`].

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// The sends of one request, in the extensions of its [`HttpRequest`](crate::HttpRequest).
///
/// The client puts it there and counts one send each time it gives the request to the transport
/// service, its repeats included. A layer of that service that sends a request again itself, as one
/// that renews a session after HTTP 401 does, adds each of its own sends with
/// [`add_one`](Self::add_one). [`Response::sends`](crate::Response::sends) and
/// [`Error::sends`](crate::Error::sends) return the sum.
///
/// The client takes one send back when the service ends with an
/// [`AuthorizeError`](crate::AuthorizeError), as the last send counted was refused before it was
/// sent. So a layer calls [`add_one`](Self::add_one) before a further send is authorized, and before
/// it returns an `AuthorizeError` of its own once the org has answered a send, as when the renewed
/// token cannot be used. Without that call the answered send is the one taken back.
///
/// A clone counts for the same request, and so does the one in a clone of the `HttpRequest`. The
/// count outlasts an attempt that ends without an answer, so the sends of a layer are not lost when
/// the client stops waiting for it.
///
/// # Examples
///
/// A service that sends a request once more when its connection is lost:
///
/// ```
/// use busbar_sf_client::{BoxError, HttpRequest, HttpResponse, HttpService, ResponseBody, Sends};
/// use tower::ServiceExt;
///
/// async fn send_twice(
///     inner: HttpService,
///     request: HttpRequest,
/// ) -> Result<HttpResponse<ResponseBody>, BoxError> {
///     let sends = request.extensions().get::<Sends>().cloned();
///     match inner.clone().oneshot(request.clone()).await {
///         Ok(response) => Ok(response),
///         Err(_) => {
///             if let Some(sends) = sends {
///                 sends.add_one();
///             }
///             inner.oneshot(request).await
///         }
///     }
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Sends(
    /// The sends counted so far, shared by the clones.
    Arc<AtomicU32>,
);

impl Sends {
    /// Counts one send more.
    ///
    /// A layer calls it before each send it makes after its first, and before that send is
    /// authorized: a send refused with an [`AuthorizeError`](crate::AuthorizeError) is taken back.
    /// The first is the one the client has counted.
    pub fn add_one(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns the count of a request that is not sent yet.
    pub(crate) fn none() -> Self {
        Self(Arc::default())
    }

    /// Takes back the last send, which was refused before it was sent.
    pub(crate) fn remove_one(&self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }

    /// Returns the sends counted so far.
    pub(crate) fn count(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
}
