//! Reading the state of an asynchronous process of the org until the process is done.

use std::future::Future;
use std::time::Duration;

use tokio::time::{sleep, Instant};

use crate::error::{Error, Result};

/// Calls `read` every `poll_interval` until the state it returns satisfies `is_done`, and
/// returns that state.
///
/// A read that fails in the transport does not end the wait: the state is read again after
/// `poll_interval`. Any other error of a read is returned at once.
///
/// # Errors
///
/// Returns an error of the kind [`ErrorKind::Timeout`](crate::ErrorKind::Timeout), which
/// names `async_process_id`, when more than `timeout` has passed and no read returned a done
/// state. Its source is the error of the last read when that read failed in the transport.
pub(super) async fn until_done<S, R>(
    async_process_id: &str,
    timeout: Duration,
    poll_interval: Duration,
    mut read: impl FnMut() -> R,
    is_done: impl Fn(&S) -> bool,
) -> Result<S>
where
    R: Future<Output = Result<S>>,
{
    let start = Instant::now();
    let mut failed_read = None;

    loop {
        if start.elapsed() > timeout {
            return Err(Error::timeout(async_process_id, timeout, failed_read));
        }

        match read().await {
            Ok(state) if is_done(&state) => return Ok(state),
            Ok(_) => failed_read = None,
            Err(error) if error.is_transport_failure() => failed_read = Some(error),
            Err(error) => return Err(error),
        }

        sleep(poll_interval).await;
    }
}
