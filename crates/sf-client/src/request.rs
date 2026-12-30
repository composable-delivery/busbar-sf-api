//! HTTP request building with Salesforce-specific headers.

use bytes::Bytes;
use serde::Serialize;
use std::collections::HashMap;

use crate::authorize::Placement;
use crate::error::{Error, ErrorKind, Result};
use crate::retry::RetryCondition;
use crate::transport::HttpRequest;

/// HTTP request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestMethod {
    Get,
    Post,
    Patch,
    Put,
    Delete,
    Head,
}

impl From<RequestMethod> for http::Method {
    fn from(method: RequestMethod) -> Self {
        match method {
            RequestMethod::Get => http::Method::GET,
            RequestMethod::Post => http::Method::POST,
            RequestMethod::Patch => http::Method::PATCH,
            RequestMethod::Put => http::Method::PUT,
            RequestMethod::Delete => http::Method::DELETE,
            RequestMethod::Head => http::Method::HEAD,
        }
    }
}

/// Builder for HTTP requests with Salesforce-specific options.
#[derive(Debug)]
pub struct RequestBuilder {
    pub(crate) method: RequestMethod,
    pub(crate) url: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) query_params: Vec<(String, String)>,
    pub(crate) body: Option<RequestBody>,
    pub(crate) placement: Option<Placement>,
    /// The faults after which the request is sent again.
    pub(crate) retry: RetryCondition,
    /// ETag for If-Match header (optimistic concurrency).
    pub(crate) if_match: Option<String>,
    /// ETag for If-None-Match header (conditional GET).
    pub(crate) if_none_match: Option<String>,
    /// Timestamp for If-Modified-Since header.
    pub(crate) if_modified_since: Option<String>,
    /// Timestamp for If-Unmodified-Since header.
    pub(crate) if_unmodified_since: Option<String>,
}

/// Request body content.
///
/// [`Debug`](std::fmt::Debug) prints the variant and the size of the body,
/// never its content.
pub enum RequestBody {
    Json(serde_json::Value),
    Text(String),
    Bytes(Bytes),
    Form(HashMap<String, String>),
}

impl std::fmt::Debug for RequestBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(value) => {
                let size = match value {
                    serde_json::Value::Object(map) => format!("{} fields", map.len()),
                    serde_json::Value::Array(items) => format!("{} items", items.len()),
                    _ => "1 value".to_string(),
                };
                write!(f, "Json({size})")
            }
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Self::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
            Self::Form(fields) => write!(f, "Form({} fields)", fields.len()),
        }
    }
}

impl RequestBuilder {
    /// Create a new request builder.
    pub fn new(method: RequestMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: HashMap::new(),
            query_params: Vec::new(),
            body: None,
            placement: None,
            retry: RetryCondition::default(),
            if_match: None,
            if_none_match: None,
            if_modified_since: None,
            if_unmodified_since: None,
        }
    }

    /// Set where the request carries its credential.
    ///
    /// The request holds no credential; a service such as
    /// [`Authorize`](crate::Authorize) applies it before the request is sent.
    pub fn credential(mut self, placement: Placement) -> Self {
        self.placement = Some(placement);
        self
    }

    /// Set the faults after which the request is sent again.
    ///
    /// Without it a request of any method is sent again after
    /// [`RetryCondition::AnyFault`]. Give [`RetryCondition::RateLimited`] to a request that
    /// makes something in the org each time it is carried out.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_client::{RetryCondition, SalesforceClient};
    ///
    /// # async fn example(client: SalesforceClient) -> busbar_sf_client::Result<()> {
    /// let creation = client
    ///     .post(&client.rest_url("sobjects/Account"))
    ///     .json(&serde_json::json!({"Name": "Example"}))?
    ///     .retry(RetryCondition::RateLimited);
    /// let created = client.execute(creation).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn retry(mut self, condition: RetryCondition) -> Self {
        self.retry = condition;
        self
    }

    /// Add a header.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Add a query parameter.
    pub fn query(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.query_params.push((name.into(), value.into()));
        self
    }

    /// Set JSON body.
    pub fn json<T: Serialize>(mut self, body: &T) -> Result<Self> {
        let value = serde_json::to_value(body)?;
        self.body = Some(RequestBody::Json(value));
        self.headers
            .insert("Content-Type".to_string(), "application/json".to_string());
        Ok(self)
    }

    /// Set raw JSON body.
    pub fn json_value(mut self, body: serde_json::Value) -> Self {
        self.body = Some(RequestBody::Json(body));
        self.headers
            .insert("Content-Type".to_string(), "application/json".to_string());
        self
    }

    /// Set text body.
    pub fn text(mut self, body: impl Into<String>) -> Self {
        self.body = Some(RequestBody::Text(body.into()));
        self.headers
            .insert("Content-Type".to_string(), "text/plain".to_string());
        self
    }

    /// Set bytes body.
    pub fn bytes(mut self, body: impl Into<Bytes>) -> Self {
        self.body = Some(RequestBody::Bytes(body.into()));
        self
    }

    /// Set form body.
    pub fn form(mut self, data: HashMap<String, String>) -> Self {
        self.body = Some(RequestBody::Form(data));
        self.headers.insert(
            "Content-Type".to_string(),
            "application/x-www-form-urlencoded".to_string(),
        );
        self
    }

    /// Set CSV body (for Bulk API).
    pub fn csv(mut self, data: impl Into<String>) -> Self {
        self.body = Some(RequestBody::Text(data.into()));
        self.headers
            .insert("Content-Type".to_string(), "text/csv".to_string());
        self
    }

    /// Set XML body (for SOAP/Metadata API).
    pub fn xml(mut self, data: impl Into<String>) -> Self {
        self.body = Some(RequestBody::Text(data.into()));
        self.headers.insert(
            "Content-Type".to_string(),
            "text/xml; charset=UTF-8".to_string(),
        );
        self
    }

    /// Set If-Match header for optimistic concurrency.
    /// The request will fail with 412 if the ETag doesn't match.
    pub fn if_match(mut self, etag: impl Into<String>) -> Self {
        self.if_match = Some(etag.into());
        self
    }

    /// Set If-None-Match header for conditional GET.
    /// Returns 304 Not Modified if the ETag matches.
    pub fn if_none_match(mut self, etag: impl Into<String>) -> Self {
        self.if_none_match = Some(etag.into());
        self
    }

    /// Set If-Modified-Since header.
    /// Returns 304 Not Modified if not modified since the given timestamp.
    pub fn if_modified_since(mut self, timestamp: impl Into<String>) -> Self {
        self.if_modified_since = Some(timestamp.into());
        self
    }

    /// Set If-Unmodified-Since header.
    /// The request will fail with 412 if modified since the given timestamp.
    pub fn if_unmodified_since(mut self, timestamp: impl Into<String>) -> Self {
        self.if_unmodified_since = Some(timestamp.into());
        self
    }

    /// Accept gzip compression for the response.
    pub fn accept_gzip(mut self) -> Self {
        self.headers
            .insert("Accept-Encoding".to_string(), "gzip".to_string());
        self
    }

    /// Set Sforce-Call-Options header (for partner API, etc.).
    pub fn sforce_call_options(mut self, options: impl Into<String>) -> Self {
        self.headers
            .insert("Sforce-Call-Options".to_string(), options.into());
        self
    }

    /// Set Sforce-Query-Options header (for query batch size).
    pub fn sforce_query_options(mut self, batch_size: u32) -> Self {
        self.headers.insert(
            "Sforce-Query-Options".to_string(),
            format!("batchSize={}", batch_size),
        );
        self
    }

    /// Convert this builder to an [`HttpRequest`].
    ///
    /// The URI carries the query parameters. The request carries the headers,
    /// the conditional headers, the encoded body and, when set, the
    /// [`Placement`] in its extensions. It carries no credential. A
    /// `Content-Type` header is added for JSON and form bodies when none is
    /// set. No `Accept-Encoding` header is added. Performs no I/O.
    pub fn to_http(&self) -> Result<HttpRequest> {
        let uri = if self.query_params.is_empty() {
            self.url.clone()
        } else {
            let mut url = url::Url::parse(&self.url)
                .map_err(|e| Error::with_source(ErrorKind::InvalidUrl(self.url.clone()), e))?;
            for (key, value) in &self.query_params {
                url.query_pairs_mut().append_pair(key, value);
            }
            url.to_string()
        };

        let mut headers = http::HeaderMap::new();

        for (name, value) in &self.headers {
            append_header(&mut headers, name, value)?;
        }

        let conditionals = [
            ("If-Match", &self.if_match),
            ("If-None-Match", &self.if_none_match),
            ("If-Modified-Since", &self.if_modified_since),
            ("If-Unmodified-Since", &self.if_unmodified_since),
        ];
        for (name, value) in conditionals {
            if let Some(value) = value {
                append_header(&mut headers, name, value)?;
            }
        }

        let body = match &self.body {
            None => Bytes::new(),
            Some(RequestBody::Json(value)) => {
                default_content_type(&mut headers, "application/json");
                Bytes::from(serde_json::to_vec(value)?)
            }
            Some(RequestBody::Text(text)) => Bytes::from(text.clone()),
            Some(RequestBody::Bytes(bytes)) => bytes.clone(),
            Some(RequestBody::Form(data)) => {
                let encoded = serde_urlencoded::to_string(data).map_err(|e| {
                    Error::with_source(
                        ErrorKind::Serialization("Failed to encode form data".to_string()),
                        e,
                    )
                })?;
                default_content_type(&mut headers, "application/x-www-form-urlencoded");
                Bytes::from(encoded)
            }
        };

        let mut request = http::Request::builder()
            .method(http::Method::from(self.method))
            .uri(uri.as_str())
            .body(body)
            .map_err(|e| Error::with_source(ErrorKind::InvalidUrl(uri.clone()), e))?;
        *request.headers_mut() = headers;
        if let Some(placement) = self.placement {
            request.extensions_mut().insert(placement);
        }
        Ok(request)
    }
}

fn invalid_header(name: &str, source: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::with_source(ErrorKind::Other(format!("Invalid header: {name}")), source)
}

fn append_header(headers: &mut http::HeaderMap, name: &str, value: &str) -> Result<()> {
    let header_name =
        http::HeaderName::from_bytes(name.as_bytes()).map_err(|e| invalid_header(name, e))?;
    let header_value = http::HeaderValue::from_str(value).map_err(|e| invalid_header(name, e))?;
    headers.append(header_name, header_value);
    Ok(())
}

fn default_content_type(headers: &mut http::HeaderMap, value: &'static str) {
    if !headers.contains_key(http::header::CONTENT_TYPE) {
        headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static(value),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_builder() {
        let req = RequestBuilder::new(RequestMethod::Get, "https://example.com/api")
            .credential(Placement::BearerHeader)
            .header("X-Custom", "value")
            .query("q", "SELECT Id FROM Account");

        assert_eq!(req.method, RequestMethod::Get);
        assert_eq!(req.url, "https://example.com/api");
        assert_eq!(req.placement, Some(Placement::BearerHeader));
        assert_eq!(req.headers.get("X-Custom"), Some(&"value".to_string()));
        assert_eq!(req.query_params.len(), 1);
    }

    #[test]
    fn test_conditional_headers() {
        let req = RequestBuilder::new(RequestMethod::Get, "https://example.com")
            .if_none_match("\"abc123\"")
            .if_modified_since("Wed, 21 Oct 2015 07:28:00 GMT");

        assert_eq!(req.if_none_match, Some("\"abc123\"".to_string()));
        assert_eq!(
            req.if_modified_since,
            Some("Wed, 21 Oct 2015 07:28:00 GMT".to_string())
        );
    }

    #[test]
    fn test_json_body() {
        let data = serde_json::json!({"Name": "Test Account"});
        let req = RequestBuilder::new(RequestMethod::Post, "https://example.com")
            .json(&data)
            .unwrap();

        assert!(matches!(req.body, Some(RequestBody::Json(_))));
        assert_eq!(
            req.headers.get("Content-Type"),
            Some(&"application/json".to_string())
        );
    }

    #[test]
    fn test_to_http_form_body() {
        let mut data = HashMap::new();
        data.insert("grant_type".to_string(), "refresh_token".to_string());
        let req = RequestBuilder::new(RequestMethod::Post, "https://example.com/token")
            .query("v", "1")
            .form(data)
            .to_http()
            .unwrap();

        assert_eq!(req.method(), http::Method::POST);
        assert_eq!(req.uri().to_string(), "https://example.com/token?v=1");
        let content_types: Vec<_> = req
            .headers()
            .get_all(http::header::CONTENT_TYPE)
            .iter()
            .collect();
        assert_eq!(content_types, ["application/x-www-form-urlencoded"]);
        assert_eq!(req.body().as_ref(), b"grant_type=refresh_token");
    }

    #[test]
    fn debug_of_a_form_body_shows_no_value() {
        let mut data = HashMap::new();
        data.insert("refresh_token".to_string(), "SECRET-VALUE".to_string());
        let req = RequestBuilder::new(RequestMethod::Post, "https://example.com/token").form(data);

        let text = format!("{req:?}");
        assert!(!text.contains("SECRET-VALUE"));
        assert!(!text.contains("refresh_token=") && !text.contains("\"refresh_token\""));
        assert!(text.contains("Form(1 fields)"));
    }

    #[test]
    fn debug_of_a_json_body_shows_no_content() {
        let req = RequestBuilder::new(RequestMethod::Post, "https://example.com")
            .json_value(serde_json::json!({"Name": "JSON-SECRET"}));

        let text = format!("{req:?}");
        assert!(!text.contains("JSON-SECRET"));
        assert!(!text.contains("Name"));
        assert!(text.contains("Json(1 fields)"));
    }

    #[test]
    fn debug_of_a_text_or_bytes_body_shows_no_content() {
        let text_req =
            RequestBuilder::new(RequestMethod::Post, "https://example.com").text("TEXT-SECRET");
        let bytes_req = RequestBuilder::new(RequestMethod::Post, "https://example.com")
            .bytes(Bytes::from_static(b"BYTES-SECRET"));

        let text = format!("{text_req:?}");
        assert!(!text.contains("TEXT-SECRET"));
        assert!(text.contains("Text(11 bytes)"));
        let text = format!("{bytes_req:?}");
        assert!(!text.contains("BYTES-SECRET"));
        assert!(text.contains("Bytes(12 bytes)"));
    }

    #[test]
    fn test_csv_body() {
        let req = RequestBuilder::new(RequestMethod::Put, "https://example.com")
            .csv("Id,Name\n001xx,Test");

        assert!(matches!(req.body, Some(RequestBody::Text(_))));
        assert_eq!(
            req.headers.get("Content-Type"),
            Some(&"text/csv".to_string())
        );
    }
}
