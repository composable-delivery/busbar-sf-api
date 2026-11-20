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
    /// `force://`, has no `@`, or has fewer than three `:`-separated
    /// credential parts.
    pub fn parse(auth_url: &str) -> Result<Self> {
        let Some(url) = auth_url.strip_prefix("force://") else {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Auth URL must start with force://".to_string(),
            )));
        };

        // Split at @ to separate credentials from the instance
        let Some((credentials_part, instance)) = url.split_once('@') else {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: missing @".to_string(),
            )));
        };

        // client_id:client_secret:refresh_token[:username]
        let cred_parts: Vec<&str> = credentials_part.splitn(4, ':').collect();
        if cred_parts.len() < 3 {
            return Err(Error::new(ErrorKind::InvalidInput(
                "Invalid auth URL format: expected client_id:client_secret:refresh_token[:username]"
                    .to_string(),
            )));
        }

        Ok(Self {
            client_id: cred_parts[0].to_string(),
            client_secret: (!cred_parts[1].is_empty()).then(|| cred_parts[1].to_string()),
            refresh_token: cred_parts[2].to_string(),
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
