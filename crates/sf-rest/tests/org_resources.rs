//! The limits, the resources, the records of given IDs and a binary field, against an org whose
//! answers have the structure real orgs gave.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use busbar_sf_client::{BoxError, HttpRequest, HttpResponse, SalesforceClient, SfHttpClient};
use busbar_sf_rest::{
    ApiUsage, BinaryField, ClientConfig, ClientErrorKind, LimitName, RecordField, RequestWay,
    ResourceName, ResponseBody, SalesforceRestClient, SentRequest, StatusCode,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::user::{User, UserField};
use busbar_sf_types::sobjects::{
    FieldType, Record, SObjectApi, SObjectDescriptor, SObjectFieldDescriptor,
};
use bytes::Bytes;
use futures::{stream, StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

type TestResult = Result<(), BoxError>;

/// The name of a user, as a crate that depends on this one declares it.
#[derive(Debug, PartialEq, Deserialize)]
struct UserName {
    /// `Username`.
    #[serde(rename = "Username")]
    username: Option<String>,
}

impl Record for UserName {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[UserField::Username];
}

/// The facts of `EventLogFile` a read of its binary field needs.
static EVENT_LOG_FILE: SObjectDescriptor = SObjectDescriptor::new(
    "EventLogFile",
    "EventLogFile",
    "tests",
    "tests",
    SObjectApi::Rest,
)
.with_fields(&[SObjectFieldDescriptor::new(
    "LogFile",
    "log_file",
    FieldType::Base64,
    "xsd:base64Binary",
)]);

/// A record of `EventLogFile`, as a crate that depends on this one declares it.
#[derive(Debug, Deserialize)]
struct EventLogFile {}

/// The fields of `EventLogFile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum EventLogFileField {
    /// `LogFile`.
    LogFile,
}

impl Record for EventLogFile {
    const DESCRIPTOR: &'static SObjectDescriptor = &EVENT_LOG_FILE;
    type Field = EventLogFileField;
    const FIELDS: &'static [EventLogFileField] = &[];
}

impl RecordField for EventLogFileField {
    type Record = EventLogFile;
    const ALL: &'static [Self] = &[Self::LogFile];

    fn descriptor(self) -> &'static SObjectFieldDescriptor {
        &EVENT_LOG_FILE.fields[0]
    }
}

/// `EventLogFile.LogFile`.
struct LogFile;

impl BinaryField for LogFile {
    type Record = EventLogFile;
    const API_NAME: &'static str = "LogFile";
}

/// The requests an org received, in order.
type Received = Arc<Mutex<Vec<HttpRequest>>>;

/// A client of an org that gives each request the answer `answer` makes, with the requests it
/// received.
fn org<A>(answer: A) -> (SalesforceRestClient, Received)
where
    A: Fn(&HttpRequest) -> HttpResponse<ResponseBody> + Clone + Send + Sync + 'static,
{
    org_with_faults(move |request| Ok(answer(request)))
}

/// [`org`], over a connection that fails each request `answer` makes an error for.
fn org_with_faults<A>(answer: A) -> (SalesforceRestClient, Received)
where
    A: Fn(&HttpRequest) -> Result<HttpResponse<ResponseBody>, BoxError>
        + Clone
        + Send
        + Sync
        + 'static,
{
    let received = Received::default();
    let requests = Arc::clone(&received);
    let service = tower::service_fn(move |request: HttpRequest| {
        let response = answer(&request);
        requests.lock().expect("no test panicked").push(request);
        async move { response }
    });
    let config = ClientConfig::builder()
        .with_body_idle_timeout(IDLE_LIMIT)
        .without_retry()
        .build();
    let client = SalesforceRestClient::from_client(SalesforceClient::with_http_client(
        "https://example.my.salesforce.com",
        SfHttpClient::with_service(service, config),
    ));
    (client, received)
}

/// The longest silence of a body the client waits for.
const IDLE_LIMIT: Duration = Duration::from_secs(20);

/// An answer of an org with `body`.
fn answer(status: u16, body: impl Into<ResponseBody>) -> HttpResponse<ResponseBody> {
    http::Response::builder()
        .status(status)
        .header("Content-Type", "application/json;charset=UTF-8")
        .header("Sforce-Limit-Info", "api-usage=25/15000")
        .body(body.into())
        .expect("a status, two headers and a body make a response")
}

/// An answer of an org with the JSON `body`.
fn json_answer(status: u16, body: &Value) -> HttpResponse<ResponseBody> {
    answer(status, Bytes::from(body.to_string()))
}

/// The request each answer of [`org`] is of.
fn sent_once() -> SentRequest {
    let usage = ApiUsage {
        used: 25,
        limit: 15_000,
    };
    SentRequest::new(RequestWay::Alone, 1, Some(usage))
}

/// The method and the path of each request `received` holds.
fn addresses(received: &Received) -> Vec<String> {
    let requests = received.lock().expect("no test panicked");
    requests
        .iter()
        .map(|request| format!("{} {}", request.method(), request.uri().path()))
        .collect()
}

/// The JSON body of `request`.
fn body_of(request: &HttpRequest) -> Value {
    serde_json::from_slice(request.body()).expect("the request has a JSON body")
}

/// The invented user of the number `number`.
fn user(number: usize) -> RecordId {
    format!("005{number:012}")
        .parse()
        .expect("15 letters and digits are an ID")
}

/// An answer to a retrieve of users: null for `absent` and a record for each other ID asked.
fn users_but(absent: RecordId, request: &HttpRequest) -> HttpResponse<ResponseBody> {
    let body = body_of(request);
    let asked = body["ids"].as_array().expect("a retrieve has its IDs");
    let answered: Vec<Value> = asked
        .iter()
        .map(|id| {
            let id = id.as_str().expect("an ID is text");
            if id == absent.as_str() {
                return Value::Null;
            }
            json!({
                "attributes": {
                    "type": "User",
                    "url": format!("/services/data/v68.0/sobjects/User/{id}"),
                },
                "Username": format!("{id}@example.com"),
            })
        })
        .collect();
    json_answer(200, &Value::from(answered))
}

#[tokio::test]
async fn every_limit_an_org_sends_is_read_by_its_name() -> TestResult {
    let sent = json!({
        "DailyApiRequests": {"Max": 15_000, "Remaining": 14_212},
        "DailyAsyncApexExecutions": {"Max": 250_000, "Remaining": 250_000},
        "DataStorageMB": {"Max": 5, "Remaining": 0},
        "HourlyPublishedPlatformEvents": {"Max": 50_000, "Remaining": 49_998},
    });
    let body = sent.clone();
    let (client, received) = org(move |_| json_answer(200, &body));

    let replied = client.limits().await;

    assert_eq!(replied.request, sent_once());
    assert_eq!(addresses(&received), ["GET /services/data/v68.0/limits"]);
    let limits = replied.reply?;
    let requests = limits
        .get(&LimitName::new("DailyApiRequests"))
        .expect("the org sent the limit");
    assert_eq!((requests.max, requests.remaining), (15_000, 14_212));
    assert!(limits.get(&LimitName::new("DailyWorkflowEmails")).is_none());
    assert_eq!(serde_json::to_value(&limits)?, sent);
    Ok(())
}

#[tokio::test]
async fn the_rest_api_lists_its_resources_with_their_addresses() -> TestResult {
    let sent = json!({
        "sobjects": "/services/data/v68.0/sobjects",
        "query": "/services/data/v68.0/query",
        "limits": "/services/data/v68.0/limits",
        "tooling": "/services/data/v68.0/tooling",
    });
    let body = sent.clone();
    let (client, received) = org(move |_| json_answer(200, &body));

    let replied = client.resources().await;

    assert_eq!(replied.request, sent_once());
    assert_eq!(addresses(&received), ["GET /services/data/v68.0/"]);
    let resources = replied.reply?;
    let limits = resources
        .address(&ResourceName::new("limits"))
        .expect("the org lists the resource");
    assert_eq!(limits.as_str(), "/services/data/v68.0/limits");
    assert!(resources.address(&ResourceName::new("chatter")).is_none());
    assert_eq!(serde_json::to_value(&resources)?, sent);
    Ok(())
}

#[tokio::test]
async fn each_id_has_its_record_or_none_in_the_order_asked() -> TestResult {
    let (absent, first, last) = (user(2), user(3), user(1));
    let (client, received) = org(move |request| users_but(absent, request));

    let mut users = client.retrieve_records::<UserName>([first, absent, last]);
    let mut retrieved = Vec::new();
    while let Some(user) = users.try_next().await? {
        retrieved.push((user.id, user.record.and_then(|user| user.username)));
    }

    assert_eq!(
        retrieved,
        [
            (first, Some(format!("{first}@example.com"))),
            (absent, None),
            (last, Some(format!("{last}@example.com"))),
        ]
    );
    assert_eq!(users.requests(), [sent_once()]);
    assert_eq!(
        addresses(&received),
        ["POST /services/data/v68.0/composite/sobjects/User"]
    );
    let requests = received.lock().expect("no test panicked");
    let asked: Vec<Value> = requests.iter().map(body_of).collect();
    assert_eq!(
        asked,
        [json!({"ids": [first, absent, last], "fields": ["Username"]})]
    );
    Ok(())
}

#[tokio::test]
async fn more_than_two_thousand_ids_are_asked_for_in_several_requests() -> TestResult {
    let ids: Vec<RecordId> = (0..4_500).map(user).collect();
    let absent = user(2_000);
    let (client, received) = org(move |request| users_but(absent, request));

    let mut users = client.retrieve_records::<UserName>(ids.clone());
    let first = users
        .try_next()
        .await?
        .expect("the first ID has its record");
    assert_eq!(users.requests().len(), 1);
    let mut retrieved = vec![first.id];
    while let Some(user) = users.try_next().await? {
        assert_eq!(user.record.is_none(), user.id == absent, "{:?}", user.id);
        retrieved.push(user.id);
    }

    assert_eq!(retrieved, ids);
    assert_eq!(users.requests().len(), 3);
    let requests = received.lock().expect("no test panicked");
    let asked: Vec<Option<usize>> = requests
        .iter()
        .map(|request| body_of(request)["ids"].as_array().map(Vec::len))
        .collect();
    assert_eq!(asked, [Some(2_000), Some(2_000), Some(500)]);
    Ok(())
}

#[tokio::test]
async fn a_failed_retrieve_ends_the_stream_after_the_records_already_read() -> TestResult {
    let ids: Vec<RecordId> = (1..=4_500).map(user).collect();
    let first_of_second = ids[2_000];
    let (client, _) = org_with_faults(move |request| {
        if body_of(request)["ids"][0] == first_of_second.as_str() {
            return Err("the connection was reset".into());
        }
        Ok(users_but(user(0), request))
    });

    let mut users = client.retrieve_records::<UserName>(ids.clone());
    let mut retrieved = Vec::new();
    loop {
        match users.try_next().await {
            Ok(Some(user)) => retrieved.push(user.id),
            Ok(None) => panic!("the second request failed"),
            Err(_) => break,
        }
    }

    assert_eq!(retrieved, ids[..2_000]);
    assert!(users.try_next().await?.is_none());
    let sends: Vec<u32> = users
        .requests()
        .iter()
        .map(|request| request.sends)
        .collect();
    assert_eq!(sends, [1, 1]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn the_bytes_of_a_binary_field_are_given_before_its_body_ends() -> TestResult {
    const HEADER: &[u8] = b"\"EVENT_TYPE\",\"TIMESTAMP\"\n";
    let log_file: RecordId = "0AT000000000001".parse()?;
    let (client, received) = org(|_| {
        let first = stream::iter([Ok::<_, BoxError>(Bytes::from_static(HEADER))]);
        answer(
            200,
            ResponseBody::from_stream(first.chain(stream::pending())),
        )
    });

    let replied = client.binary_field::<LogFile>(log_file).await;

    assert_eq!(replied.request, sent_once());
    assert_eq!(
        addresses(&received),
        [format!(
            "GET /services/data/v68.0/sobjects/EventLogFile/{log_file}/LogFile"
        )]
    );
    let mut body = replied.reply?;
    assert_eq!(body.try_next().await?.as_deref(), Some(HEADER));
    let silent = body.try_next().await.expect_err("the rest never arrives");
    assert!(
        matches!(silent.kind, ClientErrorKind::BodyIdle { after } if after == IDLE_LIMIT),
        "{silent:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_refused_binary_field_states_its_request_and_the_errors_of_the_org() -> TestResult {
    let (client, _) = org(|_| {
        let error = json!([{"errorCode": "MALFORMED_ID", "message": "an example message"}]);
        json_answer(400, &error)
    });

    let replied = client
        .binary_field::<LogFile>("0AT000000000001".parse()?)
        .await;

    assert_eq!(replied.request.sends, 1);
    let error = replied.reply.expect_err("the org has no such record");
    let refusal = error.api_errors().expect("the org answered with an error");
    assert_eq!(refusal.status, 400);
    assert_eq!(
        refusal.errors[0].code.listed(),
        Some(StatusCode::MALFORMEDID)
    );
    Ok(())
}
