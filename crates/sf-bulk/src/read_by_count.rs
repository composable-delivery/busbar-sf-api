//! [`ReadByCount`] and [`UncountedWay`].

use std::fmt;

use busbar_sf_rest::{NoSemiJoin, PagesPerRequest, Query, SelectedRecord};

use crate::job_threshold::JobThreshold;

/// A read of the records of a [`Query`] that chooses its way from the number of records the org
/// states with the first page.
///
/// [`BulkApiClient::read_by_count`](crate::BulkApiClient::read_by_count) sends it.
///
/// | The first page | The records after it |
/// |---|---|
/// | is the last | none: the read is one request |
/// | states fewer records than the [`JobThreshold`] | composite requests of the further pages |
/// | states as many or more | one query job for the whole query, whose records replace those of the first page |
/// | states no number, as for a big object | the [`UncountedWay`] given to [`new`](Self::new) |
/// | is of an object whose descriptor names the Tooling API | one request for each further page, whatever their number |
///
/// No org has been asked for the pages of a Tooling object by a composite request or a query job,
/// so neither is sent for one: the [`UncountedWay`], the [`JobThreshold`] and the
/// [`PagesPerRequest`] change nothing there. That holds also for an object such as `ApexClass`,
/// which the data API has too and a job could read.
///
/// A parent with no value in any selected field is `None` when a job reads it and present when
/// pages do: see the values of [`read_by_count`](crate::BulkApiClient::read_by_count).
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_bulk::{JobThreshold, ReadByCount, UncountedWay};
/// use busbar_sf_rest::{PagesPerRequest, Query};
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
///
/// let read = ReadByCount::new(Query::<PermissionSetAssignment>::new(), UncountedWay::Job)
///     .job_threshold(JobThreshold::new(100_000))
///     .pages_per_request(PagesPerRequest::Three);
/// ```
#[must_use]
pub struct ReadByCount<R: SelectedRecord, N = NoSemiJoin> {
    /// The query.
    pub(crate) query: Query<R, N>,
    /// The way when the org states no number of records.
    pub(crate) uncounted: UncountedWay,
    /// The fewest records read by a job.
    pub(crate) threshold: JobThreshold,
    /// The most pages of one composite request.
    pub(crate) pages: PagesPerRequest,
}

/// The way a [`ReadByCount`] reads the records after the first page when the org states no number
/// of records.
///
/// An org states none for a query of a big object, such as stored login events, that has more than
/// one page. The number may then be a few thousand or many millions, which only the caller can
/// judge, so there is no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UncountedWay {
    /// Composite requests of the further pages: sooner for some thousands of records.
    Pages,
    /// One query job: sooner and with fewer requests for a large number of records, and some
    /// seconds and three requests or more for a small one.
    Job,
}

impl<R: SelectedRecord, N> ReadByCount<R, N> {
    /// Returns the read of the records of `query`, which goes on as `uncounted` says when the org
    /// states no number of records.
    ///
    /// The threshold is [`JobThreshold::DEFAULT`] and a composite request has up to
    /// [`PagesPerRequest::Five`].
    ///
    /// The records of an object whose descriptor names the Tooling API are read one page per
    /// request, as [`ReadByCount`] says, so one function reads the records of an object of either
    /// API.
    ///
    /// # Examples
    ///
    /// ```
    /// use busbar_sf_bulk::{ReadByCount, UncountedWay};
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::package_install_request::PackageInstallRequest;
    ///
    /// let read = ReadByCount::new(Query::<PackageInstallRequest>::new(), UncountedWay::Pages);
    /// ```
    pub fn new(query: Query<R, N>, uncounted: UncountedWay) -> Self {
        Self {
            query,
            uncounted,
            threshold: JobThreshold::DEFAULT,
            pages: PagesPerRequest::default(),
        }
    }

    /// Reads by a query job from `threshold` records on.
    pub fn job_threshold(mut self, threshold: JobThreshold) -> Self {
        self.threshold = threshold;
        self
    }

    /// Asks for up to `most` pages in one composite request.
    pub fn pages_per_request(mut self, most: PagesPerRequest) -> Self {
        self.pages = most;
        self
    }
}

impl<R: SelectedRecord, N> Clone for ReadByCount<R, N> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            uncounted: self.uncounted,
            threshold: self.threshold,
            pages: self.pages,
        }
    }
}

impl<R: SelectedRecord, N> fmt::Debug for ReadByCount<R, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadByCount")
            .field("query", &self.query)
            .field("uncounted", &self.uncounted)
            .field("threshold", &self.threshold)
            .field("pages", &self.pages)
            .finish()
    }
}
