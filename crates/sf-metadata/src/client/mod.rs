//! Metadata API client.

#[cfg(feature = "reqwest")]
use busbar_sf_auth::{Credentials, SalesforceCredentials};
use busbar_sf_client::{Placement, SalesforceClient, SoapApi, SOAP_ENVELOPE_OPEN};

use crate::error::{Error, ErrorKind, Result};
use crate::types::DEFAULT_API_VERSION;

mod crud_sync;
mod deploy;
mod describe;
mod list;
mod retrieve;
#[cfg(feature = "typed")]
mod typed_deploy;
mod xml_helpers;

/// Salesforce Metadata API client.
///
/// The client holds no access token. Every request carries a
/// [`Placement::SoapSessionHeader`] for [`SoapApi::Metadata`]; the transport of the wrapped
/// [`SalesforceClient`] writes the credential just before sending.
#[derive(Debug, Clone)]
pub struct MetadataClient {
    client: SalesforceClient,
    api_version: String,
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
        Self {
            client,
            api_version: DEFAULT_API_VERSION.to_string(),
        }
    }

    /// Set the API version.
    pub fn with_api_version(mut self, version: impl Into<String>) -> Self {
        self.api_version = version.into();
        self
    }

    /// Get the current API version.
    pub fn api_version(&self) -> &str {
        &self.api_version
    }

    /// Get the Metadata API SOAP endpoint URL.
    pub(crate) fn metadata_url(&self) -> String {
        format!(
            "{}/services/Soap/m/{}",
            self.client.instance_url(),
            self.api_version
        )
    }

    /// Send one SOAP operation and return the response body.
    ///
    /// `body` is the operation element. The envelope around it is fixed and
    /// carries no credential. A SOAP fault in the reply is an error whatever
    /// the HTTP status; any other non-2xx status is an error naming the
    /// status.
    pub(crate) async fn call(&self, soap_action: &str, body: &str) -> Result<String> {
        let envelope = format!("{SOAP_ENVELOPE_OPEN}<soap:Body>{body}</soap:Body></soap:Envelope>");
        let request = self
            .client
            .post(&self.metadata_url())
            .xml(envelope)
            .header("Content-Type", "text/xml;charset=UTF-8")
            .header("SOAPAction", soap_action)
            .credential(Placement::SoapSessionHeader(SoapApi::Metadata));

        let response = self.client.send_once(request).await?;
        let status = response.status();
        let success = response.is_success();
        let text = response.text().await?;

        if let Some(fault) = self.parse_soap_fault(&text) {
            return Err(Error::new(ErrorKind::SoapFault(fault)));
        }
        if !success {
            return Err(Error::from_status(status));
        }
        Ok(text)
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use std::convert::Infallible;
    use std::sync::{Arc, Mutex};

    use busbar_sf_client::{
        AccessToken, Authorize, ClientConfig, Placement, SalesforceClient, SfHttpClient,
        SOAP_ENVELOPE_OPEN,
    };
    use bytes::Bytes;

    use super::*;
    use crate::error::ErrorKind;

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

    pub(crate) fn body_text(request: &http::Request<Bytes>) -> &str {
        std::str::from_utf8(request.body()).unwrap()
    }

    const OK_BODY: &str = "<checkDeployStatusResponse><result><done>false</done><id>0Af000000000001</id><status>InProgress</status><success>false</success></result></checkDeployStatusResponse>";

    const FAULT_BODY: &str = r#"<?xml version="1.0" encoding="UTF-8"?><soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/" xmlns:sf="http://soap.sforce.com/2006/04/metadata"><soapenv:Body><soapenv:Fault><faultcode>sf:INVALID_SESSION_ID</faultcode><faultstring>INVALID_SESSION_ID: Invalid Session ID found in SessionHeader: Illegal Session</faultstring></soapenv:Fault></soapenv:Body></soapenv:Envelope>"#;

    #[test]
    fn test_client_creation() {
        let client = MetadataClient::from_parts("https://test.salesforce.com", "token123").unwrap();
        assert_eq!(client.api_version, DEFAULT_API_VERSION);
    }

    #[test]
    fn test_from_parts_refuses_an_instance_url_without_an_origin() {
        assert!(MetadataClient::from_parts("not a url", "token123").is_err());
    }

    #[test]
    fn test_client_with_version() {
        let client = MetadataClient::from_parts("https://test.salesforce.com", "token123")
            .unwrap()
            .with_api_version("58.0");
        assert_eq!(client.api_version, "58.0");
    }

    #[test]
    fn test_metadata_url_construction() {
        let client = MetadataClient::from_parts("https://na1.salesforce.com", "token")
            .unwrap()
            .with_api_version("62.0");
        assert_eq!(
            client.metadata_url(),
            "https://na1.salesforce.com/services/Soap/m/62.0"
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
        assert!(body_text(request).starts_with(SOAP_ENVELOPE_OPEN));
        assert!(!request.headers().contains_key(http::header::AUTHORIZATION));
        assert!(!body_text(request).contains("SessionHeader"));
        assert!(!body_text(request).contains(TOKEN));
        assert_eq!(
            request.extensions().get::<Placement>(),
            Some(&Placement::SoapSessionHeader(SoapApi::Metadata))
        );
        assert_eq!(
            request.uri().to_string(),
            format!("https://na1.salesforce.com/services/Soap/m/{DEFAULT_API_VERSION}")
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
        let body = body_text(request);
        assert!(body.starts_with(SOAP_ENVELOPE_OPEN));
        assert!(body.contains(&format!(
            r#"<SessionHeader xmlns="http://soap.sforce.com/2006/04/metadata"><sessionId>{TOKEN}</sessionId></SessionHeader>"#
        )));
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

        assert!(matches!(err.kind, ErrorKind::Http(_)), "{err:?}");
        assert!(err.to_string().contains("503"), "{err}");
        assert_eq!(seen.lock().unwrap().len(), 1);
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
    async fn test_every_operation_sends_the_fixed_envelope_around_its_element() {
        let (client, seen) = plain_client(200, OK_BODY);
        let _ = client.describe_metadata().await;
        let seen = seen.lock().unwrap();
        let body = body_text(&seen[0]);
        assert!(body.starts_with(&format!("{SOAP_ENVELOPE_OPEN}<soap:Body>")));
        assert!(body.ends_with("</soap:Body></soap:Envelope>"));
        assert!(!body.contains("<soap:Header>"));
    }
}
