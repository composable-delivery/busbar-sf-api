//! The spans and events the clients make for their requests.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use busbar_sf_api::bulk::{BulkApiClient, QueryJobId};
use busbar_sf_api::client::{
    AccessToken, Authorize, BoxError, ClientConfig, HttpRequest, HttpResponse, RetryConfig,
    SalesforceClient, SfHttpClient, API_VERSION,
};
use busbar_sf_api::metadata::MetadataClient;
use busbar_sf_api::rest::SalesforceRestClient;
use busbar_sf_api::tooling::ToolingClient;
use busbar_sf_types::record_id::RecordId;
use bytes::Bytes;
use serde_json::{json, Value};
use tracing_subscriber::fmt::format::FmtSpan;

const INSTANCE: &str = "https://example.my.salesforce.com";
const TOKEN: &str = "ExampleAccessToken";
const REFUSAL: &str = "No such column 'Colour__c' on entity 'User'";

/// The text a subscriber writes of every span and event.
#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<u8>>>);

impl Trace {
    /// The text written so far.
    fn text(&self) -> String {
        let bytes = self.0.lock().expect("no test panicked");
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Write for Trace {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("no test panicked").write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// An answer of `status` with `body`.
fn answer(status: u16, body: impl Into<Bytes>) -> HttpResponse {
    http::Response::builder()
        .status(status)
        .body(body.into())
        .expect("a status and a body make a response")
}

/// Sends requests with every client, tracing as `enabled` says: one whose connection is lost and
/// that is sent again, one the org refuses, and one it answers for each client. Returns the trace.
async fn trace_of_requests(enabled: bool) -> Result<String, BoxError> {
    const DESCRIBED: &str =
        include_str!("../crates/sf-metadata/tests/fixtures/replies/describe-metadata.xml");
    let page = json!({"totalSize": 0, "done": true, "records": []}).to_string();
    let refusal = json!([{"message": REFUSAL, "errorCode": "INVALID_FIELD"}]).to_string();
    let answers = Arc::new(Mutex::new(VecDeque::from([
        None,
        Some(answer(200, page.clone())),
        Some(answer(400, refusal)),
        Some(answer(200, page)),
        Some(answer(204, "")),
        Some(answer(200, DESCRIBED)),
    ])));
    let org = tower::service_fn(move |request: HttpRequest| {
        let next = answers.lock().expect("no test panicked").pop_front();
        // The error of a transport can hold the whole address.
        let lost = || BoxError::from(format!("connection lost for {}", request.uri()));
        let answered = next.flatten().ok_or_else(lost);
        async move { answered }
    });
    let service = Authorize::new(org, AccessToken::new(TOKEN), INSTANCE)?;
    let config = ClientConfig::builder()
        .with_retry(RetryConfig::default().with_initial_delay(Duration::from_millis(1)))
        .with_tracing(enabled)
        .build();
    let client =
        SalesforceClient::with_http_client(INSTANCE, SfHttpClient::with_service(service, config));

    let trace = Trace::default();
    let writer = trace.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(FmtSpan::FULL)
        .with_writer(move || writer.clone())
        .finish();
    let _recording = tracing::subscriber::set_default(subscriber);

    let rest = SalesforceRestClient::from_client(client.clone());
    rest.query::<Value>("SELECT Id FROM User").await?;
    rest.query::<Value>("SELECT Colour__c FROM User")
        .await
        .expect_err("the org refused the query");
    ToolingClient::from_client(client.clone())
        .query::<Value>("SELECT Id FROM ApexClass")
        .await?;
    let job = QueryJobId::try_from("750000000000001AAA".parse::<RecordId>()?)?;
    BulkApiClient::from_client(client.clone())
        .delete_query(job)
        .await?;
    MetadataClient::from_client(client)
        .describe_metadata()
        .await?;
    Ok(trace.text())
}

#[tokio::test]
async fn requests_are_traced_without_secrets_and_only_when_asked() -> Result<(), BoxError> {
    assert_eq!(trace_of_requests(false).await?, "");

    let trace = trace_of_requests(true).await?;
    let address = format!("{INSTANCE}/services/data/v{API_VERSION}/query");
    assert!(trace.contains(&address), "{trace}");
    assert!(trace.contains("retrying"), "{trace}");
    for secret in ["SELECT", "Colour__c", "?q=", TOKEN] {
        assert!(!trace.contains(secret), "{secret} is in {trace}");
    }
    Ok(())
}
