//! Metadata API client.

#[cfg(feature = "reqwest")]
use busbar_sf_auth::{Credentials, SalesforceCredentials};
use busbar_sf_client::{Placement, SalesforceClient, SoapApi};

use crate::envelope::{self, Operation, Reply};
use crate::error::{Error, ErrorKind, Result};

#[cfg(feature = "typed")]
mod component_deploy;
mod crud;
mod deploy;
mod describe;
mod list;
mod poll;
mod retrieve;

/// Salesforce Metadata API client.
///
/// The client holds no access token. Every request carries a
/// [`Placement::SoapSessionHeader`] for [`SoapApi::Metadata`]; the transport of the wrapped
/// [`SalesforceClient`] writes the credential just before sending.
///
/// [`read_metadata`](Self::read_metadata) is sent again as the client's
/// [`RetryConfig`](busbar_sf_client::RetryConfig) allows. The request of every other operation is
/// sent once.
#[derive(Debug, Clone)]
pub struct MetadataClient {
    client: SalesforceClient,
}

impl MetadataClient {
    /// Create a new Metadata API client from credentials.
    ///
    /// Present with the `reqwest` feature; without it use [`from_client`](Self::from_client).
    #[cfg(feature = "reqwest")]
    pub fn new(credentials: &SalesforceCredentials) -> Result<Self> {
        Self::from_parts(credentials.instance_url(), credentials.access_token())
    }

    /// Create a new Metadata API client from instance URL and access token.
    ///
    /// Present with the `reqwest` feature; without it use [`from_client`](Self::from_client).
    #[cfg(feature = "reqwest")]
    pub fn from_parts(instance_url: impl Into<String>, token: impl Into<String>) -> Result<Self> {
        Ok(Self::from_client(SalesforceClient::new(
            instance_url,
            token,
        )?))
    }

    /// Create a Metadata API client that sends through the given
    /// [`SalesforceClient`], whose transport applies the credential.
    pub fn from_client(client: SalesforceClient) -> Self {
        Self { client }
    }

    /// The API version of the endpoint this client calls: always
    /// [`API_VERSION`](crate::API_VERSION).
    pub fn api_version(&self) -> &'static str {
        self.client.api_version()
    }

    /// Get the Metadata API SOAP endpoint URL.
    pub(crate) fn metadata_url(&self) -> String {
        self.client.metadata_url()
    }

    /// Sends one operation and returns the content of its `Response` element.
    ///
    /// The request is the operation serialized inside a SOAP envelope that carries no
    /// credential. It is sent again as [`Operation::RETRY`] states, and never after a reply that
    /// holds a SOAP fault with HTTP 500.
    ///
    /// # Errors
    ///
    /// Returns an error of the kind
    ///
    /// - [`ErrorKind::RequestNotSerialized`] when the operation does not serialize, before
    ///   anything is sent,
    /// - [`ErrorKind::Client`] when the request is not sent or the reply is not read,
    /// - [`ErrorKind::SoapFault`] when the reply holds a SOAP fault, whatever its HTTP status,
    /// - [`ErrorKind::Http`], which holds the status and the body, when the reply has a
    ///   non-2xx status and holds no SOAP fault,
    /// - [`ErrorKind::Parse`] when a reply with a 2xx status does not deserialize.
    pub(crate) async fn call<O: Operation>(&self, operation: &O) -> Result<O::Reply> {
        let request = self
            .client
            .post(&self.metadata_url())
            .xml(envelope::request(operation)?)
            .header("Content-Type", "text/xml;charset=UTF-8")
            .header("SOAPAction", O::NAME)
            .credential(Placement::SoapSessionHeader(SoapApi::Metadata));

        let response = match O::RETRY {
            None => self.client.send_once(request).await?,
            Some(condition) => {
                let request = request.retry(condition);
                self.client.execute_any_status(request).await?
            }
        };
        let status = response.status();
        let success = response.is_success();
        let text = response.text().await?;

        match (envelope::reply::<O>(&text), success) {
            (Ok(Reply::Fault(fault)), _) => Err(Error::new(ErrorKind::SoapFault(fault))),
            (_, false) => Err(Error::http(status, &text)),
            (Ok(Reply::Response(response)), true) => Ok(response),
            (Err(error), true) => Err(error),
        }
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use std::convert::Infallible;
    use std::sync::{Arc, Mutex};

    use busbar_sf_client::{
        AccessToken, Authorize, ClientConfig, Placement, SalesforceClient, SfHttpClient,
    };
    use bytes::Bytes;
    use quick_xml::events::Event;
    use quick_xml::name::{Namespace, ResolveResult};
    use quick_xml::NsReader;

    use super::*;
    use crate::envelope::{METADATA_NAMESPACE, SOAP_NAMESPACE};
    use crate::error::ErrorKind;
    use crate::{DeployStatus, API_VERSION};

    pub(crate) const INSTANCE: &str = "https://na1.salesforce.com";
    pub(crate) const TOKEN: &str = "tok-123";

    pub(crate) type Seen = Arc<Mutex<Vec<http::Request<Bytes>>>>;

    /// A service that records each request and answers with `status` and `body`.
    pub(crate) fn recording_service(
        seen: Seen,
        status: u16,
        body: &'static str,
    ) -> impl tower::Service<
        http::Request<Bytes>,
        Response = http::Response<Bytes>,
        Error = Infallible,
        Future = impl std::future::Future<
            Output = std::result::Result<http::Response<Bytes>, Infallible>,
        > + Send,
    > + Clone {
        tower::service_fn(move |request: http::Request<Bytes>| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(request);
                let response = http::Response::builder()
                    .status(status)
                    .body(Bytes::from_static(body.as_bytes()))
                    .unwrap();
                Ok::<_, Infallible>(response)
            }
        })
    }

    /// A client whose stack has no `Authorize`.
    pub(crate) fn plain_client(status: u16, body: &'static str) -> (MetadataClient, Seen) {
        let seen = Seen::default();
        let http = SfHttpClient::with_service(
            recording_service(seen.clone(), status, body),
            ClientConfig::builder().without_retry().build(),
        );
        let client =
            MetadataClient::from_client(SalesforceClient::with_http_client(INSTANCE, http));
        (client, seen)
    }

    /// A client whose stack has `Authorize` around the recording service.
    pub(crate) fn authorized_client(status: u16, body: &'static str) -> (MetadataClient, Seen) {
        let seen = Seen::default();
        let service = Authorize::new(
            recording_service(seen.clone(), status, body),
            AccessToken::new(TOKEN),
            INSTANCE,
        )
        .unwrap();
        let http =
            SfHttpClient::with_service(service, ClientConfig::builder().without_retry().build());
        let client =
            MetadataClient::from_client(SalesforceClient::with_http_client(INSTANCE, http));
        (client, seen)
    }

    /// What a [`scripted_client`] answers one request with.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Answer {
        /// A reply of this status and body.
        Reply(u16, &'static str),
        /// No reply: the service fails, as a transport does on a refused connection.
        ConnectionFailure,
    }

    /// A client whose stack has no `Authorize`, and whose service records each request and
    /// answers the first with the first of `answers`, the second with the second, and every
    /// request after the last of `answers` with that last one.
    pub(crate) fn scripted_client(answers: &'static [Answer]) -> (MetadataClient, Seen) {
        let seen = Seen::default();
        let service = {
            let seen = seen.clone();
            tower::service_fn(move |request: http::Request<Bytes>| {
                let seen = seen.clone();
                async move {
                    let mut seen = seen.lock().unwrap();
                    let answer = answers[seen.len().min(answers.len() - 1)];
                    seen.push(request);
                    match answer {
                        Answer::Reply(status, body) => Ok(http::Response::builder()
                            .status(status)
                            .body(Bytes::from_static(body.as_bytes()))
                            .unwrap()),
                        Answer::ConnectionFailure => Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionRefused,
                            "connection refused",
                        )),
                    }
                }
            })
        };
        let http =
            SfHttpClient::with_service(service, ClientConfig::builder().without_retry().build());
        let client =
            MetadataClient::from_client(SalesforceClient::with_http_client(INSTANCE, http));
        (client, seen)
    }

    pub(crate) fn body_text(request: &http::Request<Bytes>) -> &str {
        std::str::from_utf8(request.body()).unwrap()
    }

    /// The text of the operation's element in `request`: what the XML reader finds between
    /// the start tag and the end tag of the SOAP `Body` that is a child of the root element.
    pub(crate) fn operation_text(request: &http::Request<Bytes>) -> &str {
        let body = body_text(request);
        let position = |reader: &NsReader<&[u8]>| {
            usize::try_from(reader.buffer_position()).expect("a position in the body")
        };
        let mut reader = NsReader::from_str(body);
        let mut depth = 0_usize;
        let mut content_start = None;
        loop {
            let event_start = position(&reader);
            let (namespace, event) = reader.read_resolved_event().unwrap();
            let in_soap_namespace = namespace == ResolveResult::Bound(Namespace(SOAP_NAMESPACE));
            match event {
                Event::Start(element) => {
                    if depth == 1 && in_soap_namespace && element.local_name().as_ref() == "Body" {
                        content_start = Some(position(&reader));
                    }
                    depth += 1;
                }
                Event::End(_) => {
                    depth -= 1;
                    if let (1, Some(content_start)) = (depth, content_start) {
                        return &body[content_start..event_start];
                    }
                }
                Event::Eof => panic!("the request has no SOAP body with content: {body}"),
                _ => {}
            }
        }
    }

    /// The path of an [`Element`] from pairs of a namespace and a local name.
    pub(crate) fn path(names: &[(&str, &str)]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|&(namespace, name)| (namespace.to_string(), name.to_string()))
            .collect()
    }

    /// An element of a request's body: the namespace and local name of each element from
    /// the root down to it, and the text events directly inside it.
    pub(crate) type Element = (Vec<(String, String)>, String);

    /// Every element of `request`'s body, in document order.
    pub(crate) fn elements(request: &http::Request<Bytes>) -> Vec<Element> {
        let mut reader = NsReader::from_str(body_text(request));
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
            match event {
                // The reader reports an empty-element tag as a start and an end.
                Event::Start(element) => {
                    let mut path = open
                        .last()
                        .map(|&parent| elements[parent].0.clone())
                        .unwrap_or_default();
                    path.push((namespace, element.local_name().as_ref().to_string()));
                    open.push(elements.len());
                    elements.push((path, String::new()));
                }
                Event::Text(text) => {
                    if let Some(&current) = open.last() {
                        elements[current].1.push_str(&text);
                    }
                }
                Event::End(_) => {
                    open.pop();
                }
                Event::Eof => return elements,
                _ => {}
            }
        }
    }

    /// Includes the recorded reply `tests/fixtures/replies/<case>.xml`.
    macro_rules! recorded {
        ($case:literal) => {
            include_str!(concat!("../../tests/fixtures/replies/", $case, ".xml"))
        };
    }
    pub(crate) use recorded;

    const OK_BODY: &str = recorded!("check-deploy-status-check-only-first");

    const FAULT_BODY: &str = recorded!("fault-invalid-session");

    #[test]
    fn test_client_creation() {
        let client = MetadataClient::from_parts("https://test.salesforce.com", "token123").unwrap();
        assert_eq!(client.api_version(), API_VERSION);
    }

    #[test]
    fn test_from_parts_refuses_an_instance_url_without_an_origin() {
        assert!(MetadataClient::from_parts("not a url", "token123").is_err());
    }

    #[test]
    fn test_metadata_url_construction() {
        let client = MetadataClient::from_parts("https://na1.salesforce.com", "token").unwrap();
        assert_eq!(
            client.metadata_url(),
            format!("https://na1.salesforce.com/services/Soap/m/{API_VERSION}")
        );
    }

    #[test]
    fn test_debug_does_not_show_the_token() {
        let client =
            MetadataClient::from_parts("https://na1.salesforce.com", "secret-token-xyz").unwrap();
        assert!(!format!("{client:?}").contains("secret-token-xyz"));
    }

    #[tokio::test]
    async fn test_request_without_authorize_carries_no_credential() {
        let (client, seen) = plain_client(200, OK_BODY);
        client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let request = &seen[0];
        assert!(!request.headers().contains_key(http::header::AUTHORIZATION));
        assert!(!body_text(request).contains("SessionHeader"));
        assert!(!body_text(request).contains(TOKEN));
        assert_eq!(
            request.extensions().get::<Placement>(),
            Some(&Placement::SoapSessionHeader(SoapApi::Metadata))
        );
        assert_eq!(
            request.uri().to_string(),
            format!("https://na1.salesforce.com/services/Soap/m/{API_VERSION}")
        );
        assert_eq!(request.method(), http::Method::POST);
        assert_eq!(request.headers()["content-type"], "text/xml;charset=UTF-8");
        assert_eq!(request.headers()["soapaction"], "checkDeployStatus");
    }

    #[tokio::test]
    async fn test_request_with_authorize_carries_the_token() {
        let (client, seen) = authorized_client(200, OK_BODY);
        client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap();

        let seen = seen.lock().unwrap();
        let request = &seen[0];
        let session_ids: Vec<Element> = elements(request)
            .into_iter()
            .filter(|(path, _)| path.last().is_some_and(|(_, name)| name == "sessionId"))
            .collect();
        assert_eq!(
            session_ids,
            [(
                path(&[
                    (SOAP_NAMESPACE, "Envelope"),
                    (SOAP_NAMESPACE, "Header"),
                    (METADATA_NAMESPACE, "SessionHeader"),
                    (METADATA_NAMESPACE, "sessionId"),
                ]),
                TOKEN.to_string()
            )]
        );
        assert_eq!(
            operation_text(request),
            format!(
                r#"<checkDeployStatus xmlns="{METADATA_NAMESPACE}"><asyncProcessId>0Af000000000001</asyncProcessId><includeDetails>false</includeDetails></checkDeployStatus>"#
            )
        );
        assert_eq!(
            request.headers()[http::header::AUTHORIZATION],
            format!("Bearer {TOKEN}").as_str()
        );
    }

    #[tokio::test]
    async fn test_fault_with_http_500_is_a_soap_fault_after_one_call() {
        let (client, seen) = plain_client(500, FAULT_BODY);
        let err = client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap_err();

        match &err.kind {
            ErrorKind::SoapFault(fault) => {
                assert_eq!(fault.fault_code, "sf:INVALID_SESSION_ID");
                assert!(fault.fault_string.contains("Illegal Session"));
            }
            other => panic!("expected SoapFault, got {other:?}"),
        }
        assert_eq!(
            err.to_string(),
            "SOAP Fault: sf:INVALID_SESSION_ID - INVALID_SESSION_ID: Invalid Session ID found in SessionHeader: Illegal Session"
        );
        assert_eq!(err.http_status(), None);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_http_503_without_a_fault_names_the_status() {
        let (client, seen) = plain_client(503, "Service Unavailable");
        let err = client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap_err();

        assert!(
            matches!(err.kind, ErrorKind::Http { status: 503, .. }),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            "Metadata API returned HTTP status 503: Service Unavailable"
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_http_500_with_an_html_body_holds_the_status_and_the_body() {
        const HTML: &str = "<html><head><title>Error</title></head>\
                            <body><h1>Internal Server Error</h1><p>Proxy café down</p></body></html>";
        let (client, _) = plain_client(500, HTML);
        let err = client.describe_metadata().await.unwrap_err();

        match &err.kind {
            ErrorKind::Http {
                status,
                body,
                omitted_bytes,
            } => {
                assert_eq!(*status, 500);
                assert_eq!(body, HTML);
                assert_eq!(*omitted_bytes, 0);
            }
            other => panic!("expected Http, got {other:?}"),
        }
        assert_eq!(
            err.to_string(),
            format!("Metadata API returned HTTP status 500: {HTML}")
        );
        assert!(std::error::Error::source(&err).is_none());
    }

    #[tokio::test]
    async fn test_http_error_does_not_show_a_session_id_of_the_body() {
        const BODY: &str = "<html><body>request was <sessionId>\
                            00Dxx0000001abcEAA!AQEAQNPSomeLongTokenBody123</sessionId></body></html>";
        let (client, _) = plain_client(500, BODY);
        let err = client.describe_metadata().await.unwrap_err();

        let shown = format!("{err} {err:?}");
        assert!(!shown.contains("AQEAQNPSomeLongTokenBody123"), "{shown}");
        assert_eq!(
            err.to_string(),
            "Metadata API returned HTTP status 500: <html><body>request was \
             <sessionId>[REDACTED]</sessionId></body></html>"
        );
    }

    #[tokio::test]
    async fn test_http_error_cuts_a_long_body_at_a_character_boundary_and_says_so() {
        // 2047 one-byte characters, then two-byte characters: the cut at 2048 bytes would
        // split the first of them.
        static BODY: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| ["a".repeat(2047), "é".repeat(100)].concat());
        let (client, _) = plain_client(502, &BODY);
        let err = client.describe_metadata().await.unwrap_err();

        match &err.kind {
            ErrorKind::Http {
                status: 502,
                body,
                omitted_bytes,
            } => {
                assert_eq!(*body, "a".repeat(2047));
                assert_eq!(*omitted_bytes, 200);
            }
            other => panic!("expected Http, got {other:?}"),
        }
        assert!(
            err.to_string()
                .ends_with("a (the body is cut here; 200 more bytes are not shown)"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn test_http_error_with_an_empty_body_says_so() {
        let (client, _) = plain_client(504, "");
        let err = client.describe_metadata().await.unwrap_err();
        assert_eq!(
            err.to_string(),
            "Metadata API returned HTTP status 504 with an empty body"
        );
    }

    #[tokio::test]
    async fn test_http_status_is_a_number_on_a_non_2xx_reply_without_a_fault() {
        let (client, _) = plain_client(503, "Service Unavailable");
        let err = client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap_err();
        assert_eq!(err.http_status(), Some(503));
    }

    #[tokio::test]
    async fn test_http_status_is_absent_on_a_fault_and_on_an_unparsable_success() {
        let (client, _) = plain_client(500, FAULT_BODY);
        let fault = client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap_err();
        assert_eq!(fault.http_status(), None);

        let (client, _) = plain_client(200, "not xml");
        let unparsable = client
            .check_deploy_status("0Af000000000001", false)
            .await
            .unwrap_err();
        assert_eq!(unparsable.http_status(), None);
    }

    #[tokio::test]
    async fn test_an_operation_is_the_one_element_of_the_body_of_an_envelope_without_a_header() {
        let (client, seen) = plain_client(200, OK_BODY);
        let _ = client.describe_metadata().await;
        let seen = seen.lock().unwrap();
        let paths: Vec<Vec<(String, String)>> = elements(&seen[0])
            .into_iter()
            .map(|(path, _)| path)
            .filter(|path| path.len() <= 3)
            .collect();
        assert_eq!(
            paths,
            [
                path(&[(SOAP_NAMESPACE, "Envelope")]),
                path(&[(SOAP_NAMESPACE, "Envelope"), (SOAP_NAMESPACE, "Body")]),
                path(&[
                    (SOAP_NAMESPACE, "Envelope"),
                    (SOAP_NAMESPACE, "Body"),
                    (METADATA_NAMESPACE, "describeMetadata"),
                ]),
            ]
        );
    }

    #[tokio::test]
    async fn test_a_reply_of_another_operation_is_a_parse_error() {
        let (client, _) = plain_client(200, OK_BODY);
        let result = client.check_deploy_status("0Af", false).await.unwrap();
        assert_eq!(result.status, DeployStatus::InProgress);

        let (client, _) = plain_client(200, OK_BODY);
        let error = client.describe_metadata().await.unwrap_err();
        match &error.kind {
            ErrorKind::Parse(text) => assert!(
                text.contains("checkDeployStatusResponse, not describeMetadataResponse"),
                "{text}"
            ),
            other => panic!("expected Parse, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_a_parse_error_does_not_show_a_session_id_of_the_reply() {
        const SESSION: &str = "00Dxx0000001abcEAA!AQEAQNPSomeLongTokenBody123";
        const REPLY: &str = r#"<soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/"><soapenv:Body><checkDeployStatusResponse><result><status>00Dxx0000001abcEAA!AQEAQNPSomeLongTokenBody123</status></result></checkDeployStatusResponse></soapenv:Body></soapenv:Envelope>"#;
        assert!(REPLY.contains(SESSION));

        let (client, _) = plain_client(200, REPLY);
        let error = client.check_deploy_status("0Af", false).await.unwrap_err();

        assert!(matches!(error.kind, ErrorKind::Parse(_)), "{error:?}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("AQEAQNPSomeLongTokenBody123"), "{shown}");
        assert!(std::error::Error::source(&error).is_none());
    }
}
