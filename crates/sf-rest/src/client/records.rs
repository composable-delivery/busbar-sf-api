use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::Record;

use crate::error::{Error, Result};
use crate::records::{
    CountQuery, Counted, GroupedQuery, GroupedRecord, GroupedRecords, NextGroups, NextPage,
    NoSemiJoin, Operation, Pages, PagesPerRequest, PagesRead, Query, RetrievedRecords,
    SelectedRecord, SemiJoinCount,
};
use crate::{RequestWay, SentRequest};

impl super::SalesforceRestClient {
    /// Returns the pages of the records `query` asks for, as a stream.
    ///
    /// The query goes to the query resource of the API that holds the object, the REST API or
    /// the Tooling API, as the object's descriptor states. No request is sent until the stream
    /// is polled.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`](crate::Error) when a request fails. When the org
    /// answered with errors, [`Error::api_errors`](crate::Error::api_errors) holds them and the
    /// HTTP status. When the org says another page follows and gives no address for it, the kind
    /// is [`ErrorKind::MissingNextPage`](crate::ErrorKind::MissingNextPage).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, SalesforceRestClient};
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SalesforceRestClient) -> Result<(), busbar_sf_rest::Error> {
    /// let mut pages = client.query_pages(Query::<PermissionSetAssignment>::new());
    /// while let Some(page) = pages.try_next().await? {
    ///     for assignment in &page.records {
    ///         println!("{:?}", assignment.assignee_id);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn query_pages<R, N>(&self, query: Query<R, N>) -> Pages<R>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        Pages::new(PagesRead::of_query(self.clone(), query, None))
    }

    /// Returns the pages after one already read, as a stream, with one request for each.
    ///
    /// `next` is the [`Page::next`](crate::Page::next) of the page before them, which may have come
    /// from any read of the first page, a composite batch among them.
    ///
    /// # Errors
    ///
    /// The stream ends with an error as that of [`query_pages`](Self::query_pages) does.
    pub fn pages_after<R>(&self, next: NextPage<R>) -> Pages<R>
    where
        R: SelectedRecord + Send + 'static,
    {
        let read = PagesRead::<R, NoSemiJoin>::after(self.clone(), next, None);
        Pages::new(read)
    }

    /// Returns the pages of the records `query` asks for, as [`query_pages`](Self::query_pages)
    /// does, with fewer requests: the first page alone, then up to `most` pages in each composite
    /// request.
    ///
    /// The pages are the same and arrive in the same order. A composite request asks for no more
    /// pages than the records left fill, when the org states their number, and for `most` when it
    /// does not. One page that is left alone is asked for alone. The answer to a composite request
    /// is held whole until its pages are given.
    ///
    /// No org has been asked for the further pages of an object of the Tooling API as parts, so each
    /// page of such an object is asked for alone, as [`query_pages`](Self::query_pages) does.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`](crate::Error) as that of
    /// [`query_pages`](Self::query_pages) does. When the org refuses a part, the pages before it
    /// are given first, and [`Error::api_errors`](crate::Error::api_errors) holds the errors and
    /// the HTTP status of the part. A part that asks for a page after the last is no error.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{PagesPerRequest, Query, SalesforceRestClient};
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignment;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SalesforceRestClient) -> busbar_sf_rest::Result<()> {
    /// let query = Query::<PermissionSetAssignment>::new();
    /// let mut pages = client.composite_pages(query, PagesPerRequest::Five);
    /// while let Some(page) = pages.try_next().await? {
    ///     for assignment in &page.records {
    ///         println!("{:?}", assignment.assignee_id);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn composite_pages<R, N>(&self, query: Query<R, N>, most: PagesPerRequest) -> Pages<R>
    where
        R: SelectedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        Pages::new(PagesRead::of_query(self.clone(), query, Some(most)))
    }

    /// Returns the pages after one already read, as [`composite_pages`](Self::composite_pages)
    /// reads those after the first, its first request included: `next` holds the number of records
    /// left, when the org states it. The pages of an object of the Tooling API are asked for one by
    /// one, as there.
    ///
    /// `next` is the [`Page::next`](crate::Page::next) of the page before them.
    ///
    /// # Errors
    ///
    /// The stream ends with an error as that of [`composite_pages`](Self::composite_pages) does.
    pub fn composite_pages_after<R>(&self, next: NextPage<R>, most: PagesPerRequest) -> Pages<R>
    where
        R: SelectedRecord + Send + 'static,
    {
        let read = PagesRead::<R, NoSemiJoin>::after(self.clone(), next, Some(most));
        Pages::new(read)
    }

    /// Returns what the org has for each of `ids`, in the order asked, as a stream: the record,
    /// read as `R`, or that the org gave none.
    ///
    /// One request asks for up to 2,000 IDs, the most an org takes, with the sObject Collections
    /// resource. More are asked for in several requests, one after the other, each sent when the
    /// stream is polled for a record it brings. `ids` is read as far as the next request needs. No
    /// ID sends no request.
    ///
    /// It does not compile for an object whose descriptor says it is not retrieveable, for an object
    /// of the Tooling API, or for a record type with no fields or whose `Field` is the field enum of
    /// another object than its `DESCRIPTOR`. The compiler reports each when it builds the code, not
    /// in `cargo check`. A [`RecordWithParent`](crate::RecordWithParent) is no [`Record`] and does
    /// not compile either.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`](crate::Error) when a request fails, after the records of
    /// the requests before it. When the org answered with errors,
    /// [`Error::api_errors`](crate::Error::api_errors) holds them and the HTTP status. The kind is
    /// [`ErrorKind::UnexpectedRecordCount`](crate::ErrorKind::UnexpectedRecordCount) when an answer
    /// does not have one record or null for each ID asked.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::SalesforceRestClient;
    /// use busbar_sf_types::record_id::RecordId;
    /// use busbar_sf_types::sobjects::user::User;
    /// use futures::TryStreamExt;
    ///
    /// # async fn example(client: SalesforceRestClient, ids: Vec<RecordId>) -> busbar_sf_rest::Result<()> {
    /// let mut users = client.retrieve_records::<User>(ids);
    /// while let Some(user) = users.try_next().await? {
    ///     match user.record {
    ///         Some(record) => println!("{}: {:?}", user.id, record.username),
    ///         None => println!("{}: no record", user.id),
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// An object of the Tooling API:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::SalesforceRestClient;
    /// use busbar_sf_types::sobjects::apex_class::ApexClass;
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = SalesforceRestClient::new("https://example.my.salesforce.com", "example")?;
    /// let classes = client.retrieve_records::<ApexClass>(["01p000000000001".parse()?]);
    /// # Ok(())
    /// # }
    /// ```
    pub fn retrieve_records<R>(
        &self,
        ids: impl IntoIterator<Item = RecordId, IntoIter: Send + 'static>,
    ) -> RetrievedRecords<R>
    where
        R: Record + Send + 'static,
    {
        const { RetrievedRecords::<R>::RECORD_TYPE_IS_RETRIEVABLE };
        RetrievedRecords::new(self.clone(), ids.into_iter())
    }

    /// Asks for the number of records of a query, with one request of its own.
    ///
    /// The request goes to the API that holds the object, the REST API or the Tooling API, as the
    /// object's descriptor states. [`batch`](Self::batch) sends the numbers of several queries in
    /// one request.
    ///
    /// A failure is the [`reply`](Counted::reply), so the [`request`](Counted::request) is stated
    /// either way. When the org answered with errors,
    /// [`Error::api_errors`](crate::Error::api_errors) holds them and the HTTP status. An org
    /// refuses to count the records of a big object, as [`CountQuery`] says.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, QueryField, SalesforceRestClient};
    /// use busbar_sf_types::sobjects::user::{User, UserField};
    ///
    /// # async fn example(client: SalesforceRestClient) -> Result<(), Box<dyn std::error::Error>> {
    /// let active = Query::<User>::new().matching(UserField::IsActive.equals(true))?;
    /// let counted = client.count(active.count()).await;
    /// println!("{} active users", counted.reply?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn count<R, N>(&self, query: CountQuery<R, N>) -> Counted
    where
        R: SelectedRecord,
        N: SemiJoinCount,
    {
        let (request, body) = self.send(RequestWay::Alone, &query).await;
        let reply = body.map(|body| body.total_size());
        Counted { reply, request }
    }

    /// Returns every group `query` asks for, one record for each, as a stream.
    ///
    /// Each answer takes one request of its own. When one is full, the next asks again from the
    /// last value of one group field, as [`GroupedQuery`] says, and each group is given once.
    /// No request is sent until the stream is polled.
    ///
    /// # Errors
    ///
    /// The stream ends with an [`Error`](crate::Error) when a request fails. When the org answered
    /// with errors, [`Error::api_errors`](crate::Error::api_errors) holds them and the HTTP status.
    ///
    /// It ends with one too when an answer is full, so that groups may follow it, and no request can
    /// ask for them. The groups of the full answer, each of them whole, are given before it. The
    /// kind is [`ErrorKind::KeyFillsAnswer`](crate::ErrorKind::KeyFillsAnswer) when they all have
    /// one value of the group field the read goes on from, and
    /// [`ErrorKind::KeyNotContinued`](crate::ErrorKind::KeyNotContinued) when there is no such
    /// field.
    pub fn grouped_records<G, N>(&self, query: GroupedQuery<G, N>) -> GroupedRecords<G>
    where
        G: GroupedRecord + Send + 'static,
        N: SemiJoinCount,
    {
        GroupedRecords::new(self.clone(), query.into_request())
    }

    /// Returns the groups after those of one answer already read, as
    /// [`grouped_records`](Self::grouped_records) reads them.
    ///
    /// `next` is the [`GroupedPage::next`](crate::GroupedPage::next) of the answer before them.
    ///
    /// # Errors
    ///
    /// The stream ends with an error as that of [`grouped_records`](Self::grouped_records) does.
    pub fn grouped_records_after<G>(&self, next: NextGroups<G>) -> GroupedRecords<G>
    where
        G: GroupedRecord + Send + 'static,
    {
        GroupedRecords::new(self.clone(), next.into_request())
    }

    /// Sends `operation` as `way` says, and returns the request with its reply.
    pub(crate) async fn send<O: Operation>(
        &self,
        way: RequestWay,
        operation: &O,
    ) -> (SentRequest, Result<O::Reply>) {
        let mut request = SentRequest::new(way, 0, None);
        let answered = async {
            let response = self
                .client
                .execute(operation.request(&self.client)?)
                .await?;
            request.sends = response.sends();
            request.api_usage = response.api_usage();
            response.json().await
        };
        let reply = answered.await;
        if let Err(error) = &reply {
            // An error with no count is of building the request, which was not sent.
            request.sends = error.sends().unwrap_or(0);
        }
        (request, reply.map_err(Error::from))
    }
}
