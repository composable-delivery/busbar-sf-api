//! [`Query`].

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::num::NonZeroU32;

use busbar_sf_client::{RequestBuilder, SalesforceClient};
use busbar_sf_types::sobjects::SObjectApi;

use super::operation::{Operation, PageSize};
use super::page::Body;
use super::selected_record::sealed::Parents;
use super::semi_join::Conjunct;
use super::semi_join_count::sealed::Plus;
use super::subquery::Where;
use super::{BuildQueryError, CountQuery, NoSemiJoin, Order, Page, QueryCondition, SelectedRecord};
use crate::batch::{BatchPart, BatchResource};
use crate::error::{Error, Result};

/// A query of the records of one object, read as `R`.
///
/// It selects the [`FIELDS`](busbar_sf_types::sobjects::Record::FIELDS) of `R` from the object
/// of its [`DESCRIPTOR`](busbar_sf_types::sobjects::Record::DESCRIPTOR), so a record type with a
/// few of an object's fields asks the org for those alone.
/// [`SalesforceRestClient::query_pages`](crate::SalesforceRestClient::query_pages) sends it.
///
/// In a record type written by hand, list in `FIELDS` every member the struct reads. The compiler
/// does not compare the two: an `Option` member whose field is left out is read as `None`, the
/// same as a field with no value in the org.
///
/// `N` is the number of semi-joins in the query, a [`SemiJoinCount`](super::SemiJoinCount).
/// [`new`](Self::new) begins with none and [`matching`](Self::matching) adds those of its
/// condition.
///
/// The Tooling API answers a query that selects `FullName` or `Metadata` only when it has one
/// record. The generated record of an object with either, such as `ApexClass`, therefore reads
/// one record at a time, and a record type without them reads many.
///
/// # Examples
///
/// A record type with three fields of a generated one, and the newest hundred of its active
/// records:
///
/// ```
/// use busbar_sf_rest::{Query, QueryField};
/// use busbar_sf_types::record_id::RecordId;
/// use busbar_sf_types::sobjects::permission_set_assignment::{
///     PermissionSetAssignment, PermissionSetAssignmentField,
/// };
/// use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
/// use serde::Deserialize;
///
/// /// The user and the permission set of an assignment.
/// #[derive(Debug, Deserialize)]
/// struct Assignment {
///     /// `Id`.
///     #[serde(rename = "Id")]
///     id: RecordId,
///     /// `AssigneeId`.
///     #[serde(rename = "AssigneeId")]
///     assignee: RecordId,
///     /// `PermissionSetId`.
///     #[serde(rename = "PermissionSetId")]
///     permission_set: Option<RecordId>,
/// }
///
/// impl Record for Assignment {
///     const DESCRIPTOR: &'static SObjectDescriptor = PermissionSetAssignment::DESCRIPTOR;
///     type Field = PermissionSetAssignmentField;
///     const FIELDS: &'static [PermissionSetAssignmentField] = &[
///         PermissionSetAssignmentField::Id,
///         PermissionSetAssignmentField::AssigneeId,
///         PermissionSetAssignmentField::PermissionSetId,
///     ];
/// }
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let query = Query::<Assignment>::new()
///     .matching(PermissionSetAssignmentField::IsActive.equals(true))?
///     .ordered_by(PermissionSetAssignmentField::SystemModstamp.descending())?
///     .limit(100);
/// # Ok(())
/// # }
/// ```
///
/// A record type of an object of the Tooling API, without `FullName` and `Metadata`:
///
/// ```
/// use busbar_sf_rest::Query;
/// use busbar_sf_types::sobjects::apex_class::{ApexClass, ApexClassField};
/// use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
/// use serde::Deserialize;
///
/// /// The name of an Apex class.
/// #[derive(Debug, Deserialize)]
/// struct ClassName {
///     /// `Name`.
///     #[serde(rename = "Name")]
///     name: Option<String>,
/// }
///
/// impl Record for ClassName {
///     const DESCRIPTOR: &'static SObjectDescriptor = ApexClass::DESCRIPTOR;
///     type Field = ApexClassField;
///     const FIELDS: &'static [ApexClassField] = &[ApexClassField::Name];
/// }
///
/// let query = Query::<ClassName>::new();
/// ```
#[must_use]
pub struct Query<R: SelectedRecord, N = NoSemiJoin> {
    /// The conditions on the records, which all hold; empty for every record.
    conjuncts: Vec<Conjunct>,
    /// The orders, the first given deciding first.
    orders: Vec<Order<R::Field>>,
    /// The most records of the whole query; `None` for no limit.
    limit: Option<u32>,
    /// The page size asked for; `None` for the org's own.
    page_size: Option<PageSize>,
    /// Whether deleted and archived records are read too.
    deleted: Deleted,
    /// The record type.
    record: PhantomData<fn() -> R>,
    /// The number of semi-joins.
    count: PhantomData<fn() -> N>,
}

/// Whether a query reads deleted and archived records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Deleted {
    /// They are left out: the `query` resource.
    #[default]
    Excluded,
    /// They are read too: the `queryAll` resource.
    Included,
}

impl<R: SelectedRecord> Query<R> {
    /// Returns the query of every record of the object.
    ///
    /// It does not compile for an object whose descriptor says it is not queryable, for a record
    /// type or a parent type with no fields or whose `Field` is the field enum of another object
    /// than its `DESCRIPTOR`, or for a record with two parents of one relationship name. The
    /// compiler reports each when it builds the code, not in `cargo check`.
    ///
    /// # Examples
    ///
    /// An object that is not queryable:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::user::{User, UserField};
    /// use busbar_sf_types::sobjects::{Record, SObjectApi, SObjectDescriptor};
    ///
    /// static NOT_QUERYABLE: SObjectDescriptor =
    ///     SObjectDescriptor::new("User", "User", "example", "example", SObjectApi::Rest)
    ///         .with_queryable(false);
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl Record for Example {
    ///     const DESCRIPTOR: &'static SObjectDescriptor = &NOT_QUERYABLE;
    ///     type Field = UserField;
    ///     const FIELDS: &'static [UserField] = &[UserField::Id];
    /// }
    ///
    /// let query = Query::<Example>::new();
    /// ```
    ///
    /// The descriptor of one object and the field enum of another:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
    /// use busbar_sf_types::sobjects::user::User;
    /// use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl Record for Example {
    ///     const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    ///     type Field = PermissionSetAssignmentField;
    ///     const FIELDS: &'static [PermissionSetAssignmentField] =
    ///         &[PermissionSetAssignmentField::Id];
    /// }
    ///
    /// let query = Query::<Example>::new();
    /// ```
    ///
    /// One reference followed twice:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{Query, RecordWithParent};
    /// use busbar_sf_types::sobjects::user::{references, User};
    ///
    /// type Managed = RecordWithParent<User, references::Manager, User>;
    ///
    /// let query = Query::<RecordWithParent<Managed, references::Manager, User>>::new();
    /// ```
    pub fn new() -> Self {
        const { Self::RECORD_TYPE_IS_SELECTABLE };
        Self {
            conjuncts: Vec::new(),
            orders: Vec::new(),
            limit: None,
            page_size: None,
            deleted: Deleted::default(),
            record: PhantomData,
            count: PhantomData,
        }
    }
}

impl<R: SelectedRecord, N> Query<R, N> {
    /// The rules of a record type a query selects, which the compiler checks where this is named.
    const RECORD_TYPE_IS_SELECTABLE: () = {
        assert!(
            R::OBJECT.queryable,
            "the object of this record type is not queryable"
        );
        assert!(
            matches!(R::OBJECT.api, SObjectApi::Rest | SObjectApi::Tooling),
            "this crate knows no query resource of the object's API"
        );
        assert!(
            R::HAS_FIELDS,
            "this record type, or that of its parent, has no fields"
        );
        assert!(
            R::FIELDS_ARE_OF_OBJECT,
            "the descriptor and the field enum of this record type, or of that of its parent, \
             are of two objects"
        );
        assert!(
            !Parents::repeat(R::PARENTS),
            "this record type has two parents of one relationship name"
        );
    };

    /// Returns the same query for another record type of its object.
    ///
    /// Every condition, order and semi-join is kept, and so are the limit, the page size and the
    /// choice of deleted records. Only the fields selected change, to those of `S`.
    ///
    /// `S` is any record type with the field enum of `R`: one with fewer fields, or a
    /// [`RecordWithParent`](super::RecordWithParent). A record type of another object does not
    /// compile. Neither does one that [`new`](Query::new) refuses, which the compiler reports when
    /// it builds the code, not in `cargo check`.
    ///
    /// # Examples
    ///
    /// The names of the active users, without the alias when the org refuses a field:
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, QueryField, SalesforceRestClient, StatusCode};
    /// use busbar_sf_types::sobjects::user::{User, UserField};
    /// use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
    /// use futures::TryStreamExt;
    /// use serde::Deserialize;
    ///
    /// /// The name of a user.
    /// #[derive(Debug, Deserialize)]
    /// struct UserName {
    ///     /// `Username`.
    ///     #[serde(rename = "Username")]
    ///     username: Option<String>,
    /// }
    ///
    /// impl Record for UserName {
    ///     const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    ///     type Field = UserField;
    ///     const FIELDS: &'static [UserField] = &[UserField::Username];
    /// }
    ///
    /// /// The name and the alias of a user.
    /// #[derive(Debug, Deserialize)]
    /// struct UserAlias {
    ///     /// `Username`.
    ///     #[serde(rename = "Username")]
    ///     username: Option<String>,
    ///     /// `Alias`.
    ///     #[serde(rename = "Alias")]
    ///     alias: Option<String>,
    /// }
    ///
    /// impl Record for UserAlias {
    ///     const DESCRIPTOR: &'static SObjectDescriptor = User::DESCRIPTOR;
    ///     type Field = UserField;
    ///     const FIELDS: &'static [UserField] = &[UserField::Username, UserField::Alias];
    /// }
    ///
    /// # async fn example(client: SalesforceRestClient) -> Result<(), Box<dyn std::error::Error>> {
    /// let query = Query::<UserAlias>::new().matching(UserField::IsActive.equals(true))?;
    /// match client.query_pages(query.clone()).try_next().await {
    ///     Ok(page) => println!("{page:?}"),
    ///     Err(error)
    ///         if error.api_errors().is_some_and(|answer| {
    ///             let mut codes = answer.errors.iter().map(|error| error.code.listed());
    ///             codes.any(|code| code == Some(StatusCode::INVALIDFIELD))
    ///         }) =>
    ///     {
    ///         let mut pages = client.query_pages(query.reading_as::<UserName>());
    ///         println!("{:?}", pages.try_next().await?);
    ///     }
    ///     Err(error) => return Err(error.into()),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A record type of another object:
    ///
    /// ```compile_fail,E0271
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::permission_set::PermissionSet;
    /// use busbar_sf_types::sobjects::user::User;
    ///
    /// let query = Query::<User>::new().reading_as::<PermissionSet>();
    /// ```
    ///
    /// The field enum of the object with the descriptor of another:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::permission_set::PermissionSet;
    /// use busbar_sf_types::sobjects::user::{User, UserField};
    /// use busbar_sf_types::sobjects::{Record, SObjectDescriptor};
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl Record for Example {
    ///     const DESCRIPTOR: &'static SObjectDescriptor = PermissionSet::DESCRIPTOR;
    ///     type Field = UserField;
    ///     const FIELDS: &'static [UserField] = &[UserField::Id];
    /// }
    ///
    /// let query = Query::<User>::new().reading_as::<Example>();
    /// ```
    pub fn reading_as<S>(self) -> Query<S, N>
    where
        S: SelectedRecord<Field = R::Field>,
    {
        const { Query::<S, N>::RECORD_TYPE_IS_SELECTABLE };
        Query {
            conjuncts: self.conjuncts,
            orders: self.orders,
            limit: self.limit,
            page_size: self.page_size,
            deleted: self.deleted,
            record: PhantomData,
            count: PhantomData,
        }
    }

    /// Narrows the records to those `condition` holds for, and those every condition given
    /// before holds for.
    ///
    /// It does not compile when the query would have a third semi-join; see
    /// [`SemiJoinCount`](super::SemiJoinCount).
    ///
    /// # Errors
    ///
    /// Returns [`BuildQueryError`] when the condition has a field that is not filterable, a
    /// value of a type its field does not hold, an empty list, or a semi-join by a field that
    /// holds no record ID or the IDs of another object than the subquery selects.
    pub fn matching<C>(
        mut self,
        condition: C,
    ) -> std::result::Result<Query<R, <C::SemiJoins as Plus<N>>::Sum>, BuildQueryError>
    where
        C: QueryCondition<R::Field>,
        C::SemiJoins: Plus<N>,
    {
        let conjuncts = condition.into_conjuncts();
        conjuncts
            .iter()
            .try_for_each(|conjunct| conjunct.check(R::OBJECT))?;
        self.conjuncts.extend(conjuncts);
        Ok(Query {
            conjuncts: self.conjuncts,
            orders: self.orders,
            limit: self.limit,
            page_size: self.page_size,
            deleted: self.deleted,
            record: PhantomData,
            count: PhantomData,
        })
    }

    /// Orders the records by `order`, among those that every order given before leaves equal.
    ///
    /// # Errors
    ///
    /// Returns [`BuildQueryError::NotSortable`] when the field is not sortable.
    pub fn ordered_by(
        mut self,
        order: Order<R::Field>,
    ) -> std::result::Result<Self, BuildQueryError> {
        order.check()?;
        self.orders.push(order);
        Ok(self)
    }

    /// Limits the whole query to `records` records.
    pub fn limit(mut self, records: u32) -> Self {
        self.limit = Some(records);
        self
    }

    /// Asks for pages of `records` records.
    ///
    /// The org decides the size of each page, and may give another. The size goes to:
    ///
    /// | The read | The size is |
    /// |---|---|
    /// | [`query_pages`](crate::SalesforceRestClient::query_pages) | the `Sforce-Query-Options` header of each request |
    /// | [`composite_pages`](crate::SalesforceRestClient::composite_pages) | that header of the first request and of each part after it |
    /// | the first page as a part of a composite batch | not sent, as a part of a batch has no headers; the pages after it ask for the size |
    /// | `BulkApiClient::query_records` of `busbar-sf-bulk` | the most records of one page of the results (`maxRecords`) |
    /// | `BulkApiClient::read_by_count` of `busbar-sf-bulk` | that of its pages, and never of the results of its job |
    ///
    /// # Examples
    ///
    /// ```
    /// use std::num::NonZeroU32;
    ///
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::user::User;
    ///
    /// const PAGE: NonZeroU32 = NonZeroU32::new(500).unwrap();
    ///
    /// let query = Query::<User>::new().page_size(PAGE);
    /// assert_eq!(query.asked_page_size(), Some(PAGE));
    /// ```
    pub fn page_size(mut self, records: NonZeroU32) -> Self {
        self.page_size = Some(PageSize(records));
        self
    }

    /// Reads deleted and archived records too.
    ///
    /// The query goes to the `queryAll` resource, which the Tooling API does not have, so it
    /// does not compile for an object whose descriptor says it is of the Tooling API. The
    /// compiler reports it when it builds the code, not in `cargo check`.
    ///
    /// # Examples
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::Query;
    /// use busbar_sf_types::sobjects::apex_class::ApexClass;
    ///
    /// let query = Query::<ApexClass>::new().including_deleted();
    /// ```
    pub fn including_deleted(mut self) -> Self {
        const {
            assert!(
                matches!(R::OBJECT.api, SObjectApi::Rest),
                "the Tooling API has no queryAll resource"
            );
        }
        self.deleted = Deleted::Included;
        self
    }

    /// Returns the request of the number of records this query asks for, `SELECT COUNT()` with the
    /// same conditions, limit and choice of deleted records.
    ///
    /// The orders are left out, as they change no number.
    /// [`SalesforceRestClient::count`](crate::SalesforceRestClient::count) sends it alone, and
    /// [`batch`](crate::SalesforceRestClient::batch) as a part of a composite batch.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use busbar_sf_rest::{Query, QueryField};
    /// use busbar_sf_types::sobjects::user::{User, UserField};
    ///
    /// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
    /// let active = Query::<User>::new()
    ///     .matching(UserField::IsActive.equals(true))?
    ///     .count();
    /// # Ok(())
    /// # }
    /// ```
    pub fn count(&self) -> CountQuery<R, N> {
        CountQuery::new(self.clone())
    }

    /// Returns each selected field as SOQL writes it, in the order selected.
    fn paths() -> Vec<String> {
        R::fields().iter().map(ToString::to_string).collect()
    }

    /// Returns the records of a page, as [`page_size`](Self::page_size) asks for them, or `None`
    /// when the query leaves the size to the org.
    #[must_use]
    pub fn asked_page_size(&self) -> Option<NonZeroU32> {
        self.page_size.map(|PageSize(records)| records)
    }

    /// Returns the page size asked for.
    pub(super) fn asked_page(&self) -> Option<PageSize> {
        self.page_size
    }

    /// Returns whether the query reads deleted and archived records too, as
    /// [`including_deleted`](Self::including_deleted) asks.
    #[must_use]
    pub fn includes_deleted(&self) -> bool {
        self.deleted == Deleted::Included
    }

    /// Returns the query as SOQL.
    ///
    /// It is the text the org receives. The [`page_size`](Self::page_size) and
    /// [`including_deleted`](Self::including_deleted) are not part of it.
    #[must_use]
    pub fn soql(&self) -> String {
        let mut soql = self.selecting(&Self::paths().join(", "));
        if !self.orders.is_empty() {
            let orders: Vec<String> = self.orders.iter().map(Order::soql).collect();
            soql.push_str(" ORDER BY ");
            soql.push_str(&orders.join(", "));
        }
        self.limited(soql)
    }

    /// Returns the SOQL that selects `selected` from the records the conditions hold for.
    fn selecting(&self, selected: &str) -> String {
        let object = R::OBJECT.api_name;
        format!("SELECT {selected} FROM {object}{}", Where(&self.conjuncts))
    }

    /// Returns `soql` with the limit of the query.
    fn limited(&self, soql: String) -> String {
        match self.limit {
            Some(limit) => format!("{soql} LIMIT {limit}"),
            None => soql,
        }
    }

    /// Returns the address that answers with the number of records.
    pub(super) fn counted_resource(&self) -> QueryResource {
        self.resource_of(self.limited(self.selecting("COUNT()")))
    }

    /// Returns the address of the query resource for `soql`.
    fn resource_of(&self, soql: String) -> QueryResource {
        QueryResource {
            path: match (R::OBJECT.api, self.deleted) {
                (SObjectApi::Tooling, _) => &["tooling", "query"],
                (_, Deleted::Excluded) => &["query"],
                (_, Deleted::Included) => &["queryAll"],
            },
            soql,
        }
    }
}

impl<R: SelectedRecord, N> Operation for Query<R, N> {
    type Reply = Body<R>;

    fn request(&self, client: &SalesforceClient) -> busbar_sf_client::Result<RequestBuilder> {
        let resource = self.resource_of(self.soql());
        Ok(resource.request(client, self.page_size))
    }
}

/// The address of a query resource with the text of a query.
#[derive(Debug)]
pub struct QueryResource {
    /// The names of the path.
    path: &'static [&'static str],
    /// The query.
    soql: String,
}

impl QueryResource {
    /// Returns the address that answers `soql` with records that are not deleted, of the REST API.
    pub(super) fn of_data_api(soql: String) -> Self {
        Self {
            path: &["query"],
            soql,
        }
    }

    /// Returns the request of this address alone, for pages of `page_size`.
    pub(super) fn request(
        self,
        client: &SalesforceClient,
        page_size: Option<PageSize>,
    ) -> RequestBuilder {
        let request = client.get(&client.rest_url(&self.path.join("/")));
        PageSize::ask(page_size, request.query("q", self.soql))
    }
}

impl BatchResource for QueryResource {
    fn segments(&self) -> impl IntoIterator<Item = Cow<'_, str>> {
        self.path.iter().copied().map(Cow::Borrowed)
    }

    fn parameters(&self) -> impl IntoIterator<Item = (Cow<'_, str>, Cow<'_, str>)> {
        [(Cow::Borrowed("q"), Cow::Borrowed(self.soql.as_str()))]
    }
}

/// The first page of the query. A page that is not the last holds the page after it in
/// [`Page::next`].
impl<R: SelectedRecord, N> BatchPart for Query<R, N> {
    type Resource = QueryResource;
    type Answer = Body<R>;
    type Reply = Page<R>;
    type Error = Error;

    fn resource(&self) -> Self::Resource {
        self.resource_of(self.soql())
    }

    fn read(&self, answer: Self::Answer) -> Result<Self::Reply> {
        answer.into_first_page(self.asked_page(), None)
    }
}

impl<R: SelectedRecord> Default for Query<R> {
    /// Returns the query of every record of the object, as [`new`](Self::new) does.
    fn default() -> Self {
        Self::new()
    }
}

impl<R: SelectedRecord, N> Clone for Query<R, N> {
    fn clone(&self) -> Self {
        Self {
            conjuncts: self.conjuncts.clone(),
            orders: self.orders.clone(),
            limit: self.limit,
            page_size: self.page_size,
            deleted: self.deleted,
            record: PhantomData,
            count: PhantomData,
        }
    }
}

impl<R: SelectedRecord, N> fmt::Debug for Query<R, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Query")
            .field("object", &R::OBJECT.api_name)
            .field("fields", &Self::paths())
            .field("conjuncts", &self.conjuncts)
            .field("orders", &self.orders)
            .field("limit", &self.limit)
            .field("page_size", &self.page_size)
            .field("deleted", &self.deleted)
            .finish()
    }
}
