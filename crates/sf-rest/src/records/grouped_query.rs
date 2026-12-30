//! [`GroupedQuery`].

use std::convert::Infallible;
use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{SObjectApi, SObjectDescriptor};

use super::column_alias::{is_field_of, is_name, is_record_attributes, is_reserved};
use super::grouped_page::GroupedBody;
use super::grouped_request::GroupedRequest;
use super::member_names::MemberNames;
use super::query::QueryResource;
use super::semi_join::Conjunct;
use super::semi_join_count::sealed::Plus;
use super::{BuildQueryError, GroupField, GroupedPage, GroupedRecord, NoSemiJoin, QueryCondition};
use crate::batch::BatchPart;

/// A query with `GROUP BY` of the records of one object, read as `G`.
///
/// It selects the [`GROUPS`](GroupedRecord::GROUPS) and the
/// [`AGGREGATES`](GroupedRecord::AGGREGATES) of `G`.
/// [`SalesforceRestClient::grouped_records`](crate::SalesforceRestClient::grouped_records) reads
/// every group, and [`batch`](crate::SalesforceRestClient::batch) sends the query as a part of a
/// composite batch, whose reply is a [`GroupedPage`].
///
/// `N` is the number of semi-joins in the query, as in a [`Query`](super::Query).
///
/// # The groups of one answer
///
/// An org answers a query with `GROUP BY` with at most 2,000 groups and gives no next page. The
/// query asks for that many. When an answer has them all, the read asks again from the last value of
/// one [group field](GroupedRecord#more-than-one-answer): the groups of that value are left out of
/// the full answer and read again whole, so each group is given once. The groups with
/// no value come first and are not asked for again.
///
/// The answers are separate queries, so a record that changes between two of them can be counted
/// in both or in neither.
///
/// # No query job and no composite request
///
/// An org refuses a query job with `GROUP BY`, and a composite request of pages follows a next
/// page, which a grouped answer does not have. A `GroupedQuery` is no [`Query`](super::Query), so
/// neither compiles:
///
/// ```compile_fail,E0308
/// use busbar_sf_rest::{GroupedQuery, GroupedRecord, PagesPerRequest, SalesforceRestClient};
///
/// fn read<G: GroupedRecord>(client: SalesforceRestClient, query: GroupedQuery<G>) {
///     let pages = client.composite_pages(query, PagesPerRequest::Five);
/// }
/// ```
///
/// # Examples
///
/// The number of active users of each profile:
///
/// ```no_run
/// use busbar_sf_rest::{
///     Aggregate, GroupField, GroupedQuery, GroupedRecord, QueryField, SalesforceRestClient,
/// };
/// use busbar_sf_types::record_id::RecordId;
/// use busbar_sf_types::sobjects::user::UserField;
/// use futures::TryStreamExt;
/// use serde::Deserialize;
///
/// /// The users of one profile.
/// #[derive(Debug, Deserialize)]
/// struct ProfileUsers {
///     /// `ProfileId`.
///     #[serde(rename = "ProfileId")]
///     profile: Option<RecordId>,
///     /// `COUNT(Id)`.
///     users: u64,
/// }
///
/// impl GroupedRecord for ProfileUsers {
///     type Field = UserField;
///     const GROUPS: &'static [GroupField<UserField>] = &[GroupField::new(&UserField::ProfileId)];
///     const AGGREGATES: &'static [Aggregate<UserField>] = &[Aggregate::count("users")];
/// }
///
/// # async fn example(client: SalesforceRestClient) -> Result<(), Box<dyn std::error::Error>> {
/// let query = GroupedQuery::<ProfileUsers>::new()?.matching(UserField::IsActive.equals(true))?;
/// let mut profiles = client.grouped_records(query);
/// while let Some(profile) = profiles.try_next().await? {
///     println!("{:?}: {} users", profile.profile, profile.users);
/// }
/// # Ok(())
/// # }
/// ```
#[must_use]
pub struct GroupedQuery<G: GroupedRecord, N = NoSemiJoin> {
    /// The request of the first answer.
    request: GroupedRequest<G>,
    /// The number of semi-joins.
    count: PhantomData<fn() -> N>,
}

impl<G: GroupedRecord> GroupedQuery<G> {
    /// Returns the query of every group of every record of the object.
    ///
    /// It does not compile for an object that is not queryable or is of the Tooling API, for a
    /// type with neither a group field nor an aggregate, or for an alias that breaks a rule of
    /// [`GroupedRecord`](GroupedRecord#aliases). The compiler reports each when it builds the
    /// code, not in `cargo check`.
    ///
    /// # Errors
    ///
    /// Returns [`BuildQueryError::NotGroupable`] for a group field whose descriptor says it is not
    /// groupable, [`BuildQueryError::GroupedTwice`] for one listed twice,
    /// [`BuildQueryError::NotAggregatable`] for a sum of a field that holds no number,
    /// and [`BuildQueryError::ColumnNotRead`] for a column that no member of `G` reads.
    ///
    /// # Examples
    ///
    /// A reserved word as an alias:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{Aggregate, GroupField, GroupedQuery, GroupedRecord};
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl GroupedRecord for Example {
    ///     type Field = UserField;
    ///     const GROUPS: &'static [GroupField<UserField>] = &[];
    ///     const AGGREGATES: &'static [Aggregate<UserField>] = &[Aggregate::count("limit")];
    /// }
    ///
    /// let query = GroupedQuery::<Example>::new();
    /// ```
    ///
    /// One alias twice:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{Aggregate, GroupField, GroupedQuery, GroupedRecord};
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl GroupedRecord for Example {
    ///     type Field = UserField;
    ///     const GROUPS: &'static [GroupField<UserField>] = &[];
    ///     const AGGREGATES: &'static [Aggregate<UserField>] = &[
    ///         Aggregate::count("users"),
    ///         Aggregate::count_distinct(&UserField::ProfileId, "Users"),
    ///     ];
    /// }
    ///
    /// let query = GroupedQuery::<Example>::new();
    /// ```
    ///
    /// The name of a field of the object as an alias:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{Aggregate, GroupField, GroupedQuery, GroupedRecord};
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl GroupedRecord for Example {
    ///     type Field = UserField;
    ///     const GROUPS: &'static [GroupField<UserField>] = &[GroupField::new(&UserField::Alias)];
    ///     const AGGREGATES: &'static [Aggregate<UserField>] = &[Aggregate::count("alias")];
    /// }
    ///
    /// let query = GroupedQuery::<Example>::new();
    /// ```
    ///
    /// An object of the Tooling API:
    ///
    /// ```compile_fail,E0080
    /// use busbar_sf_rest::{Aggregate, GroupField, GroupedQuery, GroupedRecord};
    /// use busbar_sf_types::sobjects::apex_class::ApexClassField;
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Example {}
    ///
    /// impl GroupedRecord for Example {
    ///     type Field = ApexClassField;
    ///     const GROUPS: &'static [GroupField<ApexClassField>] = &[];
    ///     const AGGREGATES: &'static [Aggregate<ApexClassField>] = &[Aggregate::count("classes")];
    /// }
    ///
    /// let query = GroupedQuery::<Example>::new();
    /// ```
    pub fn new() -> Result<Self, BuildQueryError> {
        const { Self::RECORD_TYPE_IS_GROUPABLE };
        Self::check_columns()?;
        Ok(Self::with(Vec::new()))
    }
}

impl<G: GroupedRecord, N> GroupedQuery<G, N> {
    /// The facts of the object whose records are grouped.
    const OBJECT: &'static SObjectDescriptor = GroupedRequest::<G>::OBJECT;

    /// The rules of a type a grouped query reads, which the compiler checks where this is named.
    const RECORD_TYPE_IS_GROUPABLE: () = {
        assert!(
            Self::OBJECT.queryable,
            "the object of this grouped record is not queryable"
        );
        assert!(
            matches!(Self::OBJECT.api, SObjectApi::Rest),
            "a grouped query reads an object of the REST API"
        );
        let columns = G::GROUPS.len() + G::AGGREGATES.len();
        assert!(
            columns > 0,
            "this grouped record has neither a group field nor an aggregate"
        );
        let mut index = 0;
        while index < columns {
            if let Some(alias) = Self::alias(index) {
                assert!(is_name(alias), "an alias of this grouped record is no name");
                assert!(
                    !is_reserved(alias),
                    "an alias of this grouped record is a reserved word of SOQL"
                );
                assert!(
                    !is_record_attributes(alias),
                    "an alias of this grouped record is the member `attributes` of every record"
                );
                assert!(
                    !is_field_of(alias, Self::OBJECT),
                    "an alias of this grouped record is the name of a field of the object"
                );
                let mut other = index + 1;
                while other < columns {
                    if let Some(other) = Self::alias(other) {
                        assert!(
                            !alias.eq_ignore_ascii_case(other),
                            "this grouped record has one alias twice"
                        );
                    }
                    other += 1;
                }
            }
            index += 1;
        }
    };

    /// Returns the alias of the column at `index`, the aggregates after the group fields; `None`
    /// for a column with the API name of its field.
    const fn alias(index: usize) -> Option<&'static str> {
        if index < G::GROUPS.len() {
            G::GROUPS[index].alias
        } else {
            Some(G::AGGREGATES[index - G::GROUPS.len()].alias)
        }
    }

    /// Returns the query of the records every one of `conjuncts` holds for.
    fn with(conjuncts: Vec<Conjunct>) -> Self {
        Self {
            request: GroupedRequest::first(conjuncts),
            count: PhantomData,
        }
    }

    /// Checks the columns of `G` against the facts of their fields and the members of `G`.
    fn check_columns() -> Result<(), BuildQueryError> {
        let object = Self::OBJECT;
        let mut grouped = Vec::with_capacity(G::GROUPS.len());
        for group in G::GROUPS {
            let field = group.selected();
            if !field.descriptor.groupable {
                return Err(BuildQueryError::NotGroupable { object, field });
            }
            if grouped.contains(&field) {
                return Err(BuildQueryError::GroupedTwice { object, field });
            }
            grouped.push(field);
        }
        G::AGGREGATES
            .iter()
            .try_for_each(|aggregate| aggregate.check(object))?;

        let Some(members) = MemberNames::of::<G>() else {
            return Ok(());
        };
        let groups = G::GROUPS.iter().map(GroupField::column);
        let mut columns = groups.chain(G::AGGREGATES.iter().map(|aggregate| aggregate.alias));
        match columns.find(|column| !members.contains(column)) {
            Some(column) => Err(BuildQueryError::ColumnNotRead { object, column }),
            None => Ok(()),
        }
    }

    /// Returns the request of the first answer.
    pub(crate) fn into_request(self) -> GroupedRequest<G> {
        self.request
    }

    /// Narrows the records grouped to those `condition` holds for, and those every condition given
    /// before holds for.
    ///
    /// It takes every condition [`Query::matching`](super::Query::matching) does, and does not
    /// compile when the query would have a third semi-join.
    ///
    /// # Errors
    ///
    /// Returns [`BuildQueryError`] as [`Query::matching`](super::Query::matching) does.
    pub fn matching<C>(
        mut self,
        condition: C,
    ) -> Result<GroupedQuery<G, <C::SemiJoins as Plus<N>>::Sum>, BuildQueryError>
    where
        C: QueryCondition<G::Field>,
        C::SemiJoins: Plus<N>,
    {
        let conjuncts = condition.into_conjuncts();
        conjuncts
            .iter()
            .try_for_each(|conjunct| conjunct.check(Self::OBJECT))?;
        self.request.conjuncts.extend(conjuncts);
        Ok(GroupedQuery::with(self.request.conjuncts))
    }

    /// Returns the query of the same records for another grouped record of the object, with every
    /// condition kept.
    ///
    /// It serves an org that refuses a field with `INVALID_FIELD`. A grouped record without a group
    /// field of `G` has fewer and larger groups. One of another object does not compile, nor does
    /// one that [`new`](GroupedQuery::new) refuses to compile.
    ///
    /// # Errors
    ///
    /// Returns [`BuildQueryError`] as [`new`](GroupedQuery::new) does.
    pub fn reading_as<H>(self) -> Result<GroupedQuery<H, N>, BuildQueryError>
    where
        H: GroupedRecord<Field = G::Field>,
    {
        const { GroupedQuery::<H, N>::RECORD_TYPE_IS_GROUPABLE };
        GroupedQuery::<H, N>::check_columns()?;
        Ok(GroupedQuery::with(self.request.conjuncts))
    }

    /// Returns the query as SOQL, the text the org receives.
    #[must_use]
    pub fn soql(&self) -> String {
        self.request.soql()
    }
}

/// The groups of one answer. [`GroupedPage::next`] states those after a full one, or the error that
/// no request asks for them.
impl<G: GroupedRecord, N> BatchPart for GroupedQuery<G, N> {
    type Resource = QueryResource;
    type Answer = GroupedBody<G>;
    type Reply = GroupedPage<G>;
    type Error = Infallible;

    fn resource(&self) -> Self::Resource {
        self.request.resource()
    }

    fn read(&self, answer: Self::Answer) -> Result<Self::Reply, Infallible> {
        Ok(self.request.read(answer).into_page())
    }
}

impl<G: GroupedRecord, N> Clone for GroupedQuery<G, N> {
    fn clone(&self) -> Self {
        Self::with(self.request.conjuncts.clone())
    }
}

impl<G: GroupedRecord, N> fmt::Debug for GroupedQuery<G, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupedQuery")
            .field("object", &Self::OBJECT.api_name)
            .field("groups", &G::GROUPS)
            .field("aggregates", &G::AGGREGATES)
            .field("conjuncts", &self.request.conjuncts)
            .finish()
    }
}
