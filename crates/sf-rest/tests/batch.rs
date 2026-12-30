//! Typed requests sent as parts of composite batches, against an org whose answers have the
//! structure real orgs gave.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, HttpResponse, SalesforceClient, SfHttpClient, API_VERSION,
};
use busbar_sf_rest::{
    ParentField, PartError, Query, QueryField, RequestWay, SalesforceRestClient, StatusCode,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::apex_class::{ApexClass, ApexClassField};
use busbar_sf_types::sobjects::permission_set_assignment::{
    references, PermissionSetAssignment, PermissionSetAssignmentField,
};
use busbar_sf_types::sobjects::user::{User, UserField};
use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
use bytes::Bytes;
use futures::StreamExt;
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

/// The alias of a user.
#[derive(Debug, PartialEq, Deserialize)]
struct UserAlias {
    /// `Alias`.
    #[serde(rename = "Alias")]
    alias: Option<String>,
}

impl Record for UserAlias {
    const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    type Field = UserField;
    const FIELDS: &'static [UserField] = &[UserField::Alias];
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

const ASSIGNMENT: &str = "0Pa000000000001CAA";

/// An org with one assignment, to an active user, and one Apex class, whose users have no alias,
/// that keeps the number of parts of each batch it received.
///
/// It takes longer to answer its first batch than any other.
#[derive(Clone, Default)]
struct Org {
    /// The batch whose connection is lost before the answer, the first being 1.
    lost: Option<usize>,
    /// The number of parts of each batch, in order.
    batches: Arc<Mutex<Vec<usize>>>,
    /// The batches received and not answered.
    in_flight: Arc<AtomicUsize>,
    /// The most batches that were received and not answered at one time.
    most_in_flight: Arc<AtomicUsize>,
}

impl Org {
    /// A client of the org with the configuration `config`.
    fn client(&self, config: ClientConfig) -> SalesforceRestClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let org = org.clone();
            async move { org.answer(&request).await }
        });
        SalesforceRestClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            SfHttpClient::with_service(service, config),
        ))
    }

    /// The answer to `request`, a composite batch.
    async fn answer(&self, request: &HttpRequest) -> Result<HttpResponse, BoxError> {
        assert_eq!(
            request.uri().path(),
            format!("/services/data/v{API_VERSION}/composite/batch")
        );
        let batch: Value = serde_json::from_slice(request.body())?;
        assert_eq!(batch["haltOnError"], false);
        let parts = batch["batchRequests"].as_array().ok_or("parts")?;
        let place = {
            let mut batches = self.batches.lock().expect("no test panicked");
            batches.push(parts.len());
            batches.len()
        };

        let in_flight = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_in_flight.fetch_max(in_flight, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(if place == 1 { 3 } else { 1 })).await;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);

        if self.lost == Some(place) {
            return Err("connection lost".into());
        }
        let (status, body) = if parts.len() > 25 {
            let message = "Only 25 requests are allowed in a single batch operation";
            let error = json!([{"errorCode": "OPERATION_TOO_LARGE", "message": message}]);
            (400, error)
        } else {
            let results: Vec<Value> = parts.iter().map(Self::part).collect();
            let has_errors = results.iter().any(|part| part["statusCode"] != 200);
            (200, json!({"hasErrors": has_errors, "results": results}))
        };
        Ok(http::Response::builder()
            .status(status)
            .header("Content-Type", "application/json;charset=UTF-8")
            .header("Sforce-Limit-Info", "api-usage=25/15000")
            .body(Bytes::from(body.to_string()))?)
    }

    /// The answer to `part`, a query.
    ///
    /// A count is the limit of its query, or 1 for a query without one.
    fn part(part: &Value) -> Value {
        assert_eq!(part["method"], "GET");
        let url = part["url"].as_str().expect("a URL");
        let root = "https://example.my.salesforce.com/services/data/";
        let url = url::Url::parse(root)
            .and_then(|root| root.join(url))
            .expect("a URL below the root of the data API");
        let resource = url
            .path()
            .strip_prefix(&format!("/services/data/v{API_VERSION}/"))
            .expect("a resource of the API version of the client");
        let (_, soql) = url
            .query_pairs()
            .find(|(name, _)| name == "q")
            .expect("a query");
        let result = match (resource, soql.as_ref()) {
            ("query", "SELECT Id FROM PermissionSetAssignment") => {
                let url = format!(
                    "/services/data/v{API_VERSION}/sobjects/PermissionSetAssignment/{ASSIGNMENT}"
                );
                let record = json!({
                    "attributes": {"type": "PermissionSetAssignment", "url": url},
                    "Id": ASSIGNMENT,
                });
                json!({"totalSize": 1, "done": true, "records": [record]})
            }
            (
                "query",
                "SELECT Id FROM PermissionSetAssignment WHERE Assignee.IsActive = false"
                | "SELECT COUNT() FROM PermissionSetAssignment WHERE Assignee.IsActive = false",
            ) => json!({"totalSize": 0, "done": true, "records": []}),
            ("query", "SELECT Alias FROM User") => {
                let message = "No such column 'Alias' on entity 'User'.";
                return json!({
                    "statusCode": 400,
                    "result": [{"errorCode": "INVALID_FIELD", "message": message}],
                });
            }
            ("tooling/query", "SELECT Name FROM ApexClass") => {
                let url = format!(
                    "/services/data/v{API_VERSION}/tooling/sobjects/ApexClass/01p000000000001AAA"
                );
                let record = json!({
                    "attributes": {"type": "ApexClass", "url": url},
                    "Name": "Example",
                });
                json!({
                    "size": 1,
                    "totalSize": 1,
                    "done": true,
                    "queryLocator": null,
                    "entityTypeName": "ApexClass",
                    "records": [record],
                })
            }
            ("query", soql) => {
                let limit = soql
                    .strip_prefix("SELECT COUNT() FROM PermissionSetAssignment")
                    .unwrap_or_else(|| panic!("no answer to {soql}"));
                let count: u64 = limit
                    .strip_prefix(" LIMIT ")
                    .map_or(1, |limit| limit.parse().expect("a number"));
                json!({"totalSize": count, "done": true, "records": []})
            }
            (resource, soql) => panic!("no answer to {soql} of {resource}"),
        };
        json!({"statusCode": 200, "result": result})
    }
}

#[tokio::test(start_paused = true)]
async fn each_part_of_a_batch_is_answered_as_its_own_type() -> TestResult {
    let org = Org::default();
    let client = org.client(ClientConfig::builder().without_retry().build());
    let assignments = Query::<Assignment>::new();

    let batched = client
        .batch((
            assignments.clone(),
            Query::<UserAlias>::new(),
            assignments.count(),
            Query::<ClassName>::new(),
        ))
        .await;

    let (assignments, users, count, classes) = batched.replies;
    let assignments = assignments?;
    assert_eq!(assignments.records[0].id.as_str(), ASSIGNMENT);
    assert_eq!(assignments.total_size, Some(1));
    assert_eq!(count?, 1);
    assert_eq!(classes?.records[0].name.as_deref(), Some("Example"));
    let Err(PartError::Refused(refusal)) = users else {
        return Err("the org has no such field".into());
    };
    assert_eq!(refusal.status, 400);
    assert_eq!(
        refusal.errors[0].code.listed(),
        Some(StatusCode::INVALIDFIELD)
    );

    let ways: Vec<_> = batched.requests.iter().map(|request| request.way).collect();
    assert_eq!(ways, [RequestWay::CompositeBatch]);
    assert_eq!(*org.batches.lock().expect("no test panicked"), [4]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_condition_on_a_parents_field_narrows_a_page_and_a_count() -> TestResult {
    let client = Org::default().client(ClientConfig::builder().without_retry().build());
    let of_inactive_users =
        ParentField::new(references::Assignee, UserField::IsActive).equals(false);
    let assignments = Query::<Assignment>::new().matching(of_inactive_users)?;
    let count = assignments.count();

    let (page, counted) = client.batch((assignments, count)).await.replies;

    assert_eq!(page?.records, []);
    assert_eq!(counted?, 0);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn any_number_of_requests_is_answered_in_the_order_of_the_requests() -> TestResult {
    let two = NonZeroUsize::new(2).ok_or("two is not zero")?;
    let org = Org::default();
    let config = ClientConfig::builder()
        .without_retry()
        .with_max_requests_in_flight(two)
        .build();
    let client = org.client(config);
    let counts = || (1..=80).map(|limit| Query::<Assignment>::new().limit(limit).count());

    let mut replies = client.batch_each(counts());
    let mut streamed = Vec::new();
    while let Some(reply) = replies.next().await {
        streamed.push(reply?);
    }

    let in_order: Vec<u64> = (1..=80).collect();
    assert_eq!(streamed, in_order);
    // An org refuses a batch of more than 25 parts, so 80 take four.
    assert_eq!(org.batches.lock().expect("no test panicked").len(), 4);
    assert_eq!(replies.requests().len(), 4);
    assert_eq!(org.most_in_flight.load(Ordering::SeqCst), 2);

    let batched = client.batch(counts().collect::<Vec<_>>()).await;
    let together: Vec<u64> = batched
        .replies
        .into_iter()
        .collect::<Result<_, PartError>>()?;
    assert_eq!(together, in_order);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_batch_that_fails_leaves_the_replies_of_the_others() -> TestResult {
    let org = Org {
        lost: Some(2),
        ..Org::default()
    };
    let client = org.client(ClientConfig::builder().without_retry().build());
    let counts: Vec<_> = (1..=60)
        .map(|limit| Query::<Assignment>::new().limit(limit).count())
        .collect();

    let batched = client.batch(counts.clone()).await;

    // The second 25 of the 60 parts were in the batch that failed.
    for (limit, reply) in (1..=60).zip(batched.replies) {
        match reply {
            Ok(count) => {
                assert_eq!(count, limit);
                assert!(!(26..=50).contains(&limit), "{limit}");
            }
            Err(PartError::BatchFailed(error)) => {
                assert!((26..=50).contains(&limit), "{limit}");
                assert_eq!(error.sends(), Some(1));
            }
            Err(error) => return Err(error.into()),
        }
    }
    // The batch with no answer was sent too.
    let sends: Vec<u32> = batched
        .requests
        .iter()
        .map(|request| request.sends)
        .collect();
    assert_eq!(sends, [1, 1, 1]);

    let org = Org {
        lost: Some(2),
        ..Org::default()
    };
    let client = org.client(ClientConfig::builder().without_retry().build());
    let replies: Vec<_> = client.batch_each(counts).collect().await;
    assert_eq!(replies.iter().filter(|reply| reply.is_ok()).count(), 35);
    assert_eq!(replies.len(), 60);
    Ok(())
}
