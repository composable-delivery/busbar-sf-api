//! Parsing of the SFDX auth URL.

use std::str::FromStr;

use crate::error::{Error, ErrorKind, Result};

/// The parts of an SFDX auth URL.
///
/// The accepted forms are
/// `force://<client_id>:<client_secret>:<refresh_token>[:<username>]@<instance>`,
/// where the client secret may be empty. The username, when present, is
/// accepted and ignored.
///
/// [`Debug`](std::fmt::Debug) prints the client id and the instance and
/// redacts the client secret and the refresh token. The type has no `Display`
/// and no `Serialize`. A parse error never contains any part of the input.
#[derive(Clone, PartialEq, Eq)]
pub struct SfdxAuthUrl {
    client_id: String,
    client_secret: Option<String>,
    refresh_token: String,
    instance: String,
}

impl SfdxAuthUrl {
    /// Parses an SFDX auth URL.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidInput`] when the text does not start with
    /// `force://`, has no `@`, has fewer than three `:`-separated credential
    /// parts, or has an empty client id, refresh token or instance. The text is
    /// split at the last `@`, so a username containing `@` is accepted.
    pub fn parse(auth_url: &str) -> Result<Self> {
        let Some(url) = auth_url.strip_prefix("force://") else {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Auth URL must start with force://".to_string(),
            )));
        };

        // Split at the last @: the username may itself contain an @.
        let Some((credentials_part, instance)) = url.rsplit_once('@') else {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: missing @".to_string(),
            )));
        };

        // client_id:client_secret:refresh_token[:username]
        let mut parts = credentials_part.splitn(4, ':');
        let (Some(client_id), Some(client_secret), Some(refresh_token)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: expected client_id:client_secret:refresh_token[:username]"
                    .to_string(),
            )));
        };

        if client_id.is_empty() {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: empty client id".to_string(),
            )));
        }
        if refresh_token.is_empty() {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: empty refresh token".to_string(),
            )));
        }
        if instance.is_empty() {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: empty instance".to_string(),
            )));
        }

        Ok(Self {
            client_id: client_id.to_string(),
            client_secret: (!client_secret.is_empty()).then(|| client_secret.to_string()),
            refresh_token: refresh_token.to_string(),
            instance: instance.to_string(),
        })
    }

    /// The client id (consumer key) of the connected app.
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// The client secret, or `None` when the URL has an empty one.
    pub fn client_secret(&self) -> Option<&str> {
        self.client_secret.as_deref()
    }

    /// The refresh token.
    pub fn refresh_token(&self) -> &str {
        &self.refresh_token
    }

    /// The instance as written after the `@`.
    pub fn instance(&self) -> &str {
        &self.instance
    }
}

impl FromStr for SfdxAuthUrl {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

impl std::fmt::Debug for SfdxAuthUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SfdxAuthUrl")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("refresh_token", &"[REDACTED]")
            .field("instance", &self.instance)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_part_form() {
        let url: SfdxAuthUrl = "force://client123:secret456:refresh789@https://test.salesforce.com"
            .parse()
            .unwrap();
        assert_eq!(url.client_id(), "client123");
        assert_eq!(url.client_secret(), Some("secret456"));
        assert_eq!(url.refresh_token(), "refresh789");
        assert_eq!(url.instance(), "https://test.salesforce.com");
    }

    #[test]
    fn four_part_form_ignores_the_username() {
        let url = SfdxAuthUrl::parse("force://client123:secret456:refresh789:user@host").unwrap();
        assert_eq!(url.client_id(), "client123");
        assert_eq!(url.client_secret(), Some("secret456"));
        assert_eq!(url.refresh_token(), "refresh789");
        assert_eq!(url.instance(), "host");
    }

    #[test]
    fn username_containing_at_does_not_leak_into_the_instance() {
        let url = SfdxAuthUrl::parse(
            "force://client123:secret456:refresh789:user@example.com@login.salesforce.com",
        )
        .unwrap();
        assert_eq!(url.refresh_token(), "refresh789");
        assert_eq!(url.instance(), "login.salesforce.com");
    }

    #[test]
    fn empty_client_id_refresh_token_and_instance_are_refused() {
        for input in [
            "force://:SECRET-VALUE:REFRESH-VALUE@host",
            "force://client123:SECRET-VALUE:@host",
            "force://client123:SECRET-VALUE:REFRESH-VALUE@",
        ] {
            let err = SfdxAuthUrl::parse(input).unwrap_err();
            assert!(matches!(err.kind, ErrorKind::InvalidInput(_)), "{input}");
            let text = err.to_string();
            for part in ["client123", "SECRET-VALUE", "REFRESH-VALUE", "host"] {
                assert!(!text.contains(part), "{input}: {text}");
            }
        }
    }

    #[test]
    fn empty_secret_is_none() {
        let url = SfdxAuthUrl::parse("force://client123::refresh789@host").unwrap();
        assert_eq!(url.client_secret(), None);
        assert_eq!(url.refresh_token(), "refresh789");
    }

    #[test]
    fn missing_at_is_refused() {
        let err = SfdxAuthUrl::parse("force://client123:secret456:refresh789").unwrap_err();
        assert!(matches!(err.kind, ErrorKind::InvalidInput(_)));
        assert_eq!(
            err.to_string(),
            "Invalid input: Invalid auth URL format: missing @"
        );
    }

    #[test]
    fn too_few_parts_is_refused() {
        let err = SfdxAuthUrl::parse("force://client123:secret456@host").unwrap_err();
        assert!(matches!(err.kind, ErrorKind::InvalidInput(_)));
        assert!(err.to_string().contains("expected client_id:client_secret"));
    }

    #[test]
    fn wrong_scheme_is_refused() {
        let err = SfdxAuthUrl::parse("https://client123:secret456:refresh789@host").unwrap_err();
        assert!(matches!(err.kind, ErrorKind::InvalidInput(_)));
        assert_eq!(
            err.to_string(),
            "Invalid input: Auth URL must start with force://"
        );
    }

    #[test]
    fn debug_redacts_the_secret_and_the_refresh_token() {
        let url = SfdxAuthUrl::parse("force://client123:SECRET-VALUE:REFRESH-VALUE@host").unwrap();
        let text = format!("{url:?}");
        assert!(!text.contains("SECRET-VALUE"));
        assert!(!text.contains("REFRESH-VALUE"));
        assert!(text.contains("client123"));
        assert!(text.contains("host"));
    }

    #[test]
    fn errors_contain_no_part_of_the_input() {
        for input in [
            "force://client123:REFRESH-VALUE",
            "force://client123:REFRESH-VALUE@host",
            "https://client123:SECRET-VALUE:REFRESH-VALUE@host",
        ] {
            let text = SfdxAuthUrl::parse(input).unwrap_err().to_string();
            for part in ["client123", "SECRET-VALUE", "REFRESH-VALUE", "host"] {
                assert!(!text.contains(part), "{input}: {text}");
            }
        }
    }
}
