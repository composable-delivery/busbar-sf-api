//! # busbar-sf-metadata
//!
//! Salesforce Metadata API client: the SOAP API that deploys, retrieves, describes, lists and
//! edits an org's metadata.
//!
//! | Calls of [`MetadataClient`] | Operation |
//! |---|---|
//! | `deploy`, `check_deploy_status`, `poll_deploy_status`, `deploy_and_wait`, `cancel_deploy`, `deploy_recent_validation` | deployment of a zip file |
//! | `retrieve`, `retrieve_unpackaged`, `retrieve_packaged`, `check_retrieve_status`, `poll_retrieve_status`, `retrieve_unpackaged_and_wait` | retrieve into a zip file |
//! | `describe_metadata`, `list_metadata_types`, `describe_value_type` | the org's metadata types and their fields |
//! | `list_metadata` | the components of a type |
//! | `create_metadata`, `read_metadata`, `update_metadata`, `upsert_metadata`, `delete_metadata`, `rename_metadata` | single components, in one call that takes effect at once |
//!
//! ## Types
//!
//! Every request and every reply is a typed value. The messages of the API ([`DeployOptions`],
//! [`DeployResult`], [`RetrieveRequest`], [`RetrieveResult`], [`FileProperties`],
//! [`DescribeMetadataResult`], [`SaveResult`] and the others re-exported here) are the types
//! `busbar-sf-types` generates from the API's declarations. They are written and read by
//! `quick-xml`'s serde support, inside a SOAP envelope that is a typed value too.
//!
//! This crate enables no metadata component type of `busbar-sf-types`. The calls that carry a
//! component (`create_metadata`, `read_metadata`, `update_metadata`, `upsert_metadata`) are
//! generic over [`MetadataType`], so the component types that exist are the ones whose
//! features the caller enables on the types crate:
//!
//! ```toml
//! [dependencies]
//! busbar-sf-metadata = "0.0.4"
//! busbar-sf-types = { version = "0.0.2", default-features = false, features = ["integration"] }
//! ```
//!
//! ## Optional features
//!
//! | Feature | Adds |
//! |---|---|
//! | `reqwest` (default) | [`MetadataClient::new`] and [`MetadataClient::from_parts`], which send through `reqwest` |
//! | `typed` | `ComponentArchive`, which builds the zip file of typed components and their `package.xml` without a client, and `MetadataClient::deploy_component`, `deploy_components` and `deploy_component_archive`, which deploy it |
//!
//! With `typed`, each component is written by the types crate's Metadata API XML writer at
//! the path its registry of metadata types gives. A type that is not one XML file per
//! component, such as an Apex class with its body, is refused with
//! [`ErrorKind::UnsupportedComponent`]; the documentation of `ComponentArchive` lists what is
//! refused and has the examples.
//!
//! ## Example
//!
//! ```no_run
//! # #[cfg(feature = "reqwest")]
//! # mod example {
//! use busbar_sf_metadata::{
//!     DeployOptions, ListMetadataQuery, MetadataClient, Package, PackageTypeMembers,
//!     API_VERSION,
//! };
//! use busbar_sf_auth::SalesforceCredentials;
//! use std::time::Duration;
//!
//! #[tokio::main]
//! # pub
//! async fn main() -> Result<(), busbar_sf_metadata::Error> {
//!     let creds = SalesforceCredentials::from_env()?;
//!     let client = MetadataClient::new(&creds)?;
//!
//!     // Deploy a zip file whose files are at its root, and wait for the result.
//!     let zip_bytes = std::fs::read("package.zip")?;
//!     let options = DeployOptions {
//!         single_package: true,
//!         rollback_on_error: true,
//!         ..DeployOptions::default()
//!     };
//!     let started = client.deploy(&zip_bytes, &options).await?;
//!     let result = client
//!         .poll_deploy_status(&started.id, Duration::from_secs(600), Duration::from_secs(5))
//!         .await?;
//!     println!("Deploy status: {:?}", result.status);
//!
//!     // Retrieve every Apex class.
//!     let manifest = Package {
//!         types: vec![PackageTypeMembers {
//!             members: vec!["*".to_string()],
//!             name: "ApexClass".to_string(),
//!         }],
//!         version: API_VERSION.to_string(),
//!         ..Package::default()
//!     };
//!     let retrieve = client.retrieve_unpackaged(&manifest).await?;
//!     println!("Retrieve id: {}", retrieve.id);
//!
//!     // List the Apex classes.
//!     let classes = ListMetadataQuery {
//!         r#type: "ApexClass".to_string(),
//!         ..ListMetadataQuery::default()
//!     };
//!     for class in client.list_metadata(&[classes]).await? {
//!         println!("  {}", class.full_name);
//!     }
//!
//!     Ok(())
//! }
//! # }
//! # fn main() {}
//! ```

mod attributes;
mod client;
mod envelope;
mod error;
mod fault;
mod operations;
mod record;
mod redact;

#[cfg(feature = "typed")]
mod component_archive;

pub use busbar_sf_client::API_VERSION;
pub use busbar_sf_types::metadata::deploy::{DeployOptions, TestLevel};
/// One error of a [`SaveResult`], an [`UpsertResult`] or a [`DeleteResult`]: the Metadata
/// API's `Error` type.
pub use busbar_sf_types::metadata::metadata_api::Error as ComponentError;
pub use busbar_sf_types::metadata::metadata_api::{
    AsyncRequestState, AsyncResult, CancelDeployResult, CodeCoverageResult, CodeCoverageWarning,
    CodeLocation, DeleteResult, DeployDetails, DeployExtensionResult, DeployExtensionStatus,
    DeployMessage, DeployNotification, DeployProblemType, DeployResult, DeployStatus,
    DescribeMetadataObject, DescribeMetadataResult, DescribeValueTypeResult, ExtendedErrorCode,
    ExtendedErrorDetails, FileProperties, FlowCoverageResult, FlowCoverageWarning,
    ListMetadataQuery, ManageableState, PicklistEntry, RetrieveMessage, RetrieveRequest,
    RetrieveResult, RetrieveStatus, RunTestFailure, RunTestSuccess, RunTestsResult, SaveResult,
    StatusCode, UpsertResult, ValueTypeField,
};
pub use busbar_sf_types::packaging::packages::{Package, PackageTypeMembers};
pub use busbar_sf_types::traits::MetadataType;
pub use client::MetadataClient;
pub use error::{Error, ErrorKind, Result, UnsupportedReason};
pub use fault::SoapFault;

#[cfg(feature = "typed")]
pub use component_archive::ComponentArchive;
