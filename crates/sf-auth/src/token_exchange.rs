//! Types of the OAuth 2.0 token exchange, [`crate::OAuthClient::exchange_token`].

use busbar_sf_client::Response;
use serde::Deserialize;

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
#[derive(Clone, Deserialize)]
pub struct TokenExchangeResponse {
    /// Access token.
    pub access_token: String,
    /// Instance URL, when the reply includes one.
    #[serde(default)]
    pub instance_url: Option<String>,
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
/// that supplied the text, never the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenExchangeRefusal {
    status: u16,
    error: Option<String>,
    text: Option<(RefusalSource, String)>,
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
                .filter(|text| !text.is_empty())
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
        let kind = ErrorKind::OAuth {
            error: self
                .error
                .clone()
                .unwrap_or_else(|| "token_exchange_refused".to_string()),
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
    Ok(serde_json::from_value(serde_json::Value::Object(members))?)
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
            token.instance_url.as_deref(),
            Some("https://example.my.salesforce.com")
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn success_without_instance_url_or_refresh_token() {
        let (result, _, _) = exchange(200, r#"{"access_token":"A1"}"#).await;
        let token = result.unwrap();
        assert_eq!(token.access_token, "A1");
        assert_eq!(token.instance_url, None);
    }

    #[tokio::test]
    async fn success_without_access_token_is_a_json_error() {
        let (result, _, _) = exchange(200, r#"{"instance_url":"https://x.example.com"}"#).await;
        assert!(matches!(result.unwrap_err().kind, ErrorKind::Json(_)));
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

    #[tokio::test]
    async fn the_subject_token_appears_in_no_debug_or_display() {
        let (ok, _, client) = exchange(200, r#"{"access_token":"A1"}"#).await;
        let (err, _) = refusal(exchange(400, r#"{"error":"invalid_request"}"#).await.0);
        let mut texts = vec![
            format!("{:?}", SubjectToken::new(SUBJECT)),
            format!("{:?}", ClientId::new("client-1")),
            format!("{:?}", HandlerName::new("Handler_1")),
            format!("{:?}", ok.unwrap()),
            format!("{err:?}"),
            err.to_string(),
            format!("{client:?}"),
        ];
        texts.push(format!("{:?}", err.token_exchange_refusal()));
        for text in texts {
            assert!(!text.contains(SUBJECT), "{text}");
        }
        assert_eq!(
            format!("{:?}", SubjectToken::new(SUBJECT)),
            "SubjectToken([REDACTED])"
        );
    }

    #[test]
    fn the_access_token_is_redacted_in_debug() {
        let token = TokenExchangeResponse {
            access_token: "secret-access".to_string(),
            instance_url: None,
        };
        assert!(!format!("{token:?}").contains("secret-access"));
    }
}
