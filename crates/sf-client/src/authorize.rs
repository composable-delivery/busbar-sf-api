//! Applying a credential to a request just before it is sent.
//!
//! A [`RequestBuilder`](crate::RequestBuilder) states only where a credential
//! goes, as a [`Placement`]. [`Authorize`] is a [`tower::Service`] that holds
//! the [`AccessToken`] and writes it into the request, so every layer between
//! the request builder and [`Authorize`] sees request bytes without a
//! credential.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use zeroize::Zeroizing;

use crate::transport::{BoxError, HttpRequest, HttpResponse};

/// The opening of the SOAP 1.1 envelope a SOAP request body starts with, up
/// to and including the `>` of the `<soap:Envelope ...>` start tag.
///
/// [`Authorize`] inserts the session header immediately after this text for
/// [`Placement::SoapSessionHeader`]; a body that does not start with it is
/// refused.
pub const SOAP_ENVELOPE_OPEN: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">"#;

/// A Salesforce SOAP API whose `SessionHeader` element carries the session
/// id.
///
/// Each API declares `SessionHeader` and its `sessionId` child in the target
/// namespace of its WSDL, returned by [`namespace`](Self::namespace).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SoapApi {
    /// The Metadata API, `/services/Soap/m/<version>`.
    Metadata,
    /// The Apex API, `/services/Soap/s/<version>`.
    Apex,
    /// The Partner API, `/services/Soap/u/<version>`.
    Partner,
    /// The Enterprise API, `/services/Soap/c/<version>`.
    Enterprise,
    /// The Tooling SOAP API, `/services/Soap/T/<version>`.
    Tooling,
}

impl SoapApi {
    /// Returns the target namespace URI of the API's WSDL, in which its
    /// `SessionHeader` element is declared.
    #[must_use]
    pub const fn namespace(self) -> &'static str {
        match self {
            Self::Metadata => "http://soap.sforce.com/2006/04/metadata",
            Self::Apex => "http://soap.sforce.com/2006/08/apex",
            Self::Partner => "urn:partner.soap.sforce.com",
            Self::Enterprise => "urn:enterprise.soap.sforce.com",
            Self::Tooling => "urn:tooling.soap.sforce.com",
        }
    }
}

/// Where a request carries its credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Placement {
    /// In the `Authorization: Bearer` header.
    BearerHeader,
    /// In the `Authorization: Bearer` header and in a SOAP `SessionHeader`
    /// element in the [`namespace`](SoapApi::namespace) of the given
    /// [`SoapApi`], inserted after [`SOAP_ENVELOPE_OPEN`].
    SoapSessionHeader(SoapApi),
    /// In the form body `token=<access token>`, for an OAuth 2.0 token
    /// revocation request ([RFC 7009](https://datatracker.ietf.org/doc/html/rfc7009)).
    /// The request must have an empty body and no `Authorization` header is
    /// set.
    RevocationForm,
}

/// An access token.
///
/// The text is zeroized on drop. [`Debug`](std::fmt::Debug) prints a fixed
/// redaction. The type has no `Display` and no `Serialize`; only
/// [`expose_secret`](Self::expose_secret) returns the text.
#[derive(Clone)]
pub struct AccessToken(Zeroizing<String>);

impl AccessToken {
    /// Wraps the token text.
    pub fn new(token: impl Into<String>) -> Self {
        Self(Zeroizing::new(token.into()))
    }

    /// Returns the token text.
    ///
    /// The text is a live credential: whatever receives it can act as the
    /// token's user until the token expires or is revoked.
    pub fn expose_secret(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessToken([REDACTED])")
    }
}

/// Why [`Authorize`] could not be created or refused to send a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AuthorizeError {
    /// The instance URL given to [`Authorize::new`] has no scheme, host and
    /// port.
    #[error("instance URL has no origin")]
    InvalidOrigin,
    /// The request is addressed to a scheme, host or port other than those
    /// of the instance the token belongs to.
    #[error("request is not addressed to the origin of the token's instance")]
    OriginMismatch,
    /// The request already carries an `Authorization` header.
    #[error("request already has an Authorization header")]
    AuthorizationPresent,
    /// A SOAP placement was requested but the body does not start with
    /// [`SOAP_ENVELOPE_OPEN`].
    #[error("request body does not start with the expected SOAP envelope opening")]
    NotSoapEnvelope,
    /// A SOAP placement was requested but a `<soap:Header` element follows
    /// [`SOAP_ENVELOPE_OPEN`], optionally after white space, so a second
    /// header would be written.
    #[error("request body already has a SOAP header")]
    SoapHeaderPresent,
    /// The token cannot be written into an HTTP header.
    #[error("access token is not a valid header value")]
    InvalidToken,
    /// A revocation placement was requested but the request already has a
    /// body.
    #[error("revocation request must have an empty body")]
    BodyNotEmpty,
    /// The request reached the service that sends it with a [`Placement`]
    /// still in its extensions: a credential was requested and no service,
    /// such as [`Authorize`], applied it. The request is not sent.
    #[error("a credential placement was requested and no service applied it")]
    PlacementNotApplied,
}

/// A [`tower::Service`] that writes its [`AccessToken`] into each request
/// according to the request's [`Placement`], then calls the inner service.
///
/// - No [`Placement`] in the request extensions: the request passes through
///   unchanged.
/// - A request whose scheme, host or port differs from the instance URL's is
///   refused, so the token is sent only to the instance it belongs to.
/// - A request that already has an `Authorization` header is refused.
/// - [`Placement::BearerHeader`] sets `Authorization: Bearer <token>`, marked
///   sensitive.
/// - [`Placement::SoapSessionHeader`] sets the same header and inserts
///   `<soap:Header><SessionHeader xmlns="<namespace>"><sessionId><token></sessionId></SessionHeader></soap:Header>`
///   immediately after [`SOAP_ENVELOPE_OPEN`], with the namespace of the
///   placement's [`SoapApi`] and the token XML-escaped. A body that does not
///   start with [`SOAP_ENVELOPE_OPEN`], or in which `<soap:Header` follows it,
///   is refused. The body is not parsed.
/// - [`Placement::RevocationForm`] sets the body to `token=<token>`, form
///   encoded, and `Content-Type: application/x-www-form-urlencoded`. It sets
///   no `Authorization` header. A request that already has a body is refused.
///
/// A request with a [`Placement`] is passed to the inner service with the
/// credential applied and the [`Placement`] removed from its extensions, so a
/// service that sends requests can refuse any request that still carries one
/// with [`AuthorizeError::PlacementNotApplied`].
///
/// The credential is applied on every call, so retries are authorized too.
#[derive(Debug, Clone)]
pub struct Authorize<S> {
    inner: S,
    token: AccessToken,
    origin: url::Origin,
}

impl<S> Authorize<S> {
    /// Wraps `inner` so each request it receives for the instance at
    /// `instance_url` is authorized with `token`.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizeError::InvalidOrigin`] when `instance_url` is not a
    /// URL with a scheme, host and port.
    pub fn new(inner: S, token: AccessToken, instance_url: &str) -> Result<Self, AuthorizeError> {
        Ok(Self {
            inner,
            token,
            origin: origin_of(instance_url).ok_or(AuthorizeError::InvalidOrigin)?,
        })
    }
}

/// A [`tower::Layer`] that wraps a service in [`Authorize`].
#[derive(Debug, Clone)]
pub struct AuthorizeLayer {
    token: AccessToken,
    origin: url::Origin,
}

impl AuthorizeLayer {
    /// A layer that authorizes requests for the instance at `instance_url`
    /// with `token`.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizeError::InvalidOrigin`] when `instance_url` is not a
    /// URL with a scheme, host and port.
    pub fn new(token: AccessToken, instance_url: &str) -> Result<Self, AuthorizeError> {
        Ok(Self {
            token,
            origin: origin_of(instance_url).ok_or(AuthorizeError::InvalidOrigin)?,
        })
    }
}

impl<S> tower::Layer<S> for AuthorizeLayer {
    type Service = Authorize<S>;

    fn layer(&self, inner: S) -> Self::Service {
        Authorize {
            inner,
            token: self.token.clone(),
            origin: self.origin.clone(),
        }
    }
}

/// Returns the scheme, host and port of `url`, or `None` when it has none.
fn origin_of(url: &str) -> Option<url::Origin> {
    let origin = url::Url::parse(url).ok()?.origin();
    origin.is_tuple().then_some(origin)
}

type ResponseFuture = Pin<Box<dyn Future<Output = Result<HttpResponse, BoxError>> + Send>>;

impl<S> tower::Service<HttpRequest> for Authorize<S>
where
    S: tower::Service<HttpRequest, Response = HttpResponse>,
    S::Error: Into<BoxError>,
    S::Future: Send + 'static,
{
    type Response = HttpResponse;
    type Error = BoxError;
    type Future = ResponseFuture;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, mut request: HttpRequest) -> Self::Future {
        if let Err(err) = apply(&self.token, &self.origin, &mut request) {
            return Box::pin(std::future::ready(Err(BoxError::from(err))));
        }
        let future = self.inner.call(request);
        Box::pin(async move { future.await.map_err(Into::into) })
    }
}

/// Writes the credential into `request` as its [`Placement`] says, when the
/// request is addressed to `origin`, and removes the [`Placement`].
///
/// A request this refuses is dropped by the caller, so removing the
/// [`Placement`] before the checks never lets a refused request through.
fn apply(
    token: &AccessToken,
    origin: &url::Origin,
    request: &mut HttpRequest,
) -> Result<(), AuthorizeError> {
    let Some(placement) = request.extensions_mut().remove::<Placement>() else {
        return Ok(());
    };
    if origin_of(&request.uri().to_string()).as_ref() != Some(origin) {
        return Err(AuthorizeError::OriginMismatch);
    }
    if request.headers().contains_key(http::header::AUTHORIZATION) {
        return Err(AuthorizeError::AuthorizationPresent);
    }

    if let Placement::SoapSessionHeader(api) = placement {
        let body = request.body();
        let rest = body
            .strip_prefix(SOAP_ENVELOPE_OPEN.as_bytes())
            .ok_or(AuthorizeError::NotSoapEnvelope)?;
        if rest
            .trim_ascii_start()
            .starts_with(SOAP_HEADER_OPEN.as_bytes())
        {
            return Err(AuthorizeError::SoapHeaderPresent);
        }
        let session_header = Zeroizing::new(format!(
            r#"<soap:Header><SessionHeader xmlns="{}"><sessionId>{}</sessionId></SessionHeader></soap:Header>"#,
            api.namespace(),
            escape_text(token.expose_secret()).as_str()
        ));
        let mut new_body = Vec::with_capacity(body.len() + session_header.len());
        new_body.extend_from_slice(SOAP_ENVELOPE_OPEN.as_bytes());
        new_body.extend_from_slice(session_header.as_bytes());
        new_body.extend_from_slice(rest);
        let length = new_body.len();
        *request.body_mut() = bytes::Bytes::from(new_body);
        if request.headers().contains_key(http::header::CONTENT_LENGTH) {
            request.headers_mut().insert(
                http::header::CONTENT_LENGTH,
                http::HeaderValue::from(length),
            );
        }
    }

    if placement == Placement::RevocationForm {
        if !request.body().is_empty() {
            return Err(AuthorizeError::BodyNotEmpty);
        }
        let encoded = Zeroizing::new(
            serde_urlencoded::to_string([("token", token.expose_secret())])
                .map_err(|_| AuthorizeError::InvalidToken)?,
        );
        let length = encoded.len();
        *request.body_mut() = bytes::Bytes::from(encoded.as_bytes().to_vec());
        request.headers_mut().insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("application/x-www-form-urlencoded"),
        );
        if request.headers().contains_key(http::header::CONTENT_LENGTH) {
            request.headers_mut().insert(
                http::header::CONTENT_LENGTH,
                http::HeaderValue::from(length),
            );
        }
        return Ok(());
    }

    let bearer = Zeroizing::new(format!("Bearer {}", token.expose_secret()));
    let mut value =
        http::HeaderValue::from_str(&bearer).map_err(|_| AuthorizeError::InvalidToken)?;
    value.set_sensitive(true);
    request
        .headers_mut()
        .insert(http::header::AUTHORIZATION, value);
    Ok(())
}

/// The start of a SOAP header element under the `soap` prefix that
/// [`SOAP_ENVELOPE_OPEN`] binds.
const SOAP_HEADER_OPEN: &str = "<soap:Header";

fn escape_text(value: &str) -> Zeroizing<String> {
    let mut escaped = Zeroizing::new(String::with_capacity(value.len()));
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::sync::{Arc, Mutex};

    use tower::{Service, ServiceExt};

    use super::*;
    use crate::request::{RequestBuilder, RequestMethod};

    type Seen = Arc<Mutex<Vec<HttpRequest>>>;

    fn recording_service(
        seen: Seen,
    ) -> impl tower::Service<
        HttpRequest,
        Response = HttpResponse,
        Error = Infallible,
        Future = impl Future<Output = Result<HttpResponse, Infallible>> + Send,
    > + Clone {
        tower::service_fn(move |request: HttpRequest| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(request);
                Ok::<_, Infallible>(http::Response::new(bytes::Bytes::new()))
            }
        })
    }

    fn builder() -> RequestBuilder {
        RequestBuilder::new(RequestMethod::Post, "https://example.my.salesforce.com/x")
    }

    fn soap_body(rest: &str) -> String {
        format!("{SOAP_ENVELOPE_OPEN}{rest}")
    }

    const INSTANCE: &str = "https://example.my.salesforce.com";

    async fn send(token: &str, request: HttpRequest) -> (Result<HttpResponse, BoxError>, Seen) {
        let seen: Seen = Arc::default();
        let service = Authorize::new(
            recording_service(seen.clone()),
            AccessToken::new(token),
            INSTANCE,
        )
        .unwrap();
        (service.oneshot(request).await, seen)
    }

    #[tokio::test]
    async fn a_request_to_another_host_scheme_or_port_is_refused() {
        for url in [
            "https://other.example.com/x",
            "http://example.my.salesforce.com/x",
            "https://example.my.salesforce.com:8443/x",
            "https://example.my.salesforce.com.other.example.com/x",
        ] {
            let request = RequestBuilder::new(RequestMethod::Get, url)
                .credential(Placement::BearerHeader)
                .to_http()
                .unwrap();
            let (result, seen) = send("tok", request).await;
            assert_eq!(
                result.unwrap_err().downcast_ref::<AuthorizeError>(),
                Some(&AuthorizeError::OriginMismatch),
                "{url}"
            );
            assert!(seen.lock().unwrap().is_empty(), "{url}");
        }
    }

    #[test]
    fn an_instance_url_without_an_origin_is_refused() {
        for instance_url in ["", "example.my.salesforce.com", "data:text/plain,x"] {
            let result = AuthorizeLayer::new(AccessToken::new("tok"), instance_url);
            assert_eq!(result.err(), Some(AuthorizeError::InvalidOrigin));
        }
    }

    #[tokio::test]
    async fn an_instance_url_with_a_path_authorizes_requests_to_its_origin() {
        let seen: Seen = Arc::default();
        let layer = AuthorizeLayer::new(
            AccessToken::new("tok"),
            "https://example.my.salesforce.com:443/services/",
        )
        .unwrap();
        let service = tower::Layer::layer(&layer, recording_service(seen.clone()));
        let request = builder()
            .credential(Placement::BearerHeader)
            .to_http()
            .unwrap();
        service.oneshot(request).await.unwrap();
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn to_http_with_placement_has_no_authorization_header() {
        let request = builder()
            .credential(Placement::BearerHeader)
            .to_http()
            .unwrap();
        assert!(!request.headers().contains_key(http::header::AUTHORIZATION));
        assert_eq!(
            request.extensions().get::<Placement>(),
            Some(&Placement::BearerHeader)
        );
    }

    #[tokio::test]
    async fn bearer_header_is_set_and_sensitive() {
        let request = builder()
            .credential(Placement::BearerHeader)
            .to_http()
            .unwrap();
        let (result, seen) = send("tok123", request).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        let value = &seen[0].headers()[http::header::AUTHORIZATION];
        assert_eq!(value, "Bearer tok123");
        assert!(value.is_sensitive());
    }

    /// Each API with the namespace URI its WSDL declares, written out rather
    /// than read from [`SoapApi::namespace`] so a wrong URI fails the tests.
    const SOAP_APIS: [(SoapApi, &str); 5] = [
        (SoapApi::Metadata, "http://soap.sforce.com/2006/04/metadata"),
        (SoapApi::Apex, "http://soap.sforce.com/2006/08/apex"),
        (SoapApi::Partner, "urn:partner.soap.sforce.com"),
        (SoapApi::Enterprise, "urn:enterprise.soap.sforce.com"),
        (SoapApi::Tooling, "urn:tooling.soap.sforce.com"),
    ];

    #[tokio::test]
    async fn soap_header_is_inserted_after_the_envelope_opening() {
        let request = builder()
            .xml(soap_body("<soap:Body/></soap:Envelope>"))
            .credential(Placement::SoapSessionHeader(SoapApi::Metadata))
            .to_http()
            .unwrap();
        let (result, seen) = send("tok123", request).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        let expected = format!(
            "{SOAP_ENVELOPE_OPEN}<soap:Header><SessionHeader xmlns=\"http://soap.sforce.com/2006/04/metadata\"><sessionId>tok123</sessionId></SessionHeader></soap:Header><soap:Body/></soap:Envelope>"
        );
        assert_eq!(seen[0].body().as_ref(), expected.as_bytes());
        let value = &seen[0].headers()[http::header::AUTHORIZATION];
        assert_eq!(value, "Bearer tok123");
        assert!(value.is_sensitive());
    }

    #[tokio::test]
    async fn soap_header_is_in_the_namespace_of_each_api() {
        for (api, namespace) in SOAP_APIS {
            let request = builder()
                .xml(soap_body("<soap:Body/></soap:Envelope>"))
                .credential(Placement::SoapSessionHeader(api))
                .to_http()
                .unwrap();
            let (result, seen) = send("tok123", request).await;
            result.unwrap();
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1, "{api:?}");
            let body = std::str::from_utf8(seen[0].body()).unwrap();
            let expected = format!(
                "{SOAP_ENVELOPE_OPEN}<soap:Header><SessionHeader xmlns=\"{namespace}\"><sessionId>tok123</sessionId></SessionHeader></soap:Header><soap:Body/></soap:Envelope>"
            );
            assert_eq!(body, expected, "{api:?}");
            assert_eq!(body.matches("<SessionHeader").count(), 1, "{api:?}");
            assert_eq!(body.matches("<sessionId>").count(), 1, "{api:?}");
            assert_eq!(seen[0].extensions().get::<Placement>(), None, "{api:?}");
        }
    }

    #[tokio::test]
    async fn soap_token_is_xml_escaped() {
        for (api, namespace) in SOAP_APIS {
            let request = builder()
                .xml(soap_body("<soap:Body/>"))
                .credential(Placement::SoapSessionHeader(api))
                .to_http()
                .unwrap();
            let (result, seen) = send("a&b<c>d", request).await;
            result.unwrap();
            let seen = seen.lock().unwrap();
            let body = std::str::from_utf8(seen[0].body()).unwrap();
            assert!(
                body.contains(&format!(
                    "<SessionHeader xmlns=\"{namespace}\"><sessionId>a&amp;b&lt;c&gt;d</sessionId>"
                )),
                "{api:?}: {body}"
            );
            assert!(!body.contains("a&b<c>d"), "{api:?}");
        }
    }

    #[tokio::test]
    async fn soap_body_with_a_header_after_the_envelope_opening_is_refused() {
        for (api, _) in SOAP_APIS {
            for rest in [
                "<soap:Header/><soap:Body/></soap:Envelope>",
                "\n  <soap:Header><SessionHeader/></soap:Header><soap:Body/>",
            ] {
                let request = builder()
                    .xml(soap_body(rest))
                    .credential(Placement::SoapSessionHeader(api))
                    .to_http()
                    .unwrap();
                let (result, seen) = send("tok", request).await;
                let err = result.unwrap_err();
                assert_eq!(
                    err.downcast_ref::<AuthorizeError>(),
                    Some(&AuthorizeError::SoapHeaderPresent),
                    "{api:?} {rest:?}"
                );
                assert!(!err.to_string().contains("tok"), "{api:?} {rest:?}");
                assert!(seen.lock().unwrap().is_empty(), "{api:?} {rest:?}");
            }
        }
    }

    #[tokio::test]
    async fn soap_content_length_matches_new_body() {
        let mut request = builder()
            .xml(soap_body("<soap:Body/>"))
            .credential(Placement::SoapSessionHeader(SoapApi::Metadata))
            .to_http()
            .unwrap();
        let old_length = request.body().len();
        request.headers_mut().insert(
            http::header::CONTENT_LENGTH,
            http::HeaderValue::from(old_length),
        );
        let (result, seen) = send("tok", request).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        let length: usize = seen[0].headers()[http::header::CONTENT_LENGTH]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(length, seen[0].body().len());
        assert!(length > old_length);
    }

    #[tokio::test]
    async fn soap_body_without_the_envelope_opening_is_refused() {
        for (api, _) in SOAP_APIS {
            let request = builder()
                .xml("<soap:Envelope><soap:Body/></soap:Envelope>")
                .credential(Placement::SoapSessionHeader(api))
                .to_http()
                .unwrap();
            let (result, seen) = send("tok", request).await;
            let err = result.unwrap_err();
            assert_eq!(
                err.downcast_ref::<AuthorizeError>(),
                Some(&AuthorizeError::NotSoapEnvelope),
                "{api:?}"
            );
            assert!(!err.to_string().contains("tok"), "{api:?}");
            assert!(seen.lock().unwrap().is_empty(), "{api:?}");
        }
    }

    #[tokio::test]
    async fn no_placement_passes_the_request_unchanged() {
        let request = builder().text("hello").to_http().unwrap();
        let (result, seen) = send("tok", request).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        assert!(!seen[0].headers().contains_key(http::header::AUTHORIZATION));
        assert_eq!(seen[0].body().as_ref(), b"hello");
    }

    #[tokio::test]
    async fn existing_authorization_header_is_refused() {
        let request = builder()
            .header("Authorization", "Bearer other")
            .credential(Placement::BearerHeader)
            .to_http()
            .unwrap();
        let (result, seen) = send("tok", request).await;
        let err = result.unwrap_err();
        assert_eq!(
            err.downcast_ref::<AuthorizeError>(),
            Some(&AuthorizeError::AuthorizationPresent)
        );
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn every_call_is_authorized() {
        let seen: Seen = Arc::default();
        let mut service = Authorize::new(
            recording_service(seen.clone()),
            AccessToken::new("tok"),
            INSTANCE,
        )
        .unwrap();
        for _ in 0..2 {
            let request = builder()
                .credential(Placement::BearerHeader)
                .to_http()
                .unwrap();
            service.ready().await.unwrap().call(request).await.unwrap();
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen
            .iter()
            .all(|r| r.headers()[http::header::AUTHORIZATION] == "Bearer tok"));
    }

    #[tokio::test]
    async fn revocation_form_sets_the_body_and_content_type_and_no_authorization() {
        let request = builder()
            .credential(Placement::RevocationForm)
            .to_http()
            .unwrap();
        let (result, seen) = send("tok123", request).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].body().as_ref(), b"token=tok123");
        assert_eq!(
            seen[0].headers()[http::header::CONTENT_TYPE],
            "application/x-www-form-urlencoded"
        );
        assert!(!seen[0].headers().contains_key(http::header::AUTHORIZATION));
    }

    #[tokio::test]
    async fn revocation_form_encodes_the_token() {
        let original = "a!b&c=d+e";
        let request = builder()
            .credential(Placement::RevocationForm)
            .to_http()
            .unwrap();
        let (result, seen) = send(original, request).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        let body = std::str::from_utf8(seen[0].body()).unwrap();
        assert!(!body.contains('&') && !body.contains('+') && body.matches('=').count() == 1);
        let decoded: Vec<(String, String)> = serde_urlencoded::from_str(body).unwrap();
        assert_eq!(decoded, [("token".to_string(), original.to_string())]);
    }

    #[tokio::test]
    async fn revocation_form_with_a_body_is_refused() {
        let request = builder()
            .text("already here")
            .credential(Placement::RevocationForm)
            .to_http()
            .unwrap();
        let (result, seen) = send("tok", request).await;
        let err = result.unwrap_err();
        assert_eq!(
            err.downcast_ref::<AuthorizeError>(),
            Some(&AuthorizeError::BodyNotEmpty)
        );
        assert!(!err.to_string().contains("tok"));
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn revocation_form_to_another_origin_is_refused() {
        let request = RequestBuilder::new(RequestMethod::Post, "https://other.example.com/revoke")
            .credential(Placement::RevocationForm)
            .to_http()
            .unwrap();
        let (result, seen) = send("tok", request).await;
        assert_eq!(
            result.unwrap_err().downcast_ref::<AuthorizeError>(),
            Some(&AuthorizeError::OriginMismatch)
        );
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn revocation_form_with_an_authorization_header_is_refused() {
        let request = builder()
            .header("Authorization", "Bearer other")
            .credential(Placement::RevocationForm)
            .to_http()
            .unwrap();
        let (result, seen) = send("tok", request).await;
        assert_eq!(
            result.unwrap_err().downcast_ref::<AuthorizeError>(),
            Some(&AuthorizeError::AuthorizationPresent)
        );
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_inner_service_sees_no_placement() {
        for (placement, request) in [
            (Placement::BearerHeader, builder()),
            (
                Placement::SoapSessionHeader(SoapApi::Metadata),
                builder().xml(soap_body("<soap:Body/>")),
            ),
            (
                Placement::SoapSessionHeader(SoapApi::Tooling),
                builder().xml(soap_body("<soap:Body/>")),
            ),
            (Placement::RevocationForm, builder()),
        ] {
            let request = request.credential(placement).to_http().unwrap();
            let (result, seen) = send("tok", request).await;
            result.unwrap();
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1, "{placement:?}");
            assert_eq!(
                seen[0].extensions().get::<Placement>(),
                None,
                "{placement:?}"
            );
        }
    }

    #[test]
    fn debug_does_not_show_the_token() {
        let token = AccessToken::new("super-secret-token");
        assert!(!format!("{token:?}").contains("super-secret-token"));
    }
}
