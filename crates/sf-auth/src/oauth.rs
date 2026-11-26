//! OAuth 2.0 authentication flows.
//!
//! This module provides secure OAuth 2.0 flows for Salesforce authentication:
//! - **Web Server Flow** - For web applications with user interaction
//! - **JWT Bearer Flow** - For server-to-server integration (see jwt.rs)
//! - **Refresh Token** - For refreshing expired access tokens
//!
//! Note: Device Code Flow has been intentionally excluded as it is being
//! deprecated due to security concerns.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[cfg(feature = "reqwest")]
use busbar_sf_client::{ClientConfig, ReqwestService};
use busbar_sf_client::{Placement, Response, SfHttpClient};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::credentials::SalesforceCredentials;
use crate::error::{Error, ErrorKind, Result};
use crate::incomplete_token_reply::IncompleteTokenReply;
use crate::token_exchange::{
    is_error_code, read_exchange_response, token_endpoint, ClientId, HandlerName, SubjectToken,
    TokenExchangeResponse, UNRECOGNIZED_ERROR_CODE,
};

/// The `grant_type` of a token exchange request.
const TOKEN_EXCHANGE_GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";

/// The `subject_token_type` of a JWT subject token.
const JWT_SUBJECT_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:jwt";

fn token_error(error: OAuthErrorResponse) -> Error {
    Error::new(ErrorKind::OAuth {
        error: error.error,
        description: error.error_description,
    })
}

/// Reads a token endpoint reply: a [`TokenResponse`] on success, an
/// [`ErrorKind::OAuth`] built by [`parse_error_response`] otherwise. It sends
/// no request.
pub(crate) async fn read_token_reply(response: Response) -> Result<TokenResponse> {
    let status = response.status();
    let success = response.is_success();
    let body = response.text().await?;
    if !success {
        return Err(parse_error_response(status, &body));
    }
    parse_token_response(&body)
}

/// Sends one revocation request for `token` to `login_url`. A blank token is
/// no token: nothing is sent and the result is success.
async fn send_revocation(http: &SfHttpClient, token: &str, login_url: &str) -> Result<()> {
    if token.trim().is_empty() {
        return Ok(());
    }
    let form_data = HashMap::from([("token".to_string(), token.to_string())]);
    let response = http
        .send_once(
            http.post(format!("{}/services/oauth2/revoke", login_url))
                .form(form_data),
        )
        .await?;
    read_revocation_response(response).await
}

/// Builds the error for a token endpoint reply whose status is not a success.
///
/// A body that is a JSON object becomes [`ErrorKind::OAuth`]. Its `error` is
/// the reply's `error` member when that is text of the shape
/// [`is_error_code`] accepts, and a fixed placeholder otherwise. Its
/// description is the reply's `error_description` when that is text, and a
/// fixed sentence naming the status otherwise. A body that is not a JSON
/// object becomes [`ErrorKind::Http`] naming the status. No error has a source,
/// and no message holds a part of the reply other than the two accepted
/// members.
pub(crate) fn parse_error_response(status: u16, body: &str) -> Error {
    let Ok(serde_json::Value::Object(members)) = serde_json::from_str(body) else {
        return Error::new(ErrorKind::Http(format!(
            "token endpoint reply with status {status} is not a JSON object"
        )));
    };
    let text = |name: &str| members.get(name).and_then(serde_json::Value::as_str);
    let error = match text("error") {
        Some(code) if is_error_code(code) => code,
        _ => UNRECOGNIZED_ERROR_CODE,
    };
    let description = text("error_description")
        .map(str::to_string)
        .unwrap_or_else(|| format!("token endpoint refused with status {status}"));
    Error::new(ErrorKind::OAuth {
        error: error.to_string(),
        description,
    })
}

/// Builds a [`TokenResponse`] from a successful reply.
///
/// `access_token` and `instance_url` are required: each must be text that is
/// not empty or only white space, or the result is an error. The optional
/// members are `refresh_token`, `id`, `token_type`, `scope`, `signature` and
/// `issued_at`; each is read as absent when it is missing or is not a string,
/// so none of them turns a reply into an error. A reply that holds an access
/// token but no usable `instance_url` is an error whose source is an
/// [`IncompleteTokenReply`] holding that token. The error messages are fixed
/// and hold no part of the reply.
pub(crate) fn parse_token_response(body: &str) -> Result<TokenResponse> {
    let json_error = |message: &str| Error::new(ErrorKind::Json(message.to_string()));
    let Ok(serde_json::Value::Object(members)) = serde_json::from_str(body) else {
        return Err(json_error("token endpoint reply is not a JSON object"));
    };
    let text = |name: &str| {
        members
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let required = |name: &str| text(name).filter(|value| !value.trim().is_empty());
    let access_token = required("access_token")
        .ok_or_else(|| json_error("token endpoint reply has no access_token string"))?;
    let Some(instance_url) = required("instance_url") else {
        return Err(IncompleteTokenReply::read(access_token, &members)
            .into_error("token endpoint reply has no instance_url string"));
    };
    Ok(TokenResponse {
        access_token,
        refresh_token: text("refresh_token"),
        instance_url,
        id: text("id"),
        token_type: text("token_type"),
        scope: text("scope"),
        signature: text("signature"),
        issued_at: text("issued_at"),
    })
}

/// Reads a revocation reply. A non-JSON failure is
/// [`ErrorKind::Http`] naming the status.
async fn read_revocation_response(response: Response) -> Result<()> {
    if !response.is_success() {
        // Salesforce may return non-JSON (HTML, empty body).
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if let Ok(error) = serde_json::from_str::<OAuthErrorResponse>(&body) {
            return Err(token_error(error));
        }
        return Err(Error::new(ErrorKind::Http(format!(
            "Token revocation failed with status {status}"
        ))));
    }
    Ok(())
}

/// The client the constructors without a client argument build.
#[cfg(feature = "reqwest")]
pub(crate) fn default_http_client() -> Result<SfHttpClient> {
    Ok(SfHttpClient::new(ClientConfig::default())?)
}

/// Without the `reqwest` feature no constructor leaves the client out, so
/// this is not reached; it refuses rather than panics.
#[cfg(not(feature = "reqwest"))]
pub(crate) fn default_http_client() -> Result<SfHttpClient> {
    Err(no_default_transport())
}

/// The client of the token exchange when the caller supplies none: its
/// transport follows no redirect.
#[cfg(feature = "reqwest")]
fn default_no_redirect_http_client() -> Result<SfHttpClient> {
    let config = ClientConfig::default();
    let service = ReqwestService::without_redirects(&config)?;
    Ok(SfHttpClient::with_service(service, config))
}

/// Without the `reqwest` feature this refuses rather than panics.
#[cfg(not(feature = "reqwest"))]
fn default_no_redirect_http_client() -> Result<SfHttpClient> {
    Err(no_default_transport())
}

/// A default client built at most once and shared by the clones of the value
/// that holds it.
///
/// Building a client loads the TLS roots and starts a connection pool, so
/// the first request builds it and later requests reuse it. A failed build
/// is not remembered: the next request tries again.
#[derive(Clone, Default)]
pub(crate) struct LazyClient(Arc<Mutex<Option<SfHttpClient>>>);

impl LazyClient {
    /// The held client, built with `build` when none is held yet.
    pub(crate) fn get_or_build(
        &self,
        build: impl FnOnce() -> Result<SfHttpClient>,
    ) -> Result<SfHttpClient> {
        // A panic in `build` leaves the slot as it was, so a poisoned lock
        // still guards a valid value.
        let mut held = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(client) = held.as_ref() {
            return Ok(client.clone());
        }
        let client = build()?;
        *held = Some(client.clone());
        Ok(client)
    }
}

/// The error for a request that has no client to send through.
#[cfg(not(feature = "reqwest"))]
fn no_default_transport() -> Error {
    Error::new(ErrorKind::Config(
        "no HTTP client: the `reqwest` feature is off and none was supplied".to_string(),
    ))
}

/// OAuth 2.0 configuration for a connected app.
///
/// Sensitive fields like `consumer_secret` are redacted in Debug output
/// to prevent accidental exposure in logs.
#[derive(Clone)]
pub struct OAuthConfig {
    /// Consumer key (client_id).
    pub consumer_key: String,
    /// Consumer secret (client_secret). Optional for some flows.
    consumer_secret: Option<String>,
    /// Redirect URI for web flow.
    pub redirect_uri: Option<String>,
    /// Scopes to request.
    pub scopes: Vec<String>,
}

impl std::fmt::Debug for OAuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthConfig")
            .field("consumer_key", &self.consumer_key)
            .field("consumer_secret", &"[REDACTED]")
            .field("redirect_uri", &self.redirect_uri)
            .field("scopes", &self.scopes)
            .finish()
    }
}

impl OAuthConfig {
    /// Create a new OAuth config.
    pub fn new(consumer_key: impl Into<String>) -> Self {
        Self {
            consumer_key: consumer_key.into(),
            consumer_secret: None,
            redirect_uri: None,
            scopes: vec!["api".to_string(), "refresh_token".to_string()],
        }
    }

    /// Set the consumer secret.
    pub fn with_secret(mut self, secret: impl Into<String>) -> Self {
        self.consumer_secret = Some(secret.into());
        self
    }

    /// Get the consumer secret (for internal use).
    pub(crate) fn consumer_secret(&self) -> Option<&str> {
        self.consumer_secret.as_deref()
    }

    /// Set the redirect URI.
    pub fn with_redirect_uri(mut self, uri: impl Into<String>) -> Self {
        self.redirect_uri = Some(uri.into());
        self
    }

    /// Set the scopes.
    pub fn with_scopes(mut self, scopes: Vec<String>) -> Self {
        self.scopes = scopes;
        self
    }
}

/// OAuth client for authenticating with Salesforce.
#[derive(Clone)]
pub struct OAuthClient {
    config: OAuthConfig,
    /// Client supplied by the caller; the default client is built when a
    /// request is sent without one.
    http_client: Option<SfHttpClient>,
    /// The default client, built by the first request that needs it.
    default_http: LazyClient,
    /// The default client of the token exchange, whose transport follows no
    /// redirect, built by the first exchange.
    default_exchange_http: LazyClient,
}

impl std::fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl OAuthClient {
    /// Create a new OAuth client that sends with a default [`SfHttpClient`],
    /// built when the first request is sent.
    ///
    /// Present with the `reqwest` feature; without it use
    /// [`with_http_client`](Self::with_http_client).
    #[cfg(feature = "reqwest")]
    pub fn new(config: OAuthConfig) -> Self {
        Self {
            config,
            http_client: None,
            default_http: LazyClient::default(),
            default_exchange_http: LazyClient::default(),
        }
    }

    /// Create a new OAuth client that sends every request through
    /// `http_client`.
    pub fn with_http_client(config: OAuthConfig, http_client: SfHttpClient) -> Self {
        Self {
            config,
            http_client: Some(http_client),
            default_http: LazyClient::default(),
            default_exchange_http: LazyClient::default(),
        }
    }

    /// The client requests are sent through.
    fn http(&self) -> Result<SfHttpClient> {
        match &self.http_client {
            Some(client) => Ok(client.clone()),
            None => self.default_http.get_or_build(default_http_client),
        }
    }

    /// The client the token exchange is sent through: the caller's, or one
    /// whose transport follows no redirect.
    fn exchange_http(&self) -> Result<SfHttpClient> {
        match &self.http_client {
            Some(client) => Ok(client.clone()),
            None => self
                .default_exchange_http
                .get_or_build(default_no_redirect_http_client),
        }
    }

    /// Get the OAuth config.
    pub fn config(&self) -> &OAuthConfig {
        &self.config
    }

    /// Refresh an access token using a refresh token.
    ///
    /// Sends one request, to `{login_url}/services/oauth2/token`, and no
    /// other.
    ///
    /// The refresh_token parameter is not logged to prevent credential exposure.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Json`] whose source is an [`IncompleteTokenReply`]
    /// when a successful reply holds an access token but no usable
    /// `instance_url`; [`Error::incomplete_token_reply`] returns it. That
    /// access token, and any refresh token the reply held, are live and are
    /// not revoked.
    #[instrument(skip(self, refresh_token))]
    pub async fn refresh_token(
        &self,
        refresh_token: &str,
        login_url: &str,
    ) -> Result<TokenResponse> {
        let mut params = HashMap::from([
            ("grant_type".to_string(), "refresh_token".to_string()),
            ("refresh_token".to_string(), refresh_token.to_string()),
            ("client_id".to_string(), self.config.consumer_key.clone()),
        ]);

        if let Some(secret) = self.config.consumer_secret() {
            params.insert("client_secret".to_string(), secret.to_string());
        }

        let http = self.http()?;
        let response = http
            .send_once(
                http.post(format!("{}/services/oauth2/token", login_url))
                    .form(params),
            )
            .await?;

        read_token_reply(response).await
    }

    /// Exchanges a JWT for an access token with Salesforce's OAuth 2.0 token
    /// exchange flow.
    ///
    /// Sends one `POST` to `{instance_url}/services/oauth2/token`. `instance_url`
    /// must be an `https` origin: a host, an optional port, no userinfo, no
    /// query, no fragment and no path other than `/`; nothing is sent for any
    /// other value. The form carries `grant_type`, `subject_token_type`,
    /// `subject_token`, `client_id` and `token_handler`; it carries no client
    /// secret, scope or audience, and the client's [`OAuthConfig`] is not
    /// read. The reply need not include a refresh token or an instance URL.
    ///
    /// A client made with [`OAuthClient::new`] sends through a transport that
    /// follows no redirect, so a redirect is returned as the reply. A client
    /// made with [`OAuthClient::with_http_client`] sends through the caller's
    /// transport, which decides: it must follow no redirect, or the form,
    /// which carries the subject token, can be sent more than once.
    ///
    /// No argument is logged.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use busbar_sf_auth::{
    /// #     ClientId, HandlerName, OAuthClient, OAuthConfig, SubjectToken,
    /// # };
    /// # #[cfg(feature = "reqwest")]
    /// # async fn example() -> Result<(), busbar_sf_auth::Error> {
    /// let client = OAuthClient::new(OAuthConfig::new("unused"));
    ///
    /// let token = client
    ///     .exchange_token(
    ///         &SubjectToken::new("header.payload.signature"),
    ///         &ClientId::new("consumer_key"),
    ///         &HandlerName::new("Example_Handler"),
    ///         "https://example.my.salesforce.com",
    ///     )
    ///     .await?;
    /// println!("{:?}", token.instance_url);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::OAuth`] error when Salesforce answers with a
    /// status other than a success and a JSON object. Its source is a
    /// [`TokenExchangeRefusal`](crate::TokenExchangeRefusal), which [`Error::token_exchange_refusal`]
    /// returns; it carries the status, the `error` code, and the text from
    /// `custom_error`, `error_description` or `error`, in that order.
    ///
    /// Returns an [`ErrorKind::Http`] error naming the status when the reply
    /// is not a JSON object, whatever the status. Its source is a
    /// [`TokenExchangeUnreadable`](crate::TokenExchangeUnreadable), which
    /// [`Error::token_exchange_unreadable`] returns; it carries the status and
    /// whether the body was not JSON or was JSON of another kind.
    ///
    /// Returns [`ErrorKind::Json`] with a fixed message when a successful
    /// reply is a JSON object whose `access_token` is missing, is not a
    /// string, or is empty or only white space; neither accessor answers for
    /// it. Without the token, no session the org may have opened can be
    /// revoked.
    ///
    /// Returns [`ErrorKind::Json`] whose source is an
    /// [`IncompleteTokenReply`] when a successful reply holds an
    /// `access_token` of text that is not blank and an `instance_url` that is
    /// present and is not a string or `null`;
    /// [`Error::incomplete_token_reply`] returns it. That access token is
    /// live and is not revoked. A successful reply with such an
    /// `access_token` and an `instance_url` that is missing, `null` or a
    /// string is returned, whatever its other members. A reply with any other
    /// status is a refusal even when it holds an `access_token`.
    ///
    /// Returns [`ErrorKind::Http`] without either source when the request
    /// cannot be sent or when the body of a reply cannot be read. After a
    /// success status, an unreadable body, a body that is not a JSON object
    /// and a missing `access_token` are the cases in which the org may have
    /// opened a session that this method cannot return a token for.
    #[instrument(skip_all)]
    pub async fn exchange_token(
        &self,
        subject_token: &SubjectToken,
        client_id: &ClientId,
        handler: &HandlerName,
        instance_url: &str,
    ) -> Result<TokenExchangeResponse> {
        let endpoint = token_endpoint(instance_url)?;
        self.send_token_exchange(&endpoint, subject_token, client_id, handler)
            .await
    }

    /// Sends the token exchange form to `endpoint`, which the caller has
    /// validated.
    pub(crate) async fn send_token_exchange(
        &self,
        endpoint: &str,
        subject_token: &SubjectToken,
        client_id: &ClientId,
        handler: &HandlerName,
    ) -> Result<TokenExchangeResponse> {
        let params = HashMap::from([
            ("grant_type".to_string(), TOKEN_EXCHANGE_GRANT.to_string()),
            (
                "subject_token_type".to_string(),
                JWT_SUBJECT_TOKEN_TYPE.to_string(),
            ),
            (
                "subject_token".to_string(),
                subject_token.expose().to_string(),
            ),
            ("client_id".to_string(), client_id.as_str().to_string()),
            ("token_handler".to_string(), handler.as_str().to_string()),
        ]);

        let http = self.exchange_http()?;
        let response = http.send_once(http.post(endpoint).form(params)).await?;

        read_exchange_response(response).await
    }

    /// Validate an access token.
    ///
    /// The token parameter is not logged to prevent credential exposure.
    /// Uses POST with token in body to avoid exposing token in URL/logs.
    #[instrument(skip(self, token))]
    pub async fn validate_token(&self, token: &str, login_url: &str) -> Result<TokenInfo> {
        // Use POST with token in body instead of GET with query param
        // This prevents the token from appearing in server logs
        let form_data = HashMap::from([("access_token".to_string(), token.to_string())]);

        let http = self.http()?;
        let response = http
            .send_once(
                http.post(format!("{}/services/oauth2/tokeninfo", login_url))
                    .form(form_data),
            )
            .await?;

        if !response.is_success() {
            return Err(Error::new(ErrorKind::TokenInvalid(
                "Token validation failed".to_string(),
            )));
        }

        let info: TokenInfo = response.json().await?;
        Ok(info)
    }

    /// Revoke an access token or refresh token.
    ///
    /// This method implements [RFC 7009](https://datatracker.ietf.org/doc/html/rfc7009)
    /// OAuth 2.0 Token Revocation. It programmatically invalidates tokens, enabling
    /// clean session management and security-sensitive applications.
    ///
    /// # Token Type Behavior
    ///
    /// - **Revoking a refresh token**: Invalidates the refresh token AND all associated
    ///   access tokens that were issued from it. Use this for complete session termination.
    /// - **Revoking an access token**: Invalidates only that specific access token. The
    ///   refresh token and other access tokens remain valid.
    ///
    /// # Idempotency
    ///
    /// This endpoint is idempotent - revoking an already invalid or non-existent token
    /// will still return success (HTTP 200). This prevents information leakage about
    /// token validity.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use busbar_sf_auth::{OAuthClient, OAuthConfig};
    /// # #[cfg(feature = "reqwest")]
    /// # async fn example() -> Result<(), busbar_sf_auth::Error> {
    /// let config = OAuthConfig::new("consumer_key");
    /// let client = OAuthClient::new(config);
    ///
    /// // Revoke a refresh token (also revokes all its access tokens)
    /// client.revoke_token("refresh_token_here", "https://login.salesforce.com").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A `token` that is empty or only white space is no token: nothing is
    /// sent and the result is success.
    ///
    /// The token parameter is not logged to prevent credential exposure.
    #[instrument(skip(self, token))]
    pub async fn revoke_token(&self, token: &str, login_url: &str) -> Result<()> {
        let http = self.http()?;
        send_revocation(&http, token, login_url).await
    }

    /// Revoke the access token that the client's transport holds.
    ///
    /// The request has an empty body and carries
    /// [`Placement::RevocationForm`]; a service such as
    /// [`Authorize`](busbar_sf_client::Authorize) in the transport writes
    /// `token=<access token>` into the body just before sending, so the caller
    /// never holds the token text. Revokes only that access token; the
    /// refresh token stays valid. The reply is handled as in
    /// [`revoke_token`](Self::revoke_token).
    ///
    /// Only a client made with [`OAuthClient::with_http_client`] has a
    /// transport that can hold the token.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Config`] without sending anything when the client
    /// was made with [`OAuthClient::new`].
    ///
    /// Returns [`ErrorKind::Http`] when the request cannot be sent, including
    /// when the transport refuses it because no service applied the token, as
    /// [`ReqwestService`] does without
    /// [`Authorize`](busbar_sf_client::Authorize); the source is the
    /// [`busbar_sf_client::Error`].
    ///
    /// Returns [`ErrorKind::OAuth`] when the reply has a status other than a
    /// success and a JSON error body, and [`ErrorKind::Http`] naming the
    /// status when that body is not JSON.
    #[instrument(skip(self))]
    pub async fn revoke_access(&self, instance_url: &str) -> Result<()> {
        let Some(http) = &self.http_client else {
            return Err(Error::new(ErrorKind::Config(
                "revoke_access needs a client made with OAuthClient::with_http_client \
                 whose transport applies the access token"
                    .to_string(),
            )));
        };
        let response = http
            .send_once(
                http.post(format!(
                    "{}/services/oauth2/revoke",
                    instance_url.trim_end_matches('/')
                ))
                .credential(Placement::RevocationForm),
            )
            .await?;

        read_revocation_response(response).await
    }
}

/// Web Server OAuth flow for web applications.
#[derive(Clone)]
pub struct WebFlowAuth {
    config: OAuthConfig,
    http_client: SfHttpClient,
}

impl std::fmt::Debug for WebFlowAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebFlowAuth")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl WebFlowAuth {
    /// Create a new web flow authenticator that sends with a default
    /// [`SfHttpClient`].
    ///
    /// Present with the `reqwest` feature; without it use
    /// [`with_http_client`](Self::with_http_client).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Config`] when `config` has no redirect URI, and
    /// the error of building the default client.
    #[cfg(feature = "reqwest")]
    pub fn new(config: OAuthConfig) -> Result<Self> {
        Self::with_http_client(config, default_http_client()?)
    }

    /// Create a new web flow authenticator that sends every request through
    /// `http_client`.
    pub fn with_http_client(config: OAuthConfig, http_client: SfHttpClient) -> Result<Self> {
        if config.redirect_uri.is_none() {
            return Err(Error::new(ErrorKind::Config(
                "redirect_uri is required for web flow".to_string(),
            )));
        }

        Ok(Self {
            config,
            http_client,
        })
    }

    /// Generate the authorization URL to redirect users to.
    pub fn authorization_url(&self, login_url: &str, state: Option<&str>) -> String {
        let redirect_uri = self.config.redirect_uri.as_ref().unwrap();
        let scopes = self.config.scopes.join(" ");

        let mut url = format!(
            "{}/services/oauth2/authorize?response_type=code&client_id={}&redirect_uri={}",
            login_url,
            urlencoding::encode(&self.config.consumer_key),
            urlencoding::encode(redirect_uri),
        );

        if !scopes.is_empty() {
            url.push_str(&format!("&scope={}", urlencoding::encode(&scopes)));
        }

        if let Some(state) = state {
            url.push_str(&format!("&state={}", urlencoding::encode(state)));
        }

        url
    }

    /// Exchange an authorization code for tokens.
    ///
    /// Sends one request, to `{login_url}/services/oauth2/token`, and no
    /// other.
    ///
    /// The code parameter is not logged to prevent credential exposure.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Json`] whose source is an [`IncompleteTokenReply`]
    /// when a successful reply holds an access token but no usable
    /// `instance_url`; [`Error::incomplete_token_reply`] returns it. That
    /// access token, and any refresh token the reply held, are live and are
    /// not revoked.
    #[instrument(skip(self, code))]
    pub async fn exchange_code(&self, code: &str, login_url: &str) -> Result<TokenResponse> {
        let redirect_uri = self.config.redirect_uri.as_ref().unwrap();

        let mut params = HashMap::from([
            ("grant_type".to_string(), "authorization_code".to_string()),
            ("code".to_string(), code.to_string()),
            ("client_id".to_string(), self.config.consumer_key.clone()),
            ("redirect_uri".to_string(), redirect_uri.clone()),
        ]);

        if let Some(secret) = self.config.consumer_secret() {
            params.insert("client_secret".to_string(), secret.to_string());
        }

        let response = self
            .http_client
            .send_once(
                self.http_client
                    .post(format!("{}/services/oauth2/token", login_url))
                    .form(params),
            )
            .await?;

        read_token_reply(response).await
    }
}

/// Token response from OAuth.
///
/// Sensitive fields like `access_token` and `refresh_token` are redacted
/// in Debug output to prevent accidental exposure in logs.
#[derive(Clone, Deserialize, Serialize)]
pub struct TokenResponse {
    /// Access token.
    pub access_token: String,
    /// Refresh token (if requested). A reply whose `refresh_token` is missing
    /// or is not a string leaves this `None`, so the refresh token the caller
    /// already holds is the one to keep.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Instance URL.
    pub instance_url: String,
    /// User ID URL.
    #[serde(default)]
    pub id: Option<String>,
    /// Token type (usually "Bearer").
    #[serde(default)]
    pub token_type: Option<String>,
    /// Scopes granted.
    #[serde(default)]
    pub scope: Option<String>,
    /// Signature for verification.
    #[serde(default)]
    pub signature: Option<String>,
    /// Issued at timestamp.
    #[serde(default)]
    pub issued_at: Option<String>,
}

impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("instance_url", &self.instance_url)
            .field("id", &self.id)
            .field("token_type", &self.token_type)
            .field("scope", &self.scope)
            .field("signature", &self.signature.as_ref().map(|_| "[REDACTED]"))
            .field("issued_at", &self.issued_at)
            .finish()
    }
}

impl TokenResponse {
    /// Convert to SalesforceCredentials.
    pub fn to_credentials(&self, api_version: &str) -> SalesforceCredentials {
        let mut creds =
            SalesforceCredentials::new(&self.instance_url, &self.access_token, api_version);

        if let Some(ref rt) = self.refresh_token {
            creds = creds.with_refresh_token(rt);
        }

        creds
    }
}

/// Token info from validation.
#[derive(Debug, Clone, Deserialize)]
pub struct TokenInfo {
    /// Whether the token is active.
    pub active: bool,
    /// Scopes.
    #[serde(default)]
    pub scope: Option<String>,
    /// Client ID.
    #[serde(default)]
    pub client_id: Option<String>,
    /// Username.
    #[serde(default)]
    pub username: Option<String>,
    /// Token type.
    #[serde(default)]
    pub token_type: Option<String>,
    /// Expiration time.
    #[serde(default)]
    pub exp: Option<u64>,
    /// Issued at.
    #[serde(default)]
    pub iat: Option<u64>,
    /// Subject.
    #[serde(default)]
    pub sub: Option<String>,
}

/// OAuth error response.
#[derive(Debug, Deserialize)]
struct OAuthErrorResponse {
    error: String,
    error_description: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::Credentials;
    use busbar_sf_client::ClientConfig;

    const _: () = {
        const fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<OAuthClient>();
        assert_send_sync::<LazyClient>();
    };

    #[cfg(feature = "reqwest")]
    #[test]
    fn lazy_client_builds_once_and_clones_share_it() {
        use std::cell::Cell;

        let builds = Cell::new(0_u32);
        let build = || {
            builds.set(builds.get() + 1);
            default_http_client()
        };
        let lazy = LazyClient::default();
        let shared = lazy.clone();
        lazy.get_or_build(build).unwrap();
        lazy.get_or_build(build).unwrap();
        shared.get_or_build(build).unwrap();
        assert_eq!(builds.get(), 1);
    }

    #[test]
    fn lazy_client_does_not_remember_a_failed_build() {
        let lazy = LazyClient::default();
        let failure = || Err(Error::new(ErrorKind::Config("no client".to_string())));
        assert!(lazy.get_or_build(failure).is_err());
        assert!(lazy.get_or_build(failure).is_err());
    }

    #[test]
    fn test_oauth_config() {
        let config = OAuthConfig::new("consumer_key")
            .with_secret("secret")
            .with_redirect_uri("https://example.com/callback")
            .with_scopes(vec!["api".to_string(), "web".to_string()]);

        assert_eq!(config.consumer_key, "consumer_key");
        assert_eq!(config.consumer_secret(), Some("secret"));
        assert_eq!(
            config.redirect_uri,
            Some("https://example.com/callback".to_string())
        );
        assert_eq!(config.scopes, vec!["api", "web"]);
    }

    #[test]
    fn test_oauth_config_debug_redacts_secret() {
        let config = OAuthConfig::new("consumer_key").with_secret("super_secret_value");

        let debug_output = format!("{:?}", config);
        assert!(debug_output.contains("[REDACTED]"));
        assert!(!debug_output.contains("super_secret_value"));
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn test_web_flow_auth_url() {
        let config = OAuthConfig::new("my_client_id")
            .with_redirect_uri("https://localhost:8080/callback")
            .with_scopes(vec!["api".to_string()]);

        let auth = WebFlowAuth::new(config).unwrap();
        let url = auth.authorization_url("https://login.salesforce.com", Some("state123"));

        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=my_client_id"));
        assert!(url.contains("redirect_uri="));
        assert!(url.contains("state=state123"));
    }

    #[test]
    fn test_token_response_to_credentials() {
        let token = TokenResponse {
            access_token: "access123".to_string(),
            refresh_token: Some("refresh456".to_string()),
            instance_url: "https://na1.salesforce.com".to_string(),
            id: None,
            token_type: Some("Bearer".to_string()),
            scope: None,
            signature: None,
            issued_at: None,
        };

        let creds = token.to_credentials("62.0");
        assert_eq!(creds.instance_url(), "https://na1.salesforce.com");
        assert_eq!(creds.access_token(), "access123");
        assert_eq!(creds.refresh_token(), Some("refresh456"));
    }

    #[test]
    fn test_token_response_debug_redacts_tokens() {
        let token = TokenResponse {
            access_token: "super_secret_access_token".to_string(),
            refresh_token: Some("super_secret_refresh_token".to_string()),
            instance_url: "https://na1.salesforce.com".to_string(),
            id: None,
            token_type: Some("Bearer".to_string()),
            scope: None,
            signature: Some("signature_value".to_string()),
            issued_at: None,
        };

        let debug_output = format!("{:?}", token);
        assert!(debug_output.contains("[REDACTED]"));
        assert!(!debug_output.contains("super_secret_access_token"));
        assert!(!debug_output.contains("super_secret_refresh_token"));
        assert!(!debug_output.contains("signature_value"));
    }

    mod supplied_client {
        use busbar_sf_client::{AccessToken, Authorize};

        use super::*;
        use crate::test_transport::{client_over, form_fields, recording};

        const LOGIN: &str = "https://login.example.com";
        const TOKEN_JSON: &str = r#"{"access_token":"A1","refresh_token":"R1","instance_url":"https://example.my.salesforce.com"}"#;
        const ERROR_JSON: &str =
            r#"{"error":"invalid_grant","error_description":"expired access/refresh token"}"#;

        fn field<'a>(fields: &'a [(String, String)], name: &str) -> Option<&'a str> {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        }

        #[tokio::test]
        async fn refresh_token_posts_one_form_without_authorization() {
            let (service, seen) = recording(200, TOKEN_JSON);
            let client = OAuthClient::with_http_client(
                OAuthConfig::new("client-1").with_secret("secret-1"),
                client_over(service),
            );

            let token = client.refresh_token("refresh-1", LOGIN).await.unwrap();

            assert_eq!(token.instance_url, "https://example.my.salesforce.com");
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].method(), http::Method::POST);
            assert_eq!(
                seen[0].uri().to_string(),
                "https://login.example.com/services/oauth2/token"
            );
            assert!(!seen[0].headers().contains_key(http::header::AUTHORIZATION));
            let fields = form_fields(&seen[0]);
            assert_eq!(field(&fields, "grant_type"), Some("refresh_token"));
            assert_eq!(field(&fields, "refresh_token"), Some("refresh-1"));
            assert_eq!(field(&fields, "client_id"), Some("client-1"));
            assert_eq!(field(&fields, "client_secret"), Some("secret-1"));
        }

        #[tokio::test]
        async fn refresh_token_oauth_error_json_is_an_oauth_error() {
            let (service, seen) = recording(400, ERROR_JSON);
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("client-1"), client_over(service));

            let err = client.refresh_token("refresh-1", LOGIN).await.unwrap_err();

            assert!(
                matches!(&err.kind, ErrorKind::OAuth { error, .. } if error == "invalid_grant"),
                "{:?}",
                err.kind
            );
            assert_eq!(seen.lock().unwrap().len(), 1);
        }

        const OPTIONAL_MEMBERS: [&str; 6] = [
            "refresh_token",
            "id",
            "token_type",
            "scope",
            "signature",
            "issued_at",
        ];
        const WRONG_TYPES: [&str; 4] =
            [r#"12345"#, r#"{"k":"MARKER-1"}"#, r#"["MARKER-1"]"#, "true"];

        async fn refresh_with(body: String) -> Result<TokenResponse> {
            let body: &'static str = Box::leak(body.into_boxed_str());
            let (service, _) = recording(200, body);
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("client-1"), client_over(service));
            client.refresh_token("refresh-1", LOGIN).await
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

        fn assert_members_absent(token: &TokenResponse, members: &[&str]) {
            for member in members {
                let value = match *member {
                    "refresh_token" => &token.refresh_token,
                    "id" => &token.id,
                    "token_type" => &token.token_type,
                    "scope" => &token.scope,
                    "signature" => &token.signature,
                    "issued_at" => &token.issued_at,
                    other => panic!("{other}"),
                };
                assert_eq!(value, &None, "{member}");
            }
        }

        #[tokio::test]
        async fn an_optional_member_of_the_wrong_type_is_read_as_absent() {
            for member in OPTIONAL_MEMBERS {
                for wrong in WRONG_TYPES.into_iter().chain(["null"]) {
                    let body = format!(
                        r#"{{"access_token":"A1","instance_url":"https://example.my.salesforce.com","{member}":{wrong}}}"#
                    );
                    let token = refresh_with(body.clone())
                        .await
                        .unwrap_or_else(|err| panic!("{body}: {:?}", err.kind));
                    assert_eq!(token.access_token, "A1", "{body}");
                    assert_eq!(token.instance_url, "https://example.my.salesforce.com");
                    assert_members_absent(&token, &[member]);
                    let debug = format!("{token:?}");
                    assert!(!debug.contains("MARKER-1"), "{debug}");
                    assert!(!debug.contains("12345"), "{debug}");
                }
            }
        }

        #[tokio::test]
        async fn every_optional_member_of_the_wrong_type_at_once_is_read_as_absent() {
            for wrong in WRONG_TYPES {
                let members: Vec<String> = OPTIONAL_MEMBERS
                    .iter()
                    .map(|member| format!(r#""{member}":{wrong}"#))
                    .collect();
                let body = format!(
                    r#"{{"access_token":"A1","instance_url":"https://example.my.salesforce.com",{}}}"#,
                    members.join(",")
                );
                let token = refresh_with(body.clone())
                    .await
                    .unwrap_or_else(|err| panic!("{body}: {:?}", err.kind));
                assert_eq!(token.access_token, "A1");
                assert_members_absent(&token, &OPTIONAL_MEMBERS);
            }
        }

        #[tokio::test]
        async fn optional_members_that_are_strings_are_still_read() {
            let token = refresh_with(
                r#"{"access_token":"A1","instance_url":"https://example.my.salesforce.com","refresh_token":"R1","id":"i","token_type":"Bearer","scope":"api","signature":"s","issued_at":"1"}"#
                    .to_string(),
            )
            .await
            .unwrap();
            assert_eq!(token.refresh_token.as_deref(), Some("R1"));
            assert_eq!(token.id.as_deref(), Some("i"));
            assert_eq!(token.token_type.as_deref(), Some("Bearer"));
            assert_eq!(token.scope.as_deref(), Some("api"));
            assert_eq!(token.signature.as_deref(), Some("s"));
            assert_eq!(token.issued_at.as_deref(), Some("1"));
        }

        #[tokio::test]
        async fn a_malformed_success_reply_is_a_fixed_error_without_reply_text() {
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
                (r#"{"access_token":"A1","note":"MARKER-1"}"#, "instance_url"),
                (
                    r#"{"access_token":"A1","instance_url":["MARKER-1"]}"#,
                    "instance_url",
                ),
                (
                    r#"{"access_token":"A1","instance_url":12345}"#,
                    "instance_url",
                ),
                (r#"["MARKER-1"]"#, "JSON object"),
                (r#"MARKER-1 not json"#, "JSON object"),
                ("12345", "JSON object"),
            ];
            for (body, names) in cases {
                let err = refresh_with(body.to_string()).await.unwrap_err();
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

        const BLANKS: [&str; 4] = [r#""""#, r#""   ""#, r#""\t\n""#, r#"" ""#];

        async fn refresh_with_status(status: u16, body: String) -> Result<TokenResponse> {
            let body: &'static str = Box::leak(body.into_boxed_str());
            let (service, _) = recording(status, body);
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("client-1"), client_over(service));
            client.refresh_token("refresh-1", LOGIN).await
        }

        async fn web_with_status(status: u16, body: String) -> Result<TokenResponse> {
            let body: &'static str = Box::leak(body.into_boxed_str());
            let (service, _) = recording(status, body);
            let auth = WebFlowAuth::with_http_client(
                OAuthConfig::new("client-1").with_redirect_uri("https://app.example.com/cb"),
                client_over(service),
            )
            .unwrap();
            auth.exchange_code("code-1", LOGIN).await
        }

        #[tokio::test]
        async fn a_well_formed_error_reply_produces_the_same_error() {
            for result in [
                refresh_with_status(400, ERROR_JSON.to_string()).await,
                web_with_status(400, ERROR_JSON.to_string()).await,
            ] {
                let err = result.unwrap_err();
                assert_eq!(
                    err.to_string(),
                    "OAuth error: invalid_grant - expired access/refresh token"
                );
                assert!(
                    matches!(
                        &err.kind,
                        ErrorKind::OAuth { error, description }
                            if error == "invalid_grant"
                                && description == "expired access/refresh token"
                    ),
                    "{:?}",
                    err.kind
                );
                assert!(err.source.is_none());
            }
        }

        #[tokio::test]
        async fn a_malformed_error_reply_is_a_fixed_error_without_reply_text() {
            let cases = [
                (r#"{"error":12345}"#, "unrecognized_error"),
                (
                    r#"{"error":12345,"error_description":"d"}"#,
                    "unrecognized_error",
                ),
                (r#"{"error":"invalid_grant"}"#, "invalid_grant"),
                (
                    r#"{"error":"invalid_grant","error_description":12345}"#,
                    "invalid_grant",
                ),
                (
                    r#"{"error":{"k":"MARKER-1"},"error_description":"d"}"#,
                    "unrecognized_error",
                ),
                (
                    r#"{"error":"MARKER-1 x","error_description":"d"}"#,
                    "unrecognized_error",
                ),
                (r#"{"error":null}"#, "unrecognized_error"),
                (r#"{}"#, "unrecognized_error"),
                (r#"["MARKER-1"]"#, ""),
                (r#"MARKER-1 not json"#, ""),
                ("", ""),
            ];
            for status in [400, 401, 500] {
                for (body, code) in cases {
                    for result in [
                        refresh_with_status(status, body.to_string()).await,
                        web_with_status(status, body.to_string()).await,
                    ] {
                        let err = result.unwrap_err();
                        assert!(err.source.is_none(), "{body}: {err:?}");
                        if !code.is_empty() {
                            assert!(
                                matches!(&err.kind, ErrorKind::OAuth { error, .. } if error == code),
                                "{body}: {:?}",
                                err.kind
                            );
                        }
                        for text in error_texts(&err) {
                            assert!(!text.contains("MARKER-1"), "{body}: {text}");
                            assert!(!text.contains("12345"), "{body}: {text}");
                        }
                    }
                }
            }
        }

        #[tokio::test]
        async fn a_blank_access_token_or_instance_url_is_read_as_missing() {
            let valid_url = r#""https://example.my.salesforce.com""#;
            for blank in BLANKS {
                let bodies = [
                    format!(r#"{{"access_token":{blank},"instance_url":{valid_url}}}"#),
                    format!(r#"{{"access_token":"A1","instance_url":{blank}}}"#),
                ];
                for (body, names) in bodies.into_iter().zip(["access_token", "instance_url"]) {
                    for result in [
                        refresh_with_status(200, body.clone()).await,
                        web_with_status(200, body.clone()).await,
                    ] {
                        let err = result.unwrap_err();
                        assert!(
                            matches!(&err.kind, ErrorKind::Json(message) if message.contains(names)),
                            "{body}: {:?}",
                            err.kind
                        );
                        if names == "instance_url" {
                            assert!(err.incomplete_token_reply().is_some(), "{body}");
                        } else {
                            assert!(err.source.is_none(), "{body}");
                        }
                    }
                }
            }
        }

        #[tokio::test]
        async fn validate_token_failure_is_token_invalid() {
            let (service, seen) = recording(400, "");
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("client-1"), client_over(service));

            let err = client.validate_token("tok", LOGIN).await.unwrap_err();

            assert!(matches!(err.kind, ErrorKind::TokenInvalid(_)));
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(
                seen[0].uri().to_string(),
                "https://login.example.com/services/oauth2/tokeninfo"
            );
        }

        /// Runs the refresh flow and the web flow, each against its own
        /// service that answers with `replies`, and returns each flow's name,
        /// result and recorded requests.
        async fn both_flows(
            replies: Vec<(u16, &'static str)>,
        ) -> Vec<(
            &'static str,
            Result<TokenResponse>,
            crate::test_transport::Seen,
        )> {
            use crate::test_transport::sequence;

            let (service, seen) = sequence(replies.clone());
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("client-1"), client_over(service));
            let refresh = client.refresh_token("refresh-1", LOGIN).await;

            let (service, web_seen) = sequence(replies);
            let auth = WebFlowAuth::with_http_client(
                OAuthConfig::new("client-1").with_redirect_uri("https://app.example.com/cb"),
                client_over(service),
            )
            .unwrap();
            let web = auth.exchange_code("code-1", LOGIN).await;
            vec![("refresh", refresh, seen), ("web", web, web_seen)]
        }

        const TOKEN_URL: &str = "https://login.example.com/services/oauth2/token";

        fn sent(seen: &crate::test_transport::Seen) -> Vec<(String, Vec<u8>)> {
            seen.lock()
                .unwrap()
                .iter()
                .map(|request| (request.uri().to_string(), request.body().to_vec()))
                .collect()
        }

        #[tokio::test]
        async fn a_token_without_a_usable_instance_url_is_given_to_the_caller_and_not_revoked() {
            use crate::ReplyInstanceUrl;

            let bodies: [(&'static str, ReplyInstanceUrl); 6] = [
                (
                    r#"{"access_token":"A1","note":"MARKER-1"}"#,
                    ReplyInstanceUrl::Absent,
                ),
                (
                    r#"{"access_token":"A1","instance_url":null}"#,
                    ReplyInstanceUrl::Absent,
                ),
                (
                    r#"{"access_token":"A1","instance_url":""}"#,
                    ReplyInstanceUrl::Url(String::new()),
                ),
                (
                    r#"{"access_token":"A1","instance_url":"  \t"}"#,
                    ReplyInstanceUrl::Url("  \t".to_string()),
                ),
                (
                    r#"{"access_token":"A1","instance_url":12345}"#,
                    ReplyInstanceUrl::NotText,
                ),
                (
                    r#"{"access_token":"A1","instance_url":["MARKER-1"]}"#,
                    ReplyInstanceUrl::NotText,
                ),
            ];
            for (body, instance_url) in bodies {
                // A second request would be answered; none must be sent.
                for (flow, result, seen) in both_flows(vec![(200, body), (200, "")]).await {
                    let err = result.unwrap_err();
                    assert!(
                        matches!(&err.kind, ErrorKind::Json(message) if message.contains("instance_url")),
                        "{flow} {body}: {:?}",
                        err.kind
                    );
                    let incomplete = err
                        .incomplete_token_reply()
                        .unwrap_or_else(|| panic!("{flow} {body}: {:?}", err.kind));
                    assert_eq!(
                        incomplete.access_token().expose_secret(),
                        "A1",
                        "{flow} {body}"
                    );
                    assert_eq!(incomplete.instance_url(), &instance_url, "{flow} {body}");
                    for text in error_texts(&err) {
                        assert!(!text.contains("A1"), "{flow} {body}: {text}");
                        assert!(!text.contains("MARKER-1"), "{flow} {body}: {text}");
                    }
                    let sent = sent(&seen);
                    assert_eq!(sent.len(), 1, "{flow} {body}");
                    assert_eq!(sent[0].0, TOKEN_URL, "{flow} {body}");
                }
            }
        }

        #[tokio::test]
        async fn an_incomplete_reply_gives_its_other_members_and_requests_nothing_more() {
            let body = r#"{"access_token":"A1","refresh_token":"R1","id":"https://id.example.com/1","token_type":"Bearer","scope":"api","issued_at":"1","instance_url":""}"#;
            let refusal = r#"{"error":"unsupported_token_type","error_description":"MARKER-1"}"#;
            for (flow, result, seen) in both_flows(vec![(200, body), (400, refusal)]).await {
                let err = result.unwrap_err();
                let incomplete = err
                    .incomplete_token_reply()
                    .unwrap_or_else(|| panic!("{flow}: {:?}", err.kind));
                assert_eq!(incomplete.access_token().expose_secret(), "A1", "{flow}");
                assert_eq!(incomplete.refresh_token(), Some("R1"), "{flow}");
                assert_eq!(incomplete.id(), Some("https://id.example.com/1"), "{flow}");
                assert_eq!(incomplete.token_type(), Some("Bearer"), "{flow}");
                assert_eq!(incomplete.scope(), Some("api"), "{flow}");
                assert_eq!(incomplete.issued_at(), Some("1"), "{flow}");
                for text in error_texts(&err) {
                    assert!(!text.contains("A1"), "{flow}: {text}");
                    assert!(!text.contains("R1"), "{flow}: {text}");
                    assert!(!text.contains("MARKER-1"), "{flow}: {text}");
                }
                assert_eq!(sent(&seen).len(), 1, "{flow}");
            }
        }

        #[tokio::test]
        async fn a_reply_with_no_token_sends_no_revocation() {
            let url = r#""https://example.my.salesforce.com""#;
            let mut bodies: Vec<String> = vec![
                format!(r#"{{"instance_url":{url}}}"#),
                format!(r#"{{"access_token":null,"instance_url":{url}}}"#),
                format!(r#"{{"access_token":12345,"instance_url":{url}}}"#),
                r#"{"access_token":["A1"]}"#.to_string(),
                "not json".to_string(),
            ];
            for blank in BLANKS {
                bodies.push(format!(
                    r#"{{"access_token":{blank},"instance_url":{url}}}"#
                ));
                bodies.push(format!(r#"{{"access_token":{blank}}}"#));
            }
            for body in bodies {
                let body: &'static str = Box::leak(body.into_boxed_str());
                for (flow, result, seen) in both_flows(vec![(200, body)]).await {
                    let err = result.unwrap_err();
                    assert!(err.incomplete_token_reply().is_none(), "{flow} {body}");
                    let sent = sent(&seen);
                    assert_eq!(sent.len(), 1, "{flow} {body}");
                    assert_eq!(sent[0].0, TOKEN_URL, "{flow} {body}");
                }
            }
        }

        #[tokio::test]
        async fn a_failure_status_or_a_complete_reply_sends_no_revocation() {
            let ok = r#"{"access_token":"A1","instance_url":"https://example.my.salesforce.com"}"#;
            let refused =
                r#"{"access_token":"A1","error":"invalid_grant","error_description":"d"}"#;
            for (status, body) in [(200, ok), (400, refused), (500, "A1")] {
                for (flow, _, seen) in both_flows(vec![(status, body)]).await {
                    assert_eq!(sent(&seen).len(), 1, "{flow} {status}");
                }
            }
        }

        #[tokio::test]
        async fn revoke_token_with_a_blank_token_sends_nothing() {
            for blank in ["", "   ", "\t\n"] {
                let (service, seen) = recording(200, "");
                let client = OAuthClient::with_http_client(
                    OAuthConfig::new("client-1"),
                    client_over(service),
                );
                client.revoke_token(blank, LOGIN).await.unwrap();
                assert!(seen.lock().unwrap().is_empty(), "{blank:?}");
            }
        }

        #[tokio::test]
        async fn revoke_token_sends_the_token_and_names_a_non_json_failure() {
            let (service, seen) = recording(400, "<html>Bad Request</html>");
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("client-1"), client_over(service));

            let err = client.revoke_token("tok-1", LOGIN).await.unwrap_err();

            assert!(matches!(&err.kind, ErrorKind::Http(message) if message.contains("400")));
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(
                seen[0].uri().to_string(),
                "https://login.example.com/services/oauth2/revoke"
            );
            assert_eq!(seen[0].body().as_ref(), b"token=tok-1");
        }

        #[tokio::test]
        async fn revoke_access_through_authorize_sends_the_encoded_token() {
            let original = "00D!x&y=z+w";
            let (service, seen) = recording(200, "");
            let authorize = Authorize::new(
                service,
                AccessToken::new(original),
                "https://example.my.salesforce.com",
            )
            .unwrap();
            let client = OAuthClient::with_http_client(
                OAuthConfig::new("client-1"),
                client_over_service(authorize),
            );

            client
                .revoke_access("https://example.my.salesforce.com")
                .await
                .unwrap();

            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(
                seen[0].uri().to_string(),
                "https://example.my.salesforce.com/services/oauth2/revoke"
            );
            assert_eq!(
                seen[0].body().as_ref(),
                serde_urlencoded::to_string([("token", original)])
                    .unwrap()
                    .as_bytes()
            );
            let fields = form_fields(&seen[0]);
            assert_eq!(field(&fields, "token"), Some(original));
            assert_eq!(
                seen[0].headers()[http::header::CONTENT_TYPE],
                "application/x-www-form-urlencoded"
            );
            assert!(!seen[0].headers().contains_key(http::header::AUTHORIZATION));
            assert_eq!(seen[0].extensions().get::<Placement>(), None);
        }

        #[cfg(feature = "reqwest")]
        #[tokio::test]
        async fn revoke_access_without_a_supplied_client_is_refused_and_sends_nothing() {
            let server = wiremock::MockServer::start().await;
            wiremock::Mock::given(wiremock::matchers::any())
                .respond_with(wiremock::ResponseTemplate::new(200))
                .mount(&server)
                .await;
            let client = OAuthClient::new(OAuthConfig::new("client-1"));

            let err = client.revoke_access(&server.uri()).await.unwrap_err();

            assert!(matches!(err.kind, ErrorKind::Config(_)), "{err:?}");
            assert!(server.received_requests().await.unwrap().is_empty());
        }

        #[cfg(feature = "reqwest")]
        #[tokio::test]
        async fn revoke_access_through_reqwest_without_authorize_is_refused_and_sends_nothing() {
            let server = wiremock::MockServer::start().await;
            wiremock::Mock::given(wiremock::matchers::any())
                .respond_with(wiremock::ResponseTemplate::new(200))
                .mount(&server)
                .await;
            let client = OAuthClient::with_http_client(
                OAuthConfig::new("client-1"),
                SfHttpClient::new(ClientConfig::default()).unwrap(),
            );

            let err = client.revoke_access(&server.uri()).await.unwrap_err();

            assert!(server.received_requests().await.unwrap().is_empty());
            let client_error = std::error::Error::source(&err)
                .and_then(|source| source.downcast_ref::<busbar_sf_client::Error>())
                .expect("the source is the client's error");
            assert!(!client_error.is_retryable());
            let refusal = client_error
                .source
                .as_deref()
                .and_then(|source| source.downcast_ref::<busbar_sf_client::AuthorizeError>());
            assert_eq!(
                refusal,
                Some(&busbar_sf_client::AuthorizeError::PlacementNotApplied)
            );
        }

        #[cfg(feature = "reqwest")]
        #[tokio::test]
        async fn revoke_access_through_authorize_over_reqwest_sends_the_token_once() {
            use wiremock::matchers::{body_string, header, method, path};

            let server = wiremock::MockServer::start().await;
            wiremock::Mock::given(method("POST"))
                .and(path("/services/oauth2/revoke"))
                .and(header("content-type", "application/x-www-form-urlencoded"))
                .and(body_string("token=tok-1"))
                .respond_with(wiremock::ResponseTemplate::new(200))
                .expect(1)
                .mount(&server)
                .await;
            let config = ClientConfig::default();
            let authorize = Authorize::new(
                busbar_sf_client::ReqwestService::new(&config).unwrap(),
                AccessToken::new("tok-1"),
                &server.uri(),
            )
            .unwrap();
            let client = OAuthClient::with_http_client(
                OAuthConfig::new("client-1"),
                SfHttpClient::with_service(authorize, config),
            );

            client.revoke_access(&server.uri()).await.unwrap();

            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }

        #[tokio::test]
        async fn web_flow_exchange_code_sends_through_the_supplied_client() {
            let (service, seen) = recording(200, TOKEN_JSON);
            let auth = WebFlowAuth::with_http_client(
                OAuthConfig::new("client-1").with_redirect_uri("https://app.example.com/cb"),
                client_over(service),
            )
            .unwrap();

            auth.exchange_code("code-1", LOGIN).await.unwrap();

            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(
                seen[0].uri().to_string(),
                "https://login.example.com/services/oauth2/token"
            );
            let fields = form_fields(&seen[0]);
            assert_eq!(field(&fields, "grant_type"), Some("authorization_code"));
            assert_eq!(field(&fields, "code"), Some("code-1"));
        }

        fn client_over_service<S>(service: S) -> SfHttpClient
        where
            S: tower::Service<
                    busbar_sf_client::HttpRequest,
                    Response = busbar_sf_client::HttpResponse,
                > + Clone
                + Send
                + Sync
                + 'static,
            S::Error: Into<busbar_sf_client::BoxError>,
            S::Future: Send + 'static,
        {
            SfHttpClient::with_service(service, ClientConfig::default())
        }
    }

    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn test_revoke_token_success() {
        use wiremock::matchers::{body_string_contains, header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        // Mock the revoke endpoint - returns 200 with empty body on success
        Mock::given(method("POST"))
            .and(path("/services/oauth2/revoke"))
            .and(header("Content-Type", "application/x-www-form-urlencoded"))
            .and(body_string_contains("token=test_token_to_revoke"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&mock_server)
            .await;

        let config = OAuthConfig::new("test_client_id");
        let client = OAuthClient::new(config);

        let result = client
            .revoke_token("test_token_to_revoke", &mock_server.uri())
            .await;

        assert!(result.is_ok(), "Token revocation should succeed");
    }

    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn test_revoke_token_idempotency() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        // Mock the revoke endpoint - returns 200 even for invalid tokens (idempotent)
        Mock::given(method("POST"))
            .and(path("/services/oauth2/revoke"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&mock_server)
            .await;

        let config = OAuthConfig::new("test_client_id");
        let client = OAuthClient::new(config);

        // First revocation
        let result1 = client
            .revoke_token("already_invalid_token", &mock_server.uri())
            .await;
        assert!(result1.is_ok(), "First revocation should succeed");

        // Second revocation of same token (idempotent behavior)
        let result2 = client
            .revoke_token("already_invalid_token", &mock_server.uri())
            .await;
        assert!(
            result2.is_ok(),
            "Second revocation should also succeed (idempotent)"
        );
    }

    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn test_revoke_token_failure() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        // Mock the revoke endpoint returning an error
        Mock::given(method("POST"))
            .and(path("/services/oauth2/revoke"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_request",
                "error_description": "Token parameter is missing"
            })))
            .mount(&mock_server)
            .await;

        let config = OAuthConfig::new("test_client_id");
        let client = OAuthClient::new(config);

        let result = client
            .revoke_token("malformed_token", &mock_server.uri())
            .await;

        assert!(result.is_err(), "Token revocation should fail");
        let err = result.unwrap_err();
        assert!(
            matches!(err.kind, ErrorKind::OAuth { .. }),
            "Should return OAuth error"
        );
    }

    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn test_revoke_token_non_json_error() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        // Mock revoke endpoint returning non-JSON error body (HTML or empty)
        Mock::given(method("POST"))
            .and(path("/services/oauth2/revoke"))
            .respond_with(ResponseTemplate::new(400).set_body_string("<html>Bad Request</html>"))
            .mount(&mock_server)
            .await;

        let config = OAuthConfig::new("test_client_id");
        let client = OAuthClient::new(config);

        let result = client.revoke_token("some_token", &mock_server.uri()).await;

        assert!(result.is_err(), "Should fail with non-JSON error body");
        let err = result.unwrap_err();
        assert!(
            matches!(err.kind, ErrorKind::Http(_)),
            "Should return Http error, got: {:?}",
            err.kind
        );
        assert!(
            err.to_string().contains("revocation failed"),
            "Error should mention revocation failed"
        );
    }
}
