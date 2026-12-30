//! The pages of a typed query read by composite requests, against an org whose answers have the
//! structure real orgs gave.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, SalesforceClient, SfHttpClient, API_VERSION,
};
use busbar_sf_rest::{Page, PagesPerRequest, Query, RequestWay, SalesforceRestClient};
use busbar_sf_types::record_id::RecordId;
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

/// An org with some assignments, two to a page, that keeps each request it received.
#[derive(Clone)]
struct Org {
    /// The number of assignments.
    assignments: usize,
    /// Whether a page that is not the last states the number.
    states_number: bool,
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
            refused_from: None,
            requests: Arc::default(),
        }
    }

    /// The org, stating no number of records on a page that is not the last, as for a big object.
    fn stating_no_number(self) -> Self {
        Self {
            states_number: false,
            ..self
        }
    }

    /// The org, refusing the page that begins with the assignment at `from`.
    fn refusing_from(self, from: usize) -> Self {
        Self {
            refused_from: Some(from),
            ..self
        }
    }

    /// A client of the org.
    fn client(&self) -> SalesforceRestClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let (status, body) = org.answer(&request);
            org.requests.lock().expect("no test panicked").push(request);
            let response = http::Response::builder()
                .status(status)
                .header("Content-Type", "application/json;charset=UTF-8")
                .header("Sforce-Limit-Info", "api-usage=25/15000")
                .body(Bytes::from(body.to_string()));
            async move { response.map_err(BoxError::from) }
        });
        let config = ClientConfig::builder().without_retry().build();
        SalesforceRestClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            SfHttpClient::with_service(service, config),
        ))
    }

    /// The status and the body of the answer to `request`.
    fn answer(&self, request: &HttpRequest) -> (u16, Value) {
        if request.uri().path() == composite_path() {
            let body = serde_json::from_slice(request.body()).expect("a composite request is JSON");
            return (200, self.composite(&body));
        }
        let from = Self::first_of(request.uri().path());
        (200, self.page(from))
    }

    /// The place of the first assignment of the page at `address`; 0 for that of the query.
    fn first_of(address: &str) -> usize {
        address.rsplit_once('-').map_or(0, |(_, from)| {
            from.parse().expect("an address the org gave")
        })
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
        for part in parts {
            let answer = self.part(part, &answers);
            answers.push(answer);
        }
        json!({ "compositeResponse": answers })
    }

    /// The answer to `part`, which comes after the parts with `answers`.
    fn part(&self, part: &Value, answers: &[Value]) -> Value {
        let name = part["referenceId"].as_str().expect("a reference ID");
        let refused = |message: &str| {
            json!({
                "body": [{"errorCode": "PROCESSING_HALTED", "message": message}],
                "httpHeaders": {},
                "httpStatusCode": 400,
                "referenceId": name,
            })
        };
        if let Some(halted) = answers.last().filter(|last| last["httpStatusCode"] != 200) {
            let first = answers
                .iter()
                .find(|answer| answer["httpStatusCode"] != 200)
                .unwrap_or(halted);
            let operation = first["referenceId"].as_str().unwrap_or_default();
            return refused(&format!(
                "Execution halted as previous operation ({operation}) was not successful."
            ));
        }
        let url = part["url"].as_str().expect("a URL");
        let address = match url
            .strip_prefix("@{")
            .and_then(|rest| rest.strip_suffix(".nextRecordsUrl}"))
        {
            None => url.to_owned(),
            Some(before) => {
                let next = answers
                    .iter()
                    .find(|answer| answer["referenceId"] == before)
                    .and_then(|answer| answer["body"]["nextRecordsUrl"].as_str());
                let Some(next) = next else {
                    return refused(&format!(
                        "Invalid reference specified. No value for {before}.nextRecordsUrl found \
                         in {before}. Provided referenceId ('{before}.nextRecordsUrl') must start \
                         with a letter or a number, and it can contain only letters, numbers and \
                         underscores ('_')."
                    ));
                };
                next.to_owned()
            }
        };
        let from = Self::first_of(&address);
        if answers.len() == 5 {
            return refused("Limit number of query or Collections in Rest Operations reached.");
        }
        if self.refused_from == Some(from) {
            return json!({
                "body": [{
                    "errorCode": "INVALID_QUERY_LOCATOR",
                    "message": "invalid query locator",
                    "extendedErrorDetails": [],
                }],
                "httpHeaders": {},
                "httpStatusCode": 400,
                "referenceId": name,
            });
        }
        json!({
            "body": self.page(from),
            "httpHeaders": {},
            "httpStatusCode": 200,
            "referenceId": name,
        })
    }

    /// The path of each request received, in order.
    fn paths(&self) -> Vec<String> {
        let requests = self.requests.lock().expect("no test panicked");
        requests
            .iter()
            .map(|request| request.uri().path().to_owned())
            .collect()
    }

    /// The body of each composite request received, in order.
    fn composite_requests(&self) -> Vec<Value> {
        let requests = self.requests.lock().expect("no test panicked");
        requests
            .iter()
            .filter(|request| request.uri().path() == composite_path())
            .map(|request| serde_json::from_slice(request.body()).expect("JSON"))
            .collect()
    }
}

/// The path of the composite resource.
fn composite_path() -> String {
    format!("/services/data/v{API_VERSION}/composite")
}

/// The ID of the assignment at `place`, the first at 0.
fn id_at(place: usize) -> String {
    let id: RecordId = format!("0Pa{place:012}")
        .parse()
        .expect("15 letters and digits are a record ID");
    id.as_str().to_owned()
}

/// The IDs of the assignments of `pages`, page by page.
fn ids(pages: &[Page<Assignment>]) -> Vec<Vec<String>> {
    pages
        .iter()
        .map(|page| {
            page.records
                .iter()
                .map(|record| record.id.as_str().to_owned())
                .collect()
        })
        .collect()
}

/// The IDs of the assignments from the place `from` up to `end`, page by page.
fn ids_from(from: usize, end: usize) -> Vec<Vec<String>> {
    let places: Vec<usize> = (from..end).collect();
    places
        .chunks(Org::PAGE)
        .map(|page| page.iter().copied().map(id_at).collect())
        .collect()
}

#[tokio::test]
async fn composite_requests_bring_the_pages_one_request_each_brings() -> TestResult {
    // Thirteen pages: the first, then two composite requests of five and one of two.
    let org = Org::with(26);
    let query = Query::<Assignment>::new().page_size(NonZeroU32::new(200).ok_or("not zero")?);

    let pages: Vec<_> = org
        .client()
        .composite_pages(query.clone(), PagesPerRequest::Five)
        .try_collect()
        .await?;

    let one_by_one: Vec<_> = Org::with(26)
        .client()
        .query_pages(query)
        .try_collect()
        .await?;
    assert_eq!(ids(&pages), ids(&one_by_one));
    assert_eq!(pages[12].total_size, Some(26));
    assert_eq!(org.paths().len(), 4);
    let composite_requests = org.composite_requests();
    assert_eq!(composite_requests.len(), 3);
    for request in &composite_requests {
        assert_eq!(request["allOrNone"], false);
        for part in request["compositeRequest"].as_array().ok_or("parts")? {
            assert_eq!(part["method"], "GET");
            assert_eq!(part["httpHeaders"]["Sforce-Query-Options"], "batchSize=200");
        }
    }
    Ok(())
}

#[tokio::test]
async fn parts_after_the_last_page_are_the_end_of_the_pages() -> TestResult {
    // Four pages, of which the org does not say how many follow the first.
    let org = Org::with(7).stating_no_number();

    let pages: Vec<_> = org
        .client()
        .composite_pages(Query::<Assignment>::new(), PagesPerRequest::Five)
        .try_collect()
        .await?;

    assert_eq!(ids(&pages), ids_from(0, 7));
    assert_eq!(pages[0].total_size, None);
    Ok(())
}

#[tokio::test]
async fn a_refused_part_ends_the_pages_after_those_before_it() -> TestResult {
    let org = Org::with(12).refusing_from(6);
    let mut pages = org
        .client()
        .composite_pages(Query::<Assignment>::new(), PagesPerRequest::Five);

    let mut given = Vec::new();
    let error = loop {
        match pages.try_next().await {
            Ok(Some(page)) => given.push(page),
            Ok(None) => return Err("the pages ended without the error of the part".into()),
            Err(error) => break error,
        }
    };

    assert_eq!(ids(&given), ids_from(0, 6));
    let answer = error.api_errors().ok_or("the errors of the part")?;
    assert_eq!(answer.status, 400);
    assert_eq!(answer.errors[0].code.as_str(), "INVALID_QUERY_LOCATOR");
    assert_eq!(answer.errors[0].message, "invalid query locator");
    assert!(pages.try_next().await?.is_none());
    Ok(())
}

#[tokio::test]
async fn the_pages_after_one_already_read_are_read_from_it() -> TestResult {
    let org = Org::with(8);
    let client = org.client();
    let mut pages = client.query_pages(Query::<Assignment>::new());
    let first = pages.try_next().await?.ok_or("a first page")?;
    let next = first.next.ok_or("a page after the first")?;

    let alone: Vec<_> = client.pages_after(next.clone()).try_collect().await?;
    let composite: Vec<_> = client
        .composite_pages_after(next, PagesPerRequest::Five)
        .try_collect()
        .await?;

    assert_eq!(ids(&alone), ids_from(2, 8));
    assert_eq!(ids(&composite), ids_from(2, 8));
    assert_eq!(composite.last().ok_or("a last page")?.next, None);
    // Three pages are left, as the first page states, so no part asks for a page after the last.
    let [request] = org.composite_requests().try_into().map_err(|_| "one")?;
    assert_eq!(
        request["compositeRequest"].as_array().map(Vec::len),
        Some(3)
    );
    Ok(())
}

#[tokio::test]
async fn the_way_each_request_of_the_pages_travelled_is_told() -> TestResult {
    let org = Org::with(26).refusing_from(20);
    let mut pages = org
        .client()
        .composite_pages(Query::<Assignment>::new(), PagesPerRequest::Five);

    while let Ok(Some(_)) = pages.try_next().await {}

    let told: Vec<_> = pages.requests().iter().map(|request| request.way).collect();
    let received: Vec<_> = org
        .paths()
        .iter()
        .map(|path| match path == &composite_path() {
            true => RequestWay::CompositeRequest,
            false => RequestWay::Alone,
        })
        .collect();
    assert_eq!(told, received);
    assert!(told.contains(&RequestWay::CompositeRequest));
    let usage = pages.requests()[0].api_usage.as_ref().ok_or("the usage")?;
    assert_eq!((usage.used, usage.limit), (25, 15_000));
    Ok(())
}
