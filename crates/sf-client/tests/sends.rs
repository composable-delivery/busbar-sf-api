//! The number of times a request is sent.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use busbar_sf_client::{
    Answer, BoxError, ClientConfig, HttpRequest, HttpResponse, QueryResult, RetryConfig, Sends,
    SfHttpClient,
};
use bytes::Bytes;
use serde_json::{json, Value};

type TestResult = Result<(), BoxError>;

/// A request the org does not answer with a success.
#[derive(Clone, Copy)]
enum Fault {
    /// The connection is lost.
    Lost,
    /// The answer has this status and body.
    Refused(u16, &'static str),
}

/// An org that has some faults, then answers each request with the last page of a query.
#[derive(Clone, Default)]
struct Org {
    /// The faults of the next requests.
    faults: Arc<Mutex<VecDeque<Fault>>>,
}

impl Org {
    /// The org, losing the connection of its next `requests`.
    fn losing(requests: usize) -> Self {
        Self::with_faults(vec![Fault::Lost; requests])
    }

    /// The org with `faults`, the first request's first.
    fn with_faults(faults: Vec<Fault>) -> Self {
        Self {
            faults: Arc::new(Mutex::new(faults.into())),
        }
    }

    /// Receives one request.
    fn receive(&self) -> Result<HttpResponse, BoxError> {
        let page = json!({"totalSize": 0, "done": true, "records": []}).to_string();
        let fault = self.faults.lock().expect("no test panicked").pop_front();
        let (status, body) = match fault {
            Some(Fault::Lost) => return Err("connection lost".into()),
            Some(Fault::Refused(status, body)) => (status, Bytes::from_static(body.as_bytes())),
            None => (200, Bytes::from(page)),
        };
        Ok(http::Response::builder()
            .status(status)
            .header("Content-Type", "application/json;charset=UTF-8")
            .body(body)?)
    }

    /// A client that sends a request again up to twice, over a service that sends each again once
    /// itself when its connection is lost.
    fn client(&self) -> SfHttpClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let sends = request.extensions().get::<Sends>().cloned();
            let answer = org.receive().or_else(|_| {
                sends.expect("the client counts the sends").add_one();
                org.receive()
            });
            async move { answer }
        });
        let config = ClientConfig::builder()
            .with_retry(RetryConfig::default().with_max_attempts(2))
            .build();
        SfHttpClient::with_service(service, config)
    }
}

#[tokio::test(start_paused = true)]
async fn every_send_of_a_request_is_counted() -> TestResult {
    const ADDRESS: &str = "https://example.my.salesforce.com/services/data/v68.0/query";
    const REFUSAL: &str = r#"[{"message":"No such column 'Colour__c' on entity 'User'","errorCode":"INVALID_FIELD"}]"#;

    let client = Org::default().client();
    assert_eq!(client.execute(client.get(ADDRESS)).await?.sends(), 1);

    // The client sends twice, and the service once more each time.
    let client = Org::losing(3).client();
    assert_eq!(client.execute(client.get(ADDRESS)).await?.sends(), 4);

    let client = Org::losing(3).client();
    let streamed = client.execute_streamed(client.get(ADDRESS)).await?;
    assert_eq!(streamed.sends(), 4);

    let client = Org::losing(3).client();
    let page: Answer<QueryResult<Value>> = client.send_json(client.get(ADDRESS)).await?;
    assert_eq!((page.sends, page.value.total_size), (4, 0));

    let client = Org::losing(6).client();
    let unanswered = client.execute(client.get(ADDRESS)).await;
    let error = unanswered.expect_err("every connection was lost");
    assert_eq!(error.sends(), Some(6));

    let unavailable = Fault::Refused(503, "");
    let client = Org::with_faults(vec![unavailable]).client();
    assert_eq!(client.execute(client.get(ADDRESS)).await?.sends(), 2);

    let client = Org::with_faults(vec![unavailable, Fault::Refused(400, REFUSAL)]).client();
    let refused = client.execute(client.get(ADDRESS)).await;
    let error = refused.expect_err("the org refused the query");
    assert!(error.api_errors().is_some(), "{error:?}");
    assert_eq!(error.sends(), Some(2));
    Ok(())
}
