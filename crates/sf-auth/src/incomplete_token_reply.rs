//! A successful token reply whose access token a flow cannot return.

use busbar_sf_client::AccessToken;

use crate::error::{Error, ErrorKind};

/// The `instance_url` member of a token reply.
///
/// [`Debug`] prints the text of [`Url`](Self::Url), which is not a secret, and
/// nothing of the member's content for [`NotText`](Self::NotText).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplyInstanceUrl {
    /// The member is missing or `null`.
    Absent,
    /// The member is a string. The text is whatever the reply held and is
    /// not checked.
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

    fn of(members: &serde_json::Map<String, serde_json::Value>) -> Self {
        match members.get("instance_url") {
            None | Some(serde_json::Value::Null) => Self::Absent,
            Some(serde_json::Value::String(url)) => Self::Url(url.clone()),
            Some(_) => Self::NotText,
        }
    }
}

/// A successful token reply that holds an access token and cannot become the
/// return value of the flow that received it.
///
/// The access token is **live**: Salesforce issued it, and it stays valid
/// until it expires or is revoked. The crate sends no request for it, neither
/// a revocation nor any other. A caller with no use for it revokes it with
/// [`OAuthClient::revoke_token`](crate::OAuthClient::revoke_token), passing
/// [`AccessToken::expose_secret`].
///
/// It is the [`source`](std::error::Error::source) of the [`Error`] of kind
/// [`ErrorKind::Json`] that these flows return, and
/// [`Error::incomplete_token_reply`] returns it:
///
/// - [`OAuthClient::refresh_token`](crate::OAuthClient::refresh_token),
///   [`WebFlowAuth::exchange_code`](crate::WebFlowAuth::exchange_code) and
///   [`JwtAuth::authenticate`](crate::JwtAuth::authenticate), when the reply's
///   `instance_url` is missing, `null`, not a string, or empty or only white
///   space;
/// - [`OAuthClient::exchange_token`](crate::OAuthClient::exchange_token), when
///   the reply's `instance_url` is present and is not a string or `null`.
///
/// A reply without an `access_token` that is text and not blank has no token
/// to give and is an error without this source.
///
/// [`Display`](std::fmt::Display) prints a fixed sentence. [`Debug`] prints
/// the access token as [`AccessToken`] does, whether a refresh token is
/// present, and the `instance_url` member; it prints no token text and no
/// other member. The access token and the refresh token are zeroized on drop.
///
/// # Example
///
/// ```no_run
/// # use busbar_sf_auth::{OAuthClient, OAuthConfig};
/// # #[cfg(feature = "reqwest")]
/// # async fn example() -> Result<(), busbar_sf_auth::Error> {
/// let client = OAuthClient::new(OAuthConfig::new("consumer_key"));
/// let login_url = "https://login.salesforce.com";
///
/// match client.refresh_token("refresh_token_here", login_url).await {
///     Ok(token) => println!("{}", token.instance_url),
///     Err(err) => {
///         if let Some(reply) = err.incomplete_token_reply() {
///             // The token is live and this caller has no use for it.
///             client
///                 .revoke_token(reply.access_token().expose_secret(), login_url)
///                 .await?;
///         }
///         return Err(err);
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct IncompleteTokenReply {
    access_token: AccessToken,
    /// Held in an [`AccessToken`] for its zeroizing and its redacted `Debug`.
    refresh_token: Option<AccessToken>,
    instance_url: ReplyInstanceUrl,
    id: Option<String>,
    token_type: Option<String>,
    scope: Option<String>,
    issued_at: Option<String>,
}

impl IncompleteTokenReply {
    /// Reads the members of a reply whose `access_token` is `access_token`.
    /// An optional member is read as absent when it is missing or is not a
    /// string.
    pub(crate) fn read(
        access_token: String,
        members: &serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        let text = |name: &str| {
            members
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        Self {
            access_token: AccessToken::new(access_token),
            refresh_token: text("refresh_token").map(AccessToken::new),
            instance_url: ReplyInstanceUrl::of(members),
            id: text("id"),
            token_type: text("token_type"),
            scope: text("scope"),
            issued_at: text("issued_at"),
        }
    }

    /// The error of kind [`ErrorKind::Json`] with `message` whose source is
    /// this reply.
    pub(crate) fn into_error(self, message: &str) -> Error {
        Error::with_source(ErrorKind::Json(message.to_string()), self)
    }

    /// Returns the access token of the reply. It is live.
    pub fn access_token(&self) -> &AccessToken {
        &self.access_token
    }

    /// Returns the reply's `refresh_token`, when it is a string. It is live:
    /// revoking it also revokes the access tokens issued from it.
    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh_token.as_ref().map(AccessToken::expose_secret)
    }

    /// Returns what the reply's `instance_url` member was.
    pub fn instance_url(&self) -> &ReplyInstanceUrl {
        &self.instance_url
    }

    /// Returns the reply's `id`, the identity URL, when it is a string.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Returns the reply's `token_type`, when it is a string.
    pub fn token_type(&self) -> Option<&str> {
        self.token_type.as_deref()
    }

    /// Returns the reply's `scope`, when it is a string.
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    /// Returns the reply's `issued_at`, when it is a string.
    pub fn issued_at(&self) -> Option<&str> {
        self.issued_at.as_deref()
    }
}

impl std::fmt::Debug for IncompleteTokenReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncompleteTokenReply")
            .field("access_token", &self.access_token)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("instance_url", &self.instance_url)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Display for IncompleteTokenReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("successful token reply holds a live access token that the flow cannot return")
    }
}

impl std::error::Error for IncompleteTokenReply {}

impl Error {
    /// Returns the successful token reply whose live access token the flow
    /// could not return, when this error is one.
    pub fn incomplete_token_reply(&self) -> Option<&IncompleteTokenReply> {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<IncompleteTokenReply>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCESS: &str = "ACCESS-SECRET-1";
    const REFRESH: &str = "REFRESH-SECRET-1";

    fn reply(body: &str) -> IncompleteTokenReply {
        let Ok(serde_json::Value::Object(members)) = serde_json::from_str(body) else {
            panic!("not an object: {body}");
        };
        IncompleteTokenReply::read(ACCESS.to_string(), &members)
    }

    #[test]
    fn the_members_are_read_and_a_member_of_another_type_is_absent() {
        let read = reply(
            r#"{"refresh_token":"REFRESH-SECRET-1","instance_url":12,"id":"i","token_type":"Bearer","scope":"api","issued_at":"1"}"#,
        );
        assert_eq!(read.access_token().expose_secret(), ACCESS);
        assert_eq!(read.refresh_token(), Some(REFRESH));
        assert_eq!(read.instance_url(), &ReplyInstanceUrl::NotText);
        assert_eq!(read.id(), Some("i"));
        assert_eq!(read.token_type(), Some("Bearer"));
        assert_eq!(read.scope(), Some("api"));
        assert_eq!(read.issued_at(), Some("1"));

        let read = reply(r#"{"refresh_token":5,"id":[],"instance_url":null}"#);
        assert_eq!(read.refresh_token(), None);
        assert_eq!(read.id(), None);
        assert_eq!(read.instance_url(), &ReplyInstanceUrl::Absent);
    }

    #[test]
    fn no_token_text_appears_in_any_debug_or_display_of_the_source_chain() {
        let err = reply(r#"{"refresh_token":"REFRESH-SECRET-1","instance_url":"  "}"#)
            .into_error("token endpoint reply has no instance_url string");
        let incomplete = err.incomplete_token_reply().unwrap();
        assert_eq!(incomplete.access_token().expose_secret(), ACCESS);

        let mut texts = vec![
            format!("{err:?}"),
            err.to_string(),
            format!("{incomplete:?}"),
            incomplete.to_string(),
            format!("{:?}", incomplete.access_token()),
        ];
        let mut source = std::error::Error::source(&err);
        while let Some(cause) = source {
            texts.push(format!("{cause:?}"));
            texts.push(cause.to_string());
            source = cause.source();
        }
        assert!(texts.len() >= 7, "the chain has a source: {texts:?}");
        for text in texts {
            assert!(!text.contains(ACCESS), "{text}");
            assert!(!text.contains(REFRESH), "{text}");
            assert!(!text.contains("SECRET"), "{text}");
        }
    }
}
