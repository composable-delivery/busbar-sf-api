//! The records of a typed query read by the way their number asks for, against an org whose
//! answers have the structure real orgs gave.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use busbar_sf_bulk::{
    BulkApiClient, JobFailure, JobThreshold, QueryJobId, ReadByCount, ReadStep, UncountedWay,
};
use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, HttpResponse, SalesforceClient, SfHttpClient, API_VERSION,
};
use busbar_sf_rest::{Query, RequestWay};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::apex_class::{ApexClass, ApexClassField};
use busbar_sf_types::sobjects::permission_set_assignment::{
    PermissionSetAssignment, PermissionSetAssignmentField,
};
use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
use bytes::Bytes;
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

type TestResult = Result<(), BoxError>;

/// The ID of an assignment.
#[derive(Debug, PartialEq, Deserialize)]
struct Assignment {
    /// `Id`.
    #[serde(rename = "Id")]
    id: RecordId,
}

impl Record for Assignment {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSetAssignment::DESCRIPTOR;
    type Field = PermissionSetAssignmentField;
    const FIELDS: &'static [PermissionSetAssignmentField] = &[PermissionSetAssignmentField::Id];
}

/// The name of an Apex class.
#[derive(Debug, PartialEq, Deserialize)]
struct ClassName {
    /// `Name`.
    #[serde(rename = "Name")]
    name: Option<String>,
}

impl Record for ClassName {
    const DESCRIPTOR: &'static SObjectDescriptor = ApexClass::DESCRIPTOR;
    type Field = ApexClassField;
    const FIELDS: &'static [ApexClassField] = &[ApexClassField::Name];
}

const JOB: &str = "750000000000001AAA";

/// What the org does with a query job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Jobs {
    /// It completes the job.
    Completed,
    /// It refuses to create the job.
    Refused,
    /// The connection is lost before the answer to the creation.
    Lost,
    /// It never completes the job.
    Unfinished,
    /// It completes the job with one record fewer than the org counts.
    Short,
}

/// An org with some assignments, two to a page, and one Apex class, that keeps each request it
/// received.
#[derive(Clone)]
struct Org {
    /// The number of assignments.
    assignments: usize,
    /// Whether a page that is not the last states the number.
    states_number: bool,
    /// What the org does with a query job.
    jobs: Jobs,
    /// The first assignment of the page the org refuses to answer as a part.
    refused_from: Option<usize>,
    /// The requests received, in order.
    requests: Arc<Mutex<Vec<HttpRequest>>>,
}

impl Org {
    /// The assignments of a page.
    const PAGE: usize = 2;

    /// The org with `assignments` assignments.
    fn with(assignments: usize) -> Self {
        Self {
            assignments,
            states_number: true,
            jobs: Jobs::Completed,
            refused_from: None,
            requests: Arc::default(),
        }
    }

    /// A client of the org that waits up to a minute for a job.
    fn client(&self) -> BulkApiClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let answer = org.answer(&request);
            org.requests.lock().expect("no test panicked").push(request);
            async move { answer }
        });
        let config = ClientConfig::builder().without_retry().build();
        BulkApiClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            SfHttpClient::with_service(service, config),
        ))
        .with_max_wait(Duration::from_secs(60))
    }

    /// The answer to `request`.
    fn answer(&self, request: &HttpRequest) -> Result<HttpResponse, BoxError> {
        let path = request.uri().path();
        let resource = path
            .strip_prefix(&format!("/services/data/v{API_VERSION}/"))
            .ok_or("a resource of the data API")?;
        if resource == "tooling/query" {
            return query_answer(&json!({
                "size": 1,
                "totalSize": 1,
                "done": true,
                "queryLocator": null,
                "entityTypeName": "ApexClass",
                "records": [{
                    "attributes": {
                        "type": "ApexClass",
                        "url": format!(
                            "/services/data/v{API_VERSION}/tooling/sobjects/ApexClass/\
                             01p000000000001AAA"
                        ),
                    },
                    "Name": "Example",
                }],
            }));
        }
        if resource == "composite" {
            return query_answer(&self.composite(&serde_json::from_slice(request.body())?));
        }
        if resource == "jobs/query" {
            return match self.jobs {
                Jobs::Lost => Err("connection lost".into()),
                Jobs::Refused => json_answer(
                    400,
                    &json!([{
                        "errorCode": "API_ERROR",
                        "message": "Aggregate Relationships not supported in Bulk Query",
                    }]),
                ),
                Jobs::Completed | Jobs::Unfinished | Jobs::Short => {
                    json_answer(200, &job("UploadComplete"))
                }
            };
        }
        if resource == format!("jobs/query/{JOB}") {
            let mut status = match self.jobs {
                Jobs::Unfinished => job("InProgress"),
                _ => job("JobComplete"),
            };
            status["jobType"] = "V2Query".into();
            status["numberRecordsProcessed"] = match self.jobs {
                Jobs::Unfinished => 0.into(),
                Jobs::Short => (self.assignments - 1).into(),
                _ => self.assignments.into(),
            };
            status["retries"] = 0.into();
            status["totalProcessingTime"] = 120.into();
            status["isPkChunkingSupported"] = false.into();
            return json_answer(200, &status);
        }
        if resource == format!("jobs/query/{JOB}/results") {
            // A query with no order has none, so a job need not give the order of the pages.
            let lines: String = (0..self.assignments)
                .rev()
                .map(|place| format!("\"{}\"\n", id_at(place)))
                .collect();
            return Ok(http::Response::builder()
                .status(200)
                .header("Content-Type", "text/csv")
                .header("Sforce-NumberOfRecords", self.assignments)
                .header("Sforce-Locator", "null")
                .body(Bytes::from(format!("\"Id\"\n{lines}")))?);
        }
        query_answer(&self.page(first_of(path)))
    }

    /// The page that begins with the assignment at `from`.
    fn page(&self, from: usize) -> Value {
        let end = self.assignments.min(from + Self::PAGE);
        let records: Vec<Value> = (from..end)
            .map(|place| {
                let id = id_at(place);
                let url =
                    format!("/services/data/v{API_VERSION}/sobjects/PermissionSetAssignment/{id}");
                json!({
                    "attributes": {"type": "PermissionSetAssignment", "url": url},
                    "Id": id,
                })
            })
            .collect();
        let is_last = end == self.assignments;
        let mut page = json!({
            "totalSize": self.assignments,
            "done": is_last,
            "records": records,
        });
        if !is_last {
            let next = format!("/services/data/v{API_VERSION}/query/0r8000000000001AAA-{end}");
            page["nextRecordsUrl"] = next.into();
            if !self.states_number {
                page["totalSize"] = (-1).into();
            }
        }
        page
    }

    /// The answer to the composite request `request`, each part of which is a page.
    fn composite(&self, request: &Value) -> Value {
        let parts = request["compositeRequest"].as_array().expect("parts");
        let mut answers: Vec<Value> = Vec::new();
        // The page a part answered last; `None` for a part that was refused.
        let mut before: Option<(String, Value)> = None;
        for (place, part) in parts.iter().enumerate() {
            let name = part["referenceId"].as_str().expect("a reference ID");
            let url = part["url"].as_str().expect("a URL");
            let address = match (&before, place) {
                (None, 0) => Ok(url.to_owned()),
                (Some((last, page)), _) => {
                    assert_eq!(url, format!("@{{{last}.nextRecordsUrl}}"));
                    page["nextRecordsUrl"]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            format!(
                                "Invalid reference specified. No value for {last}.nextRecordsUrl \
                             found in {last}. Provided referenceId ('{last}.nextRecordsUrl') must \
                             start with a letter or a number, and it can contain only letters, \
                             numbers and underscores ('_')."
                            )
                        })
                }
                (None, _) => {
                    let halted = answers
                        .iter()
                        .find(|answer| answer["httpStatusCode"] != 200)
                        .and_then(|answer| answer["referenceId"].as_str())
                        .unwrap_or_default();
                    Err(format!(
                        "Execution halted as previous operation ({halted}) was not successful."
                    ))
                }
            };
            let halted =
                |message: String| json!([{"errorCode": "PROCESSING_HALTED", "message": message}]);
            let answer = match address {
                Ok(address) if self.refused_from == Some(first_of(&address)) => Err(json!([{
                    "errorCode": "INVALID_QUERY_LOCATOR",
                    "message": "invalid query locator",
                    "extendedErrorDetails": [],
                }])),
                Ok(address) => Ok(self.page(first_of(&address))),
                Err(message) => Err(halted(message)),
            };
            before = answer.clone().ok().map(|page| (name.to_owned(), page));
            let (status, body) = match answer {
                Ok(page) => (200, page),
                Err(errors) => (400, errors),
            };
            answers.push(json!({
                "body": body,
                "httpHeaders": {},
                "httpStatusCode": status,
                "referenceId": name,
            }));
        }
        json!({ "compositeResponse": answers })
    }

    /// The way of each request received, in order, by the resource it went to.
    fn ways(&self) -> Vec<RequestWay> {
        let requests = self.requests.lock().expect("no test panicked");
        requests
            .iter()
            .map(|request| {
                let path = request.uri().path();
                if path.contains("/jobs/query") {
                    RequestWay::QueryJob
                } else if path.ends_with("/composite") {
                    RequestWay::CompositeRequest
                } else {
                    RequestWay::Alone
                }
            })
            .collect()
    }

    /// The number of requests to create a job the org received.
    fn creations(&self) -> usize {
        let requests = self.requests.lock().expect("no test panicked");
        requests
            .iter()
            .filter(|request| request.uri().path().ends_with("/jobs/query"))
            .count()
    }
}

/// The place of the first assignment of the page at `address`; 0 for that of the query.
fn first_of(address: &str) -> usize {
    address.rsplit_once('-').map_or(0, |(_, from)| {
        from.parse().expect("an address the org gave")
    })
}

/// The answer to a query or a composite request, with the JSON `body`.
fn query_answer(body: &Value) -> Result<HttpResponse, BoxError> {
    let mut answer = json_answer(200, body)?;
    let usage = http::HeaderValue::from_static("api-usage=25/15000");
    answer.headers_mut().insert("Sforce-Limit-Info", usage);
    Ok(answer)
}

/// The answer of `status` with the JSON `body`.
fn json_answer(status: u16, body: &Value) -> Result<HttpResponse, BoxError> {
    Ok(http::Response::builder()
        .status(status)
        .header("Content-Type", "application/json;charset=UTF-8")
        .body(Bytes::from(body.to_string()))?)
}

/// The job of the org in `state`, as the answer to its creation states it.
fn job(state: &str) -> Value {
    json!({
        "id": JOB,
        "operation": "query",
        "object": "PermissionSetAssignment",
        "createdById": "005000000000001AAA",
        "createdDate": "2024-05-01T12:34:56.000+0000",
        "systemModstamp": "2024-05-01T12:34:56.000+0000",
        "state": state,
        "concurrencyMode": "Parallel",
        "contentType": "CSV",
        "apiVersion": 68.0,
        "lineEnding": "LF",
        "columnDelimiter": "COMMA",
    })
}

/// The ID of the assignment at `place`, the first at 0.
fn id_at(place: usize) -> String {
    let id: RecordId = format!("0Pa{place:012}")
        .parse()
        .expect("15 letters and digits are a record ID");
    id.as_str().to_owned()
}

/// The IDs of the first `count` assignments.
fn first_ids(count: usize) -> Vec<String> {
    (0..count).map(id_at).collect()
}

/// `ids` in the order of the assignments, for a read whose order is that of a job.
fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// The read of every assignment, by a job from `threshold` records on.
fn read_from(threshold: u64, uncounted: UncountedWay) -> ReadByCount<Assignment> {
    ReadByCount::new(Query::new(), uncounted).job_threshold(JobThreshold::new(threshold))
}

/// The IDs of the records `read` gives.
async fn ids(org: &Org, read: ReadByCount<Assignment>) -> Result<Vec<String>, BoxError> {
    let records: Vec<Assignment> = org.client().read_by_count(read).try_collect().await?;
    Ok(records
        .iter()
        .map(|record| record.id.as_str().to_owned())
        .collect())
}

#[tokio::test(start_paused = true)]
async fn the_number_of_records_decides_the_way_they_are_read() -> TestResult {
    let one_page = Org::with(2);
    let read = read_from(1, UncountedWay::Job);
    assert_eq!(ids(&one_page, read).await?, first_ids(2));
    assert_eq!(one_page.ways(), [RequestWay::Alone]);

    let under = Org::with(7);
    let read = read_from(8, UncountedWay::Job);
    assert_eq!(ids(&under, read).await?, first_ids(7));
    assert_eq!(
        under.ways(),
        [RequestWay::Alone, RequestWay::CompositeRequest]
    );

    let at = Org::with(7);
    let read = read_from(7, UncountedWay::Pages);
    assert_eq!(sorted(ids(&at, read).await?), first_ids(7));
    assert_eq!(at.creations(), 1);
    assert!(!at.ways().contains(&RequestWay::CompositeRequest));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn records_the_org_does_not_count_are_read_the_way_the_user_stated() -> TestResult {
    for (stated, creations) in [(UncountedWay::Pages, 0), (UncountedWay::Job, 1)] {
        let org = Org {
            states_number: false,
            ..Org::with(7)
        };
        let read = ReadByCount::new(Query::new(), stated);
        assert_eq!(sorted(ids(&org, read).await?), first_ids(7), "{stated:?}");
        assert_eq!(org.creations(), creations, "{stated:?}");
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_job_that_gives_no_record_returns_the_read_to_pages() -> TestResult {
    let made = Some(QueryJobId::try_from(JOB.parse::<RecordId>()?)?);
    for (jobs, job) in [
        (Jobs::Refused, None),
        (Jobs::Lost, None),
        (Jobs::Unfinished, made),
    ] {
        let org = Org {
            jobs,
            ..Org::with(7)
        };
        let mut steps = org.client().read_steps(read_from(7, UncountedWay::Job));

        let mut given = Vec::new();
        let mut failures: Vec<JobFailure> = Vec::new();
        while let Some(step) = steps.try_next().await? {
            match step {
                ReadStep::Record(record) => given.push(record.id.as_str().to_owned()),
                ReadStep::ReturnToPages(failure) => {
                    assert!(given.is_empty(), "{jobs:?}");
                    failures.push(failure);
                }
                _ => {}
            }
        }

        assert_eq!(given, first_ids(7), "{jobs:?}");
        assert_eq!(org.creations(), 1, "{jobs:?}");
        let [failure] = failures.as_slice() else {
            return Err(format!("one failure for {jobs:?}: {failures:?}").into());
        };
        assert_eq!(failure.job(), job, "{jobs:?}");
        match (jobs, failure) {
            (Jobs::Refused, JobFailure::NotCreated { error }) => {
                let answer = error.api_errors().ok_or("the org's errors")?;
                assert_eq!(answer.status, 400);
                assert_eq!(answer.errors[0].code.as_str(), "API_ERROR");
            }
            (Jobs::Lost, JobFailure::CreationUnknown { .. })
            | (Jobs::Unfinished, JobFailure::WaitEnded { .. }) => {}
            _ => return Err(format!("another failure for {jobs:?}: {failure:?}").into()),
        }
        // The first page is not asked for again, and those after it share one request.
        let mut of_pages = org.ways();
        of_pages.retain(|way| *way != RequestWay::QueryJob);
        assert_eq!(
            of_pages,
            [RequestWay::Alone, RequestWay::CompositeRequest],
            "{jobs:?}"
        );
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_job_that_counts_fewer_records_than_the_org_returns_the_read_to_pages() -> TestResult {
    let org = Org {
        jobs: Jobs::Short,
        ..Org::with(7)
    };
    let mut records = org.client().read_by_count(read_from(7, UncountedWay::Job));

    let read: Vec<Assignment> = (&mut records).try_collect().await?;

    // A job of this org gives its records from the last to the first; pages give them in order.
    let given: Vec<_> = read.iter().map(|record| record.id.as_str()).collect();
    assert_eq!(given, first_ids(7));
    let Some(&JobFailure::FewerRecordsThanCounted {
        job,
        counted,
        processed,
    }) = records.job_failure()
    else {
        return Err(format!("another failure: {:?}", records.job_failure()).into());
    };
    assert_eq!(job.to_string(), JOB);
    assert_eq!((counted, processed), (7, 6));
    assert_eq!(org.creations(), 1);
    let requests = org.requests.lock().expect("no test panicked");
    assert!(!requests
        .iter()
        .any(|request| request.uri().path().ends_with("/results")));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_way_each_request_of_a_read_travelled_is_told() -> TestResult {
    for (jobs, threshold) in [
        (Jobs::Completed, 7),
        (Jobs::Completed, 8),
        (Jobs::Refused, 7),
    ] {
        let org = Org {
            jobs,
            ..Org::with(7)
        };
        let steps: Vec<_> = org
            .client()
            .read_steps(read_from(threshold, UncountedWay::Job))
            .try_collect()
            .await?;

        let told: Vec<_> = steps
            .iter()
            .filter_map(|step| match step {
                ReadStep::Request(request) => Some(request.way),
                _ => None,
            })
            .collect();
        assert_eq!(told, org.ways(), "{jobs:?} from {threshold}");
        let Some(ReadStep::Request(first)) = steps.first() else {
            return Err("the first step is the request of the first page".into());
        };
        let usage = first.api_usage.ok_or("the usage the answer states")?;
        assert_eq!((usage.used, usage.limit), (25, 15_000));

        let mut records = org
            .client()
            .read_by_count(read_from(threshold, UncountedWay::Job));
        while records.try_next().await?.is_some() {}
        let kept: Vec<_> = records.requests().iter().map(|sent| sent.way).collect();
        assert_eq!(kept, told, "{jobs:?} from {threshold}");
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_job_of_a_read_that_ends_with_an_error_is_still_stated() -> TestResult {
    let org = Org {
        jobs: Jobs::Unfinished,
        refused_from: Some(4),
        ..Org::with(7)
    };
    let mut records = org
        .client()
        .read_by_count(read_from(7, UncountedWay::Pages));

    let read: Result<Vec<_>, _> = (&mut records).try_collect().await;

    assert!(read.is_err());
    let job = records.job().ok_or("the job left in the org")?.id;
    let failure = records.job_failure().ok_or("the failure of the job")?;
    assert_eq!(failure.job(), Some(job));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_page_size_of_a_query_is_not_that_of_the_results_of_its_job() -> TestResult {
    let org = Org::with(7);
    let read =
        |query| ReadByCount::new(query, UncountedWay::Job).job_threshold(JobThreshold::new(1));
    let query = Query::<Assignment>::new().page_size(NonZeroU32::new(200).ok_or("not zero")?);

    let of_org: Vec<_> = org
        .client()
        .read_by_count(read(query.clone()))
        .try_collect()
        .await?;
    let results = NonZeroU32::new(100_000).ok_or("not zero")?;
    let of_client: Vec<_> = org
        .client()
        .with_page_size(results)
        .read_by_count(read(query))
        .try_collect()
        .await?;

    assert_eq!(of_org, of_client);
    let requests = org.requests.lock().expect("no test panicked");
    let asked: Vec<_> = requests
        .iter()
        .filter(|request| request.uri().path().ends_with("/results"))
        .map(|request| request.uri().query())
        .collect();
    assert_eq!(asked, [None, Some("maxRecords=100000")]);
    assert_eq!(
        requests[0].headers()["Sforce-Query-Options"],
        "batchSize=200"
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_number_of_records_is_stated_before_the_job_and_the_records() -> TestResult {
    // A job reads the records from 7 on, and pages those under 8.
    for (states_number, threshold, stated) in
        [(true, 7, Some(7)), (true, 8, Some(7)), (false, 7, None)]
    {
        let org = Org {
            states_number,
            ..Org::with(7)
        };
        let read = || read_from(threshold, UncountedWay::Job);

        let mut records = org.client().read_by_count(read());
        records.try_next().await?.ok_or("a first record")?;
        assert_eq!(records.total_size(), stated, "from {threshold}");

        let mut steps = org.client().read_steps(read());
        let mut before = None;
        while let Some(step) = steps.try_next().await? {
            match step {
                ReadStep::TotalSize(records) => before = Some(records),
                ReadStep::Job(_) | ReadStep::Record(_) => break,
                _ => {}
            }
        }
        assert_eq!(before, stated, "from {threshold}");
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_read_by_count_gives_the_records_of_a_tooling_object() -> TestResult {
    let org = Org::with(0);
    let read = ReadByCount::new(Query::<ClassName>::new(), UncountedWay::Job);
    let mut records = org.client().read_by_count(read);

    let classes: Vec<_> = (&mut records).try_collect().await?;

    assert_eq!(
        classes,
        [ClassName {
            name: Some("Example".to_owned()),
        }]
    );
    assert_eq!(records.total_size(), Some(1));
    assert_eq!(org.ways(), [RequestWay::Alone]);
    Ok(())
}
