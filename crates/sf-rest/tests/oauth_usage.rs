//! The OAuth usage of an org, against an org whose answers have the structure real orgs gave.

use std::sync::{Arc, Mutex};

use busbar_sf_client::{BoxError, HttpRequest, HttpResponse, SalesforceClient, SfHttpClient};
use busbar_sf_rest::{
    ApiUsage, ClientConfig, ErrorKind, OAuthAppUsersRequest, OAuthAppsRequest, OAuthUsagePage,
    RequestWay, SalesforceRestClient, SentRequest, StatusCode,
};
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::DateTime;
use bytes::Bytes;
use futures::TryStreamExt;
use serde_json::{json, Value};

type TestResult = Result<(), BoxError>;

/// The address of the apps.
const APPS: &str = "/services/data/v68.0/apps/oauth/usage";

/// The rows of a full page, the page size an org states.
const PAGE_SIZE: usize = 100;

/// An org with the answers scripted for it, which keeps the requests it received.
#[derive(Clone, Default)]
struct Org {
    /// The status and the body of the answer to each address.
    answers: Vec<(String, u16, Value)>,
    /// The method and the address of each request, in order.
    received: Arc<Mutex<Vec<String>>>,
}

impl Org {
    /// The org, answering a request to `address` with `body`.
    fn on(self, address: impl Into<String>, body: Value) -> Self {
        self.on_status(address, 200, body)
    }

    /// The org, answering a request to `address` with the HTTP status `status` and `body`.
    fn on_status(mut self, address: impl Into<String>, status: u16, body: Value) -> Self {
        self.answers.push((address.into(), status, body));
        self
    }

    /// A client of the org.
    fn client(&self) -> SalesforceRestClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let answer = org.answer(&request);
            async move { answer }
        });
        let config = ClientConfig::builder().without_retry().build();
        SalesforceRestClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            SfHttpClient::with_service(service, config),
        ))
    }

    /// The answer to `request`.
    fn answer(&self, request: &HttpRequest) -> Result<HttpResponse, BoxError> {
        let address = request.uri().path_and_query().ok_or("an address")?.as_str();
        self.received
            .lock()
            .expect("no test panicked")
            .push(format!("{} {address}", request.method()));
        let (status, body) = if address == "/services/data/v68.0/composite/batch" {
            (200, self.batch(&serde_json::from_slice(request.body())?))
        } else {
            self.scripted(address)
        };
        Ok(http::Response::builder()
            .status(status)
            .header("Content-Type", "application/json;charset=UTF-8")
            .header("Sforce-Limit-Info", "api-usage=25/15000")
            .body(Bytes::from(body.to_string()))?)
    }

    /// The answer to the composite batch `batch`.
    fn batch(&self, batch: &Value) -> Value {
        let parts = batch["batchRequests"].as_array().expect("parts");
        let results: Vec<Value> = parts
            .iter()
            .map(|part| {
                assert_eq!(part["method"], "GET");
                let url = part["url"].as_str().expect("a URL");
                let (status, result) = self.scripted(&format!("/services/data/{url}"));
                json!({"statusCode": status, "result": result})
            })
            .collect();
        json!({"hasErrors": false, "results": results})
    }

    /// The status and the body scripted for `address`.
    fn scripted(&self, address: &str) -> (u16, Value) {
        let answer = self.answers.iter().find(|(at, ..)| at == address);
        let (_, status, body) = answer.unwrap_or_else(|| panic!("no answer to {address}"));
        (*status, body.clone())
    }

    /// The method and the address of each request received, in order.
    fn received(&self) -> Vec<String> {
        self.received.lock().expect("no test panicked").clone()
    }
}

/// The address of the page `page` of the list at `list`, as an org writes it.
fn page_at(list: &str, page: usize) -> String {
    format!("{list}?page={page}&pageSize={PAGE_SIZE}")
}

/// The page `page` of the list at `list`, with `rows` under the key `key`. An org gives the address
/// of a next page with every page, the last too.
fn page(key: &str, rows: &[Value], list: &str, page: usize) -> Value {
    json!({
        key: rows,
        "currentPageUrl": page_at(list, page),
        "nextPageUrl": page_at(list, page + 1),
    })
}

/// The ID of the invented app of the number `number`, in the 15 characters an org writes.
fn app_id(number: usize) -> String {
    format!("0xI{number:012}")
}

/// The ID of the invented user of the number `number`, in the 15 characters an org writes.
fn user_id(number: usize) -> String {
    format!("005{number:012}")
}

/// The address of the users of the app of the number `app`.
fn users_of(app: usize) -> String {
    format!("{APPS}/{}/users", app_id(app))
}

/// The row of the app of the number `number`.
fn app(number: usize) -> Value {
    json!({
        "identifier": app_id(number),
        "developerName": format!("Example_{number}"),
        "isFromPackage": false,
        "accessTokenFormat": "Opaque",
        "availableActions": ["disable", "enable"],
        "usageDetailsUrl": users_of(number),
    })
}

/// The row of the user of the number `user`, of the app of the number `app`.
fn user(app: usize, user: usize) -> Value {
    json!({
        "appIdentifier": app_id(app),
        "userIdentifier": user_id(user),
        "username": format!("user{user}@example.com"),
        "initialConnectionAt": "2026-10-01T08:00:00.000Z",
        "lastUsedAt": "2026-12-13T08:00:00.000Z",
        "useCount": 12,
        "accessTokenFormat": "Opaque",
        "revocationUrl": revocation_address(user),
    })
}

/// The address that revokes the tokens of the user of the number `user`.
fn revocation_address(user: usize) -> String {
    format!("{APPS}/revoke-example-{user}")
}

/// A full first page of the users of the app of the number `app`.
fn full_page_of_users(app: usize) -> Value {
    let users: Vec<Value> = (0..PAGE_SIZE).map(|number| user(app, number)).collect();
    page("users", &users, &users_of(app), 0)
}

/// The request each answer of [`Org`] is of, sent as `way` says.
fn sent_once(way: RequestWay) -> SentRequest {
    let usage = ApiUsage {
        used: 25,
        limit: 15_000,
    };
    SentRequest::new(way, 1, Some(usage))
}

/// The IDs of the users of `page`.
fn users_on(page: &OAuthUsagePage<OAuthAppUsersRequest>) -> Vec<RecordId> {
    page.rows.iter().map(|row| row.user).collect()
}

/// The IDs of the users of the numbers `numbers`.
fn users(numbers: impl IntoIterator<Item = usize>) -> Result<Vec<RecordId>, BoxError> {
    let ids = numbers.into_iter().map(|number| user_id(number).parse());
    Ok(ids.collect::<Result<_, _>>()?)
}

#[tokio::test]
async fn the_apps_end_at_a_page_with_fewer_rows_than_its_page_size() -> TestResult {
    let apps: Vec<Value> = (0..PAGE_SIZE + 3).map(app).collect();
    let (full, short) = apps.split_at(PAGE_SIZE);
    let org = Org::default()
        .on(APPS, page("apps", full, APPS, 0))
        .on(page_at(APPS, 1), page("apps", short, APPS, 1));

    let mut pages = org.client().oauth_usage_pages(OAuthAppsRequest);
    let mut read = Vec::new();
    while let Some(page) = pages.try_next().await? {
        read.push(page);
    }

    let rows: Vec<usize> = read.iter().map(|page| page.rows.len()).collect();
    assert_eq!(rows, [PAGE_SIZE, 3]);
    let last = read[1].rows.last().expect("the page has three apps");
    assert_eq!(last.app, app_id(102).parse()?);
    assert_eq!(last.developer_name.as_deref(), Some("Example_102"));
    assert_eq!(last.is_from_package, Some(false));
    let format = last.access_token_format.as_ref();
    assert_eq!(format.map(|format| format.as_str()), Some("Opaque"));
    let actions = last.available_actions.iter().flatten();
    let actions: Vec<&str> = actions.map(|action| action.as_str()).collect();
    assert_eq!(actions, ["disable", "enable"]);
    assert_eq!(
        org.received(),
        [format!("GET {APPS}"), format!("GET {}", page_at(APPS, 1))]
    );
    assert_eq!(
        pages.requests(),
        [sent_once(RequestWay::Alone), sent_once(RequestWay::Alone)]
    );
    Ok(())
}

#[tokio::test]
async fn the_users_of_an_app_are_rows_without_the_address_that_revokes_their_tokens() -> TestResult
{
    let list = users_of(7);
    let org = Org::default()
        .on(&*list, full_page_of_users(7))
        .on(page_at(&list, 1), page("users", &[], &list, 1));

    let request = OAuthAppUsersRequest::new(app_id(7).parse()?);
    let mut rows = org.client().oauth_usage_pages(request).into_rows();
    let mut read = Vec::new();
    while let Some(row) = rows.try_next().await? {
        read.push(row);
    }

    let ids: Vec<RecordId> = read.iter().map(|row| row.user).collect();
    assert_eq!(ids, users(0..PAGE_SIZE)?);
    let first = &read[0];
    assert_eq!(first.app, Some(app_id(7).parse()?));
    assert_eq!(first.username.as_deref(), Some("user0@example.com"));
    let connected: DateTime = "2026-10-01T08:00:00Z".parse()?;
    let used: DateTime = "2026-12-13T08:00:00Z".parse()?;
    assert_eq!(first.initial_connection_at, Some(connected));
    assert_eq!(first.last_used_at, Some(used));
    assert_eq!(first.use_count, Some(12));
    assert!(!format!("{read:?}").contains("revoke-example"));
    assert_eq!(
        org.received(),
        [format!("GET {list}"), format!("GET {}", page_at(&list, 1))]
    );
    assert_eq!(rows.requests().len(), 2);
    Ok(())
}

#[tokio::test]
async fn the_first_pages_of_several_apps_come_in_one_batch_and_are_read_on_from() -> TestResult {
    let (short, long) = (users_of(1), users_of(2));
    let org = Org::default()
        .on(APPS, page("apps", &[app(1), app(2)], APPS, 0))
        .on(&*short, page("users", &[user(1, 5)], &short, 0))
        .on(&*long, full_page_of_users(2))
        .on(page_at(&long, 1), page("users", &[user(2, 100)], &long, 1));
    let client = org.client();

    let of_apps = [1, 2].map(|number| app_id(number).parse().map(OAuthAppUsersRequest::new));
    let of_apps = of_apps.into_iter().collect::<Result<Vec<_>, _>>()?;
    let batched = client.batch((OAuthAppsRequest, of_apps)).await;

    assert_eq!(batched.requests, [sent_once(RequestWay::CompositeBatch)]);
    let (apps, first_pages) = batched.replies;
    let apps = apps?;
    assert_eq!(apps.rows.len(), 2);
    assert!(apps.next.is_none());
    let mut first_pages = first_pages.into_iter();
    let of_first = first_pages.next().expect("the first app has a reply")?;
    assert_eq!(users_on(&of_first), users([5])?);
    assert!(of_first.next.is_none());
    let of_second = first_pages.next().expect("the second app has a reply")?;
    assert_eq!(users_on(&of_second), users(0..PAGE_SIZE)?);

    let next = of_second.next.expect("a full page is not the last");
    let after: Vec<_> = client.oauth_usage_pages_after(next).try_collect().await?;
    let after: Vec<_> = after.iter().map(users_on).collect();
    assert_eq!(after, [users([100])?]);
    Ok(())
}

#[tokio::test]
async fn no_request_goes_to_a_next_address_that_is_not_of_the_list_asked_for() -> TestResult {
    let list = users_of(1);
    let others = [
        "/services/data/v68.0/limits".to_owned(),
        revocation_address(1),
        page_at(APPS, 1),
        page_at(&users_of(2), 1),
        page_at(&list, 1).replace("v68.0", "v67.0"),
        format!("https://example.com{}", page_at(&list, 1)),
    ];
    for other in others {
        let mut first = full_page_of_users(1);
        first["nextPageUrl"] = Value::from(other.as_str());
        let org = Org::default().on(&*list, first);

        let request = OAuthAppUsersRequest::new(app_id(1).parse()?);
        let mut pages = org.client().oauth_usage_pages(request);
        let error = pages
            .try_next()
            .await
            .expect_err("the page has no next page of its list");

        assert!(
            matches!(error.kind, ErrorKind::UnexpectedNextPage),
            "{other}: {error:?}"
        );
        assert!(pages.try_next().await?.is_none(), "{other}");
        assert_eq!(org.received(), [format!("GET {list}")], "{other}");
    }
    Ok(())
}

#[tokio::test]
async fn a_next_address_of_a_page_already_read_ends_the_stream_with_an_error() -> TestResult {
    let list = users_of(1);
    let already_read = [
        page_at(&list, 1),
        format!("{list}?pageSize={PAGE_SIZE}&page=1"),
        page_at(&list, 0),
    ];
    for next in already_read {
        let mut second = full_page_of_users(1);
        second["currentPageUrl"] = Value::from(page_at(&list, 1));
        second["nextPageUrl"] = Value::from(next.as_str());
        let org = Org::default()
            .on(&*list, full_page_of_users(1))
            .on(page_at(&list, 1), second);

        let request = OAuthAppUsersRequest::new(app_id(1).parse()?);
        let mut pages = org.client().oauth_usage_pages(request);
        let first = pages.try_next().await?.expect("the first page has users");
        assert_eq!(first.rows.len(), PAGE_SIZE, "{next}");
        let error = pages
            .try_next()
            .await
            .expect_err("the second page is followed by one already read");

        assert!(
            matches!(error.kind, ErrorKind::RepeatedNextPage),
            "{next}: {error:?}"
        );
        assert!(pages.try_next().await?.is_none(), "{next}");
        assert_eq!(org.received().len(), 2, "{next}");
    }
    Ok(())
}

#[tokio::test]
async fn a_refused_page_ends_the_stream_and_its_request_is_reported() -> TestResult {
    let list = users_of(1);
    let refusal = json!([{"errorCode": "UNKNOWN_EXCEPTION", "message": "an example message"}]);
    let org =
        Org::default()
            .on(&*list, full_page_of_users(1))
            .on_status(page_at(&list, 1), 500, refusal);

    let request = OAuthAppUsersRequest::new(app_id(1).parse()?);
    let mut pages = org.client().oauth_usage_pages(request);
    assert!(pages.try_next().await?.is_some());
    let error = pages
        .try_next()
        .await
        .expect_err("the org refuses the second page");

    let refused = error.api_errors().expect("the org answered with an error");
    assert_eq!(refused.status, 500);
    assert_eq!(
        refused.errors[0].code.listed(),
        Some(StatusCode::UNKNOWNEXCEPTION)
    );
    let sends: Vec<u32> = pages.requests().iter().map(|sent| sent.sends).collect();
    assert_eq!(sends, [1, 1]);
    Ok(())
}
