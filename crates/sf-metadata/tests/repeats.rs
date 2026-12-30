//! The operations of the Metadata API that are sent again, against an org whose replies are
//! recorded ones.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use busbar_sf_client::{
    BoxError, ClientConfig, HttpRequest, HttpResponse, RetryConfig, SalesforceClient, SfHttpClient,
};
use busbar_sf_metadata::{ErrorKind, MetadataClient};
use busbar_sf_types::metadata::integration::RemoteSiteSetting;
use bytes::Bytes;

/// The status and the body of a recorded reply.
type Recorded = (u16, &'static str);

/// An org that gives its replies in order and keeps the operation of each request it received.
#[derive(Clone, Default)]
struct Org {
    /// The replies left; `None` is a lost connection.
    replies: Arc<Mutex<VecDeque<Option<Recorded>>>>,
    /// The `SOAPAction` of each request received.
    operations: Arc<Mutex<Vec<String>>>,
}

impl Org {
    /// The org that gives `replies`.
    fn replying<const N: usize>(replies: [Option<Recorded>; N]) -> Self {
        Self {
            replies: Arc::new(Mutex::new(replies.into())),
            operations: Arc::default(),
        }
    }

    /// Receives one request.
    fn receive(&self, request: &HttpRequest) -> Result<HttpResponse, BoxError> {
        let operation = request.headers()["SOAPAction"].to_str()?.to_owned();
        let mut operations = self.operations.lock().expect("no test panicked");
        operations.push(operation);
        let reply = self.replies.lock().expect("no test panicked").pop_front();
        let (status, body) = reply.flatten().ok_or("connection lost")?;
        Ok(http::Response::builder()
            .status(status)
            .body(Bytes::from_static(body.as_bytes()))?)
    }

    /// A client of the org that sends a request again up to three times.
    fn client(&self) -> MetadataClient {
        let org = self.clone();
        let service = tower::service_fn(move |request: HttpRequest| {
            let reply = org.receive(&request);
            async move { reply }
        });
        let retry = RetryConfig::default().with_initial_delay(Duration::from_millis(1));
        let http =
            SfHttpClient::with_service(service, ClientConfig::builder().with_retry(retry).build());
        MetadataClient::from_client(SalesforceClient::with_http_client(
            "https://example.my.salesforce.com",
            http,
        ))
    }

    /// The operations received, in order.
    fn operations(&self) -> Vec<String> {
        self.operations.lock().expect("no test panicked").clone()
    }
}

#[tokio::test]
async fn a_read_is_sent_again_and_a_refusal_or_a_change_is_not() -> Result<(), BoxError> {
    const COMPONENTS: &str = include_str!("fixtures/replies/read-metadata.xml");
    const FAULT: &str = include_str!("fixtures/replies/fault-invalid-session.xml");
    const NAMES: [&str; 2] = ["RecordedSiteA", "RecordedSiteB"];

    let org = Org::replying([None, Some((200, COMPONENTS))]);
    let sites: Vec<Option<RemoteSiteSetting>> = org.client().read_metadata(&NAMES).await?;
    assert_eq!(sites.iter().flatten().count(), 2);
    assert_eq!(org.operations(), ["readMetadata", "readMetadata"]);

    for status in [429, 502, 503, 504] {
        let org = Org::replying([Some((status, "")), Some((200, COMPONENTS))]);
        let sites: Vec<Option<RemoteSiteSetting>> = org.client().read_metadata(&NAMES).await?;
        assert_eq!(sites.iter().flatten().count(), 2, "HTTP {status}");
        assert_eq!(org.operations(), ["readMetadata", "readMetadata"]);
    }

    let org = Org::replying([Some((500, FAULT)), Some((200, COMPONENTS))]);
    let refused = org
        .client()
        .read_metadata::<RemoteSiteSetting>(&NAMES)
        .await;
    let error = refused.expect_err("the org refused the call");
    assert!(matches!(error.kind, ErrorKind::SoapFault(_)), "{error:?}");
    assert_eq!(org.operations(), ["readMetadata"]);

    let org = Org::default();
    let lost = org
        .client()
        .read_metadata::<RemoteSiteSetting>(&NAMES)
        .await;
    let error = lost.expect_err("every connection was lost");
    // The first send and three repeats.
    assert_eq!(error.sends(), Some(4));
    assert_eq!(org.operations(), ["readMetadata"; 4]);

    let org = Org::default();
    let lost = org
        .client()
        .delete_metadata("RemoteSiteSetting", &NAMES)
        .await;
    lost.expect_err("the connection was lost");
    assert_eq!(org.operations(), ["deleteMetadata"]);
    Ok(())
}
