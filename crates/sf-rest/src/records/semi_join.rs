//! [`SemiJoin`] and [`QueryCondition`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{
    FieldType, Record, RecordField, SObjectDescriptor, SObjectFieldDescriptor,
};

use super::condition::Clause;
use super::constant_text::is_same_text;
use super::semi_join_count::sealed::Plus;
use super::subquery::Selection;
use super::SelectedField;
use super::{BuildQueryError, Condition, NoSemiJoin, OneSemiJoin, SemiJoinCount, Subquery};

/// A condition that a field equals one, or none, of the values a [`Subquery`] selects.
///
/// [`QueryField::in_subquery`](super::QueryField::in_subquery) and
/// [`not_in_subquery`](super::QueryField::not_in_subquery) make one, and
/// [`Query::matching`](super::Query::matching) takes it. SOQL allows a semi-join only beside
/// conditions that all hold, so it has [`and`](Self::and), and no `or` and no `!`.
///
/// `N` is the number of semi-joins in the condition, which [`and`](Self::and) adds to.
///
/// # Examples
///
/// The active users with an assignment:
///
/// ```
/// use busbar_sf_rest::{Query, QueryField, Subquery};
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::{User, UserField};
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let assignees = Subquery::new(PermissionSetAssignmentField::AssigneeId);
/// let query = Query::<User>::new().matching(
///     UserField::Id
///         .in_subquery(assignees)
///         .and(UserField::IsActive.equals(true)),
/// )?;
/// # Ok(())
/// # }
/// ```
///
/// A semi-join is not an operand of `or`, so this does not compile:
///
/// ```compile_fail,E0308
/// use busbar_sf_rest::{QueryField, Subquery};
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::UserField;
///
/// let assignees = Subquery::new(PermissionSetAssignmentField::AssigneeId);
/// let condition = UserField::IsActive
///     .equals(true)
///     .or(UserField::Id.in_subquery(assignees));
/// ```
#[derive(Clone)]
#[must_use]
pub struct SemiJoin<F: RecordField, N = OneSemiJoin> {
    /// The semi-join and the conditions beside it, which all hold.
    conjuncts: Vec<Conjunct>,
    /// The object's field enum.
    object: PhantomData<fn() -> F>,
    /// The number of semi-joins.
    count: PhantomData<fn() -> N>,
}

/// One of the conditions of a query, which all hold.
#[derive(Debug, Clone)]
pub(super) enum Conjunct {
    /// A condition with no semi-join in it.
    Clause(Clause),
    /// A semi-join.
    SemiJoin {
        /// The field compared.
        field: &'static SObjectFieldDescriptor,
        /// Whether the field is among the values selected or not.
        membership: Membership,
        /// The query that selects the values.
        selection: Selection,
    },
}

/// Whether a field is among the values a subquery selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Membership {
    /// `IN`
    In,
    /// `NOT IN`
    NotIn,
}

impl<F: RecordField> SemiJoin<F> {
    /// Returns the condition that `field` has the `membership` in the values of `subquery`.
    pub(super) fn new<G: RecordField>(
        field: F,
        membership: Membership,
        subquery: Subquery<G>,
    ) -> Self {
        const {
            assert!(
                !is_same_text(
                    <F::Record as Record>::DESCRIPTOR.api_name,
                    <G::Record as Record>::DESCRIPTOR.api_name
                ),
                "a semi-join reads another object than the query"
            );
        }
        Self {
            conjuncts: vec![Conjunct::SemiJoin {
                field: field.descriptor(),
                membership,
                selection: subquery.selection,
            }],
            object: PhantomData,
            count: PhantomData,
        }
    }
}

impl<F: RecordField, N> SemiJoin<F, N> {
    /// Returns the condition that this one and `other` both hold.
    ///
    /// It does not compile when the two have more than two semi-joins; see [`SemiJoinCount`].
    pub fn and<C>(mut self, other: C) -> SemiJoin<F, <C::SemiJoins as Plus<N>>::Sum>
    where
        C: QueryCondition<F>,
        C::SemiJoins: Plus<N>,
    {
        self.conjuncts.extend(other.into_conjuncts());
        SemiJoin {
            conjuncts: self.conjuncts,
            object: PhantomData,
            count: PhantomData,
        }
    }
}

impl<F: RecordField, N> fmt::Debug for SemiJoin<F, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SemiJoin").field(&self.conjuncts).finish()
    }
}

/// A condition [`Query::matching`](super::Query::matching) takes: a [`Condition`] or a
/// [`SemiJoin`] on the object whose fields are `F`.
///
/// No other type can implement it.
pub trait QueryCondition<F: RecordField>: sealed::IntoConjuncts {
    /// The number of semi-joins in the condition.
    type SemiJoins: SemiJoinCount;
}

impl<F: RecordField> QueryCondition<F> for Condition<F> {
    type SemiJoins = NoSemiJoin;
}

impl<F: RecordField, N: SemiJoinCount> QueryCondition<F> for SemiJoin<F, N> {
    type SemiJoins = N;
}

mod sealed {
    /// The conversion that seals [`QueryCondition`](super::QueryCondition).
    pub trait IntoConjuncts {
        /// Returns the conditions that all hold when this one does.
        #[expect(
            private_interfaces,
            reason = "only this crate can name the trait, so only it calls the method"
        )]
        fn into_conjuncts(self) -> Vec<super::Conjunct>;
    }
}

impl<F: RecordField> sealed::IntoConjuncts for Condition<F> {
    #[expect(private_interfaces, reason = "as the trait's method")]
    fn into_conjuncts(self) -> Vec<Conjunct> {
        vec![Conjunct::Clause(self.clause)]
    }
}

impl<F: RecordField, N> sealed::IntoConjuncts for SemiJoin<F, N> {
    #[expect(private_interfaces, reason = "as the trait's method")]
    fn into_conjuncts(self) -> Vec<Conjunct> {
        self.conjuncts
    }
}

impl Conjunct {
    /// Checks the condition against the facts of its fields, which are those of `object`, and
    /// those of the field a semi-join selects.
    pub(super) fn check(&self, object: &'static SObjectDescriptor) -> Result<(), BuildQueryError> {
        match self {
            Self::Clause(clause) => clause.check(object),
            Self::SemiJoin {
                field, selection, ..
            } => {
                let compared = SelectedField {
                    relationship_name: None,
                    descriptor: field,
                };
                Clause::check_filterable(object, compared)?;
                let targets = Self::id_targets(object, field)?;
                let selected = Self::id_targets(selection.object, selection.field)?;
                let is_unstated = targets.is_empty() || selected.is_empty();
                if is_unstated || targets.iter().any(|target| selected.contains(target)) {
                    Ok(())
                } else {
                    Err(BuildQueryError::IdsOfDifferentObjects {
                        object,
                        field,
                        subquery_object: selection.object,
                        subquery_field: selection.field,
                    })
                }
            }
        }
    }

    /// Returns the API names of the objects whose IDs `field`, a field of `object`, holds; none
    /// when the descriptor of a reference states none.
    fn id_targets(
        object: &'static SObjectDescriptor,
        field: &'static SObjectFieldDescriptor,
    ) -> Result<&'static [&'static str], BuildQueryError> {
        match field.field_type {
            FieldType::Id => Ok(std::slice::from_ref(&object.api_name)),
            FieldType::Reference => Ok(field.reference_to),
            _ => Err(BuildQueryError::NotAnId { object, field }),
        }
    }
}

impl fmt::Display for Conjunct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clause(clause) => clause.fmt(f),
            Self::SemiJoin {
                field,
                membership,
                selection,
            } => {
                let operator = match membership {
                    Membership::In => "IN",
                    Membership::NotIn => "NOT IN",
                };
                write!(f, "{} {operator} ({selection})", field.api_name)
            }
        }
    }
}
