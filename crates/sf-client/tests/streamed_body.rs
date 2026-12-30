//! A response body read as it arrives.

use std::time::Duration;

use busbar_sf_client::{
    BoxError, ClientConfig, ErrorKind, HttpRequest, HttpResponse, ResponseBody, SfHttpClient,
};
use bytes::Bytes;
use futures::{stream, StreamExt, TryStreamExt};

type TestResult = Result<(), BoxError>;

#[tokio::test(start_paused = true)]
async fn a_body_that_falls_silent_ends_with_an_error() -> TestResult {
    let service = tower::service_fn(|_request: HttpRequest| async {
        let first = stream::iter([Ok::<_, BoxError>(Bytes::from_static(b"first"))]);
        let body = ResponseBody::from_stream(first.chain(stream::pending()));
        Ok::<HttpResponse<ResponseBody>, BoxError>(http::Response::new(body))
    });
    let silence = Duration::from_secs(20);
    let config = ClientConfig::builder()
        .with_body_idle_timeout(silence)
        .without_retry()
        .build();
    let client = SfHttpClient::with_service(service, config);
    let request = || client.get("https://example.my.salesforce.com/example");

    let response = client.execute_streamed(request()).await?;
    let mut body = response.into_body();

    assert_eq!(body.try_next().await?.as_deref(), Some(&b"first"[..]));
    let error = body.try_next().await.expect_err("the body fell silent");
    assert!(
        matches!(error.kind, ErrorKind::BodyIdle { after } if after == silence),
        "{error:?}"
    );
    assert!(body.try_next().await?.is_none());

    // A service may give a body as it arrives to a caller who asked for a whole one.
    let error = client
        .execute(request())
        .await
        .expect_err("the body fell silent");
    assert!(
        matches!(error.kind, ErrorKind::BodyIdle { after } if after == silence),
        "{error:?}"
    );
    Ok(())
}

#[cfg(feature = "reqwest")]
#[tokio::test]
async fn a_body_may_take_longer_than_the_request_timeout_and_the_size_limit() -> TestResult {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const CHUNKS: usize = 5;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}/example", listener.local_addr()?);
    let server = async {
        let (mut socket, _) = listener.accept().await?;
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await?;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .await?;
        for _ in 0..CHUNKS {
            tokio::time::sleep(Duration::from_millis(100)).await;
            socket.write_all(b"4\r\nbody\r\n").await?;
        }
        socket.write_all(b"0\r\n\r\n").await?;
        Ok::<_, BoxError>(())
    };
    let config = ClientConfig::builder()
        .without_retry()
        .with_timeout(Duration::from_millis(300))
        .with_max_response_bytes(8)
        .build();
    let client = SfHttpClient::new(config)?;
    let read = async {
        let response = client.execute_streamed(client.get(address)).await?;
        let chunks: Vec<Bytes> = response.into_body().try_collect().await?;
        Ok::<_, BoxError>(chunks.concat())
    };

    let (body, ()) = futures::try_join!(read, server)?;

    assert_eq!(body, b"body".repeat(CHUNKS));
    Ok(())
}
