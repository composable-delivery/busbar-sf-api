//! [`JobWait`].

use std::time::Duration;

use tokio::time::Instant;

/// The wait for the end of a query job: the pauses between two reads of its state, and the time
/// it is waited for.
#[derive(Debug)]
pub(crate) struct JobWait {
    /// The next pause.
    pause: Duration,
    /// The longest pause.
    longest_pause: Duration,
    /// The time after which the state is not read again; `None` for a time no clock reaches.
    end: Option<Instant>,
}

/// The outcome of one pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paused {
    /// The state is to be read.
    ReadState,
    /// The longest wait is over.
    WaitEnded,
}

impl JobWait {
    /// The first pause: a job of a few hundred records takes about three seconds.
    const FIRST_PAUSE: Duration = Duration::from_secs(1);

    /// Returns the wait that begins now, with pauses up to `longest_pause`, and lasts
    /// `max_wait`.
    pub(crate) fn begin(longest_pause: Duration, max_wait: Duration) -> Self {
        Self {
            pause: Self::FIRST_PAUSE.min(longest_pause),
            longest_pause,
            end: Instant::now().checked_add(max_wait),
        }
    }

    /// Pauses before the next read of the state. The last pause is cut to the end of the wait.
    pub(crate) async fn pause(&mut self) -> Paused {
        let left = self.end.map_or(Duration::MAX, |end| {
            end.saturating_duration_since(Instant::now())
        });
        if left.is_zero() {
            return Paused::WaitEnded;
        }
        tokio::time::sleep(self.pause.min(left)).await;
        self.pause = self.pause.saturating_mul(2).min(self.longest_pause);
        Paused::ReadState
    }
}
