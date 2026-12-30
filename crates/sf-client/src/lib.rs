//! # sf-client
//!
//! Core HTTP client infrastructure for Salesforce APIs.
//!
//! This crate provides the foundational HTTP client with:
//! - Automatic retry with exponential backoff and jitter
//! - Compression support (gzip, deflate)
//! - Rate limit detection and handling
//! - ETag/conditional request support
//! - Connection pooling
//! - Request/response tracing
//!
//! ## Architecture
//!
//! ```text
//! ┌─────────────────────────────────────────────────────────────┐
//! │                    Application Layer                        │
//! │  (sf-rest, sf-bulk, sf-metadata, sf-tooling)               │
//! └─────────────────────────────────────────────────────────────┘
//!                              │
//!                              ▼
//! ┌─────────────────────────────────────────────────────────────┐
//! │                   SalesforceClient                          │
//! │  - Holds credentials + HTTP client                          │
//! │  - Provides typed JSON methods (get_json, post_json, etc.)  │
//! │  - Handles authentication headers                           │
//! └─────────────────────────────────────────────────────────────┘
//!                              │
//!                              ▼
//! ┌─────────────────────────────────────────────────────────────┐
//! │                    SfHttpClient                             │
//! │  - Raw HTTP with retry, compression, rate limiting          │
//! │  - Request building with conditionals                       │
//! │  - Response handling                                        │
//! └─────────────────────────────────────────────────────────────┘
//! ```
//!
//! ## Example
//!
//! ```rust,ignore
//! use sf_client::{SalesforceClient, ClientConfig};
//! use sf_auth::SalesforceCredentials;
//!
//! #[tokio::main]
//! async fn main() -> Result<(), sf_client::Error> {
//!     let creds = SalesforceCredentials::from_env()?;
//!     let client = SalesforceClient::new(creds)?;
//!
//!     // Typed JSON request
//!     let user: serde_json::Value = client
//!         .get_json("/services/oauth2/userinfo")
//!         .await?;
//!
//!     // POST with body
//!     let result: CreateResult = client
//!         .post_json("/services/data/v68.0/sobjects/Account", &new_account)
//!         .await?;
//!
//!     Ok(())
//! }
//! ```

mod address;
mod answer;
mod api_errors;
mod authorize;
mod client;
mod config;
mod error;
mod request;
mod response;
mod response_body;
mod retry;
mod salesforce_client;
pub mod security;
mod sends;
mod transport;
pub mod types;

pub use answer::{Answer, FromAnswer};
pub use api_errors::{ApiError, ApiErrorCode, ApiErrors};
pub use authorize::{AccessToken, Authorize, AuthorizeError, AuthorizeLayer, Placement, SoapApi};
pub use client::SfHttpClient;
pub use config::{ClientConfig, ClientConfigBuilder, CompressionConfig};
pub use error::{Error, ErrorKind, Result};
pub use request::{RequestBuilder, RequestMethod};
pub use response::{ApiUsage, Response, ResponseExt};
pub use response_body::ResponseBody;
pub use retry::{BackoffStrategy, RetryCondition, RetryConfig, RetryPolicy};
pub use salesforce_client::{QueryResult, SalesforceClient};
pub use sends::Sends;
pub use transport::{
    BodyLimitExceeded, BoxError, HttpRequest, HttpResponse, HttpService, StreamedBody,
};

// The listed values of an `ApiErrorCode`.
pub use busbar_sf_types::metadata::metadata_api::StatusCode;

#[cfg(feature = "reqwest")]
pub use transport::ReqwestService;

#[cfg(feature = "dependencies")]
pub use types::MetadataComponentDependency;

/// The Salesforce API version every client of this workspace sends its requests to.
///
/// The request and reply types describe this version of each endpoint, so no
/// client can be pointed at another.
pub const API_VERSION: &str = "68.0";

/// User-Agent string for the client
pub const USER_AGENT: &str = concat!("busbar-sf-api/", env!("CARGO_PKG_VERSION"));
