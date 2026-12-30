//! [`SemiJoinCount`] and its three types.

/// The number of semi-joins in a [`Query`](super::Query) or a [`SemiJoin`](super::SemiJoin), as
/// a type: [`NoSemiJoin`], [`OneSemiJoin`] or [`TwoSemiJoins`].
///
/// SOQL allows two semi-joins in one query, so there is no type for three and a third does not
/// compile. No other type can implement it.
///
/// # Examples
///
/// A signature names the count of a query that has a semi-join:
///
/// ```
/// use busbar_sf_rest::{BuildQueryError, OneSemiJoin, Query, QueryField, Subquery};
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::{User, UserField};
///
/// fn assigned_users() -> Result<Query<User, OneSemiJoin>, BuildQueryError> {
///     let assignees = Subquery::new(PermissionSetAssignmentField::AssigneeId);
///     Query::new().matching(UserField::Id.in_subquery(assignees))
/// }
/// ```
///
/// A third semi-join does not compile:
///
/// ```compile_fail,E0277
/// use busbar_sf_rest::{Query, QueryField, Subquery};
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::{User, UserField};
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let assignees = || Subquery::new(PermissionSetAssignmentField::AssigneeId);
/// let query = Query::<User>::new()
///     .matching(UserField::Id.in_subquery(assignees()))?
///     .matching(UserField::ManagerId.in_subquery(assignees()))?
///     .matching(UserField::CreatedById.not_in_subquery(assignees()))?;
/// # Ok(())
/// # }
/// ```
pub trait SemiJoinCount: sealed::Count + 'static {}

/// No semi-join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoSemiJoin {}

/// One semi-join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OneSemiJoin {}

/// Two semi-joins, the most SOQL allows in one query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TwoSemiJoins {}

impl sealed::Count for NoSemiJoin {}
impl sealed::Count for OneSemiJoin {}
impl sealed::Count for TwoSemiJoins {}

impl SemiJoinCount for NoSemiJoin {}
impl SemiJoinCount for OneSemiJoin {}
impl SemiJoinCount for TwoSemiJoins {}

pub(super) mod sealed {
    use super::SemiJoinCount;

    /// The seal of [`SemiJoinCount`].
    pub trait Count {}

    /// The addition of a count to `Other`, for each sum SOQL allows.
    #[diagnostic::on_unimplemented(
        message = "a query has at most two semi-joins",
        label = "this makes more than two"
    )]
    pub trait Plus<Other> {
        /// The count of the semi-joins of both.
        type Sum: SemiJoinCount;
    }
}

impl<N: SemiJoinCount> sealed::Plus<N> for NoSemiJoin {
    type Sum = N;
}

impl sealed::Plus<NoSemiJoin> for OneSemiJoin {
    type Sum = Self;
}

impl sealed::Plus<OneSemiJoin> for OneSemiJoin {
    type Sum = TwoSemiJoins;
}

impl sealed::Plus<NoSemiJoin> for TwoSemiJoins {
    type Sum = Self;
}
