//! A connection lost before the whole answer arrived.

#![cfg(feature = "reqwest")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_compression::tokio::bufread::GzipEncoder;
use busbar_sf_client::{
    BoxError, ClientConfig, ErrorKind, RetryCondition, RetryConfig, SfHttpClient,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type TestResult = Result<(), BoxError>;

/// The body of a whole answer.
const BODY: &[u8] = br#"{"done":true,"records":[]}"#;

/// A server on this machine that closes each connection after what it writes to it.
struct Server {
    address: String,
    requests: Arc<AtomicUsize>,
}

impl Server {
    /// Starts a server that writes `answers` in turn, the first to the first request.
    async fn answering(answers: Vec<Vec<u8>>) -> Result<Self, BoxError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = format!("http://{}/example", listener.local_addr()?);
        let requests = Arc::new(AtomicUsize::new(0));
        let received = requests.clone();
        tokio::spawn(async move {
            for answer in answers {
                let (mut socket, _) = listener.accept().await?;
                receive(&mut socket).await?;
                received.fetch_add(1, Ordering::SeqCst);
                socket.write_all(&answer).await?;
                socket.shutdown().await?;
            }
            Ok::<_, BoxError>(())
        });
        Ok(Self { address, requests })
    }

    /// The number of requests received.
    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

/// Reads the head of a request that has no body.
async fn receive(socket: &mut TcpStream) -> std::io::Result<()> {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(socket.read_u8().await?);
    }
    Ok(())
}

/// A successful answer that states the length of `body` and has the header lines `headers`.
fn answer(headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

/// The answer cut off inside its body.
fn part_of(mut answer: Vec<u8>) -> Vec<u8> {
    answer.truncate(answer.len() - 8);
    answer
}

/// The gzip form of `body`.
async fn gzipped(body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut compressed = Vec::new();
    GzipEncoder::new(body).read_to_end(&mut compressed).await?;
    Ok(compressed)
}

/// A client that sends a request again up to twice.
fn client() -> Result<SfHttpClient, BoxError> {
    let retry = RetryConfig::default().with_initial_delay(Duration::from_millis(1));
    let config = ClientConfig::builder()
        .with_retry(retry.with_max_attempts(2))
        .build();
    Ok(SfHttpClient::new(config)?)
}

/// A request unanswered on a closed connection, sent again.
#[tokio::test]
async fn a_request_whose_connection_closes_before_any_answer_is_sent_again() -> TestResult {
    let server = Server::answering(vec![Vec::new(), answer("", BODY)]).await?;
    let client = client()?;

    let response = client.execute(client.get(&server.address)).await?;

    assert_eq!((response.sends(), server.requests()), (2, 2));
    assert_eq!(response.bytes().await?, BODY);
    Ok(())
}

/// A request whose answer, plain or compressed, breaks off, sent again.
#[tokio::test]
async fn a_request_whose_connection_closes_inside_the_answer_is_sent_again() -> TestResult {
    let compressed = answer("Content-Encoding: gzip\r\n", &gzipped(BODY).await?);
    for whole in [answer("", BODY), compressed] {
        let server = Server::answering(vec![part_of(whole.clone()), whole]).await?;
        let client = client()?;

        let response = client.execute(client.get(&server.address)).await?;

        assert_eq!((response.sends(), server.requests()), (2, 2));
        assert_eq!(response.bytes().await?, BODY);
    }
    Ok(())
}

/// The error of a lost connection for a client that sends no request again.
#[tokio::test]
async fn a_lost_connection_without_retry_is_a_connection_error_after_one_send() -> TestResult {
    let client = SfHttpClient::new(ClientConfig::builder().without_retry().build())?;
    for lost in [Vec::new(), part_of(answer("", BODY))] {
        let server = Server::answering(vec![lost]).await?;

        let error = client
            .execute(client.get(&server.address))
            .await
            .expect_err("the connection was lost");

        assert!(matches!(error.kind, ErrorKind::Connection(_)), "{error:?}");
        assert_eq!((error.sends(), server.requests()), (Some(1), 1));
        assert_eq!(
            error.to_string(),
            "Connection error: lost before the whole answer arrived"
        );
    }
    Ok(())
}

/// A creation that is repeated after HTTP 429 alone, sent once.
#[tokio::test]
async fn a_request_repeated_after_429_alone_is_sent_once_when_its_connection_is_lost() -> TestResult
{
    let server = Server::answering(vec![Vec::new()]).await?;
    let client = client()?;
    let creation = client
        .post(&server.address)
        .header("Content-Length", "0")
        .retry(RetryCondition::RateLimited);

    let error = client
        .execute(creation)
        .await
        .expect_err("the connection was lost");

    assert!(matches!(error.kind, ErrorKind::Connection(_)), "{error:?}");
    assert_eq!(error.sends(), Some(1));
    Ok(())
}

/// A whole answer with an unreadable compressed body, asked for once.
#[tokio::test]
async fn a_whole_body_that_cannot_be_decompressed_is_not_asked_for_again() -> TestResult {
    let unreadable = answer("Content-Encoding: gzip\r\n", BODY);
    let server = Server::answering(vec![unreadable]).await?;
    let client = client()?;

    let error = client
        .execute(client.get(&server.address))
        .await
        .expect_err("the body is not gzip");

    assert!(matches!(error.kind, ErrorKind::Other(_)), "{error:?}");
    assert_eq!((error.sends(), server.requests()), (Some(1), 1));
    Ok(())
}

/// A whole answer that is no JSON, asked for once.
#[tokio::test]
async fn a_whole_body_that_is_no_json_is_not_asked_for_again() -> TestResult {
    let server = Server::answering(vec![answer("", b"<html>")]).await?;
    let client = client()?;

    let error = client
        .send_json::<serde_json::Value>(client.get(&server.address))
        .await
        .expect_err("the body is no JSON");

    assert!(matches!(error.kind, ErrorKind::Json(_)), "{error:?}");
    assert_eq!((error.sends(), server.requests()), (Some(1), 1));
    Ok(())
}
