//! Bulk API 2.0 client.
//!
//! Provides a high-level interface to Salesforce Bulk API 2.0 for
//! efficient large-scale data operations.

use std::num::NonZeroU32;
use std::time::Duration;
use tokio::time::sleep;
use tracing::{info_span, Instrument};

#[cfg(feature = "reqwest")]
use busbar_sf_client::ClientConfig;
use busbar_sf_client::SalesforceClient;
use busbar_sf_rest::{Query, SelectedRecord, SemiJoinCount};

use crate::counted_read::CountedRead;
use crate::error::{Error, ErrorKind, Result};
use crate::job_object::JobObject;
use crate::job_read::{JobRead, ReadSettings};
use crate::job_records::JobRecords;
use crate::query_job::QueryJobId;
use crate::read_by_count::ReadByCount;
use crate::read_steps::ReadSteps;
use crate::records_by_count::RecordsByCount;
use crate::types::*;

/// Default polling interval for job status checks.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Default maximum wait time for job completion.
const DEFAULT_MAX_WAIT: Duration = Duration::from_secs(3600); // 1 hour

/// Salesforce Bulk API 2.0 client.
///
/// Provides low-level API operations for Bulk API 2.0:
/// - Create, monitor, and manage ingest jobs
/// - Create, monitor, and manage query jobs
/// - Upload data and retrieve results
///
/// # Example
///
/// ```rust,ignore
/// use busbar_sf_bulk::{BulkApiClient, BulkOperation, CreateIngestJobRequest};
///
/// let client = BulkApiClient::new(
///     "https://myorg.my.salesforce.com",
///     "access_token_here",
/// )?;
///
/// // Create ingest job
/// let request = CreateIngestJobRequest::new("Account", BulkOperation::Insert);
/// let job = client.create_ingest_job(request).await?;
///
/// // Upload data
/// client.upload_job_data(&job.id, "Name\nTest Account 1\nTest Account 2").await?;
///
/// // Close and wait for completion
/// client.close_ingest_job(&job.id).await?;
/// let completed = client.wait_for_ingest_job(&job.id).await?;
/// ```
#[derive(Debug, Clone)]
pub struct BulkApiClient {
    client: SalesforceClient,
    poll_interval: Duration,
    max_wait: Duration,
    /// The most records of a page of the results of a typed query; `None` for the org's own.
    page_size: Option<NonZeroU32>,
}

impl BulkApiClient {
    /// Create a new Bulk API client.
    ///
    /// Present with the `reqwest` feature; without it use [`from_client`](Self::from_client).
    #[cfg(feature = "reqwest")]
    pub fn new(instance_url: impl Into<String>, access_token: impl Into<String>) -> Result<Self> {
        let client = SalesforceClient::new(instance_url, access_token)?;
        Ok(Self::from_client(client))
    }

    /// Create a new Bulk API client with custom HTTP configuration.
    ///
    /// Present with the `reqwest` feature.
    #[cfg(feature = "reqwest")]
    pub fn with_config(
        instance_url: impl Into<String>,
        access_token: impl Into<String>,
        config: ClientConfig,
    ) -> Result<Self> {
        let client = SalesforceClient::with_config(instance_url, access_token, config)?;
        Ok(Self::from_client(client))
    }

    /// Create a Bulk API client from an existing SalesforceClient.
    pub fn from_client(client: SalesforceClient) -> Self {
        Self {
            client,
            poll_interval: DEFAULT_POLL_INTERVAL,
            max_wait: DEFAULT_MAX_WAIT,
            page_size: None,
        }
    }

    /// Get the underlying SalesforceClient.
    pub fn inner(&self) -> &SalesforceClient {
        &self.client
    }

    /// Get the instance URL.
    pub fn instance_url(&self) -> &str {
        self.client.instance_url()
    }

    /// The API version of the endpoints this client calls: always
    /// [`API_VERSION`](busbar_sf_client::API_VERSION).
    pub fn api_version(&self) -> &'static str {
        self.client.api_version()
    }

    /// Set the polling interval for job status checks. The default is 5 seconds.
    ///
    /// For [`query_records`](Self::query_records) it is the longest time between two reads of
    /// the state.
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// Set the maximum wait time for job completion. The default is one hour.
    ///
    /// For [`query_records`](Self::query_records) it begins when the org has created the job. No
    /// read of the state begins after it.
    pub fn with_max_wait(mut self, max_wait: Duration) -> Self {
        self.max_wait = max_wait;
        self
    }

    /// Set the most records of one page of the results
    /// [`query_records`](Self::query_records) reads, for a query that has no
    /// [`page_size`](Query::page_size) of its own, and of every one
    /// [`read_by_count`](Self::read_by_count) reads.
    ///
    /// It is sent as `maxRecords`. It is no limit on the read, which gives every record of the
    /// query; [`Query::limit`] is that. By default none is sent and the org decides; it has given
    /// pages of a quarter of a million records. The records of a page are read as they arrive,
    /// so a large page takes no more memory than a small one, and costs fewer requests.
    pub fn with_page_size(mut self, records: NonZeroU32) -> Self {
        self.page_size = Some(records);
        self
    }

    // =========================================================================
    // Ingest Job Operations
    // =========================================================================

    /// Create a new ingest job.
    pub async fn create_ingest_job(&self, request: CreateIngestJobRequest) -> Result<IngestJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("create_ingest_job"));
        async move {
            let url = self.client.bulk_url("ingest");
            let job: IngestJob = self.client.post_json(&url, &request).await?;
            Ok(job)
        }
        .instrument(span)
        .await
    }

    /// Upload CSV data to an ingest job.
    pub async fn upload_job_data(&self, job_id: &str, csv_data: &str) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("upload_job_data", job_id));
        async move {
            let url = format!("{}/{}/batches", self.client.bulk_url("ingest"), job_id);

            let request = self.client.put(&url).csv(csv_data);

            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Upload(format!(
                    "Failed to upload job data: status {}",
                    response.status()
                ))));
            }

            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Close an ingest job (mark as UploadComplete).
    pub async fn close_ingest_job(&self, job_id: &str) -> Result<IngestJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("close_ingest_job", job_id));
        async move {
            let url = format!("{}/{}", self.client.bulk_url("ingest"), job_id);
            let request = UpdateJobStateRequest::upload_complete();

            let req = self.client.patch(&url).json(&request)?;
            let response = self.client.execute(req).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to close job: status {}",
                    response.status()
                ))));
            }

            let job: IngestJob = response.json().await?;
            Ok(job)
        }
        .instrument(span)
        .await
    }

    /// Abort an ingest job.
    pub async fn abort_ingest_job(&self, job_id: &str) -> Result<IngestJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("abort_ingest_job", job_id));
        async move {
            let url = format!("{}/{}", self.client.bulk_url("ingest"), job_id);
            let request = UpdateJobStateRequest::abort();

            let req = self.client.patch(&url).json(&request)?;
            let response = self.client.execute(req).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to abort job: status {}",
                    response.status()
                ))));
            }

            let job: IngestJob = response.json().await?;
            Ok(job)
        }
        .instrument(span)
        .await
    }

    /// Get ingest job status.
    pub async fn get_ingest_job(&self, job_id: &str) -> Result<IngestJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_ingest_job", job_id));
        async move {
            let url = format!("{}/{}", self.client.bulk_url("ingest"), job_id);
            let job: IngestJob = self.client.get_json(&url).await?;
            Ok(job)
        }
        .instrument(span)
        .await
    }

    /// Wait for an ingest job to complete.
    pub async fn wait_for_ingest_job(&self, job_id: &str) -> Result<IngestJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("wait_for_ingest_job", job_id));
        async move {
            let start = std::time::Instant::now();

            loop {
                let job = self.get_ingest_job(job_id).await?;

                if job.state.is_terminal() {
                    return Ok(job);
                }

                if start.elapsed() > self.max_wait {
                    return Err(Error::new(ErrorKind::Timeout(format!(
                        "Job {} did not complete within {:?}",
                        job_id, self.max_wait
                    ))));
                }

                sleep(self.poll_interval).await;
            }
        }
        .instrument(span)
        .await
    }

    /// Get successful results from an ingest job (CSV format).
    pub async fn get_successful_results(&self, job_id: &str) -> Result<String> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_successful_results", job_id));
        async move {
            let url = format!(
                "{}/{}/successfulResults",
                self.client.bulk_url("ingest"),
                job_id
            );

            let request = self.client.get(&url).header("Accept", "text/csv");

            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to get successful results: status {}",
                    response.status()
                ))));
            }

            response.text().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get failed results from an ingest job (CSV format).
    pub async fn get_failed_results(&self, job_id: &str) -> Result<String> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_failed_results", job_id));
        async move {
            let url = format!(
                "{}/{}/failedResults",
                self.client.bulk_url("ingest"),
                job_id
            );

            let request = self.client.get(&url).header("Accept", "text/csv");

            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to get failed results: status {}",
                    response.status()
                ))));
            }

            response.text().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Get unprocessed records from an ingest job (CSV format).
    pub async fn get_unprocessed_records(&self, job_id: &str) -> Result<String> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_unprocessed_records", job_id));
        async move {
            let url = format!(
                "{}/{}/unprocessedrecords",
                self.client.bulk_url("ingest"),
                job_id
            );

            let request = self.client.get(&url).header("Accept", "text/csv");

            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to get unprocessed records: status {}",
                    response.status()
                ))));
            }

            response.text().await.map_err(Into::into)
        }
        .instrument(span)
        .await
    }

    /// Delete an ingest job.
    pub async fn delete_ingest_job(&self, job_id: &str) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("delete_ingest_job", job_id));
        async move {
            let url = format!("{}/{}", self.client.bulk_url("ingest"), job_id);

            let request = self.client.delete(&url);
            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to delete ingest job: status {}",
                    response.status()
                ))));
            }

            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Get all ingest jobs.
    ///
    /// Returns a list of all ingest jobs in the org.
    pub async fn get_all_ingest_jobs(&self) -> Result<IngestJobList> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_all_ingest_jobs"));
        async move {
            let url = self.client.bulk_url("ingest");
            let jobs: IngestJobList = self.client.get_json(&url).await?;
            Ok(jobs)
        }
        .instrument(span)
        .await
    }

    // =========================================================================
    // Query Job Operations - SECURED
    // =========================================================================
    // All query operations now use QueryBuilder for automatic SOQL injection prevention.
    // No raw SOQL methods are exposed in the public API.

    /// Returns the records `query` asks for, read by one query job, as a stream.
    ///
    /// Use it for a large result. A job takes several requests and some seconds whatever its
    /// size, so [`SalesforceRestClient::query_pages`](busbar_sf_rest::SalesforceRestClient::query_pages)
    /// reads a few thousand records sooner.
    ///
    /// When the stream is first polled it creates the job, with the operation `queryAll` for a
    /// query [`including_deleted`](Query::including_deleted) and `query` for any other. It reads
    /// the state of the job until the job is over: at first after one second, then after twice
    /// the time before, up to the [poll interval](Self::with_poll_interval), and for no longer
    /// than the [longest wait](Self::with_max_wait). It then reads the results page by page, and
    /// each record as its line arrives.
    ///
    /// The creation is sent again only after HTTP 429, which the org answers before it acts.
    /// Every other request is sent again as the client's
    /// [`RetryConfig`](busbar_sf_client::RetryConfig) says. A page whose body stops part-way is
    /// asked for again under the same rule. The records already given are skipped by their number,
    /// so none is given twice as long as the org gives the records of a page in the same order.
    ///
    /// The job is never aborted or deleted by the read, also when the stream is dropped. The org
    /// lists it in Setup, under Bulk Data Load Jobs. Delete it with
    /// [`delete_query`](Self::delete_query) and the ID in [`JobRecords::job`]. A read that will
    /// delete its job collects through a borrow, as in the second example, since collecting the
    /// stream itself drops the ID with it. A stream dropped while the creation is under way may
    /// leave a job whose ID is not known.
    ///
    /// The [`page_size`](Query::page_size) of the query is the most records of a page of the
    /// results. A query without one has the
    /// [page size of the client](Self::with_page_size).
    ///
    /// # Values
    ///
    /// The results are CSV, and each value is read as the type its field has in the record:
    ///
    /// | In the results | Read as |
    /// |---|---|
    /// | an empty value | `None` |
    /// | `true`, `false` | a `bool` |
    /// | a time that ends in `Z` | the instant a JSON answer states with `+0000` |
    /// | an ID, a number, a date, text | the type of the member |
    /// | a picklist value | [`Picklist`](busbar_sf_types::sobjects::Picklist), listed or not |
    ///
    /// A job is not expected to read a compound field, one whose type is
    /// [`Address`](busbar_sf_types::sobjects::FieldType::Address) or
    /// [`Location`](busbar_sf_types::sobjects::FieldType::Location), such as `Address` of a
    /// `User`. The compiler does not refuse it. Use a record type with the component fields, such
    /// as `City`.
    ///
    /// The parent of a [`RecordWithParent`](busbar_sf_rest::RecordWithParent) is `None` when
    /// every value of it is empty. That is so for a record without a parent, for a parent the
    /// user who asks cannot read, and also for a parent that has no value in any field of its
    /// record type: the results do not tell the three apart, where a JSON answer tells the last
    /// from the others. Give the parent's record type its `Id` to know a parent that is there.
    ///
    /// # Errors
    ///
    /// The stream ends after the first error:
    ///
    /// | Cause | Error |
    /// |---|---|
    /// | the org refuses the job, or another request | [`ErrorKind::Client`], with [`Error::api_errors`] |
    /// | the creation has no answer that says whether the job was made | [`ErrorKind::JobCreationUnknown`] |
    /// | the longest wait ends | [`ErrorKind::JobWaitEnded`] |
    /// | the job fails or is aborted | [`ErrorKind::JobNotCompleted`] |
    /// | the header line of a page is not the fields of the query | [`ErrorKind::UnexpectedColumn`] |
    /// | a value is not of the type of its field | [`ErrorKind::UnreadableRecord`] |
    /// | a page is shorter or longer than it states | [`ErrorKind::IncompletePage`] |
    /// | a page does not say whether another follows | [`ErrorKind::MissingLocator`] |
    ///
    /// A query job gives no record whose `Id` has the key prefix `000`, a record the org computes
    /// and does not store, as observed on `FieldPermissions` and `ObjectPermissions`. Pages give
    /// such records.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_bulk::BulkApiClient;
    /// use busbar_sf_rest::{Query, QueryField};
    /// use busbar_sf_types::sobjects::permission_set_assignment::{
    ///     PermissionSetAssignment, PermissionSetAssignmentField,
    /// };
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: BulkApiClient) -> Result<(), Box<dyn std::error::Error>> {
    /// let query = Query::<PermissionSetAssignment>::new()
    ///     .matching(PermissionSetAssignmentField::IsActive.equals(true))?;
    /// let mut assignments = client.query_records(query);
    /// while let Some(assignment) = assignments.try_next().await? {
    ///     println!("{:?}", assignment.assignee_id);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// The job is deleted after the read, also after one that failed:
    ///
    /// ```no_run
    /// use busbar_sf_bulk::BulkApiClient;
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: BulkApiClient) -> busbar_sf_bulk::Result<()> {
    /// let mut records = client.query_records(Query::<PermissionSetAssignment>::new());
    /// let read: busbar_sf_bulk::Result<Vec<_>> = (&mut records).try_collect().await;
    /// if let Some(job) = records.job() {
    ///     client.delete_query(job.id).await?;
    /// }
    /// let assignments = read?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A query of an object whose descriptor names the Tooling API does not compile. That holds
    /// too for an object such as `ApexClass`, which the data API also has and a job could read.
    /// The compiler reports it when it builds a program that makes the call, not in
    /// `cargo check`:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_bulk::BulkApiClient;
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::package_install_request::PackageInstallRequest;
    ///
    /// # fn client() -> BulkApiClient { unimplemented!() }
    /// let requests = client().query_records(Query::<PackageInstallRequest>::new());
    /// ```
    ///
    /// An org refuses a query job with `GROUP BY`, so a
    /// [`GroupedQuery`](busbar_sf_rest::GroupedQuery) does not compile either:
    ///
    /// ```compile_fail,E0308
    /// use busbar_sf_bulk::BulkApiClient;
    /// use busbar_sf_rest::{GroupedQuery, GroupedRecord};
    ///
    /// fn read<G: GroupedRecord>(client: BulkApiClient, query: GroupedQuery<G>) {
    ///     let groups = client.query_records(query);
    /// }
    /// ```
    pub fn query_records<R, N>(&self, query: Query<R, N>) -> JobRecords<R>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        let object = const { JobObject::<R>::REQUIRED };
        let settings = ReadSettings {
            poll_interval: self.poll_interval,
            max_wait: self.max_wait,
            page_size: query.asked_page_size().or(self.page_size),
        };
        JobRecords::new(JobRead::new(object, self.client.clone(), settings, &query))
    }

    /// Returns the records of a query, as a stream, read in the way that suits their number.
    ///
    /// The first page is read alone. When the org says that more follow, the number of records it
    /// states decides between composite requests of the further pages and one query job for the
    /// whole query, as [`ReadByCount`] describes. No record is given twice. The records of an object
    /// of the Tooling API are read one page per request.
    ///
    /// The query's own [`page_size`](Query::page_size) is that of its pages. A page of the results
    /// of the job has the size [`with_page_size`](Self::with_page_size) sets, or the org's own: a
    /// size chosen for pages, such as 200, would take many requests for the results of a job.
    ///
    /// A job that gives no record is not the end of the read. When the org refuses to create it,
    /// when it is not known whether the org created it, when it fails, is aborted, cannot be read
    /// or outlasts [`with_max_wait`](Self::with_max_wait), the read goes on with pages from the
    /// first one, and [`RecordsByCount::job_failure`] says why. The read never aborts or deletes a
    /// job, so one that was made stays in the org: [`RecordsByCount::job`] has its ID.
    ///
    /// The read also goes on with pages, taking no record from the job, when the job completes
    /// with fewer records processed than the number the org stated with the first page
    /// ([`JobFailure::FewerRecordsThanCounted`](crate::JobFailure::FewerRecordsThanCounted)).
    /// Nothing is compared when the org states no number, or the job none; the records of such a
    /// job are given, without those the org computes, as [`query_records`](Self::query_records)
    /// says.
    ///
    /// [`read_steps`](Self::read_steps) gives each request and the news of the job among the
    /// records.
    ///
    /// # Values
    ///
    /// Records read by a job have the values [`query_records`](Self::query_records) describes, so
    /// the parent of a [`RecordWithParent`](busbar_sf_rest::RecordWithParent) can depend on the
    /// way: one that has no value in any field of its record type is `None` when a job reads it,
    /// and present when pages do. Give the parent's record type its `Id` to read the same either
    /// way.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`] when a page cannot be read, of the kind
    /// [`ErrorKind::Rest`], and when the results of a job fail after a record of them was given, as
    /// [`query_records`](Self::query_records) says.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_bulk::{BulkApiClient, ReadByCount, UncountedWay};
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: BulkApiClient) -> busbar_sf_bulk::Result<()> {
    /// let query = Query::<PermissionSetAssignment>::new();
    /// let mut assignments = client.read_by_count(ReadByCount::new(query, UncountedWay::Job));
    /// while let Some(assignment) = assignments.try_next().await? {
    ///     println!("{:?}", assignment.assignee_id);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn read_by_count<R, N>(&self, read: ReadByCount<R, N>) -> RecordsByCount<R>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        RecordsByCount::new(self.read_steps(read))
    }

    /// Returns every step of a read by count, as a stream: each request with the way it
    /// travelled, the number of records the org states, the news of the query job, and the records.
    ///
    /// It is the read [`read_by_count`](Self::read_by_count) describes, with the same records,
    /// values and errors.
    ///
    /// # Examples
    ///
    /// The requests of a read by the way they travelled, and the job that is left in the org:
    ///
    /// ```no_run
    /// use std::collections::BTreeMap;
    ///
    /// use busbar_sf_bulk::{BulkApiClient, ReadByCount, ReadStep, UncountedWay};
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: BulkApiClient) -> busbar_sf_bulk::Result<()> {
    /// let query = Query::<PermissionSetAssignment>::new();
    /// let mut steps = client.read_steps(ReadByCount::new(query, UncountedWay::Pages));
    /// let mut requests = BTreeMap::new();
    /// let mut job = None;
    /// while let Some(step) = steps.try_next().await? {
    ///     match step {
    ///         ReadStep::Request(request) => *requests.entry(request.way).or_insert(0) += 1,
    ///         ReadStep::TotalSize(records) => println!("{records} records to read"),
    ///         ReadStep::Job(status) => job = Some(status.id),
    ///         ReadStep::ReturnToPages(failure) => println!("read by pages: {failure}"),
    ///         ReadStep::Record(assignment) => println!("{:?}", assignment.assignee_id),
    ///         _ => {}
    ///     }
    /// }
    /// if let Some(job) = job {
    ///     client.delete_query(job).await?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn read_steps<R, N>(&self, read: ReadByCount<R, N>) -> ReadSteps<R>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        let settings = ReadSettings {
            poll_interval: self.poll_interval,
            max_wait: self.max_wait,
            page_size: self.page_size,
        };
        let read = CountedRead::new(self.client.clone(), settings, read);
        ReadSteps::new(read.into_steps())
    }

    /// Aborts the query job `job`.
    ///
    /// It is [`abort_query_job`](Self::abort_query_job) for a typed ID.
    ///
    /// The org keeps the job, in the state [`JobState::Aborted`], until it is deleted.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Client`] when the request fails; when the org refused it,
    /// [`Error::api_errors`] holds the org's errors.
    pub async fn abort_query(&self, job: QueryJobId) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("abort_query", %job));
        async move {
            let url = self.client.bulk_url(&format!("query/{job}"));
            let request = self
                .client
                .patch(&url)
                .json(&UpdateJobStateRequest::abort())?;
            self.client.execute(request).await?;
            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Deletes the query job `job` and its results.
    ///
    /// It is [`delete_query_job`](Self::delete_query_job) for a typed ID.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Client`] when the request fails; when the org refused it,
    /// [`Error::api_errors`] holds the org's errors.
    pub async fn delete_query(&self, job: QueryJobId) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("delete_query", %job));
        async move {
            let url = self.client.bulk_url(&format!("query/{job}"));
            self.client.execute(self.client.delete(&url)).await?;
            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Execute a complete query operation with automatic SOQL injection prevention.
    ///
    /// This is the ONLY way to execute bulk queries. It uses QueryBuilder for automatic
    /// escaping of user input, making it impossible to introduce SOQL injection vulnerabilities.
    ///
    /// Creates job, waits for completion, and returns all results.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use busbar_sf_bulk::{BulkApiClient, QueryBuilder};
    ///
    /// let client = BulkApiClient::new(instance_url, access_token)?;
    ///
    /// // User input is automatically escaped - safe by default!
    /// let user_input = "O'Brien's Company";
    /// let result = client.execute_query(
    ///     QueryBuilder::new("Account")?
    ///         .select(&["Id", "Name", "Industry"])
    ///         .where_eq("Name", user_input)?  // Automatically escaped!
    ///         .limit(10000)
    /// ).await?;
    ///
    /// println!("Retrieved {} records", result.job.number_records_processed);
    /// ```
    ///
    /// # Security
    ///
    /// QueryBuilder automatically escapes all user input to prevent SOQL injection attacks.
    /// There is no way to bypass this security - it's built into the API design.
    #[cfg(feature = "query-builder")]
    pub async fn execute_query<T>(
        &self,
        query_builder: busbar_sf_rest::QueryBuilder<T>,
    ) -> Result<QueryJobResult>
    where
        T: serde::de::DeserializeOwned + Clone,
    {
        let span = self.client.config().span(|| info_span!("execute_query"));
        async move {
            // Build the safe SOQL query
            let soql = query_builder
                .build()
                .map_err(|e| Error::new(ErrorKind::Api(format!("Failed to build query: {}", e))))?;

            // Create job
            let request = CreateQueryJobRequest::new(soql);
            let url = self.client.bulk_url("query");
            let job: QueryJob = self.client.post_json(&url, &request).await?;

            // Wait for completion
            let completed_job = self.wait_for_query_job_internal(&job.id).await?;

            // Get all results
            let results = if completed_job.state.is_success() {
                Some(self.get_all_query_results(&job.id).await?)
            } else {
                None
            };

            Ok(QueryJobResult {
                job: completed_job,
                results,
            })
        }
        .instrument(span)
        .await
    }

    /// Abort a query job.
    ///
    /// This can be used with job IDs from `execute_query()`. For a [`QueryJobId`] use
    /// [`abort_query`](Self::abort_query).
    pub async fn abort_query_job(&self, job_id: &str) -> Result<QueryJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("abort_query_job", job_id));
        async move {
            let url = format!("{}/{}", self.client.bulk_url("query"), job_id);
            let request = UpdateJobStateRequest::abort();

            let req = self.client.patch(&url).json(&request)?;
            let response = self.client.execute(req).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to abort query job: status {}",
                    response.status()
                ))));
            }

            let job: QueryJob = response.json().await?;
            Ok(job)
        }
        .instrument(span)
        .await
    }

    /// Wait for a query job to complete (internal implementation).
    #[cfg(feature = "query-builder")]
    async fn wait_for_query_job_internal(&self, job_id: &str) -> Result<QueryJob> {
        let span = self
            .client
            .config()
            .span(|| info_span!("wait_for_query_job_internal", job_id));
        async move {
            let start = std::time::Instant::now();

            loop {
                let url = format!("{}/{}", self.client.bulk_url("query"), job_id);
                let job: QueryJob = self.client.get_json(&url).await?;

                if job.state.is_terminal() {
                    return Ok(job);
                }

                if start.elapsed() > self.max_wait {
                    return Err(Error::new(ErrorKind::Timeout(format!(
                        "Query job {} did not complete within {:?}",
                        job_id, self.max_wait
                    ))));
                }

                sleep(self.poll_interval).await;
            }
        }
        .instrument(span)
        .await
    }

    /// Get query results with pagination.
    ///
    /// Returns results in CSV format. Use `locator` for pagination.
    pub async fn get_query_results(
        &self,
        job_id: &str,
        locator: Option<&str>,
        max_records: Option<usize>,
    ) -> Result<QueryResults> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_query_results", job_id));
        async move {
            let mut url = format!("{}/{}/results", self.client.bulk_url("query"), job_id);

            let mut query_params = vec![];
            if let Some(loc) = locator {
                query_params.push(format!("locator={}", urlencoding::encode(loc)));
            }
            if let Some(max) = max_records {
                query_params.push(format!("maxRecords={}", max));
            }
            if !query_params.is_empty() {
                url = format!("{}?{}", url, query_params.join("&"));
            }

            let request = self.client.get(&url).header("Accept", "text/csv");

            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to get query results: status {}",
                    response.status()
                ))));
            }

            // Get the Sforce-Locator header for pagination
            let next_locator = response
                .sforce_locator()
                .map(|s| s.to_string())
                .filter(|s| s != "null");

            let csv_data = response.text().await?;

            Ok(QueryResults {
                csv_data,
                locator: next_locator,
            })
        }
        .instrument(span)
        .await
    }

    /// Get all query results (handles pagination automatically).
    pub async fn get_all_query_results(&self, job_id: &str) -> Result<String> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_all_query_results", job_id));
        async move {
            let mut all_results = String::new();
            let mut locator: Option<String> = None;
            let mut first_batch = true;

            loop {
                let results = self
                    .get_query_results(job_id, locator.as_deref(), None)
                    .await?;

                if first_batch {
                    all_results = results.csv_data;
                    first_batch = false;
                } else {
                    // Skip header row for subsequent batches
                    let data_without_header = results
                        .csv_data
                        .lines()
                        .skip(1)
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !data_without_header.is_empty() {
                        all_results.push('\n');
                        all_results.push_str(&data_without_header);
                    }
                }

                match results.locator {
                    Some(loc) => locator = Some(loc),
                    None => break,
                }
            }

            Ok(all_results)
        }
        .instrument(span)
        .await
    }

    /// Get a batch of parallel result URLs for concurrent download (GA since API v62.0+).
    ///
    /// Returns up to 5 result URLs per call that can be downloaded concurrently,
    /// dramatically reducing download time for large datasets.
    ///
    /// # Arguments
    ///
    /// * `job_id` - The query job ID
    /// * `max_records` - Optional maximum number of result URLs to return (up to 5)
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use busbar_sf_bulk::BulkApiClient;
    ///
    /// let client = BulkApiClient::new(instance_url, access_token)?;
    ///
    /// // Get first batch of result URLs
    /// let batch = client.get_parallel_query_results(job_id, None).await?;
    ///
    /// // For simple use cases, prefer the high-level method:
    /// let csv_data = client.get_all_query_results_parallel(job_id).await?;
    /// ```
    ///
    /// # API Version
    ///
    /// This endpoint requires API version 62.0 or higher (Winter '25+).
    pub async fn get_parallel_query_results(
        &self,
        job_id: &str,
        max_records: Option<u32>,
    ) -> Result<ParallelResultsBatch> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_parallel_query_results", job_id));
        async move {
            let mut url = format!(
                "{}/{}/parallelResults",
                self.client.bulk_url("query"),
                job_id
            );

            if let Some(max) = max_records {
                url = format!("{}?maxRecords={}", url, max);
            }

            let batch: ParallelResultsBatch = self.client.get_json(&url).await?;
            Ok(batch)
        }
        .instrument(span)
        .await
    }

    /// Normalize a URL that may be relative or absolute.
    fn normalize_url(&self, url: &str) -> String {
        if url.starts_with('/') {
            format!("{}{}", self.client.instance_url(), url)
        } else if url.starts_with("http") {
            url.to_string()
        } else {
            format!("{}/{}", self.client.instance_url(), url)
        }
    }

    /// Get all query results using parallel download (high-level convenience).
    ///
    /// This method fetches all result pages concurrently using the parallel results
    /// endpoint (GA since API v62.0+), which can dramatically reduce download time
    /// for large datasets compared to serial pagination.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use busbar_sf_bulk::{BulkApiClient, QueryBuilder};
    ///
    /// let client = BulkApiClient::new(instance_url, access_token)?;
    ///
    /// // Execute query
    /// let result = client.execute_query(
    ///     QueryBuilder::new("Account")?
    ///         .select(&["Id", "Name"])
    ///         .limit(100000)
    /// ).await?;
    ///
    /// // Get all results in parallel
    /// let csv_data = client.get_all_query_results_parallel(&result.job.id).await?;
    /// ```
    ///
    /// # API Version
    ///
    /// This method requires API version 62.0 or higher (Winter '25+).
    pub async fn get_all_query_results_parallel(&self, job_id: &str) -> Result<String> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_all_query_results_parallel", job_id));
        async move {
            use futures::future::join_all;

            let mut all_results = String::new();
            let mut first_batch = true;

            // Fetch all batches of result URLs
            let mut next_batch_url: Option<String> = None;
            loop {
                // Get batch of result URLs
                let batch = if let Some(url) = next_batch_url.take() {
                    let normalized_url = self.normalize_url(&url);
                    self.client.get_json(&normalized_url).await?
                } else {
                    self.get_parallel_query_results(job_id, None).await?
                };

                // Download all URLs in this batch concurrently
                let download_tasks: Vec<_> = batch
                    .result_url
                    .into_iter()
                    .map(|url| {
                        let client = &self.client;
                        let full_url = self.normalize_url(&url);
                        async move {
                            let request = client.get(&full_url).header("Accept", "text/csv");
                            let response = client.execute(request).await?;

                            if !response.is_success() {
                                return Err(Error::new(ErrorKind::Api(format!(
                                    "Failed to get parallel result: status {}",
                                    response.status()
                                ))));
                            }

                            response.text().await.map_err(Into::into)
                        }
                    })
                    .collect();

                let results: Vec<Result<String>> = join_all(download_tasks).await;

                // Combine results
                for (i, result) in results.into_iter().enumerate() {
                    let csv_data = result?;

                    if first_batch && i == 0 {
                        // First chunk includes header
                        all_results = csv_data;
                        first_batch = false;
                    } else if let Some(newline_pos) = csv_data.find('\n') {
                        // Skip header row for subsequent chunks (more efficient than lines().skip(1))
                        if !all_results.is_empty() {
                            all_results.push('\n');
                        }
                        all_results.push_str(&csv_data[newline_pos + 1..]);
                    }
                }

                // Check if there are more batches
                if let Some(next_url) = batch.next_records_url {
                    next_batch_url = Some(next_url);
                } else {
                    break;
                }
            }

            Ok(all_results)
        }
        .instrument(span)
        .await
    }

    /// Delete a query job.
    ///
    /// For a [`QueryJobId`] use [`delete_query`](Self::delete_query).
    pub async fn delete_query_job(&self, job_id: &str) -> Result<()> {
        let span = self
            .client
            .config()
            .span(|| info_span!("delete_query_job", job_id));
        async move {
            let url = format!("{}/{}", self.client.bulk_url("query"), job_id);

            let request = self.client.delete(&url);
            let response = self.client.execute(request).await?;

            if !response.is_success() {
                return Err(Error::new(ErrorKind::Api(format!(
                    "Failed to delete query job: status {}",
                    response.status()
                ))));
            }

            Ok(())
        }
        .instrument(span)
        .await
    }

    /// Get all query jobs.
    ///
    /// Returns a list of all query jobs in the org.
    pub async fn get_all_query_jobs(&self) -> Result<QueryJobList> {
        let span = self
            .client
            .config()
            .span(|| info_span!("get_all_query_jobs"));
        async move {
            let url = self.client.bulk_url("query");
            let jobs: QueryJobList = self.client.get_json(&url).await?;
            Ok(jobs)
        }
        .instrument(span)
        .await
    }

    // =========================================================================
    // High-Level Operations
    // =========================================================================

    /// Execute a complete ingest operation.
    ///
    /// Creates job, uploads data, waits for completion, and returns results.
    pub async fn execute_ingest(
        &self,
        sobject: &str,
        operation: BulkOperation,
        csv_data: &str,
        external_id_field: Option<&str>,
    ) -> Result<IngestJobResult> {
        let span = self
            .client
            .config()
            .span(|| info_span!("execute_ingest", sobject, ?operation, ?external_id_field));
        async move {
            // Create job
            let mut request = CreateIngestJobRequest::new(sobject, operation);
            if let Some(ext_id) = external_id_field {
                request = request.with_external_id_field(ext_id);
            }

            let job = self.create_ingest_job(request).await?;

            // Upload data
            self.upload_job_data(&job.id, csv_data).await?;

            // Close job
            self.close_ingest_job(&job.id).await?;

            // Wait for completion
            let completed_job = self.wait_for_ingest_job(&job.id).await?;

            // Get results
            let successful_results = self.get_successful_results(&job.id).await.ok();
            let failed_results = self.get_failed_results(&job.id).await.ok();

            Ok(IngestJobResult {
                job: completed_job,
                successful_results,
                failed_results,
            })
        }
        .instrument(span)
        .await
    }
}

#[cfg(all(test, feature = "reqwest"))]
mod tests {
    use super::*;

    #[test]
    fn test_client_creation() {
        let client = BulkApiClient::new("https://test.salesforce.com", "token123").unwrap();

        assert_eq!(client.instance_url(), "https://test.salesforce.com");
        assert_eq!(client.api_version(), busbar_sf_client::API_VERSION);
    }

    #[tokio::test]
    async fn test_requests_go_to_the_constant_api_version() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!(
                "/services/data/v{}/jobs/ingest",
                busbar_sf_client::API_VERSION
            )))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "records": [], "done": true })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = BulkApiClient::new(server.uri(), "token").unwrap();

        let jobs = client.get_all_ingest_jobs().await.unwrap();

        assert!(jobs.records.is_empty());
    }

    #[test]
    fn test_poll_interval() {
        let client = BulkApiClient::new("https://test.salesforce.com", "token123")
            .unwrap()
            .with_poll_interval(Duration::from_secs(10));

        assert_eq!(client.poll_interval, Duration::from_secs(10));
    }

    #[test]
    fn test_max_wait() {
        let client = BulkApiClient::new("https://test.salesforce.com", "token123")
            .unwrap()
            .with_max_wait(Duration::from_secs(120));

        assert_eq!(client.max_wait, Duration::from_secs(120));
    }

    #[test]
    fn test_normalize_url_relative() {
        let client = BulkApiClient::new("https://na1.salesforce.com", "token").unwrap();
        assert_eq!(
            client.normalize_url("/services/data/v68.0/jobs/query/750xx/results/1"),
            "https://na1.salesforce.com/services/data/v68.0/jobs/query/750xx/results/1"
        );
    }

    #[test]
    fn test_normalize_url_absolute() {
        let client = BulkApiClient::new("https://na1.salesforce.com", "token").unwrap();
        assert_eq!(
            client.normalize_url(
                "https://na1.salesforce.com/services/data/v68.0/jobs/query/750xx/results/1"
            ),
            "https://na1.salesforce.com/services/data/v68.0/jobs/query/750xx/results/1"
        );
    }

    #[test]
    fn test_normalize_url_bare_path() {
        let client = BulkApiClient::new("https://na1.salesforce.com", "token").unwrap();
        assert_eq!(
            client.normalize_url("services/data/v68.0/jobs/query/750xx/results/1"),
            "https://na1.salesforce.com/services/data/v68.0/jobs/query/750xx/results/1"
        );
    }

    #[tokio::test]
    async fn test_get_parallel_query_results_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let response_body = serde_json::json!({
            "resultUrl": [
                "/services/data/v68.0/jobs/query/750xx000000001/results/1",
                "/services/data/v68.0/jobs/query/750xx000000001/results/2"
            ],
            "nextRecordsUrl": null
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/jobs/query/750xx000000001/parallelResults"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let client = BulkApiClient::new(mock_server.uri(), "test-token").unwrap();

        let batch = client
            .get_parallel_query_results("750xx000000001", None)
            .await
            .expect("get_parallel_query_results should succeed");

        assert_eq!(batch.result_url.len(), 2);
        assert!(batch.result_url[0].contains("results/1"));
        assert!(batch.result_url[1].contains("results/2"));
        assert!(batch.next_records_url.is_none());
    }

    #[tokio::test]
    async fn test_get_parallel_query_results_with_max_records() {
        use wiremock::matchers::{method, path_regex, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        let response_body = serde_json::json!({
            "resultUrl": [
                "/services/data/v68.0/jobs/query/750xx000000002/results/1"
            ]
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/jobs/query/750xx000000002/parallelResults"))
            .and(query_param("maxRecords", "3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let client = BulkApiClient::new(mock_server.uri(), "test-token").unwrap();

        let batch = client
            .get_parallel_query_results("750xx000000002", Some(3))
            .await
            .expect("get_parallel_query_results with maxRecords should succeed");

        assert_eq!(batch.result_url.len(), 1);
    }

    #[tokio::test]
    async fn test_get_all_query_results_parallel_wiremock() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock_server = MockServer::start().await;

        // Mock parallel results endpoint
        let response_body = serde_json::json!({
            "resultUrl": [
                format!("{}/services/data/v68.0/jobs/query/750xx000000003/results/1", mock_server.uri()),
                format!("{}/services/data/v68.0/jobs/query/750xx000000003/results/2", mock_server.uri())
            ]
        });

        Mock::given(method("GET"))
            .and(path_regex(".*/jobs/query/750xx000000003/parallelResults"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        // Mock result URL 1
        Mock::given(method("GET"))
            .and(path_regex(".*/results/1$"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("Id,Name\n001xx1,Account One\n001xx2,Account Two"),
            )
            .mount(&mock_server)
            .await;

        // Mock result URL 2
        Mock::given(method("GET"))
            .and(path_regex(".*/results/2$"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("Id,Name\n001xx3,Account Three\n001xx4,Account Four"),
            )
            .mount(&mock_server)
            .await;

        let client = BulkApiClient::new(mock_server.uri(), "test-token").unwrap();

        let csv = client
            .get_all_query_results_parallel("750xx000000003")
            .await
            .expect("get_all_query_results_parallel should succeed");

        // First chunk has header, subsequent chunks have header stripped
        assert!(csv.contains("Id,Name"));
        assert!(csv.contains("Account One"));
        assert!(csv.contains("Account Two"));
        assert!(csv.contains("Account Three"));
        assert!(csv.contains("Account Four"));
    }
}
