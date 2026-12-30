//! [`Subquery`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{Record, RecordField, SObjectDescriptor, SObjectFieldDescriptor};

use super::condition::Clause;
use super::{BuildQueryError, Condition};

/// The values of one field in the records of its object: the inner query of a semi-join.
///
/// [`QueryField::in_subquery`](super::QueryField::in_subquery) takes it. It has no order, limit
/// or page size.
///
/// # Examples
///
/// The assignments of active users:
///
/// ```
/// use busbar_sf_rest::{Query, QueryField, Subquery};
/// use busbar_sf_types::sobjects::permission_set_assignment::{
///     PermissionSetAssignment, PermissionSetAssignmentField,
/// };
/// use busbar_sf_types::sobjects::user::UserField;
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let active_users = Subquery::new(UserField::Id).matching(UserField::IsActive.equals(true))?;
/// let query = Query::<PermissionSetAssignment>::new()
///     .matching(PermissionSetAssignmentField::AssigneeId.in_subquery(active_users))?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[must_use]
pub struct Subquery<F: RecordField> {
    /// The query, without the type of its object.
    pub(super) selection: Selection,
    /// The object's field enum.
    object: PhantomData<fn() -> F>,
}

/// A [`Subquery`] without the type of its object.
#[derive(Debug, Clone)]
pub(super) struct Selection {
    /// The object whose records are read.
    pub(super) object: &'static SObjectDescriptor,
    /// The field selected.
    pub(super) field: &'static SObjectFieldDescriptor,
    /// The conditions on the records, which all hold; empty for every record.
    conditions: Vec<Clause>,
}

impl<F: RecordField> Subquery<F> {
    /// Returns the values of `field` in every record of its object.
    ///
    /// It does not compile for an object whose descriptor says it is not queryable. A query
    /// refuses a field that holds no record ID with
    /// [`BuildQueryError::NotAnId`](super::BuildQueryError::NotAnId).
    pub fn new(field: F) -> Self {
        const {
            assert!(
                <F::Record as Record>::DESCRIPTOR.queryable,
                "the object of this field is not queryable"
            );
        }
        Self {
            selection: Selection {
                object: F::object(),
                field: field.descriptor(),
                conditions: Vec::new(),
            },
            object: PhantomData,
        }
    }

    /// Narrows the records to those `condition` holds for, and those every condition given
    /// before holds for.
    ///
    /// A semi-join is not a condition of a subquery, so one inside another does not compile:
    ///
    /// ```compile_fail,E0308
    /// use busbar_sf_rest::{QueryField, Subquery};
    /// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
    /// use busbar_sf_types::sobjects::user::UserField;
    ///
    /// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
    /// let assignees = Subquery::new(PermissionSetAssignmentField::AssigneeId);
    /// let managers = Subquery::new(UserField::ManagerId)
    ///     .matching(UserField::Id.in_subquery(assignees))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`BuildQueryError`] when the condition has a field that is not filterable, a
    /// value of a type its field does not hold, or an empty list.
    pub fn matching(mut self, condition: Condition<F>) -> Result<Self, BuildQueryError> {
        condition.clause.check(F::object())?;
        self.selection.conditions.push(condition.clause);
        Ok(self)
    }
}

impl<F: RecordField> fmt::Debug for Subquery<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Subquery").field(&self.selection).finish()
    }
}

impl fmt::Display for Selection {
    /// Writes the query as SOQL, without parentheses around it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SELECT {} FROM {}",
            self.field.api_name, self.object.api_name
        )?;
        write!(f, "{}", Where(&self.conditions))
    }
}

/// The `WHERE` clause of conditions that all hold; nothing for none.
pub(super) struct Where<'q, C>(pub(super) &'q [C]);

impl<C: fmt::Display> fmt::Display for Where<'_, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (position, condition) in self.0.iter().enumerate() {
            let keyword = if position == 0 { "WHERE" } else { "AND" };
            write!(f, " {keyword} {condition}")?;
        }
        Ok(())
    }
}
