//! Types of the OAuth 2.0 token exchange, [`crate::OAuthClient::exchange_token`].

use busbar_sf_client::Response;
use url::Url;

use crate::error::{Error, ErrorKind, Result};

/// A JWT presented as the subject of a token exchange.
///
/// [`Debug`] prints a fixed redaction. The type has no `Display` and no
/// `Serialize`.
#[derive(Clone)]
pub struct SubjectToken(String);

impl SubjectToken {
    /// Wraps the JWT text.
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
/// Members other than the two below are ignored. [`Debug`] redacts
/// `access_token`.
#[derive(Clone)]
#[non_exhaustive]
pub struct TokenExchangeResponse {
    /// Access token.
    pub access_token: String,
    /// The reply's `instance_url`.
    pub instance_url: ReplyInstanceUrl,
}

/// The `instance_url` member of a successful token exchange reply.
///
/// A reply whose `instance_url` is not text is still a reply with an access
/// token, and the org has already opened a session for it. Returning
/// [`NotText`](Self::NotText) instead of an error gives the caller the token,
/// which it needs in order to revoke that session.
///
/// [`Debug`] prints the URL of [`Url`](Self::Url), which is not a secret, and
/// nothing of the member's content for [`NotText`](Self::NotText).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplyInstanceUrl {
    /// The member is missing or `null`.
    Absent,
    /// The member is a string. The text is whatever the reply held and is
    /// not checked: the caller must compare it with the origin it sent the
    /// request to before using it.
    Url(String),
    /// The member is present and is not a string or `null`.
    NotText,
}

impl ReplyInstanceUrl {
    /// Returns the text when the reply held a string, and `None` otherwise.
    ///
    /// The text is not checked; see [`Url`](Self::Url).
    ///
    /// # Example
    ///
    /// ```
    /// use busbar_sf_auth::ReplyInstanceUrl;
    ///
    /// let url = ReplyInstanceUrl::Url("https://example.my.salesforce.com".to_string());
    /// assert_eq!(url.as_str(), Some("https://example.my.salesforce.com"));
    /// assert_eq!(ReplyInstanceUrl::Absent.as_str(), None);
    /// assert_eq!(ReplyInstanceUrl::NotText.as_str(), None);
    /// ```
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Url(url) => Some(url),
            Self::Absent | Self::NotText => None,
        }
    }
}

impl std::fmt::Debug for TokenExchangeResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenExchangeResponse")
            .field("access_token", &"[REDACTED]")
            .field("instance_url", &self.instance_url)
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

/// Reads the members of a successful reply.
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
        None | Some(serde_json::Value::Null) => ReplyInstanceUrl::Absent,
        Some(serde_json::Value::String(url)) => ReplyInstanceUrl::Url(url.clone()),
        Some(_) => ReplyInstanceUrl::NotText,
    };
    Ok(TokenExchangeResponse {
        access_token: access_token.to_string(),
        instance_url,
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

    async fn exchange(
        status: u16,
        body: &'static str,
    ) -> (Result<TokenExchangeResponse>, Seen, OAuthClient) {
        let (service, seen) = recording(status, body);
        let client =
            OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
        let result = client
            .exchange_token(
                &SubjectToken::new(SUBJECT),
                &ClientId::new("client-1"),
                &HandlerName::new("Handler_1"),
                INSTANCE,
            )
            .await;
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
    async fn the_request_is_one_form_post_with_exactly_five_parameters() {
        let (result, seen, _) = exchange(200, r#"{"access_token":"A1"}"#).await;
        result.unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].method(), http::Method::POST);
        assert_eq!(
            seen[0].uri().to_string(),
            "https://example.my.salesforce.com/services/oauth2/token"
        );
        assert_eq!(
            seen[0].headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/x-www-form-urlencoded"
        );
        let mut fields = form_fields(&seen[0]);
        fields.sort();
        let want: Vec<(String, String)> = [
            ("client_id", "client-1"),
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange",
            ),
            ("subject_token", SUBJECT),
            ("subject_token_type", "urn:ietf:params:oauth:token-type:jwt"),
            ("token_handler", "Handler_1"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        assert_eq!(fields, want);
    }

    #[tokio::test]
    async fn a_trailing_slash_on_the_instance_url_is_dropped() {
        let (service, seen) = recording(200, r#"{"access_token":"A1"}"#);
        let client =
            OAuthClient::with_http_client(OAuthConfig::new("unused-key"), client_over(service));
        client
            .exchange_token(
                &SubjectToken::new(SUBJECT),
                &ClientId::new("client-1"),
                &HandlerName::new("Handler_1"),
                "https://example.my.salesforce.com/",
            )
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
            token.instance_url,
            ReplyInstanceUrl::Url("https://example.my.salesforce.com".to_string())
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn success_without_instance_url_or_refresh_token() {
        let (result, _, _) = exchange(200, r#"{"access_token":"A1"}"#).await;
        let token = result.unwrap();
        assert_eq!(token.access_token, "A1");
        assert_eq!(token.instance_url, ReplyInstanceUrl::Absent);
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
    async fn an_instance_url_that_is_not_text_still_returns_the_token() {
        let bodies = [
            r#"{"access_token":"A1","instance_url":12345}"#,
            r#"{"access_token":"A1","instance_url":{"k":"MARKER-1"}}"#,
            r#"{"access_token":"A1","instance_url":["MARKER-1"]}"#,
            r#"{"access_token":"A1","instance_url":true}"#,
        ];
        for body in bodies {
            let (result, seen, _) = exchange(200, body).await;
            let token = result.unwrap_or_else(|err| panic!("{body}: {:?}", err.kind));
            assert_eq!(token.access_token, "A1", "{body}");
            assert_eq!(token.instance_url, ReplyInstanceUrl::NotText, "{body}");
            let debug = format!("{token:?} {:?}", token.instance_url);
            assert!(!debug.contains("MARKER-1"), "{debug}");
            assert!(!debug.contains("12345"), "{debug}");
            assert!(!debug.contains("A1"), "{debug}");
            assert_eq!(seen.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_null_or_missing_instance_url_is_absent_and_a_string_is_a_url() {
        for (body, want) in [
            (
                r#"{"access_token":"A1","instance_url":null}"#,
                ReplyInstanceUrl::Absent,
            ),
            (r#"{"access_token":"A1"}"#, ReplyInstanceUrl::Absent),
            (
                r#"{"access_token":"A1","instance_url":"https://x.example.com"}"#,
                ReplyInstanceUrl::Url("https://x.example.com".to_string()),
            ),
        ] {
            let (result, _, _) = exchange(200, body).await;
            assert_eq!(result.unwrap().instance_url, want, "{body}");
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
                .exchange_token(
                    &SubjectToken::new(SUBJECT),
                    &ClientId::new("client-1"),
                    &HandlerName::new("Handler_1"),
                    url,
                )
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
                .exchange_token(
                    &SubjectToken::new(SUBJECT),
                    &ClientId::new("client-1"),
                    &HandlerName::new("Handler_1"),
                    url,
                )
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
                    &SubjectToken::new(SUBJECT),
                    &ClientId::new("client-1"),
                    &HandlerName::new("Handler_1"),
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
            instance_url: ReplyInstanceUrl::Absent,
        };
        assert!(!format!("{token:?}").contains("secret-access"));
    }
}
