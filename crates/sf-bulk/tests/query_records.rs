//! The records of a typed query read by one query job, against an org whose answers have the
//! structure real orgs gave.

use std::collections::VecDeque;
use std::io::Write;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use busbar_sf_bulk::{BulkApiClient, Error, ErrorKind, JobState, QueryJobId};
use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, HttpResponse, ResponseBody, RetryConfig, SalesforceClient,
    SfHttpClient, API_VERSION,
};
use busbar_sf_rest::{Query, QueryField, RecordWithParent};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::permission_set_assignment::{
    references, PermissionSetAssignment, PermissionSetAssignmentField,
};
use busbar_sf_types::sobjects::user::{User, UserField, UserUserTypeValue};
use busbar_sf_types::sobjects::{DateTime, Picklist, Record, SObjectDescriptor};
use bytes::Bytes;
use futures::channel::mpsc;
use futures::{stream, StreamExt, TryStreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::Instant;

type TestResult = Result<(), BoxError>;

/// Three fields of an assignment, as a crate that depends on this one declares them.
#[derive(Debug, PartialEq, Deserialize)]
struct Assignment {
    /// `Id`.
    #[serde(rename = "Id")]
    id: RecordId,
    /// `AssigneeId`.
    #[serde(rename = "AssigneeId")]
    assignee: RecordId,
    /// `ExpirationDate`.
    #[serde(rename = "ExpirationDate")]
    expires: Option<DateTime>,
}

impl Record for Assignment {
    const DESCRIPTOR: &'static SObjectDescriptor = PermissionSetAssignment::DESCRIPTOR;
    type Field = PermissionSetAssignmentField;
    const FIELDS: &'static [PermissionSetAssignmentField] = &[
        PermissionSetAssignmentField::Id,
        PermissionSetAssignmentField::AssigneeId,
        PermissionSetAssignmentField::ExpirationDate,
    ];
}

/// The sign-in facts of a user: one field of each type.
#[derive(Debug, PartialEq, Deserialize)]
struct SignIn {
    /// `Id`.
    #[serde(rename = "Id")]
    id: RecordId,
    /// `Name`.
    #[serde(rename = "Name")]
    name: Option<String>,
    /// `IsActive`.
    #[serde(rename = "IsActive")]
    is_active: Option<bool>,
    /// `UserType`.
    #[serde(rename = "UserType")]
    user_type: Option<Picklist<UserUserTypeValue>>,
    /// `NumberOfFailedLogins`.
    #[serde(rename = "NumberOfFailedLogins")]
    failed: Option<i32>,
    /// `LastLoginDate`.
    #[serde(rename = "LastLoginDate")]
    last: Option<DateTime>,
}

impl Record for SignIn {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[
        UserField::Id,
        UserField::Name,
        UserField::IsActive,
        UserField::UserType,
        UserField::NumberOfFailedLogins,
        UserField::LastLoginDate,
    ];
}

/// The name of a user, and whether the user is active.
#[derive(Debug, PartialEq, Deserialize)]
struct UserName {
    /// `Username`.
    #[serde(rename = "Username")]
    username: Option<String>,
    /// `IsActive`.
    #[serde(rename = "IsActive")]
    is_active: Option<bool>,
}

impl Record for UserName {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[UserField::Username, UserField::IsActive];
}

/// A request an [`Org`] received.
struct Received {
    /// The request.
    request: HttpRequest,
    /// The time it arrived.
    at: Instant,
}

/// An org that gives its answers in order, then loses the connection of every request, and keeps
/// each request it received.
#[derive(Clone, Default)]
struct Org {
    /// The answers left; `None` is a lost connection.
    answers: Arc<Mutex<VecDeque<Option<HttpResponse<ResponseBody>>>>>,
    /// The requests received, in order.
    received: Arc<Mutex<Vec<Received>>>,
}

impl Org {
    /// The org, with `answer` as its next answer.
    fn answering(self, answer: HttpResponse<ResponseBody>) -> Self {
        self.push(Some(answer))
    }

    /// The org, losing the connection of its next request.
    fn losing_connection(self) -> Self {
        self.push(None)
    }

    /// The org, creating the job and answering that it is complete.
    fn completing_job(self) -> Self {
        self.answering(created()).answering(job("JobComplete", 3))
    }

    fn push(self, answer: Option<HttpResponse<ResponseBody>>) -> Self {
        self.answers
            .lock()
            .expect("no test panicked")
            .push_back(answer);
        self
    }

    /// A client of the org that sends a request again up to three times.
    fn client(&self) -> BulkApiClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            org.received
                .lock()
                .expect("no test panicked")
                .push(Received {
                    request,
                    at: Instant::now(),
                });
            let answer = org.answers.lock().expect("no test panicked").pop_front();
            async move {
                answer
                    .flatten()
                    .ok_or_else(|| BoxError::from("connection lost"))
            }
        });
        let config = ClientConfig::builder()
            .with_retry(RetryConfig::default().with_max_attempts(3))
            .build();
        BulkApiClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            SfHttpClient::with_service(service, config),
        ))
    }

    /// The method and the path below `jobs/query` of each request received, in order.
    fn requests(&self) -> Vec<String> {
        let root = format!("/services/data/v{API_VERSION}/jobs/query");
        let received = self.received.lock().expect("no test panicked");
        received
            .iter()
            .map(|Received { request, .. }| {
                let path = request.uri().path();
                let path = path.strip_prefix(&root).unwrap_or(path);
                format!("{} {path}", request.method())
            })
            .collect()
    }

    /// The JSON body of the first request received.
    fn creation(&self) -> Value {
        let received = self.received.lock().expect("no test panicked");
        serde_json::from_slice(received[0].request.body()).expect("a creation has a JSON body")
    }

    /// The parameters of each request for a page of results, in order.
    fn page_parameters(&self) -> Vec<Vec<(String, String)>> {
        let received = self.received.lock().expect("no test panicked");
        received
            .iter()
            .filter(|received| received.request.uri().path().ends_with("/results"))
            .map(|received| {
                let query = received.request.uri().query().unwrap_or_default();
                url::form_urlencoded::parse(query.as_bytes())
                    .into_owned()
                    .collect()
            })
            .collect()
    }
}

const JOB: &str = "750000000000001AAA";
const FIRST: &str = "0Pa000000000001CAA";
const SECOND: &str = "0Pa000000000002CAA";
const THIRD: &str = "0Pa000000000003CAA";
const USER: &str = "005000000000001AAA";
const LOCATOR: &str = "ExampleLocatorOfThirtyTwoLetters";

/// The ID of the job of every [`Org`].
fn job_id() -> Result<QueryJobId, BoxError> {
    Ok(QueryJobId::try_from(JOB.parse::<RecordId>()?)?)
}

/// An answer of `status` with the JSON `body`.
fn json_answer(status: u16, body: &Value) -> HttpResponse<ResponseBody> {
    http::Response::builder()
        .status(status)
        .header("Content-Type", "application/json;charset=UTF-8")
        .body(Bytes::from(body.to_string()).into())
        .expect("a status, a header and a body make a response")
}

/// The answer to a creation the org accepted.
fn created() -> HttpResponse<ResponseBody> {
    json_answer(
        200,
        &json!({
            "id": JOB,
            "operation": "query",
            "object": "PermissionSetAssignment",
            "createdById": USER,
            "createdDate": "2024-05-01T12:34:56.000+0000",
            "systemModstamp": "2024-05-01T12:34:56.000+0000",
            "state": "UploadComplete",
            "concurrencyMode": "Parallel",
            "contentType": "CSV",
            "apiVersion": 68.0,
            "lineEnding": "LF",
            "columnDelimiter": "COMMA",
        }),
    )
}

/// The answer to a read of the state of a job in `state` that has processed `records` records.
fn job(state: &str, records: u64) -> HttpResponse<ResponseBody> {
    json_answer(
        200,
        &json!({
            "id": JOB,
            "operation": "query",
            "object": "PermissionSetAssignment",
            "createdById": USER,
            "createdDate": "2024-05-01T12:34:56.000+0000",
            "systemModstamp": "2024-05-01T12:34:57.000+0000",
            "state": state,
            "concurrencyMode": "Parallel",
            "contentType": "CSV",
            "apiVersion": 68.0,
            "jobType": "V2Query",
            "lineEnding": "LF",
            "columnDelimiter": "COMMA",
            "numberRecordsProcessed": records,
            "retries": 0,
            "totalProcessingTime": 120,
            "isPkChunkingSupported": false,
        }),
    )
}

/// The answer with the page of results `body`, of `records` records, before the page at `next`.
fn page(
    records: u64,
    next: Option<&str>,
    body: impl Into<ResponseBody>,
) -> HttpResponse<ResponseBody> {
    http::Response::builder()
        .status(200)
        .header("Content-Type", "text/csv")
        .header("Sforce-NumberOfRecords", records)
        .header("Sforce-Locator", next.unwrap_or("null"))
        .body(body.into())
        .expect("a status, three headers and a body make a response")
}

/// The header line of the results of a query of [`Assignment`].
const ASSIGNMENT_HEADER: &str = "\"Id\",\"AssigneeId\",\"ExpirationDate\"\n";

/// The line of the assignment `id`, which has no expiration date.
fn assignment_line(id: &str) -> String {
    format!("\"{id}\",\"{USER}\",\"\"\n")
}

/// The results that hold the assignments `ids`.
fn assignments(ids: &[&str]) -> Bytes {
    let lines: String = ids.iter().map(|id| assignment_line(id)).collect();
    Bytes::from(format!("{ASSIGNMENT_HEADER}{lines}"))
}

/// The ID of each of `records`.
fn ids(records: &[Assignment]) -> Vec<&str> {
    records.iter().map(|record| record.id.as_str()).collect()
}

/// The kind of the error `result` ends with.
fn kind_of<T>(result: Result<T, Error>) -> Result<ErrorKind, BoxError> {
    match result {
        Ok(_) => Err("the read did not fail".into()),
        Err(error) => Ok(error.kind),
    }
}

#[tokio::test(start_paused = true)]
async fn one_job_reads_the_records_of_a_query() -> TestResult {
    let org = Org::default()
        .answering(created())
        .answering(job("InProgress", 0))
        .answering(job("JobComplete", 2))
        .answering(page(2, None, assignments(&[FIRST, SECOND])));
    let query =
        Query::<Assignment>::new().matching(PermissionSetAssignmentField::IsActive.equals(true))?;

    let records: Vec<Assignment> = org.client().query_records(query).try_collect().await?;

    assert_eq!(
        records[0],
        Assignment {
            id: FIRST.parse()?,
            assignee: USER.parse()?,
            expires: None,
        }
    );
    assert_eq!(ids(&records), [FIRST, SECOND]);
    let creation = org.creation();
    assert_eq!(creation["operation"], "query");
    assert_eq!(
        creation["query"],
        "SELECT Id, AssigneeId, ExpirationDate FROM PermissionSetAssignment WHERE IsActive = true"
    );
    assert_eq!(
        org.requests(),
        [
            "POST ".to_owned(),
            format!("GET /{JOB}"),
            format!("GET /{JOB}"),
            format!("GET /{JOB}/results"),
        ]
    );

    // No org's answer to a job of deleted records is recorded, so the org here gives none.
    let org = Org::default();
    let query = Query::<Assignment>::new().including_deleted();
    let read: Result<Vec<_>, _> = org.client().query_records(query).try_collect().await;
    assert!(read.is_err());
    assert_eq!(org.creation()["operation"], "queryAll");
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn records_arrive_before_the_page_that_holds_them_is_complete() -> TestResult {
    let (chunks, body) = mpsc::unbounded();
    let second = assignment_line(SECOND);
    let (start, rest) = second.split_at(10);
    let body = ResponseBody::from_stream(body.map(Ok::<Bytes, BoxError>));
    let mut first_page = page(2, Some(LOCATOR), body);
    first_page.headers_mut().insert(
        http::header::CONTENT_ENCODING,
        http::HeaderValue::from_static("gzip"),
    );
    let org = Org::default()
        .completing_job()
        .answering(first_page)
        .answering(page(1, None, assignments(&[THIRD])));
    let two = NonZeroU32::new(2).ok_or("two is not zero")?;
    let mut records = org
        .client()
        .with_page_size(two)
        .query_records(Query::<Assignment>::new());

    // An org sends a page as gzip in chunks.
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let line = assignment_line(FIRST);
    gzip.write_all(format!("{ASSIGNMENT_HEADER}{line}{start}").as_bytes())?;
    gzip.flush()?;
    chunks.unbounded_send(Bytes::from(std::mem::take(gzip.get_mut())))?;
    let first = records.try_next().await?.ok_or("a first record")?;
    assert_eq!(first.id.as_str(), FIRST);

    gzip.write_all(rest.as_bytes())?;
    chunks.unbounded_send(Bytes::from(gzip.finish()?))?;
    drop(chunks);
    let others: Vec<Assignment> = records.try_collect().await?;
    assert_eq!(ids(&others), [SECOND, THIRD]);

    let size = ("maxRecords".to_owned(), "2".to_owned());
    let [first, second] = <[_; 2]>::try_from(org.page_parameters())
        .map_err(|pages| format!("two pages were asked for: {pages:?}"))?;
    assert_eq!(first.as_slice(), std::slice::from_ref(&size));
    assert_eq!(second.len(), 2);
    assert!(second.contains(&size));
    assert!(second.contains(&("locator".to_owned(), LOCATOR.to_owned())));
    let received = org.received.lock().expect("no test panicked");
    let results = &received.last().ok_or("a request")?.request;
    assert_eq!(results.headers()["Accept"], "text/csv");
    assert_eq!(results.headers()["Accept-Encoding"], "gzip");
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_page_size_of_a_query_goes_before_that_of_the_client() -> TestResult {
    let org = Org::default()
        .completing_job()
        .answering(page(1, None, assignments(&[FIRST])));
    let client = org
        .client()
        .with_page_size(NonZeroU32::new(50_000).ok_or("not zero")?);

    let query = Query::<Assignment>::new().page_size(NonZeroU32::new(200).ok_or("not zero")?);
    let _: Vec<Assignment> = client.query_records(query).try_collect().await?;

    let size = ("maxRecords".to_owned(), "200".to_owned());
    assert_eq!(org.page_parameters(), [[size]]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn values_are_read_as_the_types_of_their_fields() -> TestResult {
    let results = format!(
        "\"Id\",\"Name\",\"IsActive\",\"UserType\",\"NumberOfFailedLogins\",\"LastLoginDate\"\n\
         \"{USER}\",\"Example, Ada\",\"true\",\"Standard\",\"3\",\"2024-05-01T12:34:56.000Z\"\n\
         \"005000000000002AAA\",\"\",\"false\",\"ExampleType\",\"\",\"\"\n"
    );
    let org = Org::default()
        .completing_job()
        .answering(page(2, None, Bytes::from(results)));
    let records: Vec<SignIn> = org
        .client()
        .query_records(Query::<SignIn>::new())
        .try_collect()
        .await?;
    assert_eq!(
        records,
        [
            SignIn {
                id: USER.parse()?,
                name: Some("Example, Ada".to_owned()),
                is_active: Some(true),
                user_type: Some(Picklist::Listed(UserUserTypeValue::Standard)),
                failed: Some(3),
                // The text of the same instant in a JSON answer.
                last: Some("2024-05-01T12:34:56.000+0000".parse()?),
            },
            SignIn {
                id: "005000000000002AAA".parse()?,
                name: None,
                is_active: Some(false),
                user_type: Some(Picklist::from_wire("ExampleType")),
                failed: None,
                last: None,
            },
        ]
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_parent_is_read_from_its_columns_and_is_absent_when_they_are_empty() -> TestResult {
    type NamedAssignment = RecordWithParent<Assignment, references::Assignee, UserName>;

    // An org leaves empty the columns of a parent the user who asks cannot read.
    let results = format!(
        "\"Id\",\"AssigneeId\",\"ExpirationDate\",\"Assignee.Username\",\"Assignee.IsActive\"\n\
         \"{FIRST}\",\"{USER}\",\"\",\"ada@example.com\",\"true\"\n\
         \"{SECOND}\",\"{USER}\",\"\",\"\",\"\"\n"
    );
    let org = Org::default()
        .completing_job()
        .answering(page(2, None, Bytes::from(results)));

    let records: Vec<NamedAssignment> = org
        .client()
        .query_records(Query::<NamedAssignment>::new())
        .try_collect()
        .await?;

    let [read, withheld] = records.as_slice() else {
        return Err("two records were answered".into());
    };
    assert_eq!(read.record.id.as_str(), FIRST);
    assert_eq!(
        read.parent_of(references::Assignee),
        Some(&UserName {
            username: Some("ada@example.com".to_owned()),
            is_active: Some(true),
        })
    );
    assert_eq!(withheld.record.assignee, USER.parse()?);
    assert_eq!(withheld.parent_of(references::Assignee), None);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_wait_that_ends_leaves_the_job_and_names_it() -> TestResult {
    let interval = Duration::from_secs(20);
    let longest = Duration::from_secs(100);
    // No org has answered a state that is not listed; this one is invented.
    let mut org = Org::default().answering(created());
    for _ in 0..200 {
        org = org.answering(job("ExampleState", 0));
    }
    let client = org
        .client()
        .with_poll_interval(interval)
        .with_max_wait(longest);
    let mut records = client.query_records(Query::<Assignment>::new());

    let ErrorKind::JobWaitEnded {
        job,
        state,
        max_wait,
    } = kind_of(records.try_next().await)?
    else {
        return Err("the wait ended".into());
    };
    assert_eq!(job, job_id()?);
    assert_eq!(state.listed(), None);
    assert_eq!(state.as_str(), "ExampleState");
    assert_eq!(max_wait, longest);
    assert!(records.try_next().await?.is_none());

    let received = org.received.lock().expect("no test panicked");
    let longest_pause = received
        .windows(2)
        .map(|pair| pair[1].at - pair[0].at)
        .max()
        .ok_or("the state was read")?;
    assert_eq!(longest_pause.as_secs(), interval.as_secs());
    let creation = received.first().ok_or("a creation")?;
    let last_read = received.last().ok_or("a read of the state")?;
    assert!(last_read.at - creation.at <= longest);
    assert!(received
        .iter()
        .skip(1)
        .all(|received| received.request.method() == http::Method::GET));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_refused_job_gives_the_errors_of_the_org() -> TestResult {
    let org = Org::default().answering(json_answer(
        400,
        &json!([{
            "errorCode": "API_ERROR",
            "message": "Aggregate Relationships not supported in Bulk Query",
        }]),
    ));
    let mut records = org.client().query_records(Query::<Assignment>::new());

    let error = records
        .try_next()
        .await
        .expect_err("the org refused the job");

    let answer = error.api_errors().ok_or("the org's errors")?;
    assert_eq!(answer.status, 400);
    let [refusal] = answer.errors.as_slice() else {
        panic!("one error: {answer:?}");
    };
    assert_eq!(refusal.code.as_str(), "API_ERROR");
    assert_eq!(
        refusal.message,
        "Aggregate Relationships not supported in Bulk Query"
    );
    assert!(matches!(error.kind, ErrorKind::Client(_)), "{error:?}");
    assert!(records.try_next().await?.is_none());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_job_that_ends_without_results_gives_its_id_and_state() -> TestResult {
    for (answered, ended) in [("Failed", JobState::Failed), ("Aborted", JobState::Aborted)] {
        let org = Org::default()
            .answering(created())
            .answering(job(answered, 0));
        let mut records = org.client().query_records(Query::<Assignment>::new());

        let ErrorKind::JobNotCompleted { job, state, .. } = kind_of(records.try_next().await)?
        else {
            return Err("the job did not complete".into());
        };

        assert_eq!(job, job_id()?);
        assert_eq!(state, ended);
        assert!(records.try_next().await?.is_none());
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_creation_without_a_clear_answer_is_sent_once() -> TestResult {
    // An org that is asked a second time creates a second job.
    let org = Org::default().losing_connection().answering(created());
    let mut records = org.client().query_records(Query::<Assignment>::new());

    let kind = kind_of(records.try_next().await)?;

    assert!(matches!(kind, ErrorKind::JobCreationUnknown), "{kind:?}");
    assert!(records.job().is_none());
    assert_eq!(org.requests(), ["POST "]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_after_the_creation_loses_and_repeats_no_record() -> TestResult {
    let whole = assignments(&[FIRST, SECOND]);
    let inside_second_line = whole.len() - assignment_line(SECOND).len() / 2;
    let cut = stream::iter([
        Ok(whole.slice(..inside_second_line)),
        Err(BoxError::from("connection lost")),
    ]);
    let org = Org::default()
        .answering(created())
        .losing_connection()
        .answering(job("JobComplete", 2))
        .losing_connection()
        .answering(page(2, None, ResponseBody::from_stream(cut)))
        .answering(page(2, None, whole));

    let mut read = org.client().query_records(Query::<Assignment>::new());
    let records: Vec<Assignment> = (&mut read).try_collect().await?;

    assert_eq!(ids(&records), [FIRST, SECOND]);
    // The creation, the state, the page and the page asked for again.
    let sends: Vec<u32> = read
        .requests()
        .iter()
        .map(|request| request.sends)
        .collect();
    assert_eq!(sends, [1, 2, 2, 1]);
    Ok(())
}

#[tokio::test]
async fn a_job_is_deleted_by_its_id() -> TestResult {
    let deleted = http::Response::builder()
        .status(204)
        .body(ResponseBody::from(Bytes::new()))?;
    let org = Org::default().answering(deleted);

    org.client().delete_query(job_id()?).await?;

    assert_eq!(org.requests(), [format!("DELETE /{JOB}")]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_api_usage_of_every_request_of_a_job_is_given() -> TestResult {
    let mut answers = [
        created(),
        job("JobComplete", 2),
        page(1, Some(LOCATOR), assignments(&[FIRST])),
        page(1, None, assignments(&[SECOND])),
    ];
    // The header is recorded on answers to queries; on the answers of a job it is assumed.
    for (answer, used) in answers.iter_mut().zip(["25", "26", "27"]) {
        let usage = http::HeaderValue::from_str(&format!("api-usage={used}/15000"))?;
        answer.headers_mut().insert("Sforce-Limit-Info", usage);
    }
    let org = answers.into_iter().fold(Org::default(), Org::answering);
    let mut records = org.client().query_records(Query::<Assignment>::new());

    while records.try_next().await?.is_some() {}

    let used: Vec<Option<u64>> = records
        .requests()
        .iter()
        .map(|request| request.api_usage.map(|usage| usage.used))
        .collect();
    assert_eq!(used, [Some(25), Some(26), Some(27), None]);
    Ok(())
}
