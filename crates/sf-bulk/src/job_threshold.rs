//! [`JobThreshold`].

/// The fewest records of a query that a read by count reads by a query job.
///
/// The [`Default`] is [`DEFAULT`](Self::DEFAULT), 50,000 records, set from what an org was
/// measured to take:
///
/// | The way | Records | Requests | Time |
/// |---|---|---|---|
/// | a query job | 12 to 48,543 | 3 or 4 | 2.9 to 5.5 s |
/// | a query job | 467,699 | 8 | 25.3 s |
/// | one composite request of five pages | 10,000 | 1 | 2.2 to 3.2 s |
/// | the same five pages one by one | 10,000 | 5 | 4.4 s |
///
/// 50,000 records are about five composite requests, so from there on a job is sooner and takes
/// no more requests, however many records there are.
///
/// # Examples
///
/// ```
/// use busbar_sf_bulk::JobThreshold;
///
/// assert_eq!(JobThreshold::default(), JobThreshold::new(50_000));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobThreshold(u64);

impl JobThreshold {
    /// The default: 50,000 records.
    pub const DEFAULT: Self = Self(50_000);

    /// Returns the threshold of `records` records. With zero, every query of more than one page
    /// whose number of records the org states is read by a job.
    #[must_use]
    pub const fn new(records: u64) -> Self {
        Self(records)
    }

    /// Returns the number of records.
    #[must_use]
    pub const fn records(self) -> u64 {
        self.0
    }
}

impl Default for JobThreshold {
    /// Returns [`DEFAULT`](Self::DEFAULT).
    fn default() -> Self {
        Self::DEFAULT
    }
}
