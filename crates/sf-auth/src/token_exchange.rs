//! Types of the OAuth 2.0 token exchange ([RFC 8693]),
//! [`crate::OAuthClient::exchange_token`].
//!
//! [RFC 8693]: https://datatracker.ietf.org/doc/html/rfc8693

use std::collections::HashMap;
use std::time::Duration;

use busbar_sf_client::Response;
use url::Url;

use crate::error::{Error, ErrorKind, Result};
use crate::incomplete_token_reply::IncompleteTokenReply;

/// The `grant_type` of a token exchange request.
const TOKEN_EXCHANGE_GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";

/// The security token presented as the subject of a token exchange, sent as
/// `subject_token`.
///
/// Its type is the request's `subject_token_type`. [`Debug`] prints a fixed
/// redaction. The type has no `Display` and no `Serialize`.
#[derive(Clone)]
pub struct SubjectToken(String);

impl SubjectToken {
    /// Wraps the token text.
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SubjectToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SubjectToken([REDACTED])")
    }
}

/// The security token of the party acting for the subject of a token
/// exchange, sent as `actor_token`.
///
/// [`Debug`] prints a fixed redaction. The type has no `Display` and no
/// `Serialize`.
#[derive(Clone)]
pub struct ActorToken(String);

impl ActorToken {
    /// Wraps the token text.
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ActorToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ActorToken([REDACTED])")
    }
}

/// The consumer secret of the client app, sent as `client_secret`.
///
/// [`Debug`] prints a fixed redaction. The type has no `Display` and no
/// `Serialize`.
#[derive(Clone)]
pub struct ClientSecret(String);

impl ClientSecret {
    /// Wraps the secret text.
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ClientSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClientSecret([REDACTED])")
    }
}

/// A token type identifier of [RFC 8693, section 3], the value of
/// `subject_token_type`, `actor_token_type`, `requested_token_type` and
/// `issued_token_type`.
///
/// [`From<&str>`](From) maps each URI below to its variant and any other text
/// to [`Other`](Self::Other). [`Display`](std::fmt::Display) prints the URI.
///
/// [RFC 8693, section 3]: https://datatracker.ietf.org/doc/html/rfc8693#section-3
///
/// # Example
///
/// ```
/// use busbar_sf_auth::TokenTypeIdentifier;
///
/// let jwt = TokenTypeIdentifier::from("urn:ietf:params:oauth:token-type:jwt");
/// assert_eq!(jwt, TokenTypeIdentifier::Jwt);
/// assert_eq!(jwt.as_uri(), "urn:ietf:params:oauth:token-type:jwt");
///
/// let other = TokenTypeIdentifier::from("urn:example:token-type:custom");
/// assert_eq!(other.as_uri(), "urn:example:token-type:custom");
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum TokenTypeIdentifier {
    /// `urn:ietf:params:oauth:token-type:access_token`, an OAuth 2.0 access
    /// token.
    AccessToken,
    /// `urn:ietf:params:oauth:token-type:refresh_token`, an OAuth 2.0 refresh
    /// token.
    RefreshToken,
    /// `urn:ietf:params:oauth:token-type:id_token`, an OpenID Connect ID
    /// token.
    IdToken,
    /// `urn:ietf:params:oauth:token-type:saml1`, a base64url-encoded SAML 1.1
    /// assertion.
    Saml1,
    /// `urn:ietf:params:oauth:token-type:saml2`, a base64url-encoded SAML 2.0
    /// assertion.
    Saml2,
    /// `urn:ietf:params:oauth:token-type:jwt`, a JWT.
    Jwt,
    /// Another token type URI, sent and read as given.
    Other(String),
}

impl TokenTypeIdentifier {
    /// Returns the URI.
    pub fn as_uri(&self) -> &str {
        match self {
            Self::AccessToken => "urn:ietf:params:oauth:token-type:access_token",
            Self::RefreshToken => "urn:ietf:params:oauth:token-type:refresh_token",
            Self::IdToken => "urn:ietf:params:oauth:token-type:id_token",
            Self::Saml1 => "urn:ietf:params:oauth:token-type:saml1",
            Self::Saml2 => "urn:ietf:params:oauth:token-type:saml2",
            Self::Jwt => "urn:ietf:params:oauth:token-type:jwt",
            Self::Other(uri) => uri,
        }
    }
}

/// Two identifiers are equal when their URIs are, so [`Other`](Self::Other)
/// holding a URI that has a variant equals that variant.
impl PartialEq for TokenTypeIdentifier {
    fn eq(&self, other: &Self) -> bool {
        self.as_uri() == other.as_uri()
    }
}

impl Eq for TokenTypeIdentifier {}

impl std::hash::Hash for TokenTypeIdentifier {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_uri().hash(state);
    }
}

impl From<&str> for TokenTypeIdentifier {
    fn from(uri: &str) -> Self {
        [
            Self::AccessToken,
            Self::RefreshToken,
            Self::IdToken,
            Self::Saml1,
            Self::Saml2,
            Self::Jwt,
        ]
        .into_iter()
        .find(|known| known.as_uri() == uri)
        .unwrap_or_else(|| Self::Other(uri.to_string()))
    }
}

impl From<String> for TokenTypeIdentifier {
    fn from(uri: String) -> Self {
        match Self::from(uri.as_str()) {
            Self::Other(_) => Self::Other(uri),
            known => known,
        }
    }
}

impl std::fmt::Display for TokenTypeIdentifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_uri())
    }
}

/// A token exchange request ([RFC 8693, section 2.1]), the form
/// [`OAuthClient::exchange_token`](crate::OAuthClient::exchange_token) sends.
///
/// The form always carries `grant_type`
/// (`urn:ietf:params:oauth:grant-type:token-exchange`), `subject_token`,
/// `subject_token_type` and `client_id`. Each other parameter is sent only
/// when its `with_` method set it, with the value as given.
///
/// [`Debug`] prints the subject token, the actor token and the client secret
/// as fixed redactions, and every other member as it is.
///
/// [RFC 8693, section 2.1]: https://datatracker.ietf.org/doc/html/rfc8693#section-2.1
///
/// # Example
///
/// ```
/// use busbar_sf_auth::{
///     ClientId, HandlerName, SubjectToken, TokenExchangeRequest, TokenTypeIdentifier,
/// };
///
/// let request = TokenExchangeRequest::new(
///     ClientId::new("consumer_key"),
///     SubjectToken::new("header.payload.signature"),
///     TokenTypeIdentifier::Jwt,
/// )
/// .with_token_handler(HandlerName::new("Example_Handler"))
/// .with_scope("api refresh_token");
/// assert!(!format!("{request:?}").contains("header.payload.signature"));
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct TokenExchangeRequest {
    client_id: ClientId,
    subject_token: SubjectToken,
    subject_token_type: TokenTypeIdentifier,
    token_handler: Option<HandlerName>,
    scope: Option<String>,
    client_secret: Option<ClientSecret>,
    actor: Option<(ActorToken, TokenTypeIdentifier)>,
    requested_token_type: Option<TokenTypeIdentifier>,
    audience: Option<String>,
    resource: Option<String>,
}

impl TokenExchangeRequest {
    /// Creates a request for `subject_token`, of type `subject_token_type`,
    /// from the client app whose consumer key is `client_id`.
    pub fn new(
        client_id: ClientId,
        subject_token: SubjectToken,
        subject_token_type: TokenTypeIdentifier,
    ) -> Self {
        Self {
            client_id,
            subject_token,
            subject_token_type,
            token_handler: None,
            scope: None,
            client_secret: None,
            actor: None,
            requested_token_type: None,
            audience: None,
            resource: None,
        }
    }

    /// Sets `token_handler`, the developer name of the Apex token exchange
    /// handler that validates the subject token.
    pub fn with_token_handler(mut self, handler: HandlerName) -> Self {
        self.token_handler = Some(handler);
        self
    }

    /// Sets `scope`, the space-delimited scopes requested.
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    /// Sets `client_secret`, the consumer secret of the client app.
    pub fn with_client_secret(mut self, secret: ClientSecret) -> Self {
        self.client_secret = Some(secret);
        self
    }

    /// Sets `actor_token` and its `actor_token_type`, which are sent
    /// together.
    pub fn with_actor_token(mut self, token: ActorToken, token_type: TokenTypeIdentifier) -> Self {
        self.actor = Some((token, token_type));
        self
    }

    /// Sets `requested_token_type`, the type of token requested.
    pub fn with_requested_token_type(mut self, token_type: TokenTypeIdentifier) -> Self {
        self.requested_token_type = Some(token_type);
        self
    }

    /// Sets `audience`, the logical name of the service the token is for.
    pub fn with_audience(mut self, audience: impl Into<String>) -> Self {
        self.audience = Some(audience.into());
        self
    }

    /// Sets `resource`, the URI of the service the token is for.
    pub fn with_resource(mut self, resource: impl Into<String>) -> Self {
        self.resource = Some(resource.into());
        self
    }

    /// The form parameters of the request: the required ones and each
    /// optional one that is set.
    pub(crate) fn form(&self) -> HashMap<String, String> {
        let required = [
            ("grant_type", TOKEN_EXCHANGE_GRANT),
            ("subject_token", self.subject_token.expose()),
            ("subject_token_type", self.subject_token_type.as_uri()),
            ("client_id", self.client_id.as_str()),
        ]
        .map(|(name, value)| (name, Some(value)));
        let optional = [
            (
                "token_handler",
                self.token_handler.as_ref().map(HandlerName::as_str),
            ),
            ("scope", self.scope.as_deref()),
            (
                "client_secret",
                self.client_secret.as_ref().map(ClientSecret::expose),
            ),
            (
                "actor_token",
                self.actor.as_ref().map(|(token, _)| token.expose()),
            ),
            (
                "actor_token_type",
                self.actor
                    .as_ref()
                    .map(|(_, token_type)| token_type.as_uri()),
            ),
            (
                "requested_token_type",
                self.requested_token_type
                    .as_ref()
                    .map(TokenTypeIdentifier::as_uri),
            ),
            ("audience", self.audience.as_deref()),
            ("resource", self.resource.as_deref()),
        ];
        required
            .into_iter()
            .chain(optional)
            .filter_map(|(name, value)| value.map(|value| (name.to_string(), value.to_string())))
            .collect()
    }
}

impl std::fmt::Debug for TokenExchangeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenExchangeRequest")
            .field("client_id", &self.client_id)
            .field("subject_token", &self.subject_token)
            .field("subject_token_type", &self.subject_token_type)
            .field("token_handler", &self.token_handler)
            .field("scope", &self.scope)
            .field("client_secret", &self.client_secret)
            .field("actor_token", &self.actor.as_ref().map(|(token, _)| token))
            .field(
                "actor_token_type",
                &self.actor.as_ref().map(|(_, token_type)| token_type),
            )
            .field("requested_token_type", &self.requested_token_type)
            .field("audience", &self.audience)
            .field("resource", &self.resource)
            .finish()
    }
}

/// The consumer key of the external client app that accepts a token exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientId(String);

impl ClientId {
    /// Wraps the consumer key.
    pub fn new(consumer_key: impl Into<String>) -> Self {
        Self(consumer_key.into())
    }

    /// Returns the consumer key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The developer name of the Apex token exchange handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerName(String);

impl HandlerName {
    /// Wraps the developer name.
    pub fn new(developer_name: impl Into<String>) -> Self {
        Self(developer_name.into())
    }

    /// Returns the developer name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The reply to a successful token exchange.
///
/// Members of the reply other than those below are ignored. An optional
/// member is `None` when the reply's member is missing or is not of the type
/// the field reads. [`Debug`] redacts `access_token`, `refresh_token` and
/// `signature`.
#[derive(Clone)]
#[non_exhaustive]
pub struct TokenExchangeResponse {
    /// Access token.
    pub access_token: String,
    /// The reply's `instance_url`, or `None` when it is missing or `null`.
    /// The text is whatever the reply held and is not checked: the caller
    /// must compare it with the origin it sent the request to before using
    /// it.
    pub instance_url: Option<String>,
    /// The reply's `token_type`, usually `Bearer`.
    pub token_type: Option<String>,
    /// The reply's `issued_token_type`, the type of the token issued.
    pub issued_token_type: Option<TokenTypeIdentifier>,
    /// The reply's `refresh_token`. It is live: revoking it also revokes the
    /// access tokens issued from it.
    pub refresh_token: Option<String>,
    /// The reply's `scope`, the space-delimited scopes granted.
    pub scope: Option<String>,
    /// The reply's `id`, the identity URL of the user.
    pub id: Option<String>,
    /// The reply's `issued_at`, as the text the reply held.
    pub issued_at: Option<String>,
    /// The reply's `expires_in`, a whole number of seconds the access token
    /// is valid for.
    pub expires_in: Option<Duration>,
    /// The reply's `signature`.
    pub signature: Option<String>,
}

impl std::fmt::Debug for TokenExchangeResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenExchangeResponse")
            .field("access_token", &"[REDACTED]")
            .field("instance_url", &self.instance_url)
            .field("token_type", &self.token_type)
            .field("issued_token_type", &self.issued_token_type)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("scope", &self.scope)
            .field("id", &self.id)
            .field("issued_at", &self.issued_at)
            .field("expires_in", &self.expires_in)
            .field("signature", &self.signature.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// The member of a refusal reply that supplied its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RefusalSource {
    /// `custom_error`, written by the Apex handler when it ran.
    CustomError,
    /// `error_description`.
    ErrorDescription,
    /// `error`.
    Error,
}

impl RefusalSource {
    /// Returns the name of the reply member.
    pub fn member(self) -> &'static str {
        match self {
            Self::CustomError => "custom_error",
            Self::ErrorDescription => "error_description",
            Self::Error => "error",
        }
    }
}

/// A refusal of [`OAuthClient::exchange_token`](crate::OAuthClient::exchange_token).
///
/// It is the [`source`](std::error::Error::source) of the [`Error`] whose
/// kind is [`ErrorKind::OAuth`]; [`Error::token_exchange_refusal`] returns it.
/// [`Display`](std::fmt::Display) prints the status and the name of the member
/// that supplied the text, never the text. [`Debug`] prints the status, that
/// member's name and the length of the text, never the text or the code.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenExchangeRefusal {
    status: u16,
    error: Option<String>,
    text: Option<(RefusalSource, String)>,
}

impl std::fmt::Debug for TokenExchangeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenExchangeRefusal")
            .field("status", &self.status)
            .field(
                "text_source",
                &self.text.as_ref().map(|(source, _)| source.member()),
            )
            .field("text_len", &self.text.as_ref().map(|(_, text)| text.len()))
            .finish_non_exhaustive()
    }
}

/// The `error` code in `ErrorKind::OAuth` when the reply has none.
const NO_ERROR_CODE: &str = "token_exchange_refused";

/// The `error` code in `ErrorKind::OAuth` when the reply's `error` is not
/// 1 to 64 characters of `[a-z0-9_]`.
pub(crate) const UNRECOGNIZED_ERROR_CODE: &str = "unrecognized_error";

/// Whether `code` has the shape of an OAuth error code.
pub(crate) fn is_error_code(code: &str) -> bool {
    (1..=64).contains(&code.len())
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl TokenExchangeRefusal {
    /// Returns the HTTP status of the reply.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Returns the OAuth `error` code, when the reply has one.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Returns the refusal text and the member that supplied it, taken from
    /// `custom_error`, then `error_description`, then `error`.
    pub fn text(&self) -> Option<(RefusalSource, &str)> {
        self.text
            .as_ref()
            .map(|(source, text)| (*source, text.as_str()))
    }

    fn from_members(status: u16, members: &serde_json::Map<String, serde_json::Value>) -> Self {
        let member = |name: &str| {
            members
                .get(name)
                .and_then(serde_json::Value::as_str)
                .filter(|text| !text.trim().is_empty())
        };
        let text = [
            RefusalSource::CustomError,
            RefusalSource::ErrorDescription,
            RefusalSource::Error,
        ]
        .into_iter()
        .find_map(|source| member(source.member()).map(|text| (source, text.to_string())));
        Self {
            status,
            error: member("error").map(str::to_string),
            text,
        }
    }

    fn into_error(self) -> Error {
        let description = match &self.text {
            Some((source, _)) => format!(
                "token exchange refused with status {}; text in {}",
                self.status,
                source.member()
            ),
            None => format!("token exchange refused with status {}", self.status),
        };
        let error = match self.error.as_deref() {
            None => NO_ERROR_CODE,
            Some(code) if is_error_code(code) => code,
            Some(_) => UNRECOGNIZED_ERROR_CODE,
        };
        let kind = ErrorKind::OAuth {
            error: error.to_string(),
            description,
        };
        Error::with_source(kind, self)
    }
}

impl std::fmt::Display for TokenExchangeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "token exchange refused with status {}", self.status)?;
        if let Some((source, _)) = &self.text {
            write!(f, "; text in {}", source.member())?;
        }
        Ok(())
    }
}

impl std::error::Error for TokenExchangeRefusal {}

/// What a token exchange reply body was, when it was not a JSON object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UnreadableBody {
    /// The body is not JSON, or is empty.
    NotJson,
    /// The body is JSON of another kind: an array, a string, a number, a
    /// boolean or `null`.
    NotAnObject,
}

/// A token exchange reply whose body is not a JSON object.
///
/// It is the [`source`](std::error::Error::source) of the [`Error`] whose
/// kind is [`ErrorKind::Http`]; [`Error::token_exchange_unreadable`] returns
/// it. [`Display`](std::fmt::Display) prints the status and which kind of
/// body it was, never any of the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenExchangeUnreadable {
    status: u16,
    body: UnreadableBody,
}

impl TokenExchangeUnreadable {
    /// Returns the HTTP status of the reply.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Returns what the body was.
    pub fn body(&self) -> UnreadableBody {
        self.body
    }

    fn into_error(self) -> Error {
        let kind = ErrorKind::Http(format!(
            "Token exchange failed with status {}: reply is not a JSON object",
            self.status
        ));
        Error::with_source(kind, self)
    }
}

impl std::fmt::Display for TokenExchangeUnreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let body = match self.body {
            UnreadableBody::NotJson => "not JSON",
            UnreadableBody::NotAnObject => "JSON but not an object",
        };
        write!(
            f,
            "token exchange reply with status {} has a body that is {body}",
            self.status
        )
    }
}

impl std::error::Error for TokenExchangeUnreadable {}

impl Error {
    /// Returns the refusal of a token exchange, when this error is one.
    pub fn token_exchange_refusal(&self) -> Option<&TokenExchangeRefusal> {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<TokenExchangeRefusal>())
    }

    /// Returns the description of a token exchange reply whose body is not a
    /// JSON object, when this error is one.
    pub fn token_exchange_unreadable(&self) -> Option<&TokenExchangeUnreadable> {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<TokenExchangeUnreadable>())
    }
}

/// Returns the token endpoint of the instance at `instance_url`.
///
/// The instance URL must be an `https` origin: a host, an optional port, no
/// userinfo, no query, no fragment and no path other than `/`. The endpoint is
/// built from the parsed origin, so what is sent is what was checked. The
/// error message holds no part of the URL.
pub(crate) fn token_endpoint(instance_url: &str) -> Result<String> {
    let invalid = || {
        Error::new(ErrorKind::InvalidInput(
            "instance URL must be an https origin with no userinfo, path, query or fragment"
                .to_string(),
        ))
    };
    let url = Url::parse(instance_url).map_err(|_| invalid())?;
    let is_origin = url.scheme() == "https"
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/";
    if !is_origin {
        return Err(invalid());
    }
    Ok(format!(
        "{}/services/oauth2/token",
        url.origin().ascii_serialization()
    ))
}

/// Reads the members of a successful reply. A usable `access_token` with an
/// `instance_url` that is not a string or `null` is an error whose source is
/// an [`IncompleteTokenReply`].
fn read_success(
    members: &serde_json::Map<String, serde_json::Value>,
) -> Result<TokenExchangeResponse> {
    let access_token = members
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .filter(|token| !token.trim().is_empty())
        .ok_or_else(|| {
            Error::new(ErrorKind::Json(
                "token exchange reply has no access_token string".to_string(),
            ))
        })?;
    let instance_url = match members.get("instance_url") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(url)) => Some(url.clone()),
        Some(_) => {
            return Err(
                IncompleteTokenReply::read(access_token.to_string(), members)
                    .into_error("token exchange reply has an instance_url that is not a string"),
            )
        }
    };
    let text = |name: &str| {
        members
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    Ok(TokenExchangeResponse {
        access_token: access_token.to_string(),
        instance_url,
        token_type: text("token_type"),
        issued_token_type: text("issued_token_type").map(TokenTypeIdentifier::from),
        refresh_token: text("refresh_token"),
        scope: text("scope"),
        id: text("id"),
        issued_at: text("issued_at"),
        expires_in: members
            .get("expires_in")
            .and_then(serde_json::Value::as_u64)
            .map(Duration::from_secs),
        signature: text("signature"),
    })
}

/// Reads a token exchange reply: a [`TokenExchangeResponse`] on success, a
/// [`TokenExchangeRefusal`] error for a JSON object that is not one, and
/// [`TokenExchangeUnreadable`] error, of kind [`ErrorKind::Http`], for a body
/// that is not a JSON object.
pub(crate) async fn read_exchange_response(response: Response) -> Result<TokenExchangeResponse> {
    let status = response.status();
    let success = response.is_success();
    let body = response.text().await?;
    let members = match serde_json::from_str::<serde_json::Value>(&body) {
        Ok(serde_json::Value::Object(members)) => members,
        Ok(_) => {
            return Err(TokenExchangeUnreadable {
                status,
                body: UnreadableBody::NotAnObject,
            }
            .into_error())
        }
        Err(_) => {
            return Err(TokenExchangeUnreadable {
                status,
                body: UnreadableBody::NotJson,
            }
            .into_error())
        }
    };
    if !success {
        return Err(TokenExchangeRefusal::from_members(status, &members).into_error());
    }
    read_success(&members)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::{OAuthClient, OAuthConfig};
    use crate::test_transport::{client_over, form_fields, recording, Seen};

    const INSTANCE: &str = "https://example.my.salesforce.com";
    const SUBJECT: &str = "eyJ.fake-subject.jwt";
    const ACTOR: &str = "ACTOR-SECRET-1";
    const CLIENT_SECRET: &str = "CLIENT-SECRET-1";

    /// A request with only the members RFC 8693 and Salesforce require.
    fn minimal_request() -> TokenExchangeRequest {
        TokenExchangeRequest::new(
            ClientId::new("client-1"),
            SubjectToken::new(SUBJECT),
            TokenTypeIdentifier::Jwt,
        )
    }

    /// A request with every optional member set.
    fn full_request() -> TokenExchangeRequest {
        minimal_request()
            .with_token_handler(HandlerName::new("Handler_1"))
            .with_scope("api refresh_token")
            .with_client_secret(ClientSecret::new(CLIENT_SECRET))
            .with_actor_token(ActorToken::new(ACTOR), TokenTypeIdentifier::AccessToken)
            .with_requested_token_type(TokenTypeIdentifier::RefreshToken)
            .with_audience("https://audience.example.com")
            .with_resource("https://resource.example.com/api")
    }

    /// The form fields `request` sends, sorted.
    async fn sent_form(request: &TokenExchangeRequest) -> Vec<(String, String)> {
        let (service, seen) = recording(200, r#"{"access_token":"A1"}"#);
        let client =
            OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
        client.exchange_token(request, INSTANCE).await.unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let mut fields = form_fields(&seen[0]);
        fields.sort();
        fields
    }

    fn pairs(fields: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = fields
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        pairs.sort();
        pairs
    }

    const MINIMAL_FORM: [(&str, &str); 4] = [
        ("client_id", "client-1"),
        (
            "grant_type",
            "urn:ietf:params:oauth:grant-type:token-exchange",
        ),
        ("subject_token", SUBJECT),
        ("subject_token_type", "urn:ietf:params:oauth:token-type:jwt"),
    ];

    async fn exchange(
        status: u16,
        body: &'static str,
    ) -> (Result<TokenExchangeResponse>, Seen, OAuthClient) {
        let (service, seen) = recording(status, body);
        let client =
            OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
        let result = client.exchange_token(&full_request(), INSTANCE).await;
        (result, seen, client)
    }

    fn refusal(result: Result<TokenExchangeResponse>) -> (Error, TokenExchangeRefusal) {
        let err = result.unwrap_err();
        let refusal = err
            .token_exchange_refusal()
            .unwrap_or_else(|| panic!("not a refusal: {:?}", err.kind))
            .clone();
        (err, refusal)
    }

    #[tokio::test]
    async fn the_request_is_one_form_post_to_the_token_endpoint() {
        let (result, seen, _) = exchange(200, r#"{"access_token":"A1"}"#).await;
        result.unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].method(), http::Method::POST);
        assert_eq!(
            seen[0].uri().to_string(),
            "https://example.my.salesforce.com/services/oauth2/token"
        );
        assert!(seen[0].uri().query().is_none());
        assert_eq!(
            seen[0].headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/x-www-form-urlencoded"
        );
    }

    #[tokio::test]
    async fn a_minimal_request_sends_exactly_the_four_required_parameters() {
        assert_eq!(sent_form(&minimal_request()).await, pairs(&MINIMAL_FORM));
    }

    #[tokio::test]
    async fn each_optional_member_is_sent_exactly_when_set() {
        let cases: [(TokenExchangeRequest, &[(&str, &str)]); 7] = [
            (
                minimal_request().with_token_handler(HandlerName::new("Handler_1")),
                &[("token_handler", "Handler_1")],
            ),
            (
                minimal_request().with_scope("api refresh_token"),
                &[("scope", "api refresh_token")],
            ),
            (
                minimal_request().with_client_secret(ClientSecret::new(CLIENT_SECRET)),
                &[("client_secret", CLIENT_SECRET)],
            ),
            (
                minimal_request()
                    .with_actor_token(ActorToken::new(ACTOR), TokenTypeIdentifier::IdToken),
                &[
                    ("actor_token", ACTOR),
                    (
                        "actor_token_type",
                        "urn:ietf:params:oauth:token-type:id_token",
                    ),
                ],
            ),
            (
                minimal_request().with_requested_token_type(TokenTypeIdentifier::RefreshToken),
                &[(
                    "requested_token_type",
                    "urn:ietf:params:oauth:token-type:refresh_token",
                )],
            ),
            (
                minimal_request().with_audience("https://audience.example.com"),
                &[("audience", "https://audience.example.com")],
            ),
            (
                minimal_request().with_resource("https://resource.example.com/api"),
                &[("resource", "https://resource.example.com/api")],
            ),
        ];
        let mut every = MINIMAL_FORM.to_vec();
        for (request, added) in cases {
            let mut want = MINIMAL_FORM.to_vec();
            want.extend_from_slice(added);
            every.extend_from_slice(added);
            assert_eq!(sent_form(&request).await, pairs(&want), "{added:?}");
        }
        // The actor type in `full_request` differs from the case above.
        every.retain(|(name, _)| *name != "actor_token_type");
        every.push((
            "actor_token_type",
            "urn:ietf:params:oauth:token-type:access_token",
        ));
        assert_eq!(sent_form(&full_request()).await, pairs(&every));
    }

    #[tokio::test]
    async fn the_subject_token_type_is_sent_as_given() {
        for (token_type, want) in [
            (
                TokenTypeIdentifier::Saml2,
                "urn:ietf:params:oauth:token-type:saml2",
            ),
            (
                TokenTypeIdentifier::AccessToken,
                "urn:ietf:params:oauth:token-type:access_token",
            ),
            (
                TokenTypeIdentifier::Other("urn:example:token-type:custom".to_string()),
                "urn:example:token-type:custom",
            ),
        ] {
            let request = TokenExchangeRequest::new(
                ClientId::new("client-1"),
                SubjectToken::new(SUBJECT),
                token_type,
            );
            let fields = sent_form(&request).await;
            let sent: Vec<&str> = fields
                .iter()
                .filter(|(name, _)| name == "subject_token_type")
                .map(|(_, value)| value.as_str())
                .collect();
            assert_eq!(sent, [want]);
        }
    }

    #[test]
    fn token_type_identifiers_of_one_uri_are_equal_and_hash_alike() {
        use std::collections::HashSet;
        let spelled = TokenTypeIdentifier::Other(TokenTypeIdentifier::Jwt.as_uri().to_string());
        assert_eq!(spelled, TokenTypeIdentifier::Jwt);
        assert_ne!(spelled, TokenTypeIdentifier::Saml2);
        let set: HashSet<TokenTypeIdentifier> =
            [spelled, TokenTypeIdentifier::Jwt].into_iter().collect();
        assert_eq!(set.len(), 1);
        assert!(matches!(
            TokenTypeIdentifier::from("urn:ietf:params:oauth:token-type:jwt"),
            TokenTypeIdentifier::Jwt
        ));
    }

    #[test]
    fn a_token_type_identifier_maps_each_rfc_uri_to_its_variant() {
        let known = [
            TokenTypeIdentifier::AccessToken,
            TokenTypeIdentifier::RefreshToken,
            TokenTypeIdentifier::IdToken,
            TokenTypeIdentifier::Saml1,
            TokenTypeIdentifier::Saml2,
            TokenTypeIdentifier::Jwt,
        ];
        for variant in known {
            let uri = variant.as_uri().to_string();
            assert!(
                uri.starts_with("urn:ietf:params:oauth:token-type:"),
                "{uri}"
            );
            assert_eq!(TokenTypeIdentifier::from(uri.as_str()), variant);
            assert_eq!(TokenTypeIdentifier::from(uri.clone()), variant);
            assert_eq!(variant.to_string(), uri);
        }
        let other = "urn:ietf:params:oauth:token-type:JWT";
        assert_eq!(
            TokenTypeIdentifier::from(other),
            TokenTypeIdentifier::Other(other.to_string())
        );
        assert_eq!(TokenTypeIdentifier::from(other.to_string()).as_uri(), other);
    }

    #[tokio::test]
    async fn a_reply_keeps_every_documented_member() {
        let (result, _, _) = exchange(
            200,
            r#"{"access_token":"A1","instance_url":"https://example.my.salesforce.com","token_type":"Bearer","issued_token_type":"urn:ietf:params:oauth:token-type:access_token","refresh_token":"R1","scope":"api refresh_token","id":"https://login.salesforce.com/id/00D/005","issued_at":"1712345678901","expires_in":7200,"signature":"S1"}"#,
        )
        .await;
        let token = result.unwrap();
        assert_eq!(token.access_token, "A1");
        assert_eq!(
            token.instance_url.as_deref(),
            Some("https://example.my.salesforce.com")
        );
        assert_eq!(token.token_type.as_deref(), Some("Bearer"));
        assert_eq!(
            token.issued_token_type,
            Some(TokenTypeIdentifier::AccessToken)
        );
        assert_eq!(token.refresh_token.as_deref(), Some("R1"));
        assert_eq!(token.scope.as_deref(), Some("api refresh_token"));
        assert_eq!(
            token.id.as_deref(),
            Some("https://login.salesforce.com/id/00D/005")
        );
        assert_eq!(token.issued_at.as_deref(), Some("1712345678901"));
        assert_eq!(token.expires_in, Some(Duration::from_secs(7200)));
        assert_eq!(token.signature.as_deref(), Some("S1"));
    }

    #[tokio::test]
    async fn an_optional_reply_member_of_another_type_is_absent() {
        let (result, _, _) = exchange(
            200,
            r#"{"access_token":"A1","token_type":1,"issued_token_type":[],"refresh_token":2,"scope":{},"id":true,"issued_at":3,"expires_in":"7200","signature":null}"#,
        )
        .await;
        let token = result.unwrap();
        assert_eq!(token.token_type, None);
        assert_eq!(token.issued_token_type, None);
        assert_eq!(token.refresh_token, None);
        assert_eq!(token.scope, None);
        assert_eq!(token.id, None);
        assert_eq!(token.issued_at, None);
        assert_eq!(token.expires_in, None);
        assert_eq!(token.signature, None);

        for expires_in in ["-1", "1.5"] {
            let body = format!(r#"{{"access_token":"A1","expires_in":{expires_in}}}"#);
            let body: &'static str = Box::leak(body.into_boxed_str());
            let (result, _, _) = exchange(200, body).await;
            assert_eq!(result.unwrap().expires_in, None, "{expires_in}");
        }
        let (result, _, _) = exchange(
            200,
            r#"{"access_token":"A1","issued_token_type":"urn:example:token-type:custom"}"#,
        )
        .await;
        assert_eq!(
            result.unwrap().issued_token_type,
            Some(TokenTypeIdentifier::Other(
                "urn:example:token-type:custom".to_string()
            ))
        );
    }

    #[tokio::test]
    async fn no_secret_of_the_request_or_the_reply_appears_in_their_debug() {
        let request = format!("{:?}", full_request());
        // A failure names the secret and never prints the text that holds it.
        for (name, secret) in [
            ("subject token", SUBJECT),
            ("actor token", ACTOR),
            ("client secret", CLIENT_SECRET),
        ] {
            assert!(!request.contains(secret), "the {name} is in the Debug text");
        }
        assert!(request.contains("Handler_1"));
        assert!(request.contains("client-1"));
        assert_eq!(
            format!("{:?}", ActorToken::new(ACTOR)),
            "ActorToken([REDACTED])"
        );
        assert_eq!(
            format!("{:?}", ClientSecret::new(CLIENT_SECRET)),
            "ClientSecret([REDACTED])"
        );

        let (result, _, _) = exchange(
            200,
            r#"{"access_token":"ACCESS-SECRET-1","refresh_token":"REFRESH-SECRET-1","signature":"SIGNATURE-SECRET-1","scope":"api"}"#,
        )
        .await;
        let reply = format!("{:?}", result.unwrap());
        assert!(
            !reply.contains("SECRET"),
            "a token of the reply is in the Debug text"
        );
        assert!(reply.contains("api"));
    }

    #[tokio::test]
    async fn a_trailing_slash_on_the_instance_url_is_dropped() {
        let (service, seen) = recording(200, r#"{"access_token":"A1"}"#);
        let client =
            OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
        client
            .exchange_token(&minimal_request(), "https://example.my.salesforce.com/")
            .await
            .unwrap();
        assert_eq!(
            seen.lock().unwrap()[0].uri().to_string(),
            "https://example.my.salesforce.com/services/oauth2/token"
        );
    }

    #[tokio::test]
    async fn success_with_instance_url() {
        let (result, seen, _) = exchange(
            200,
            r#"{"access_token":"A1","instance_url":"https://example.my.salesforce.com","token_type":"Bearer"}"#,
        )
        .await;
        let token = result.unwrap();
        assert_eq!(token.access_token, "A1");
        assert_eq!(
            token.instance_url.as_deref(),
            Some("https://example.my.salesforce.com")
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn success_without_instance_url_or_refresh_token() {
        let (result, seen, _) = exchange(200, r#"{"access_token":"A1"}"#).await;
        let token = result.unwrap();
        assert_eq!(token.access_token, "A1");
        assert_eq!(token.instance_url, None);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn success_without_access_token_is_a_json_error() {
        let (result, _, _) = exchange(200, r#"{"instance_url":"https://x.example.com"}"#).await;
        assert!(matches!(result.unwrap_err().kind, ErrorKind::Json(_)));
    }

    #[tokio::test]
    async fn a_blank_access_token_is_read_as_missing() {
        for body in [
            r#"{"access_token":""}"#,
            r#"{"access_token":"   "}"#,
            r#"{"access_token":"\t\n","instance_url":"https://x.example.com"}"#,
            r#"{"access_token":" "}"#,
        ] {
            let (result, _, _) = exchange(200, body).await;
            let err = result.unwrap_err();
            assert!(
                matches!(&err.kind, ErrorKind::Json(message) if message.contains("access_token")),
                "{body}: {:?}",
                err.kind
            );
            assert!(err.source.is_none(), "{body}");
        }
    }

    #[tokio::test]
    async fn refusal_prefers_custom_error() {
        let (result, seen, _) = exchange(
            400,
            r#"{"custom_error":"no such user","error_description":"desc","error":"invalid_request"}"#,
        )
        .await;
        let (err, refusal) = refusal(result);
        assert_eq!(refusal.status(), 400);
        assert_eq!(refusal.error(), Some("invalid_request"));
        assert_eq!(
            refusal.text(),
            Some((RefusalSource::CustomError, "no such user"))
        );
        assert!(matches!(&err.kind, ErrorKind::OAuth { error, .. } if error == "invalid_request"));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refusal_falls_back_to_error_description() {
        let (result, _, _) = exchange(
            400,
            r#"{"error_description":"desc","error":"invalid_grant"}"#,
        )
        .await;
        let (_, refusal) = refusal(result);
        assert_eq!(refusal.error(), Some("invalid_grant"));
        assert_eq!(
            refusal.text(),
            Some((RefusalSource::ErrorDescription, "desc"))
        );
    }

    #[tokio::test]
    async fn refusal_falls_back_to_error() {
        let (result, _, _) = exchange(401, r#"{"error":"invalid_client"}"#).await;
        let (_, refusal) = refusal(result);
        assert_eq!(refusal.status(), 401);
        assert_eq!(refusal.error(), Some("invalid_client"));
        assert_eq!(
            refusal.text(),
            Some((RefusalSource::Error, "invalid_client"))
        );
    }

    #[tokio::test]
    async fn refusal_with_none_of_the_three_has_no_text() {
        let (result, seen, _) = exchange(400, r#"{"other":"x"}"#).await;
        let (err, refusal) = refusal(result);
        assert_eq!(refusal.status(), 400);
        assert_eq!(refusal.error(), None);
        assert_eq!(refusal.text(), None);
        assert!(matches!(err.kind, ErrorKind::OAuth { .. }));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refusal_display_names_the_member_and_never_prints_the_text() {
        let (result, _, _) = exchange(
            400,
            r#"{"custom_error":"handler-private-reason","error":"invalid_request"}"#,
        )
        .await;
        let (err, refusal) = refusal(result);
        assert_eq!(
            refusal.to_string(),
            "token exchange refused with status 400; text in custom_error"
        );
        assert_eq!(
            err.to_string(),
            "OAuth error: invalid_request - token exchange refused with status 400; text in custom_error"
        );
        assert!(!err.to_string().contains("handler-private-reason"));
    }

    #[tokio::test]
    async fn a_reply_that_is_not_a_json_object_is_an_http_error_with_the_status() {
        for (status, body) in [
            (400, "<html>Bad Request</html>"),
            (200, "<html>ok</html>"),
            (400, r#"["error"]"#),
            (200, r#"["access_token"]"#),
        ] {
            let (result, seen, _) = exchange(status, body).await;
            let err = result.unwrap_err();
            assert!(
                matches!(&err.kind, ErrorKind::Http(message)
                    if message.contains(&status.to_string())
                        && message.contains("not a JSON object")),
                "{status} {body}: {:?}",
                err.kind
            );
            assert!(err.token_exchange_refusal().is_none());
            assert_eq!(seen.lock().unwrap().len(), 1, "{status} {body}");
        }
    }

    #[tokio::test]
    async fn an_unreadable_reply_is_typed_with_its_status_and_body_kind() {
        let cases: [(&'static str, UnreadableBody); 5] = [
            ("<html>MARKER-1</html>", UnreadableBody::NotJson),
            ("", UnreadableBody::NotJson),
            (r#"["MARKER-1"]"#, UnreadableBody::NotAnObject),
            (r#""MARKER-1""#, UnreadableBody::NotAnObject),
            ("null", UnreadableBody::NotAnObject),
        ];
        for status in [400, 200] {
            for (body, want) in cases {
                let (result, seen, _) = exchange(status, body).await;
                let err = result.unwrap_err();
                let unreadable = err
                    .token_exchange_unreadable()
                    .unwrap_or_else(|| panic!("{status} {body:?}: {:?}", err.kind));
                assert_eq!(unreadable.status(), status, "{body:?}");
                assert_eq!(unreadable.body(), want, "{status} {body:?}");
                assert!(err.token_exchange_refusal().is_none());
                assert!(matches!(err.kind, ErrorKind::Http(_)));
                assert_eq!(seen.lock().unwrap().len(), 1);

                let mut texts = vec![
                    format!("{err:?}"),
                    err.to_string(),
                    format!("{unreadable:?}"),
                    unreadable.to_string(),
                ];
                let mut source = std::error::Error::source(&err);
                while let Some(cause) = source {
                    texts.push(format!("{cause:?} {cause}"));
                    source = cause.source();
                }
                for text in texts {
                    assert!(!text.contains("MARKER-1"), "{text}");
                }
            }
        }
    }

    #[tokio::test]
    async fn the_unreadable_display_is_a_fixed_sentence() {
        let (result, _, _) = exchange(502, "bad gateway").await;
        let err = result.unwrap_err();
        assert_eq!(
            err.token_exchange_unreadable().unwrap().to_string(),
            "token exchange reply with status 502 has a body that is not JSON"
        );
    }

    #[tokio::test]
    async fn a_refusal_object_is_not_unreadable() {
        let (result, _, _) = exchange(400, r#"{"error":"invalid_request"}"#).await;
        assert!(result.unwrap_err().token_exchange_unreadable().is_none());
    }

    #[tokio::test]
    async fn a_successful_object_without_access_token_is_neither() {
        let (result, _, _) = exchange(200, r#"{"instance_url":"https://x.example.com"}"#).await;
        let err = result.unwrap_err();
        assert!(err.token_exchange_unreadable().is_none());
        assert!(err.token_exchange_refusal().is_none());
    }

    /// Every text the error and its source chain can print.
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
    async fn the_subject_token_appears_in_no_debug_or_display() {
        // The mock replies carry the subject token, so each check below can fail.
        const SUBJECT_IN_REPLY: &str = "eyJ.fake-subject.jwt";
        assert_eq!(SUBJECT_IN_REPLY, SUBJECT);
        let success = r#"{"access_token":"eyJ.fake-subject.jwt","echo":"eyJ.fake-subject.jwt"}"#;
        let refusals = [
            r#"{"custom_error":"eyJ.fake-subject.jwt"}"#,
            r#"{"error_description":"eyJ.fake-subject.jwt"}"#,
            r#"{"error":"eyJ.fake-subject.jwt"}"#,
            r#"{"custom_error":"eyJ.fake-subject.jwt","error_description":"eyJ.fake-subject.jwt","error":"eyJ.fake-subject.jwt"}"#,
        ];

        let (ok, _, client) = exchange(200, success).await;
        let mut texts = vec![
            format!("{:?}", SubjectToken::new(SUBJECT)),
            format!("{:?}", ClientId::new("client-1")),
            format!("{:?}", HandlerName::new("Handler_1")),
            format!("{:?}", full_request()),
            format!("{:?}", ok.unwrap()),
            format!("{client:?}"),
        ];
        for body in refusals {
            let (err, refusal) = refusal(exchange(400, body).await.0);
            texts.extend(error_texts(&err));
            texts.push(format!("{refusal:?}"));
            texts.push(refusal.to_string());
        }
        for text in texts {
            assert!(!text.contains(SUBJECT), "{text}");
        }
        assert_eq!(
            format!("{:?}", SubjectToken::new(SUBJECT)),
            "SubjectToken([REDACTED])"
        );
    }

    #[tokio::test]
    async fn no_reply_text_appears_in_any_debug_or_display_of_a_refusal() {
        let bodies = [
            r#"{"custom_error":"MARKER-1 eyJ.fake-subject.jwt"}"#,
            r#"{"error_description":"MARKER-1 eyJ.fake-subject.jwt"}"#,
            r#"{"error":"MARKER-1 eyJ.fake-subject.jwt"}"#,
            r#"{"custom_error":"MARKER-1","error_description":"MARKER-1","error":"MARKER-1"}"#,
        ];
        for body in bodies {
            let (err, refusal) = refusal(exchange(400, body).await.0);
            let mut texts = error_texts(&err);
            texts.push(format!("{refusal:?}"));
            texts.push(refusal.to_string());
            for text in texts {
                assert!(!text.contains("MARKER-1"), "{body}: {text}");
                assert!(!text.contains(SUBJECT), "{body}: {text}");
            }
            assert!(refusal.text().unwrap().1.contains("MARKER-1"));
        }
    }

    #[tokio::test]
    async fn a_refusal_debug_is_status_member_and_text_length() {
        let (_, refusal) = refusal(
            exchange(400, r#"{"custom_error":"abcde","error":"invalid_request"}"#)
                .await
                .0,
        );
        let debug = format!("{refusal:?}");
        assert!(debug.contains("400"), "{debug}");
        assert!(debug.contains("custom_error"), "{debug}");
        assert!(debug.contains('5'), "{debug}");
        assert!(!debug.contains("abcde"), "{debug}");
        assert!(!debug.contains("invalid_request"), "{debug}");
    }

    #[tokio::test]
    async fn the_kind_holds_the_error_code_only_when_it_has_the_shape_of_one() {
        let long = format!(r#"{{"error":"{}"}}"#, "a".repeat(65));
        let long: &'static str = Box::leak(long.into_boxed_str());
        let cases: [(&'static str, &str); 6] = [
            (r#"{"error":"invalid_grant"}"#, "invalid_grant"),
            (r#"{"error":"Invalid-Grant"}"#, "unrecognized_error"),
            (r#"{"error":"MARKER-1 x"}"#, "unrecognized_error"),
            (r#"{"error":""}"#, "token_exchange_refused"),
            (long, "unrecognized_error"),
            (r#"{"custom_error":"why"}"#, "token_exchange_refused"),
        ];
        for (body, want) in cases {
            let (err, refusal) = refusal(exchange(400, body).await.0);
            assert!(
                matches!(&err.kind, ErrorKind::OAuth { error, .. } if error == want),
                "{body}: {:?}",
                err.kind
            );
            if body.contains("MARKER-1") {
                assert_eq!(refusal.error(), Some("MARKER-1 x"));
            }
        }
        let sixty_four = format!(r#"{{"error":"{}"}}"#, "a".repeat(64));
        let sixty_four: &'static str = Box::leak(sixty_four.into_boxed_str());
        let (err, _) = refusal(exchange(400, sixty_four).await.0);
        assert!(
            matches!(&err.kind, ErrorKind::OAuth { error, .. } if error.len() == 64),
            "{:?}",
            err.kind
        );
    }

    #[tokio::test]
    async fn an_access_token_of_the_wrong_type_is_a_fixed_error_without_the_value() {
        let bodies = [
            r#"{"access_token":12345}"#,
            r#"{"access_token":{"k":"MARKER-1"}}"#,
            r#"{"access_token":["MARKER-1"]}"#,
            r#"{"access_token":true,"instance_url":"https://x.example.com"}"#,
            r#"{"access_token":null}"#,
        ];
        for body in bodies {
            let (result, seen, _) = exchange(200, body).await;
            let err = result.unwrap_err();
            assert!(matches!(err.kind, ErrorKind::Json(_)), "{body}");
            assert!(err.source.is_none(), "{body}");
            assert!(err.token_exchange_refusal().is_none());
            for text in error_texts(&err) {
                assert!(!text.contains("MARKER-1"), "{body}: {text}");
                assert!(!text.contains("12345"), "{body}: {text}");
            }
            assert_eq!(seen.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn an_instance_url_that_is_not_text_gives_the_token_in_the_error_and_sends_nothing_more()
    {
        use crate::ReplyInstanceUrl;

        let bodies = [
            r#"{"access_token":"A1","instance_url":12345}"#,
            r#"{"access_token":"A1","instance_url":{"k":"MARKER-1"}}"#,
            r#"{"access_token":"A1","instance_url":["MARKER-1"]}"#,
            r#"{"access_token":"A1","instance_url":true,"id":"https://id.example.com/1"}"#,
        ];
        for body in bodies {
            let (result, seen, _) = exchange(200, body).await;
            let err = result
                .err()
                .unwrap_or_else(|| panic!("{body}: not an error"));
            assert!(
                matches!(&err.kind, ErrorKind::Json(message) if message.contains("instance_url")),
                "{body}: {:?}",
                err.kind
            );
            let incomplete = err
                .incomplete_token_reply()
                .unwrap_or_else(|| panic!("{body}: {:?}", err.kind));
            assert_eq!(incomplete.access_token().expose_secret(), "A1", "{body}");
            assert_eq!(incomplete.instance_url(), &ReplyInstanceUrl::NotText);
            if body.contains("\"id\"") {
                assert_eq!(incomplete.id(), Some("https://id.example.com/1"));
            }
            assert!(err.token_exchange_refusal().is_none());
            assert!(err.token_exchange_unreadable().is_none());
            for text in error_texts(&err) {
                assert!(!text.contains("MARKER-1"), "{body}: {text}");
                assert!(!text.contains("12345"), "{body}: {text}");
                assert!(!text.contains("A1"), "{body}: {text}");
            }
            assert_eq!(seen.lock().unwrap().len(), 1, "{body}");
        }
    }

    #[tokio::test]
    async fn a_null_or_missing_instance_url_is_none_and_a_string_is_kept() {
        for (body, want) in [
            (r#"{"access_token":"A1","instance_url":null}"#, None),
            (r#"{"access_token":"A1"}"#, None),
            (
                r#"{"access_token":"A1","instance_url":"https://x.example.com"}"#,
                Some("https://x.example.com"),
            ),
        ] {
            let (result, seen, _) = exchange(200, body).await;
            assert_eq!(result.unwrap().instance_url.as_deref(), want, "{body}");
            assert_eq!(seen.lock().unwrap().len(), 1, "{body}");
        }
    }

    #[tokio::test]
    async fn a_blank_member_is_skipped_when_choosing_the_refusal_text() {
        use RefusalSource::{CustomError, Error as ErrorMember, ErrorDescription};
        let cases: [(&'static str, Option<(RefusalSource, &str)>); 7] = [
            (
                r#"{"custom_error":"  ","error_description":"token handler not found"}"#,
                Some((ErrorDescription, "token handler not found")),
            ),
            (
                r#"{"custom_error":"","error_description":" \t\n","error":"invalid_request"}"#,
                Some((ErrorMember, "invalid_request")),
            ),
            (
                r#"{"error_description":"   ","custom_error":"why"}"#,
                Some((CustomError, "why")),
            ),
            (
                r#"{"error":"  ","custom_error":" ","error_description":"d"}"#,
                Some((ErrorDescription, "d")),
            ),
            (
                r#"{"custom_error":" ","error_description":" ","error":" "}"#,
                None,
            ),
            (
                r#"{"custom_error":"","error_description":"","error":""}"#,
                None,
            ),
            (
                r#"{"custom_error":"a","error_description":"b","error":"c"}"#,
                Some((CustomError, "a")),
            ),
        ];
        for (body, want) in cases {
            let (_, refusal) = refusal(exchange(400, body).await.0);
            assert_eq!(refusal.text(), want, "{body}");
        }
    }

    #[tokio::test]
    async fn a_blank_error_code_is_absent() {
        let (err, refusal) = refusal(exchange(400, r#"{"error":"  "}"#).await.0);
        assert_eq!(refusal.error(), None);
        assert!(
            matches!(&err.kind, ErrorKind::OAuth { error, .. } if error == "token_exchange_refused")
        );
    }

    #[tokio::test]
    async fn a_429_and_a_503_lead_to_exactly_one_request() {
        for (status, body) in [
            (429, ""),
            (503, ""),
            (429, r#"{"error":"rate"}"#),
            (503, "x"),
        ] {
            let (result, seen, _) = exchange(status, body).await;
            assert!(result.is_err());
            assert_eq!(seen.lock().unwrap().len(), 1, "{status} {body:?}");
        }
    }

    #[tokio::test]
    async fn an_instance_url_that_is_not_a_bare_https_origin_sends_nothing() {
        let bad = [
            "http://example.my.salesforce.com",
            "http://127.0.0.1:8080",
            "ftp://example.my.salesforce.com",
            "example.my.salesforce.com",
            "https://",
            "https://user@example.my.salesforce.com",
            "https://user:MARKER-1@example.my.salesforce.com",
            "https://example.my.salesforce.com/path",
            "https://example.my.salesforce.com/services",
            "https://example.my.salesforce.com?MARKER-1=1",
            "https://example.my.salesforce.com/?MARKER-1",
            "https://example.my.salesforce.com?",
            "https://example.my.salesforce.com#MARKER-1",
            "https://example.my.salesforce.com/#",
            "https://example.my.salesforce.com\\@MARKER-1.example.com",
            "",
        ];
        for url in bad {
            let (service, seen) = recording(200, r#"{"access_token":"A1"}"#);
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
            let err = client
                .exchange_token(&full_request(), url)
                .await
                .unwrap_err();
            assert!(
                matches!(err.kind, ErrorKind::InvalidInput(_)),
                "{url}: {:?}",
                err.kind
            );
            for text in error_texts(&err) {
                assert!(!text.contains("MARKER-1"), "{url}: {text}");
                assert!(!text.contains("example"), "{url}: {text}");
                assert!(!text.contains(SUBJECT), "{url}: {text}");
                assert!(!text.contains(ACTOR), "{url}: {text}");
                assert!(!text.contains(CLIENT_SECRET), "{url}: {text}");
            }
            assert!(seen.lock().unwrap().is_empty(), "{url}");
        }
    }

    #[tokio::test]
    async fn an_https_origin_with_a_port_or_a_trailing_slash_is_accepted() {
        for (url, want) in [
            (
                "https://example.my.salesforce.com/",
                "https://example.my.salesforce.com/services/oauth2/token",
            ),
            (
                "https://example.my.salesforce.com:8443",
                "https://example.my.salesforce.com:8443/services/oauth2/token",
            ),
        ] {
            let (service, seen) = recording(200, r#"{"access_token":"A1"}"#);
            let client =
                OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
            client
                .exchange_token(&minimal_request(), url)
                .await
                .unwrap();
            assert_eq!(seen.lock().unwrap()[0].uri().to_string(), want);
        }
    }

    /// The default client sends the form once, to the URL it was given, whatever
    /// the reply. The mock server is plain HTTP, so these tests call the
    /// method that sends to an already validated endpoint; the public method
    /// accepts only `https`.
    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn the_default_client_follows_no_redirect() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        for status in [307, 308] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/services/oauth2/token"))
                .respond_with(
                    ResponseTemplate::new(status).insert_header("Location", "/services/oauth2/end"),
                )
                .mount(&server)
                .await;
            Mock::given(path("/services/oauth2/end"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_string(r#"{"access_token":"A1"}"#),
                )
                .mount(&server)
                .await;

            let client = OAuthClient::new(OAuthConfig::new("unused-key"));
            let result = client
                .send_token_exchange(
                    &format!("{}/services/oauth2/token", server.uri()),
                    &full_request(),
                )
                .await;

            let err = result.unwrap_err();
            assert_eq!(
                err.token_exchange_unreadable().map(|u| u.status()),
                Some(status),
                "{:?}",
                err.kind
            );
            assert_eq!(
                server.received_requests().await.unwrap().len(),
                1,
                "{status}"
            );
        }
    }

    #[test]
    fn the_access_token_is_redacted_in_debug() {
        let token = TokenExchangeResponse {
            access_token: "secret-access".to_string(),
            instance_url: None,
            token_type: None,
            issued_token_type: None,
            refresh_token: Some("secret-refresh".to_string()),
            scope: None,
            id: None,
            issued_at: None,
            expires_in: None,
            signature: Some("secret-signature".to_string()),
        };
        let debug = format!("{token:?}");
        assert!(!debug.contains("secret"), "{debug}");
    }
}
