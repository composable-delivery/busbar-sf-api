//! [`ResultsPage`]: one page of the results of a query job.

use std::num::NonZeroU32;

use busbar_sf_client::{
    Error as ClientError, ErrorKind as ClientErrorKind, RequestBuilder, Response, ResponseBody,
    RetryPolicy, SalesforceClient,
};

use crate::csv_rows::{CsvRow, CsvRows};
use crate::error::{Error, ErrorKind, Result};
use crate::query_job::QueryJobId;

/// The place of a page in the results, as the page before it gives it (`Sforce-Locator`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Locator(String);

/// One page of the results of a query job, and the records of it that have been given.
#[derive(Debug)]
pub(crate) struct ResultsPage {
    /// The job.
    job: QueryJobId,
    /// The place of the page; `None` for the first.
    locator: Option<Locator>,
    /// The records of the pages before it.
    records_before: u64,
    /// The records of this page that have been given.
    given: u64,
    /// The times the page is asked for again after its body stopped; `None` for never.
    repeats: Option<RetryPolicy>,
}

/// The answer to the request for a page, with the records still to be read.
pub(crate) struct ArrivingPage {
    /// The page.
    page: ResultsPage,
    /// The lines of the body still to be read.
    rows: CsvRows,
    /// The records of the body that have been read.
    read: u64,
    /// The records of the page (`Sforce-NumberOfRecords`); `None` when the answer does not state
    /// them.
    stated: Option<u64>,
    /// The place of the page after it; `None` for the last page.
    next: Option<Locator>,
}

impl ResultsPage {
    /// Returns the first page of the results of `job`, asked for again as `repeats` says.
    pub(crate) fn first(job: QueryJobId, repeats: Option<RetryPolicy>) -> Self {
        Self {
            job,
            locator: None,
            records_before: 0,
            given: 0,
            repeats,
        }
    }

    /// Returns the request of the page, of at most `page_size` records.
    pub(crate) fn request(
        &self,
        client: &SalesforceClient,
        page_size: Option<NonZeroU32>,
    ) -> RequestBuilder {
        let url = client.bulk_url(&format!("query/{}/results", self.job));
        let mut request = client.get(&url).header("Accept", "text/csv");
        if let Some(Locator(locator)) = &self.locator {
            request = request.query("locator", locator);
        }
        if let Some(records) = page_size {
            request = request.query("maxRecords", records.to_string());
        }
        request
    }

    /// Returns the page, arriving in `response`.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::MissingLocator`] when the answer does not say whether another page
    /// follows.
    pub(crate) fn arriving(self, response: Response<ResponseBody>) -> Result<ArrivingPage> {
        const LAST_PAGE: &str = "null";

        let next = match response.sforce_locator() {
            None => return Err(Error::new(ErrorKind::MissingLocator)),
            Some(LAST_PAGE) => None,
            Some(locator) => Some(Locator(locator.to_owned())),
        };
        let stated = response
            .header("sforce-numberofrecords")
            .and_then(|records| records.parse().ok());
        Ok(ArrivingPage {
            page: self,
            rows: CsvRows::new(response.into_body()),
            read: 0,
            stated,
            next,
        })
    }

    /// Waits until the page is asked for again, after its body stopped with `error`.
    ///
    /// # Errors
    ///
    /// Returns `error` when it is not one of a body that stopped part-way or the client sends no
    /// request again, and [`RetriesExhausted`](ClientErrorKind::RetriesExhausted) when no
    /// repeat is left.
    pub(crate) async fn next_after(mut self, error: ClientError) -> Result<Self> {
        let Some(repeats) = self.repeats.as_mut().filter(|_| error.is_retryable()) else {
            return Err(error.into());
        };
        let Some(delay) = repeats.next_delay(None) else {
            let attempts = repeats.attempt();
            let kind = ClientErrorKind::RetriesExhausted { attempts };
            return Err(ClientError::with_source(kind, error).into());
        };
        tokio::time::sleep(delay).await;
        Ok(self)
    }
}

impl ArrivingPage {
    /// Returns the header line, or `None` for an empty body. It is read before any record.
    pub(crate) async fn header(&mut self) -> busbar_sf_client::Result<Option<CsvRow<'_>>> {
        self.rows.next().await
    }

    /// Returns the next record that no earlier answer gave, after its place in the whole
    /// results, the first being 1; `None` after the last.
    ///
    /// # Errors
    ///
    /// Returns the error the body stopped with.
    pub(crate) async fn next_record(
        &mut self,
    ) -> busbar_sf_client::Result<Option<(u64, CsvRow<'_>)>> {
        while self.read < self.page.given {
            if self.rows.next().await?.is_none() {
                return Ok(None);
            }
            self.read += 1;
        }
        let Some(row) = self.rows.next().await? else {
            return Ok(None);
        };
        self.read += 1;
        self.page.given = self.read;
        Ok(Some((self.page.records_before + self.read, row)))
    }

    /// Returns the page, to be asked for again.
    pub(crate) fn into_page(self) -> ResultsPage {
        self.page
    }

    /// Returns the page after this one, whose body has ended, or `None` after the last.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::IncompletePage`] when the body has another number of records than
    /// the answer states, or fewer than an earlier answer gave.
    pub(crate) fn into_next(self) -> Result<Option<ResultsPage>> {
        let stated = self.stated.unwrap_or(self.read).max(self.page.given);
        if stated != self.read {
            return Err(Error::new(ErrorKind::IncompletePage {
                stated,
                read: self.read,
            }));
        }
        Ok(self.next.map(|locator| ResultsPage {
            job: self.page.job,
            locator: Some(locator),
            records_before: self.page.records_before + self.read,
            given: 0,
            repeats: self.page.repeats.map(|mut repeats| {
                repeats.reset();
                repeats
            }),
        }))
    }
}
