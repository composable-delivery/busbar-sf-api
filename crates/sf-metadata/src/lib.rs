//! # busbar-sf-metadata
//!
//! Salesforce Metadata API client for deploying and retrieving metadata.
//!
//! ## Features
//!
//! - **Deploy** - Deploy metadata packages via SOAP API
//! - **Retrieve** - Retrieve metadata from an org
//! - **List Metadata** - List metadata components by type
//! - **Describe Metadata** - Get available metadata types
//! - **Status Polling** - Automatic polling for async operations
//! - **Typed Operations** (optional) - Deploy values of the types `busbar-sf-types` generates
//!
//! ## Optional Features
//!
//! ### `typed` - Typed Metadata Operations
//!
//! The `typed` feature deploys values of the metadata types `busbar-sf-types` generates. The
//! types crate is a dependency of the caller too, with the feature of each type it deploys:
//!
//! ```toml
//! [dependencies]
//! busbar-sf-metadata = { version = "0.0.4", features = ["typed"] }
//! busbar-sf-types = { version = "0.0.2", features = ["objects"] }
//! ```
//!
//! | Item | Does |
//! |---|---|
//! | `ComponentArchive` | builds the zip file of typed components and their `package.xml`, without a client |
//! | `MetadataClient::deploy_component`, `deploy_components` | deploy one component, or several of one type |
//! | `MetadataClient::deploy_component_archive` | deploys a `ComponentArchive`, which may hold several types |
//! | `MetadataClient::deploy_archive`, `deploy_status` | deploy any zip file and read the deployment's state, with the generated `typed_deploy::DeployOptions` and `DeployResult` |
//!
//! Each component is written by the types crate's Metadata API XML writer at the path its
//! registry of metadata types gives. A type that is not one XML file per component, such as
//! an Apex class with its body, is refused with `ErrorKind::UnsupportedComponent`; the
//! documentation of `ComponentArchive` lists what is refused and has the examples.
//!
//! ## Example
//!
//! ```no_run
//! # #[cfg(feature = "reqwest")]
//! # mod example {
//! use busbar_sf_metadata::{DeployOptions, MetadataClient, PackageManifest, DEFAULT_API_VERSION};
//! use busbar_sf_auth::SalesforceCredentials;
//! use std::time::Duration;
//!
//! #[tokio::main]
//! # pub
//! async fn main() -> Result<(), busbar_sf_metadata::Error> {
//!     let creds = SalesforceCredentials::from_env()?;
//!     let client = MetadataClient::new(&creds)?;
//!
//!     // Deploy a package
//!     let zip_bytes = std::fs::read("package.zip")?;
//!     let async_id = client.deploy(&zip_bytes, DeployOptions::default()).await?;
//!
//!     // Poll for completion
//!     let result = client.poll_deploy_status(
//!         &async_id,
//!         Duration::from_secs(600),
//!         Duration::from_secs(5),
//!     ).await?;
//!
//!     println!("Deploy status: {:?}", result.status);
//!
//!     // Retrieve metadata (with secure XML escaping)
//!     let manifest = PackageManifest::new(DEFAULT_API_VERSION)
//!         .add_type("ApexClass", vec!["*".to_string()])
//!         .add_type("ApexTrigger", vec!["*".to_string()]);
//!     let retrieve_id = client.retrieve_unpackaged(&manifest).await?;
//!
//!     // List metadata
//!     let apex_classes = client.list_metadata("ApexClass", None).await?;
//!     for class in apex_classes {
//!         println!("  {}", class.full_name);
//!     }
//!
//!     Ok(())
//! }
//! # }
//! # fn main() {}
//! ```

mod client;
mod deploy;
mod describe;
mod error;
mod list;
mod redact;
mod retrieve;
mod types;

#[cfg(feature = "typed")]
mod component_archive;
#[cfg(feature = "typed")]
pub mod typed_deploy;

pub use client::MetadataClient;
pub use deploy::{CancelDeployResult, ComponentFailure, DeployOptions, DeployResult, DeployStatus};
pub use describe::{
    DescribeMetadataResult, DescribeValueTypeResult, MetadataType, PicklistEntry, ValueTypeField,
};
pub use error::{Error, ErrorKind, Result, UnsupportedComponent};
pub use list::MetadataComponent;
pub use retrieve::{
    PackageManifest, PackageTypeMembers, RetrieveMessage, RetrieveOptions, RetrieveResult,
    RetrieveStatus,
};
pub use types::{
    ComponentSuccess, DeleteResult, FileProperties, MetadataError, ReadResult, SaveResult,
    SoapFault, TestFailure, TestLevel, UpsertResult, DEFAULT_API_VERSION,
};

#[cfg(feature = "typed")]
pub use component_archive::ComponentArchive;

#[cfg(feature = "typed")]
pub use busbar_sf_types::traits::MetadataType as TypedMetadata;
