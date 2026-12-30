//! [`ParentField`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{Record, RecordField, Reference};

use super::field::sealed::Compared;
use super::{QueryField, SelectedField};

/// A field of the parent that the reference `Ref` points to, in a condition on the records that
/// refer to it.
///
/// SOQL writes it as a path, such as `Assignee.IsActive`. [`QueryField`] gives it every comparison
/// a field of the record has, with the same values. Each makes a [`Condition`](super::Condition)
/// on the object of the reference, so `and`, `or` and `!` combine it with conditions on fields of
/// the record. A [`Query`](super::Query) takes it, whether or not it selects the parent, and so
/// does a [`Subquery`](super::Subquery) of that object.
///
/// The path is one reference long.
///
/// The compiler checks the parent and the field. A query refuses a field that is not filterable, a
/// value of a type the field does not hold and an empty list with
/// [`BuildQueryError`](super::BuildQueryError), which names the path. A value of another type is
/// [`BuildQueryError::WrongValueType`](super::BuildQueryError::WrongValueType), as for a field of
/// the record.
///
/// # A record with no parent
///
/// The SOQL reference states, under
/// [null values in lookup relationships](https://developer.salesforce.com/docs/platform/salesforce-soql-sosl/guide/sforce-api-calls-soql-relationships-lookup.html):
///
/// - [`is_null`](QueryField::is_null) holds for a record with no parent.
/// - A boolean field of an absent parent is `false`.
///
/// # Semi-joins
///
/// The
/// [considerations for semi-joins](https://developer.salesforce.com/docs/platform/salesforce-soql-sosl/guide/sforce-api-calls-soql-select-comparisonoperators.html)
/// allow no path as the field a semi-join compares, nor as the field its subquery selects.
/// Neither compiles. Use the reference field, such as `AssigneeId`, which holds the ID of the
/// parent.
///
/// # Examples
///
/// The assignments of active users to the permission set of a profile, or to one set:
///
/// ```
/// use busbar_sf_rest::{ParentField, Query, QueryField};
/// use busbar_sf_types::record_id::RecordId;
/// use busbar_sf_types::sobjects::permission_set::PermissionSetField;
/// use busbar_sf_types::sobjects::permission_set_assignment::{
///     references, PermissionSetAssignment, PermissionSetAssignmentField,
/// };
/// use busbar_sf_types::sobjects::user::UserField;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let set: RecordId = "0PS000000000001".parse()?;
/// let profile: RecordId = "00e000000000001".parse()?;
/// let of_active_users = ParentField::new(references::Assignee, UserField::IsActive).equals(true);
/// let of_profile =
///     ParentField::new(references::PermissionSet, PermissionSetField::ProfileId).equals(profile);
/// let of_set = PermissionSetAssignmentField::PermissionSetId.equals(set);
/// let query = Query::<PermissionSetAssignment>::new()
///     .matching(of_active_users.and(of_profile.or(of_set)))?;
/// # Ok(())
/// # }
/// ```
///
/// A parent of another object does not compile. `Assignee` is a parent of
/// `PermissionSetAssignment`, not of `User`:
///
/// ```compile_fail,E0277
/// use busbar_sf_rest::{ParentField, Query, QueryField};
/// use busbar_sf_types::sobjects::permission_set_assignment::references;
/// use busbar_sf_types::sobjects::user::{User, UserField};
///
/// # fn main() -> Result<(), busbar_sf_rest::BuildQueryError> {
/// let query = Query::<User>::new()
///     .matching(ParentField::new(references::Assignee, UserField::IsActive).equals(true))?;
/// # Ok(())
/// # }
/// ```
///
/// Nor does a field of another object than the parent. `Assignee` is a `User`:
///
/// ```compile_fail,E0308
/// use busbar_sf_rest::ParentField;
/// use busbar_sf_types::sobjects::permission_set::PermissionSetField;
/// use busbar_sf_types::sobjects::permission_set_assignment::references;
///
/// let field = ParentField::new(references::Assignee, PermissionSetField::ProfileId);
/// ```
///
/// Nor does a subquery that selects the field of a parent:
///
/// ```compile_fail,E0277
/// use busbar_sf_rest::{ParentField, Subquery};
/// use busbar_sf_types::sobjects::permission_set_assignment::references;
/// use busbar_sf_types::sobjects::user::UserField;
///
/// let managers = Subquery::new(ParentField::new(references::Assignee, UserField::ManagerId));
/// ```
#[must_use]
pub struct ParentField<Ref: Reference> {
    /// The field, of the object the reference points to.
    field: <Ref::To as Record>::Field,
    /// The reference from the record to the parent.
    reference: PhantomData<fn() -> Ref>,
}

impl<Ref: Reference> ParentField<Ref> {
    /// Returns the field `field` of the parent that `reference` points to.
    pub const fn new(reference: Ref, field: <Ref::To as Record>::Field) -> Self {
        // The reference is a unit value; its type alone names the relationship. A constant cannot
        // drop a value of a generic type.
        std::mem::forget(reference);
        Self {
            field,
            reference: PhantomData,
        }
    }
}

impl<Ref: Reference> QueryField for ParentField<Ref> {
    type Field = <Ref::From as Record>::Field;
}

impl<Ref: Reference> Compared for ParentField<Ref> {
    fn compared(self) -> SelectedField {
        SelectedField {
            relationship_name: Some(Ref::RELATIONSHIP_NAME),
            descriptor: self.field.descriptor(),
        }
    }
}

impl<Ref: Reference> Clone for ParentField<Ref> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Ref: Reference> Copy for ParentField<Ref> {}

impl<Ref: Reference> fmt::Debug for ParentField<Ref> {
    /// Writes the path of the field, such as `ParentField(Assignee.IsActive)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ParentField({})", self.compared())
    }
}
