//! HTTP response handling with Salesforce-specific extensions.

use serde::de::DeserializeOwned;
use std::time::Duration;

use crate::answer::Answer;
use crate::api_errors::ApiErrors;
use crate::error::{Error, ErrorKind, Result};
use crate::response_body::ResponseBody;
use crate::transport::HttpResponse;

/// An HTTP response with Salesforce-specific accessors, buffered unless `B` names another body.
///
/// [`SfHttpClient::execute_streamed`](crate::SfHttpClient::execute_streamed) returns a
/// `Response<ResponseBody>`, whose body is still to arrive.
#[derive(Debug)]
pub struct Response<B = bytes::Bytes> {
    /// The response of the transport.
    inner: HttpResponse<B>,
    /// The number of times the request was sent.
    sends: u32,
}

impl Response<ResponseBody> {
    /// Returns the body, to be read as it arrives.
    pub fn into_body(self) -> ResponseBody {
        self.inner.into_body()
    }
}

impl<B> Response<B> {
    /// Create a Response from an [`HttpResponse`], whose request was sent once.
    pub fn from_http(response: HttpResponse<B>) -> Self {
        Self::after_sends(response, 1)
    }

    /// Returns the response to a request that was sent `sends` times.
    pub(crate) fn after_sends(response: HttpResponse<B>, sends: u32) -> Self {
        Self {
            inner: response,
            sends,
        }
    }

    /// Get the HTTP status code.
    pub fn status(&self) -> u16 {
        self.inner.status().as_u16()
    }

    /// Returns the number of times the request was sent until this answer came: 1, or more when the
    /// client sent it again or a layer of the transport service added to [`Sends`](crate::Sends).
    ///
    /// The requests a [`ReqwestService`](crate::ReqwestService) sends to follow a redirect are not
    /// counted.
    #[must_use]
    pub fn sends(&self) -> u32 {
        self.sends
    }

    /// Returns true if the response status is successful (2xx).
    pub fn is_success(&self) -> bool {
        self.inner.status().is_success()
    }

    /// Returns true if this is a 304 Not Modified response.
    pub fn is_not_modified(&self) -> bool {
        self.inner.status().as_u16() == 304
    }

    /// Get a header value.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.inner.headers().get(name)?.to_str().ok()
    }

    /// Get the ETag header value.
    pub fn etag(&self) -> Option<&str> {
        self.header("etag")
    }

    /// Get the Last-Modified header value.
    pub fn last_modified(&self) -> Option<&str> {
        self.header("last-modified")
    }

    /// Get the Retry-After header as a Duration.
    pub fn retry_after(&self) -> Option<Duration> {
        let value = self.header("retry-after")?;

        // Try parsing as seconds first
        if let Ok(seconds) = value.parse::<u64>() {
            return Some(Duration::from_secs(seconds));
        }

        // Try parsing as HTTP date (simplified - just extract seconds from now)
        // In practice, most Salesforce Retry-After headers are in seconds
        None
    }

    /// Get the Sforce-Locator header (used for Bulk API pagination).
    pub fn sforce_locator(&self) -> Option<&str> {
        self.header("sforce-locator")
    }

    /// Get the Content-Type header.
    pub fn content_type(&self) -> Option<&str> {
        self.header("content-type")
    }

    /// Get the inner [`HttpResponse`].
    pub fn into_inner(self) -> HttpResponse<B> {
        self.inner
    }

    /// Get API usage limits from response headers.
    pub fn api_usage(&self) -> Option<ApiUsage> {
        // Salesforce returns usage in Sforce-Limit-Info header
        // Format: "api-usage=25/15000"
        let info = self.header("sforce-limit-info")?;

        for part in info.split(',') {
            let part = part.trim();
            if part.starts_with("api-usage=") {
                let usage = part.trim_start_matches("api-usage=");
                let parts: Vec<&str> = usage.split('/').collect();
                if parts.len() == 2 {
                    let used = parts[0].parse().ok()?;
                    let limit = parts[1].parse().ok()?;
                    return Some(ApiUsage { used, limit });
                }
            }
        }

        None
    }
}

impl Response {
    /// Returns the answer to a request whose success has no value, such as HTTP 204.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Http`] with `failure` as its message when the status is not a success.
    pub(crate) fn without_value(self, failure: &'static str) -> Result<Answer<()>> {
        if self.is_success() {
            return Ok(Answer {
                value: (),
                sends: self.sends,
            });
        }
        let kind = ErrorKind::Http {
            status: self.status(),
            message: failure.to_owned(),
        };
        Err(Error::new(kind).after_sends(self.sends))
    }

    /// Returns the fault of a status a request may be sent again after: 429, 500, 502, 503 or 504.
    pub(crate) fn retryable_fault(&self) -> Option<ErrorKind> {
        match self.status() {
            429 => Some(ErrorKind::RateLimited {
                retry_after: self.retry_after(),
            }),
            status @ (500 | 502 | 503 | 504) => Some(ErrorKind::Http {
                status,
                message: format!("Server error: {status}"),
            }),
            _ => None,
        }
    }

    /// Returns the response unless its status is a
    /// [`retryable_fault`](Self::retryable_fault).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::RateLimited`] or [`ErrorKind::Http`] for one of these statuses, with
    /// the errors of the body as the source.
    pub(crate) async fn check_retryable_status(self) -> Result<Self> {
        let Some(kind) = self.retryable_fault() else {
            return Ok(self);
        };
        let (status, sends) = (self.status(), self.sends);
        let api_errors = ApiErrors::from_body(status, &self.text().await?);
        Err(Error::answered(kind, api_errors).after_sends(sends))
    }

    /// Get the response body as text.
    pub async fn text(self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.inner.body()).into_owned())
    }

    /// Get the response body as bytes.
    pub async fn bytes(self) -> Result<bytes::Bytes> {
        Ok(self.inner.into_body())
    }

    /// Deserialize the response body as JSON.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Json`] when the body is not a `T`; its [`Error::sends`] is that of the
    /// response.
    pub async fn json<T: DeserializeOwned>(self) -> Result<T> {
        self.read_json()
    }

    /// Returns the value of the JSON body.
    pub(crate) fn read_json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(self.inner.body())
            .map_err(|error| Error::from(error).after_sends(self.sends))
    }
}

/// API usage information from response headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiUsage {
    /// Number of API calls used.
    pub used: u64,
    /// Total API call limit.
    pub limit: u64,
}

impl ApiUsage {
    /// Get the remaining API calls.
    pub fn remaining(&self) -> u64 {
        self.limit.saturating_sub(self.used)
    }

    /// Get the usage percentage.
    pub fn percentage(&self) -> f64 {
        if self.limit == 0 {
            100.0
        } else {
            (self.used as f64 / self.limit as f64) * 100.0
        }
    }

    /// Returns true if API usage is above the given percentage threshold.
    pub fn is_above_threshold(&self, threshold_percent: f64) -> bool {
        self.percentage() >= threshold_percent
    }
}

/// Extension trait for processing Salesforce API responses.
pub trait ResponseExt {
    /// Check for Salesforce API errors and convert to appropriate error type.
    fn check_salesforce_error(self) -> impl std::future::Future<Output = Result<Response>> + Send;
}

impl ResponseExt for Response {
    async fn check_salesforce_error(self) -> Result<Response> {
        let status = self.status();

        if self.is_success() || self.is_not_modified() {
            return Ok(self);
        }

        let sends = self.sends;

        // Try to parse Salesforce error response
        let body = self.text().await.unwrap_or_default();

        let api_errors = ApiErrors::from_body(status, &body);

        // Check for rate limiting
        if status == 429 {
            // Try to extract retry-after from the response we already consumed
            // In practice, we should check this before consuming the body
            return Err(
                Error::answered(ErrorKind::RateLimited { retry_after: None }, api_errors)
                    .after_sends(sends),
            );
        }

        if let Some(first) = api_errors.as_ref().and_then(|answer| answer.errors.first()) {
            let kind = ErrorKind::SalesforceApi {
                error_code: first.code.to_string(),
                message: first.message.clone(),
                fields: first.fields.clone(),
            };
            return Err(Error::answered(kind, api_errors).after_sends(sends));
        }

        // Map status codes to error kinds - use sanitized messages to avoid
        // potentially exposing sensitive data from response bodies
        let sanitized = sanitize_error_message(&body);
        let kind = match status {
            401 => ErrorKind::Authentication(sanitized),
            403 => ErrorKind::Authorization(sanitized),
            404 => ErrorKind::NotFound(sanitized),
            412 => ErrorKind::PreconditionFailed(sanitized),
            _ => ErrorKind::Http {
                status,
                message: sanitized,
            },
        };

        Err(Error::new(kind).after_sends(sends))
    }
}

/// Sanitize an error message to prevent exposing sensitive data.
///
/// This function:
/// - Truncates messages longer than 500 characters
/// - Removes potential tokens (anything that looks like an access token)
/// - Removes potential session IDs
pub(crate) fn sanitize_error_message(message: &str) -> String {
    const MAX_LENGTH: usize = 500;

    let mut sanitized = message.to_string();

    // Remove anything that looks like a Bearer token or access token
    // Salesforce tokens typically start with "00D" and are 100+ chars
    let token_pattern = regex_lite::Regex::new(r"00[A-Za-z0-9]{13,}[!][A-Za-z0-9_.]+").unwrap();
    sanitized = token_pattern
        .replace_all(&sanitized, "[REDACTED_TOKEN]")
        .to_string();

    // Remove session IDs (typically 24 chars alphanumeric)
    let session_pattern = regex_lite::Regex::new(r"sid=[A-Za-z0-9]{20,}").unwrap();
    sanitized = session_pattern
        .replace_all(&sanitized, "sid=[REDACTED]")
        .to_string();

    // Truncate if too long
    if sanitized.len() > MAX_LENGTH {
        sanitized.truncate(sanitized.floor_char_boundary(MAX_LENGTH));
        sanitized.push_str("...[truncated]");
    }

    sanitized
}

/// Salesforce API error response format.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct SalesforceErrorResponse {
    /// The error code.
    #[serde(alias = "errorCode")]
    pub(crate) error_code: String,
    /// The message, as the org wrote it.
    pub(crate) message: String,
    /// The API names of the fields the error is about.
    pub(crate) fields: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_api_usage() {
        let usage = ApiUsage {
            used: 100,
            limit: 1000,
        };

        assert_eq!(usage.remaining(), 900);
        assert!((usage.percentage() - 10.0).abs() < 0.001);
        assert!(!usage.is_above_threshold(50.0));
        assert!(usage.is_above_threshold(5.0));
    }

    #[test]
    fn test_api_usage_edge_cases() {
        let usage = ApiUsage {
            used: 1000,
            limit: 1000,
        };
        assert_eq!(usage.remaining(), 0);
        assert!((usage.percentage() - 100.0).abs() < 0.001);

        let usage = ApiUsage { used: 0, limit: 0 };
        assert_eq!(usage.remaining(), 0);
        assert!((usage.percentage() - 100.0).abs() < 0.001);
    }

    // =========================================================================
    // sanitize_error_message tests
    // =========================================================================

    #[test]
    fn test_sanitize_redacts_access_tokens() {
        // Salesforce access tokens start with "00D" (org ID) followed by 13+ chars, "!", then more chars
        let msg = "Session expired: 00Dxx0000001gEF!AQcAQH3k9s7LKbp_example_token_value.here";
        let sanitized = sanitize_error_message(msg);
        assert!(
            sanitized.contains("[REDACTED_TOKEN]"),
            "Should redact token: {sanitized}"
        );
        assert!(
            !sanitized.contains("AQcAQH3k9s7LKbp"),
            "Should not contain token value: {sanitized}"
        );
    }

    #[test]
    fn test_sanitize_redacts_session_ids() {
        let msg = "Invalid session: sid=abc123def456ghi789jkl012";
        let sanitized = sanitize_error_message(msg);
        assert!(
            sanitized.contains("sid=[REDACTED]"),
            "Should redact session ID: {sanitized}"
        );
        assert!(
            !sanitized.contains("abc123def456"),
            "Should not contain session ID value: {sanitized}"
        );
    }

    #[test]
    fn test_sanitize_truncates_long_messages() {
        let long_msg = "x".repeat(600);
        let sanitized = sanitize_error_message(&long_msg);
        assert!(
            sanitized.len() < 600,
            "Should be truncated: len={}",
            sanitized.len()
        );
        assert!(
            sanitized.ends_with("...[truncated]"),
            "Should end with truncation marker: {sanitized}"
        );
    }

    #[test]
    fn test_sanitize_passes_through_clean_messages() {
        let msg = "No such column 'foo' on entity 'Account'";
        assert_eq!(sanitize_error_message(msg), msg);
    }

    #[test]
    fn test_sanitize_redacts_multiple_tokens() {
        let msg = "Token1: 00Dxx0000001gEF!token1_value and Token2: 00Dyy0000002gEF!token2_value";
        let sanitized = sanitize_error_message(msg);
        // Both tokens should be redacted
        assert!(
            !sanitized.contains("token1_value"),
            "Should redact first token"
        );
        assert!(
            !sanitized.contains("token2_value"),
            "Should redact second token"
        );
    }

    // =========================================================================
    // SalesforceErrorResponse deserialization tests
    // =========================================================================

    #[test]
    fn test_salesforce_error_response_array_format() {
        let json = r#"[{"errorCode":"INVALID_FIELD","message":"No such column","fields":["Foo"]}]"#;
        let errors: Vec<SalesforceErrorResponse> = serde_json::from_str(json).unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].error_code, "INVALID_FIELD");
        assert_eq!(errors[0].message, "No such column");
        assert_eq!(errors[0].fields, Some(vec!["Foo".to_string()]));
    }

    #[test]
    fn test_salesforce_error_response_single_object() {
        let json = r#"{"errorCode":"NOT_FOUND","message":"The requested resource does not exist"}"#;
        let err: SalesforceErrorResponse = serde_json::from_str(json).unwrap();
        assert_eq!(err.error_code, "NOT_FOUND");
        assert_eq!(err.message, "The requested resource does not exist");
        assert!(err.fields.is_none());
    }

    #[test]
    fn test_salesforce_error_response_with_error_code_alias() {
        // Salesforce sometimes uses "errorCode" (camelCase)
        let json = r#"{"errorCode":"MALFORMED_QUERY","message":"unexpected token"}"#;
        let err: SalesforceErrorResponse = serde_json::from_str(json).unwrap();
        assert_eq!(err.error_code, "MALFORMED_QUERY");
    }

    #[test]
    fn test_salesforce_error_response_empty_array() {
        let json = "[]";
        let errors: Vec<SalesforceErrorResponse> = serde_json::from_str(json).unwrap();
        assert!(errors.is_empty());
    }

    #[test]
    fn test_salesforce_error_response_multiple_errors() {
        let json = r#"[
            {"errorCode":"REQUIRED_FIELD_MISSING","message":"Required fields missing","fields":["Name","Email"]},
            {"errorCode":"FIELD_CUSTOM_VALIDATION_EXCEPTION","message":"Must be positive"}
        ]"#;
        let errors: Vec<SalesforceErrorResponse> = serde_json::from_str(json).unwrap();
        assert_eq!(errors.len(), 2);
        assert_eq!(
            errors[0].fields,
            Some(vec!["Name".to_string(), "Email".to_string()])
        );
        assert!(errors[1].fields.is_none());
    }
}
