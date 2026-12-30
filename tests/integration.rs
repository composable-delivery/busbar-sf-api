//! Integration test suite (requires a real Salesforce org).
//!
//! Run all integration tests with:
//!   SF_AUTH_URL=... cargo test --test integration -- --nocapture

#[path = "integration/auth.rs"]
mod auth;
#[path = "integration/bulk.rs"]
mod bulk;
#[path = "integration/common.rs"]
mod common;
#[path = "integration/metadata.rs"]
mod metadata;
#[cfg(feature = "typed-metadata")]
#[path = "integration/metadata_typed.rs"]
mod metadata_typed;
#[path = "integration/rest.rs"]
mod rest;
#[path = "integration/tooling.rs"]
mod tooling;
#[path = "integration/typed_reads.rs"]
mod typed_reads;
#[path = "integration/typed_resources.rs"]
mod typed_resources;
