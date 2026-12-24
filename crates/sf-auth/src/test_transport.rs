//! A recording transport for unit tests: no network, one canned reply.

use std::sync::{Arc, Mutex};

use busbar_sf_client::{BoxError, ClientConfig, HttpRequest, HttpService, SfHttpClient};

/// The requests a [`recording`] service has received.
pub(crate) type Seen = Arc<Mutex<Vec<HttpRequest>>>;

/// A service that records each request and answers with `status` and `body`.
pub(crate) fn recording(status: u16, body: &'static str) -> (HttpService, Seen) {
    let seen = Seen::default();
    let sink = seen.clone();
    let service = tower::service_fn(move |request: HttpRequest| {
        let sink = sink.clone();
        async move {
            sink.lock().unwrap().push(request);
            Ok::<_, BoxError>(
                http::Response::builder()
                    .status(status)
                    .body(bytes::Bytes::from_static(body.as_bytes()))
                    .unwrap(),
            )
        }
    });
    (HttpService::new(service), seen)
}

/// A client that sends through `service`.
pub(crate) fn client_over(service: HttpService) -> SfHttpClient {
    SfHttpClient::with_service(service, ClientConfig::default())
}

/// The form fields of a recorded request body.
pub(crate) fn form_fields(request: &HttpRequest) -> Vec<(String, String)> {
    serde_urlencoded::from_bytes(request.body()).unwrap()
}

/// A service that records each request and answers the first with the first
/// of `replies`, the second with the second, and every later one with the
/// last.
pub(crate) fn sequence(replies: Vec<(u16, &'static str)>) -> (HttpService, Seen) {
    let seen = Seen::default();
    let sink = seen.clone();
    let service = tower::service_fn(move |request: HttpRequest| {
        let sink = sink.clone();
        let reply = {
            let mut seen = sink.lock().unwrap();
            let index = seen.len().min(replies.len() - 1);
            seen.push(request);
            replies[index]
        };
        async move {
            Ok::<_, BoxError>(
                http::Response::builder()
                    .status(reply.0)
                    .body(bytes::Bytes::from_static(reply.1.as_bytes()))
                    .unwrap(),
            )
        }
    });
    (HttpService::new(service), seen)
}
