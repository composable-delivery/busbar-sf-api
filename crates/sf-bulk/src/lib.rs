//! # busbar-sf-bulk
//!
//! Salesforce Bulk API 2.0 client for large-scale data operations.
//!
//! ## Features
//!
//! - **Ingest Jobs** - Insert, Update, Upsert, Delete, Hard Delete
//! - **Query Jobs** - Query and QueryAll for large datasets with automatic SOQL injection prevention
//! - **Typed Records** - The records of a typed `Query`, read as they arrive by one query job
//! - **Read by Count** - The records of a typed `Query`, by pages or by a job as their number says
//! - **Job Management** - Create, monitor, abort, and delete jobs
//! - **CSV Support** - Native CSV data handling
//! - **Automatic Pagination** - Handle large result sets automatically
//! - **Security by Default** - QueryBuilder integration prevents SOQL injection
//!
//! ## Example - Safe Bulk Query
//!
//! ```rust,ignore
//! use busbar_sf_bulk::{BulkApiClient, QueryBuilder};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), busbar_sf_bulk::Error> {
//!     let client = BulkApiClient::new(
//!         "https://myorg.my.salesforce.com",
//!         "access_token",
//!     )?;
//!
//!     // User input is automatically escaped - safe by default!
//!     let user_input = "O'Brien's Company";
//!     let result = client.execute_query(
//!         QueryBuilder::new("Account")?
//!             .select(&["Id", "Name", "Industry"])
//!             .where_eq("Name", user_input)?  // Automatically escaped!
//!             .limit(10000)
//!     ).await?;
//!
//!     println!("Retrieved {} records", result.job.number_records_processed);
//!
//!     Ok(())
//! }
//! ```
//!
//! ## Example - Bulk Insert
//!
//! ```rust,ignore
//! use busbar_sf_bulk::{BulkApiClient, BulkOperation};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), busbar_sf_bulk::Error> {
//!     let client = BulkApiClient::new(
//!         "https://myorg.my.salesforce.com",
//!         "access_token",
//!     )?;
//!
//!     let csv_data = "Name,Industry\nAcme Corp,Technology\nGlobal Inc,Finance";
//!     let result = client
//!         .execute_ingest("Account", BulkOperation::Insert, csv_data, None)
//!         .await?;
//!
//!     println!("Processed {} records", result.job.number_records_processed);
//!
//!     Ok(())
//! }
//! ```

/// The examples of the README, which the documentation tests compile.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

mod client;
mod columns;
mod counted_read;
mod csv_rows;
mod error;
mod job_object;
mod job_read;
mod job_records;
mod job_threshold;
mod job_wait;
mod query_job;
mod read_by_count;
mod read_steps;
mod records_by_count;
mod results_page;
mod types;

pub use client::BulkApiClient;
pub use error::{Error, ErrorKind, Result};
pub use job_records::JobRecords;
pub use job_threshold::JobThreshold;
pub use query_job::{NotJobIdError, QueryJobId, QueryJobStatus};
pub use read_by_count::{ReadByCount, UncountedWay};
pub use read_steps::{JobFailure, ReadStep, ReadSteps};
pub use records_by_count::RecordsByCount;
pub use types::*;

// The typed queries `BulkApiClient::query_records` and `read_by_count` read, and the types of
// their settings, steps and errors.
pub use busbar_sf_client::{ApiError, ApiErrorCode, ApiErrors, ApiUsage};
pub use busbar_sf_rest::{
    PagesPerRequest, ParentField, Query, QueryField, RecordWithParent, RequestWay, SelectedField,
    SelectedRecord, SentRequest,
};
pub use busbar_sf_types::sobjects::Picklist;

// Re-export QueryBuilder when the feature is enabled for convenient access
#[cfg(feature = "query-builder")]
pub use busbar_sf_rest::QueryBuilder;
