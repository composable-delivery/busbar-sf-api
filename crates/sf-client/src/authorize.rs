//! Applying a credential to a request just before it is sent.
//!
//! A [`RequestBuilder`](crate::RequestBuilder) states only where a credential
//! goes, as a [`Placement`]. [`Authorize`] is a [`tower::Service`] that holds
//! the [`AccessToken`] and writes it into the request, so every layer between
//! the request builder and [`Authorize`] sees request bytes without a
//! credential.

use std::borrow::Cow;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use quick_xml::events::{BytesStart, BytesText, Event};
use quick_xml::name::{Namespace, Prefix, ResolveResult};
use quick_xml::{NsReader, Writer};
use zeroize::Zeroizing;

use crate::transport::{BoxError, HttpRequest, HttpResponse};

/// The namespace of the elements of a SOAP 1.1 envelope.
const SOAP_ENVELOPE_NAMESPACE: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// The local name, in [`SOAP_ENVELOPE_NAMESPACE`], of the root element of a
/// SOAP message.
const ENVELOPE_ELEMENT: &str = "Envelope";

/// The local name, in [`SOAP_ENVELOPE_NAMESPACE`], of the element that holds
/// the header entries of a SOAP message.
const HEADER_ELEMENT: &str = "Header";

/// The local name, in the [`namespace`](SoapApi::namespace) of a [`SoapApi`],
/// of the header entry that carries the session id.
const SESSION_HEADER_ELEMENT: &str = "SessionHeader";

/// The local name of the child of [`SESSION_HEADER_ELEMENT`] whose text is
/// the session id.
const SESSION_ID_ELEMENT: &str = "sessionId";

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
    /// In the `Authorization: Bearer` header and in a `SessionHeader` element
    /// in the [`namespace`](SoapApi::namespace) of the given [`SoapApi`],
    /// inside a SOAP `Header` element written as the first child of the
    /// body's SOAP `Envelope`. The body must be a SOAP 1.1 envelope without
    /// a `Header`.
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
    /// A SOAP placement was requested but the body is not one XML document
    /// whose root element is `Envelope` in the SOAP 1.1 envelope namespace
    /// `http://schemas.xmlsoap.org/soap/envelope/`, with a start tag and an
    /// end tag. A body the XML reader refuses, an empty body, a body with a
    /// document type declaration, and a body with text or a second element
    /// outside the root element are all this error.
    #[error("request body is not a SOAP envelope")]
    NotSoapEnvelope,
    /// A SOAP placement was requested but a child of the `Envelope` is
    /// already a `Header` element in the SOAP 1.1 envelope namespace, so a
    /// second header would be written.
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
/// - [`Placement::SoapSessionHeader`] sets the same header and rewrites the
///   body, read as XML events. The root element must be `Envelope` in the
///   SOAP 1.1 envelope namespace, under any prefix or as the default
///   namespace. Immediately after its start tag a `Header` element is
///   written in that namespace, under the root element's prefix, holding
///   one `SessionHeader` element in the namespace of the placement's
///   [`SoapApi`], which holds one `sessionId` element whose text is the
///   token, escaped. Everything else in the body is written as it was read.
///   A body that is not such an envelope
///   ([`AuthorizeError::NotSoapEnvelope`]) or whose `Envelope` has a
///   `Header` child in the SOAP namespace at any position
///   ([`AuthorizeError::SoapHeaderPresent`]) is refused.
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

type ResponseFuture<B> = Pin<Box<dyn Future<Output = Result<HttpResponse<B>, BoxError>> + Send>>;

impl<S, B> tower::Service<HttpRequest> for Authorize<S>
where
    S: tower::Service<HttpRequest, Response = HttpResponse<B>>,
    S::Error: Into<BoxError>,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = HttpResponse<B>;
    type Error = BoxError;
    type Future = ResponseFuture<B>;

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
        let new_body = envelope_with_session_header(request.body(), api, token)?;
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

/// The capacity reserved, beyond the body and the escaped token, for the tags
/// of the session header: more than their length for every [`SoapApi`] under
/// a prefix of a few bytes. A header that needs more grows the
/// [`WipedBuffer`].
const SESSION_HEADER_TAGS_CAPACITY: usize = 256;

/// Returns the SOAP envelope `body` with a session header that carries
/// `token` written immediately after the start tag of its `Envelope`.
///
/// The body is read as XML events and each event is written as it was read.
/// The header is a `Header` element in the SOAP envelope namespace, under the
/// prefix of the `Envelope`, that holds a `SessionHeader` element in the
/// [`namespace`](SoapApi::namespace) of `api` with one `sessionId` child.
///
/// # Errors
///
/// Returns [`AuthorizeError::NotSoapEnvelope`] when `body` is not one XML
/// document whose root is a SOAP `Envelope` with a start and an end tag, and
/// [`AuthorizeError::SoapHeaderPresent`] when a child of that `Envelope` is a
/// SOAP `Header`.
fn envelope_with_session_header(
    body: &[u8],
    api: SoapApi,
    token: &AccessToken,
) -> Result<Vec<u8>, AuthorizeError> {
    let escaped_token = escaped_character_data(token.expose_secret());
    let capacity = body
        .len()
        .saturating_add(escaped_token.len())
        .saturating_add(SESSION_HEADER_TAGS_CAPACITY);
    let mut reader = NsReader::from_reader(body);
    let mut writer = Writer::new(WipedBuffer::with_capacity(capacity));
    // How many elements are open, and whether the root element has been read.
    let mut depth = 0_usize;
    let mut root_read = false;

    loop {
        let (namespace, event) = reader
            .read_resolved_event()
            .map_err(|_| AuthorizeError::NotSoapEnvelope)?;
        let in_soap_namespace =
            namespace == ResolveResult::Bound(Namespace(SOAP_ENVELOPE_NAMESPACE));
        let is_soap_element = |element: &BytesStart<'_>, name: &str| {
            in_soap_namespace && element.local_name().as_ref() == name
        };

        match &event {
            Event::Start(element) if depth == 0 => {
                if root_read || !is_soap_element(element, ENVELOPE_ELEMENT) {
                    return Err(AuthorizeError::NotSoapEnvelope);
                }
                let prefix = element.name().prefix().map(Prefix::into_inner);
                root_read = true;
                depth = 1;
                write_event(&mut writer, event.borrow());
                write_session_header(&mut writer, prefix, api, &escaped_token);
                continue;
            }
            Event::Start(element) => {
                if depth == 1 && is_soap_element(element, HEADER_ELEMENT) {
                    return Err(AuthorizeError::SoapHeaderPresent);
                }
                depth += 1;
            }
            Event::Empty(element) => match depth {
                0 => return Err(AuthorizeError::NotSoapEnvelope),
                1 if is_soap_element(element, HEADER_ELEMENT) => {
                    return Err(AuthorizeError::SoapHeaderPresent);
                }
                _ => {}
            },
            Event::End(_) => {
                depth = depth
                    .checked_sub(1)
                    .ok_or(AuthorizeError::NotSoapEnvelope)?;
            }
            Event::Text(text) if depth == 0 => {
                if !text
                    .chars()
                    .all(|character| XML_WHITE_SPACE.contains(&character))
                {
                    return Err(AuthorizeError::NotSoapEnvelope);
                }
            }
            Event::CData(_) | Event::GeneralRef(_) if depth == 0 => {
                return Err(AuthorizeError::NotSoapEnvelope);
            }
            Event::DocType(_) => return Err(AuthorizeError::NotSoapEnvelope),
            Event::Eof => break,
            Event::Text(_)
            | Event::CData(_)
            | Event::GeneralRef(_)
            | Event::Comment(_)
            | Event::Decl(_)
            | Event::PI(_) => {}
        }
        write_event(&mut writer, event);
    }

    if !root_read || depth != 0 {
        return Err(AuthorizeError::NotSoapEnvelope);
    }
    Ok(writer.into_inner().into_bytes())
}

/// The characters XML counts as white space.
const XML_WHITE_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Writes the session header: a `Header` element named with `envelope_prefix`
/// when there is one, so it is in the namespace of the `Envelope`, around a
/// `SessionHeader` element that declares the [`namespace`](SoapApi::namespace)
/// of `api` as its default namespace and holds `escaped_token` as the text of
/// its `sessionId` child.
fn write_session_header(
    writer: &mut Writer<WipedBuffer>,
    envelope_prefix: Option<&str>,
    api: SoapApi,
    escaped_token: &str,
) {
    let header_name = match envelope_prefix {
        Some(prefix) => Cow::Owned(format!("{prefix}:{HEADER_ELEMENT}")),
        None => Cow::Borrowed(HEADER_ELEMENT),
    };
    let header = BytesStart::new(header_name);
    let session_header =
        BytesStart::new(SESSION_HEADER_ELEMENT).with_attributes([("xmlns", api.namespace())]);
    let session_id = BytesStart::new(SESSION_ID_ELEMENT);

    write_event(writer, Event::Start(header.borrow()));
    write_event(writer, Event::Start(session_header.borrow()));
    write_event(writer, Event::Start(session_id.borrow()));
    write_event(writer, Event::Text(BytesText::from_escaped(escaped_token)));
    write_event(writer, Event::End(session_id.to_end()));
    write_event(writer, Event::End(session_header.to_end()));
    write_event(writer, Event::End(header.to_end()));
}

/// Writes `event` to `writer`. A [`WipedBuffer`] accepts every write, so the
/// write returns no error.
fn write_event(writer: &mut Writer<WipedBuffer>, event: Event<'_>) {
    writer
        .write_event(event)
        .expect("a write to a buffer in memory does not fail");
}

/// Returns `text` as the character data of an XML element: `&`, `<` and `>`
/// are replaced by the references `&amp;`, `&lt;` and `&gt;`.
///
/// The returned buffer is allocated once, at a capacity no escaped text
/// exceeds, so no copy of the text is left in memory that is not zeroized.
fn escaped_character_data(text: &str) -> Zeroizing<String> {
    const AMPERSAND: &str = "&amp;";
    const LESS_THAN: &str = "&lt;";
    const GREATER_THAN: &str = "&gt;";
    /// The most bytes one byte of the text becomes.
    const LONGEST_REFERENCE: usize = AMPERSAND.len();

    let mut escaped = Zeroizing::new(String::with_capacity(
        text.len().saturating_mul(LONGEST_REFERENCE),
    ));
    for character in text.chars() {
        match character {
            '&' => escaped.push_str(AMPERSAND),
            '<' => escaped.push_str(LESS_THAN),
            '>' => escaped.push_str(GREATER_THAN),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// A byte buffer for a request body that carries a credential.
///
/// The buffer zeroizes its allocation when it grows into a larger one and
/// when it is dropped, so the only copy of what was written that outlives it
/// is the one [`into_bytes`](Self::into_bytes) returns.
struct WipedBuffer(Zeroizing<Vec<u8>>);

impl WipedBuffer {
    /// An empty buffer that holds `capacity` bytes before it grows.
    fn with_capacity(capacity: usize) -> Self {
        Self(Zeroizing::new(Vec::with_capacity(capacity)))
    }

    /// Returns what was written, in the buffer's allocation.
    fn into_bytes(mut self) -> Vec<u8> {
        std::mem::take(&mut *self.0)
    }
}

impl io::Write for WipedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let length = self.0.len().saturating_add(bytes.len());
        if length > self.0.capacity() {
            let capacity = length.max(self.0.capacity().saturating_mul(2));
            let mut grown = Zeroizing::new(Vec::with_capacity(capacity));
            grown.extend_from_slice(&self.0);
            // Dropping the previous allocation zeroizes it.
            self.0 = grown;
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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

    /// A SOAP envelope under the `soap` prefix around `content`.
    fn soap_envelope(content: &str) -> String {
        format!(
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">{content}</soap:Envelope>"#
        )
    }

    /// An element of a parsed body.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Element {
        /// The namespace and local name of each element from the root down
        /// to this one. An element in no namespace has an empty namespace.
        path: Vec<(String, String)>,
        /// The character data directly inside the element, unescaped.
        text: String,
    }

    /// The elements of the XML document `body`, in document order.
    fn elements(body: &[u8]) -> Vec<Element> {
        let mut reader = NsReader::from_reader(body);
        reader.config_mut().expand_empty_elements = true;
        let mut elements: Vec<Element> = Vec::new();
        // The indices in `elements` of the open elements.
        let mut open: Vec<usize> = Vec::new();
        loop {
            let (namespace, event) = reader.read_resolved_event().unwrap();
            let namespace = match namespace {
                ResolveResult::Bound(Namespace(uri)) => uri.to_string(),
                ResolveResult::Unbound | ResolveResult::Unknown(_) => String::new(),
            };
            let text = match event {
                // The reader reports an empty-element tag as a start and an end.
                Event::Start(start) => {
                    let mut path = open
                        .last()
                        .map(|&parent| elements[parent].path.clone())
                        .unwrap_or_default();
                    path.push((namespace, start.local_name().as_ref().to_string()));
                    open.push(elements.len());
                    elements.push(Element {
                        path,
                        text: String::new(),
                    });
                    continue;
                }
                Event::End(_) => {
                    open.pop();
                    continue;
                }
                Event::Text(text) => text.to_string(),
                Event::CData(text) => text.to_string(),
                Event::GeneralRef(reference) => match reference.resolve_char_ref().unwrap() {
                    Some(character) => character.to_string(),
                    None => quick_xml::escape::resolve_predefined_entity(&reference)
                        .unwrap_or_else(|| panic!("unknown entity {}", &*reference))
                        .to_string(),
                },
                Event::Empty(_)
                | Event::Comment(_)
                | Event::Decl(_)
                | Event::PI(_)
                | Event::DocType(_) => continue,
                Event::Eof => return elements,
            };
            if let Some(&current) = open.last() {
                elements[current].text.push_str(&text);
            }
        }
    }

    const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";

    /// The path of the `sessionId` element of the session header of `api_namespace`.
    fn session_id_path(api_namespace: &str) -> Vec<(String, String)> {
        [
            (SOAP, "Envelope"),
            (SOAP, "Header"),
            (api_namespace, "SessionHeader"),
            (api_namespace, "sessionId"),
        ]
        .map(|(namespace, name)| (namespace.to_string(), name.to_string()))
        .to_vec()
    }

    /// The text of every `sessionId` element in `body`, whatever its
    /// namespace and wherever it is.
    fn session_ids(body: &[u8]) -> Vec<Element> {
        elements(body)
            .into_iter()
            .filter(|element| {
                element
                    .path
                    .last()
                    .is_some_and(|(_, name)| name == "sessionId")
            })
            .collect()
    }

    /// Asserts that `sent` is `original` with one session header for
    /// `api_namespace` carrying `token` as the first child of the envelope,
    /// and no other difference in its elements.
    fn assert_session_header_added(original: &[u8], sent: &[u8], api_namespace: &str, token: &str) {
        let sent_elements = elements(sent);
        assert_eq!(
            session_ids(sent),
            [Element {
                path: session_id_path(api_namespace),
                text: token.to_string(),
            }]
        );
        assert_eq!(
            sent_elements[1].path,
            session_id_path(api_namespace)[..2],
            "the header is the first child of the envelope"
        );
        let header = &session_id_path(api_namespace)[..2];
        let without_header: Vec<Element> = sent_elements
            .into_iter()
            .filter(|element| !element.path.starts_with(header))
            .collect();
        assert_eq!(without_header, elements(original));
    }

    /// Sends `body` with a SOAP placement for `api` and returns the result
    /// and what the inner service received.
    async fn send_soap(
        token: &str,
        api: SoapApi,
        body: &str,
    ) -> (Result<HttpResponse, BoxError>, Seen) {
        let request = builder()
            .xml(body)
            .credential(Placement::SoapSessionHeader(api))
            .to_http()
            .unwrap();
        send(token, request).await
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
    async fn soap_header_is_the_first_child_of_the_envelope() {
        let body = soap_envelope(
            r#"<soap:Body><describeMetadata xmlns="http://soap.sforce.com/2006/04/metadata"><asOfVersion>68.0</asOfVersion></describeMetadata></soap:Body>"#,
        );
        let (result, seen) = send_soap("tok123", SoapApi::Metadata, &body).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        assert_session_header_added(
            body.as_bytes(),
            seen[0].body(),
            "http://soap.sforce.com/2006/04/metadata",
            "tok123",
        );
        let value = &seen[0].headers()[http::header::AUTHORIZATION];
        assert_eq!(value, "Bearer tok123");
        assert!(value.is_sensitive());
    }

    #[tokio::test]
    async fn soap_header_is_in_the_namespace_of_each_api() {
        for (api, namespace) in SOAP_APIS {
            let body = soap_envelope("<soap:Body/>");
            let (result, seen) = send_soap("tok123", api, &body).await;
            result.unwrap();
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1, "{api:?}");
            assert_session_header_added(body.as_bytes(), seen[0].body(), namespace, "tok123");
            assert_eq!(seen[0].extensions().get::<Placement>(), None, "{api:?}");
        }
    }

    #[tokio::test]
    async fn soap_token_arrives_as_its_exact_text() {
        let token = r#"a<b&c>d"e]]>f'g&amp;h"#;
        for (api, namespace) in SOAP_APIS {
            let body = soap_envelope("<soap:Body/>");
            let (result, seen) = send_soap(token, api, &body).await;
            result.unwrap();
            let seen = seen.lock().unwrap();
            assert_session_header_added(body.as_bytes(), seen[0].body(), namespace, token);
        }
    }

    #[tokio::test]
    async fn soap_header_takes_the_prefix_the_envelope_binds_to_the_soap_namespace() {
        for body in [
            r#"<soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/"><soapenv:Body/></soapenv:Envelope>"#,
            r#"<Envelope xmlns="http://schemas.xmlsoap.org/soap/envelope/"><Body/></Envelope>"#,
            r#"<e:Envelope xmlns:e="http://schemas.xmlsoap.org/soap/envelope/" xmlns="urn:example:other"><e:Body><Header/></e:Body></e:Envelope>"#,
        ] {
            for (api, namespace) in SOAP_APIS {
                let (result, seen) = send_soap("tok123", api, body).await;
                result.unwrap();
                let seen = seen.lock().unwrap();
                assert_session_header_added(body.as_bytes(), seen[0].body(), namespace, "tok123");
            }
        }
    }

    #[tokio::test]
    async fn soap_header_is_written_under_a_prefix_longer_than_the_reserved_capacity() {
        let prefix = "p".repeat(2 * SESSION_HEADER_TAGS_CAPACITY);
        let body = format!(
            r#"<{prefix}:Envelope xmlns:{prefix}="http://schemas.xmlsoap.org/soap/envelope/"><{prefix}:Body/></{prefix}:Envelope>"#
        );
        let (result, seen) = send_soap("tok123", SoapApi::Partner, &body).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        assert_session_header_added(
            body.as_bytes(),
            seen[0].body(),
            "urn:partner.soap.sforce.com",
            "tok123",
        );
    }

    #[tokio::test]
    async fn soap_body_before_and_after_the_envelope_is_written_as_it_was_read() {
        let before =
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n  \t<!-- a comment -->\r\n<?target data?>";
        let after = "\n<!-- another -->\n";
        let envelope = soap_envelope("\n  <soap:Body>a &amp; b<![CDATA[<c>]]></soap:Body>\n");
        let body = [before, &envelope, after].concat();
        let (result, seen) = send_soap("tok123", SoapApi::Apex, &body).await;
        result.unwrap();
        let seen = seen.lock().unwrap();
        let sent = seen[0].body();
        assert_session_header_added(
            body.as_bytes(),
            sent,
            "http://soap.sforce.com/2006/08/apex",
            "tok123",
        );
        assert!(sent.starts_with(before.as_bytes()));
        assert!(sent.ends_with(
            "\n  <soap:Body>a &amp; b<![CDATA[<c>]]></soap:Body>\n</soap:Envelope>\n<!-- another -->\n"
                .as_bytes()
        ));
    }

    #[tokio::test]
    async fn soap_body_with_a_header_is_refused() {
        for (api, _) in SOAP_APIS {
            for body in [
                soap_envelope("<soap:Header/><soap:Body/>"),
                soap_envelope("\n  <soap:Header><SessionHeader/></soap:Header><soap:Body/>"),
                soap_envelope("<soap:Body/><soap:Header/>"),
                soap_envelope("<!-- first --><soap:Body/>\n<soap:Header></soap:Header>"),
                r#"<e:Envelope xmlns:e="http://schemas.xmlsoap.org/soap/envelope/"><e:Body/><e:Header/></e:Envelope>"#.to_string(),
                r#"<Envelope xmlns="http://schemas.xmlsoap.org/soap/envelope/"><Header/><Body/></Envelope>"#.to_string(),
                soap_envelope(
                    r#"<soap:Body/><h:Header xmlns:h="http://schemas.xmlsoap.org/soap/envelope/"/>"#,
                ),
            ] {
                let (result, seen) = send_soap("tok", api, &body).await;
                let err = result.unwrap_err();
                assert_eq!(
                    err.downcast_ref::<AuthorizeError>(),
                    Some(&AuthorizeError::SoapHeaderPresent),
                    "{api:?} {body:?}"
                );
                assert!(!err.to_string().contains("tok"), "{api:?} {body:?}");
                assert!(!format!("{err:?}").contains("tok"), "{api:?} {body:?}");
                assert!(seen.lock().unwrap().is_empty(), "{api:?} {body:?}");
            }
        }
    }

    #[tokio::test]
    async fn an_element_named_header_that_is_not_a_soap_header_of_the_envelope_is_accepted() {
        for body in [
            soap_envelope("<soap:Body><soap:Header/></soap:Body>"),
            soap_envelope(r#"<Header xmlns="urn:example:other"/><soap:Body/>"#),
            soap_envelope("<Header/><soap:Body/>"),
        ] {
            let (result, seen) = send_soap("tok123", SoapApi::Tooling, &body).await;
            result.unwrap();
            let seen = seen.lock().unwrap();
            assert_session_header_added(
                body.as_bytes(),
                seen[0].body(),
                "urn:tooling.soap.sforce.com",
                "tok123",
            );
        }
    }

    #[tokio::test]
    async fn soap_content_length_matches_new_body() {
        let mut request = builder()
            .xml(soap_envelope("<soap:Body/>"))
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
    async fn soap_body_that_is_not_a_soap_envelope_is_refused() {
        let bodies = [
            // No document.
            "",
            "  \n",
            "Service Unavailable",
            "{\"not\": \"xml\"}",
            "<!-- only a comment -->",
            // A root that is not a SOAP envelope.
            "<soap:Envelope><soap:Body/></soap:Envelope>",
            "<Envelope><Body/></Envelope>",
            r#"<Envelope xmlns="urn:example:other"><Body/></Envelope>"#,
            r#"<soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope"><soap:Body/></soap:Envelope>"#,
            r#"<soap:Body xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"/>"#,
            r#"<soap:Body xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Envelope/></soap:Body>"#,
            // An envelope without a start and an end tag.
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"/>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body>"#,
            // XML the reader refuses.
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body></soap:Envelope>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope></soap:Envelope>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope"#,
            // Content outside the root element.
            r#"text<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>text"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>&amp;"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope><![CDATA[x]]>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope><other/>"#,
            // A document type declaration.
            r#"<!DOCTYPE x><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>"#,
        ];
        for (api, _) in SOAP_APIS {
            for body in bodies {
                let (result, seen) = send_soap("tok", api, body).await;
                let err = result.unwrap_err();
                assert_eq!(
                    err.downcast_ref::<AuthorizeError>(),
                    Some(&AuthorizeError::NotSoapEnvelope),
                    "{api:?} {body:?}"
                );
                assert!(!err.to_string().contains("tok"), "{api:?} {body:?}");
                assert!(!format!("{err:?}").contains("tok"), "{api:?} {body:?}");
                assert!(seen.lock().unwrap().is_empty(), "{api:?} {body:?}");
            }
        }
    }

    #[tokio::test]
    async fn soap_body_that_is_not_utf_8_is_refused() {
        for bytes in [
            &b"\xff\xfe<\x00e\x00/\x00>\x00"[..],
            b"<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body>\xff</soap:Body></soap:Envelope>",
            b"<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Bo\xc3dy/></soap:Envelope>",
        ] {
            let mut request = builder()
                .credential(Placement::SoapSessionHeader(SoapApi::Metadata))
                .to_http()
                .unwrap();
            *request.body_mut() = bytes::Bytes::from_static(bytes);
            let (result, seen) = send("tok", request).await;
            assert_eq!(
                result.unwrap_err().downcast_ref::<AuthorizeError>(),
                Some(&AuthorizeError::NotSoapEnvelope),
                "{bytes:?}"
            );
            assert!(seen.lock().unwrap().is_empty(), "{bytes:?}");
        }
    }

    #[test]
    fn a_wiped_buffer_keeps_what_was_written_when_it_grows() {
        use std::io::Write;

        let mut buffer = WipedBuffer::with_capacity(2);
        buffer.write_all(b"ab").unwrap();
        buffer.write_all(b"cdefgh").unwrap();
        buffer.write_all(b"i").unwrap();
        assert_eq!(buffer.into_bytes(), b"abcdefghi");
    }

    #[test]
    fn escaped_character_data_never_exceeds_its_first_allocation() {
        let text = "&&&&<<>>&&&&";
        let escaped = escaped_character_data(text);
        assert_eq!(
            escaped.as_str(),
            "&amp;&amp;&amp;&amp;&lt;&lt;&gt;&gt;&amp;&amp;&amp;&amp;"
        );
        assert_eq!(escaped.capacity(), text.len() * "&amp;".len());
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
                builder().xml(soap_envelope("<soap:Body/>")),
            ),
            (
                Placement::SoapSessionHeader(SoapApi::Tooling),
                builder().xml(soap_envelope("<soap:Body/>")),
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
