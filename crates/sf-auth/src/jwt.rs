//! JWT Bearer authentication flow.

use std::collections::HashMap;

use busbar_sf_client::SfHttpClient;
use jiff::{SignedDuration, Timestamp};
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::Serialize;
use tracing::debug;

use crate::credentials::SalesforceCredentials;
use crate::error::Result;
use crate::oauth::{default_http_client, read_token_reply, LazyClient};

/// JWT Bearer authentication for server-to-server integration.
///
/// This flow is ideal for automated processes that don't require user interaction.
/// Requires a connected app with a certificate configured.
///
/// The private key is not shown in `Debug` output.
#[derive(Clone)]
pub struct JwtAuth {
    /// Consumer key (client_id) from the connected app.
    consumer_key: String,
    /// Username of the Salesforce user to authenticate as.
    username: String,
    /// Private key for signing the JWT (PEM format).
    private_key: Vec<u8>,
    /// Token expiration duration (default: 3 minutes).
    expiration: SignedDuration,
    /// Client supplied by the caller; the default client is built when
    /// authenticating without one.
    http_client: Option<SfHttpClient>,
    /// The default client, built by the first authentication that needs it.
    default_http: LazyClient,
}

impl std::fmt::Debug for JwtAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwtAuth")
            .field("consumer_key", &self.consumer_key)
            .field("username", &self.username)
            .field("private_key", &"[REDACTED]")
            .field("expiration", &self.expiration)
            .finish_non_exhaustive()
    }
}

impl JwtAuth {
    /// Create a new JWT authenticator.
    ///
    /// # Arguments
    ///
    /// * `consumer_key` - The consumer key from the connected app
    /// * `username` - The Salesforce username to authenticate as
    /// * `private_key` - The private key in PEM format (RSA)
    ///
    /// Present with the `reqwest` feature; without it use
    /// [`with_http_client`](Self::with_http_client).
    #[cfg(feature = "reqwest")]
    pub fn new(
        consumer_key: impl Into<String>,
        username: impl Into<String>,
        private_key: impl Into<Vec<u8>>,
    ) -> Self {
        Self::build(consumer_key, username, private_key, None)
    }

    fn build(
        consumer_key: impl Into<String>,
        username: impl Into<String>,
        private_key: impl Into<Vec<u8>>,
        http_client: Option<SfHttpClient>,
    ) -> Self {
        Self {
            consumer_key: consumer_key.into(),
            username: username.into(),
            private_key: private_key.into(),
            expiration: SignedDuration::from_mins(3),
            http_client,
            default_http: LazyClient::default(),
        }
    }

    /// Create a new JWT authenticator that sends its token request through
    /// `http_client`.
    ///
    /// The arguments are those of [`JwtAuth::new`].
    pub fn with_http_client(
        consumer_key: impl Into<String>,
        username: impl Into<String>,
        private_key: impl Into<Vec<u8>>,
        http_client: SfHttpClient,
    ) -> Self {
        Self::build(consumer_key, username, private_key, Some(http_client))
    }

    /// Load the private key from a file.
    ///
    /// Present with the `reqwest` feature.
    #[cfg(feature = "reqwest")]
    pub fn from_key_file(
        consumer_key: impl Into<String>,
        username: impl Into<String>,
        key_path: impl AsRef<std::path::Path>,
    ) -> Result<Self> {
        let private_key = std::fs::read(key_path.as_ref())?;
        Ok(Self::new(consumer_key, username, private_key))
    }

    /// Set the JWT expiration duration.
    pub fn with_expiration(mut self, expiration: SignedDuration) -> Self {
        self.expiration = expiration;
        self
    }

    /// Generate a signed JWT assertion.
    fn generate_assertion(&self, audience: &str) -> Result<String> {
        let iat = Timestamp::now().as_second();
        let exp = iat.saturating_add(self.expiration.as_secs());

        let claims = JwtClaims {
            iss: self.consumer_key.clone(),
            sub: self.username.clone(),
            aud: audience.to_string(),
            exp,
            iat,
        };

        let header = Header::new(Algorithm::RS256);
        let key = EncodingKey::from_rsa_pem(&self.private_key)?;

        let token = encode(&header, &claims, &key)?;
        Ok(token)
    }

    /// Authenticate using the JWT Bearer flow.
    ///
    /// # Arguments
    ///
    /// * `login_url` - The Salesforce login URL (e.g., "<https://login.salesforce.com>")
    ///
    /// # Returns
    ///
    /// Credentials containing the access token and instance URL.
    ///
    /// Sends one request, to `{login_url}/services/oauth2/token`, and no
    /// other.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Json`](crate::ErrorKind::Json) whose source is an
    /// [`IncompleteTokenReply`](crate::IncompleteTokenReply) when a successful
    /// reply holds an access token but no usable `instance_url`;
    /// [`Error::incomplete_token_reply`](crate::Error::incomplete_token_reply)
    /// returns it. That access token is live and is not revoked.
    pub async fn authenticate(&self, login_url: &str) -> Result<SalesforceCredentials> {
        let assertion = self.generate_assertion(login_url)?;

        debug!(login_url, "Authenticating with JWT Bearer flow");

        let client = match &self.http_client {
            Some(client) => client.clone(),
            None => self.default_http.get_or_build(default_http_client)?,
        };

        let form_data = HashMap::from([
            (
                "grant_type".to_string(),
                "urn:ietf:params:oauth:grant-type:jwt-bearer".to_string(),
            ),
            ("assertion".to_string(), assertion),
        ]);

        let response = client
            .send_once(
                client
                    .post(format!("{}/services/oauth2/token", login_url))
                    .form(form_data),
            )
            .await?;

        let token_response = read_token_reply(response).await?;

        Ok(SalesforceCredentials::new(
            token_response.instance_url,
            token_response.access_token,
            busbar_sf_client::DEFAULT_API_VERSION,
        ))
    }

    /// Authenticate using the JWT Bearer flow for production.
    pub async fn authenticate_production(&self) -> Result<SalesforceCredentials> {
        self.authenticate(crate::PRODUCTION_LOGIN_URL).await
    }

    /// Authenticate using the JWT Bearer flow for sandbox.
    pub async fn authenticate_sandbox(&self) -> Result<SalesforceCredentials> {
        self.authenticate(crate::SANDBOX_LOGIN_URL).await
    }
}

/// JWT claims for Salesforce OAuth.
#[derive(Debug, Serialize)]
struct JwtClaims {
    /// Issuer (consumer key).
    iss: String,
    /// Subject (username).
    sub: String,
    /// Audience (login URL).
    aud: String,
    /// Expiration time (Unix timestamp).
    exp: i64,
    /// Issued at time (Unix timestamp).
    iat: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{Error, ErrorKind};

    // Note: Full JWT tests require a valid private key
    // These are basic structure tests

    /// Generates an RSA key for one test and returns it as PKCS#8 PEM. No
    /// key is stored in the repository.
    fn generated_key() -> String {
        use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
        use aws_lc_rs::rsa::{KeyPair, KeySize};
        use base64::{engine::general_purpose::STANDARD, Engine as _};

        let pair = KeyPair::generate(KeySize::Rsa2048).unwrap();
        let der: Pkcs8V1Der<'_> = pair.as_der().unwrap();
        let encoded = STANDARD.encode(der.as_ref());
        let mut pem = String::new();
        pem.push_str("-----BEGIN ");
        pem.push_str("PRIVATE KEY-----\n");
        for line in encoded.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(line).unwrap());
            pem.push('\n');
        }
        pem.push_str("-----END ");
        pem.push_str("PRIVATE KEY-----\n");
        pem
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn debug_does_not_show_the_private_key() {
        let auth = JwtAuth::new("consumer_key", "user@example.com", "KEY-BYTES-123");
        let debug = format!("{auth:?}");
        assert!(!debug.contains("KEY-BYTES-123"));
        assert!(!debug.contains("75, 69, 89"));
    }

    #[tokio::test]
    async fn authenticate_sends_through_the_supplied_client() {
        use crate::test_transport::{client_over, form_fields, recording};

        let (service, seen) = recording(
            200,
            r#"{"access_token":"A1","instance_url":"https://example.my.salesforce.com"}"#,
        );
        let auth = JwtAuth::with_http_client(
            "consumer_key",
            "user@example.com",
            generated_key(),
            client_over(service),
        );

        let creds = auth
            .authenticate("https://login.example.com")
            .await
            .unwrap();

        assert_eq!(
            crate::Credentials::instance_url(&creds),
            "https://example.my.salesforce.com"
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].uri().to_string(),
            "https://login.example.com/services/oauth2/token"
        );
        let fields = form_fields(&seen[0]);
        assert!(fields.contains(&(
            "grant_type".to_string(),
            "urn:ietf:params:oauth:grant-type:jwt-bearer".to_string()
        )));
        assert!(fields.iter().any(|(key, _)| key == "assertion"));
    }

    async fn authenticate_with(
        key: &str,
        status: u16,
        body: &str,
    ) -> Result<SalesforceCredentials> {
        use crate::test_transport::{client_over, recording};

        let body: &'static str = Box::leak(body.to_string().into_boxed_str());
        let (service, _) = recording(status, body);
        let auth = JwtAuth::with_http_client(
            "consumer_key",
            "user@example.com",
            key,
            client_over(service),
        );
        auth.authenticate("https://login.example.com").await
    }

    fn error_texts(err: &Error) -> Vec<String> {
        let mut texts = vec![format!("{err:?}"), err.to_string()];
        let mut source = std::error::Error::source(err);
        while let Some(cause) = source {
            texts.push(format!("{cause:?}"));
            texts.push(cause.to_string());
            source = cause.source();
        }
        texts
    }

    #[tokio::test]
    async fn an_optional_member_of_the_wrong_type_does_not_lose_the_token() {
        use crate::Credentials;

        let key = generated_key();
        for member in ["scope", "id", "token_type", "refresh_token"] {
            for wrong in [
                "12345",
                r#"{"k":"MARKER-1"}"#,
                r#"["MARKER-1"]"#,
                "true",
                "null",
            ] {
                let body = format!(
                    r#"{{"access_token":"A1","instance_url":"https://example.my.salesforce.com","{member}":{wrong}}}"#
                );
                let creds = authenticate_with(&key, 200, &body)
                    .await
                    .unwrap_or_else(|err| panic!("{body}: {:?}", err.kind));
                assert_eq!(creds.access_token(), "A1", "{body}");
                assert_eq!(creds.instance_url(), "https://example.my.salesforce.com");
            }
        }
    }

    #[tokio::test]
    async fn a_malformed_success_reply_is_a_fixed_error_without_reply_text() {
        let key = generated_key();
        let cases = [
            (
                r#"{"instance_url":"https://x.example.com","note":"MARKER-1"}"#,
                "access_token",
            ),
            (
                r#"{"access_token":12345,"instance_url":"https://x.example.com"}"#,
                "access_token",
            ),
            (
                r#"{"access_token":{"k":"MARKER-1"},"instance_url":"https://x.example.com"}"#,
                "access_token",
            ),
            (
                r#"{"access_token":"","instance_url":"https://x.example.com"}"#,
                "access_token",
            ),
            (
                r#"{"access_token":"  ","instance_url":"https://x.example.com"}"#,
                "access_token",
            ),
            (r#"{"access_token":"A1","note":"MARKER-1"}"#, "instance_url"),
            (
                r#"{"access_token":"A1","instance_url":12345}"#,
                "instance_url",
            ),
            (r#"{"access_token":"A1","instance_url":""}"#, "instance_url"),
            (r#"["MARKER-1"]"#, "JSON object"),
            (r#"MARKER-1 not json"#, "JSON object"),
        ];
        for (body, names) in cases {
            let err = authenticate_with(&key, 200, body).await.unwrap_err();
            assert!(
                matches!(&err.kind, ErrorKind::Json(message) if message.contains(names)),
                "{body}: {:?}",
                err.kind
            );
            // Only a reply that holds a usable access token has a source.
            assert_eq!(
                err.incomplete_token_reply().is_some(),
                names == "instance_url",
                "{body}"
            );
            if names != "instance_url" {
                assert!(err.source.is_none(), "{body}");
            }
            for text in error_texts(&err) {
                assert!(!text.contains("MARKER-1"), "{body}: {text}");
                assert!(!text.contains("12345"), "{body}: {text}");
            }
        }
    }

    #[tokio::test]
    async fn a_token_without_a_usable_instance_url_is_given_to_the_caller_and_not_revoked() {
        use crate::test_transport::{client_over, sequence};
        use crate::ReplyInstanceUrl;

        let key = generated_key();
        for (body, instance_url) in [
            (
                r#"{"access_token":"A1","note":"MARKER-1"}"#,
                ReplyInstanceUrl::Absent,
            ),
            (
                r#"{"access_token":"A1","instance_url":""}"#,
                ReplyInstanceUrl::Url(String::new()),
            ),
            (
                r#"{"access_token":"A1","instance_url":12345}"#,
                ReplyInstanceUrl::NotText,
            ),
        ] {
            // A second request would be answered; none must be sent.
            let (service, seen) = sequence(vec![(200, body), (200, "")]);
            let auth = JwtAuth::with_http_client(
                "consumer_key",
                "user@example.com",
                key.as_str(),
                client_over(service),
            );
            let err = auth
                .authenticate("https://login.example.com")
                .await
                .unwrap_err();
            assert!(
                matches!(&err.kind, ErrorKind::Json(message) if message.contains("instance_url")),
                "{body}: {:?}",
                err.kind
            );
            let incomplete = err
                .incomplete_token_reply()
                .unwrap_or_else(|| panic!("{body}: {:?}", err.kind));
            assert_eq!(incomplete.access_token().expose_secret(), "A1", "{body}");
            assert_eq!(incomplete.instance_url(), &instance_url, "{body}");
            for text in error_texts(&err) {
                assert!(!text.contains("A1"), "{body}: {text}");
                assert!(!text.contains("MARKER-1"), "{body}: {text}");
            }
            let seen = seen.lock().unwrap();
            let uris: Vec<String> = seen.iter().map(|r| r.uri().to_string()).collect();
            assert_eq!(
                uris,
                ["https://login.example.com/services/oauth2/token"],
                "{body}"
            );
        }
    }

    #[tokio::test]
    async fn a_reply_with_no_token_sends_no_revocation() {
        use crate::test_transport::{client_over, sequence};

        let key = generated_key();
        for body in [
            r#"{"instance_url":"https://x.example.com"}"#,
            r#"{"access_token":"  ","instance_url":"https://x.example.com"}"#,
            r#"{"access_token":"\t","instance_url":""}"#,
            r#"{"access_token":12345}"#,
        ] {
            let (service, seen) = sequence(vec![(200, body)]);
            let auth = JwtAuth::with_http_client(
                "consumer_key",
                "user@example.com",
                key.as_str(),
                client_over(service),
            );
            let err = auth
                .authenticate("https://login.example.com")
                .await
                .unwrap_err();
            assert!(err.incomplete_token_reply().is_none(), "{body}");
            assert_eq!(seen.lock().unwrap().len(), 1, "{body}");
        }
    }

    #[tokio::test]
    async fn a_well_formed_error_reply_produces_the_same_error() {
        let key = generated_key();
        let body =
            r#"{"error":"invalid_grant","error_description":"expired access/refresh token"}"#;
        let err = authenticate_with(&key, 400, body).await.unwrap_err();
        assert_eq!(
            err.to_string(),
            "OAuth error: invalid_grant - expired access/refresh token"
        );
        assert!(err.source.is_none());
    }

    #[tokio::test]
    async fn a_malformed_error_reply_is_a_fixed_error_without_reply_text() {
        let key = generated_key();
        let cases = [
            r#"{"error":12345}"#,
            r#"{"error":"invalid_grant"}"#,
            r#"{"error":"invalid_grant","error_description":12345}"#,
            r#"{"error":{"k":"MARKER-1"},"error_description":"d"}"#,
            r#"{"error":"MARKER-1 x","error_description":"d"}"#,
            r#"["MARKER-1"]"#,
            r#"MARKER-1 not json"#,
            "",
        ];
        for body in cases {
            let err = authenticate_with(&key, 400, body).await.unwrap_err();
            assert!(err.source.is_none(), "{body}: {err:?}");
            for text in error_texts(&err) {
                assert!(!text.contains("MARKER-1"), "{body}: {text}");
                assert!(!text.contains("12345"), "{body}: {text}");
            }
        }
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn test_jwt_auth_creation() {
        let auth = JwtAuth::new(
            "consumer_key",
            "user@example.com",
            b"fake_private_key".to_vec(),
        );

        assert_eq!(auth.consumer_key, "consumer_key");
        assert_eq!(auth.username, "user@example.com");
    }

    #[cfg(feature = "reqwest")]
    fn claims_of(assertion: &str) -> serde_json::Value {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        let payload = assertion.split('.').nth(1).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn claims_hold_whole_seconds_and_the_default_lifetime() {
        let auth = JwtAuth::new("key", "user", generated_key());
        let claims = claims_of(
            &auth
                .generate_assertion("https://login.example.com")
                .unwrap(),
        );
        let iat = claims["iat"].as_i64().unwrap();
        let exp = claims["exp"].as_i64().unwrap();
        assert_eq!(exp - iat, 180);
        assert!(claims["iat"].is_i64() && claims["exp"].is_i64());
        assert_eq!(claims["aud"], "https://login.example.com");
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn claims_hold_the_chosen_lifetime() {
        let auth = JwtAuth::new("key", "user", generated_key())
            .with_expiration(SignedDuration::from_mins(5));
        let claims = claims_of(&auth.generate_assertion("https://x").unwrap());
        assert_eq!(
            claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
            300
        );
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn test_jwt_auth_with_expiration() {
        let auth = JwtAuth::new("key", "user", b"key".to_vec())
            .with_expiration(SignedDuration::from_mins(5));

        assert_eq!(auth.expiration, SignedDuration::from_mins(5));
    }
}
