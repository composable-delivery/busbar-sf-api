//! [`GroupField`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{Record, RecordField, Reference};

use super::column::Column;
use super::{ParentField, SelectedField};

/// A field the records of the object whose fields are `F` are grouped by.
///
/// [`GroupedRecord::GROUPS`](super::GroupedRecord::GROUPS) lists them. SOQL writes each in the
/// select list and in `GROUP BY`.
///
/// # Examples
///
/// The assignments of each permission set and profile:
///
/// ```
/// use busbar_sf_rest::{GroupField, ParentField};
/// use busbar_sf_types::sobjects::permission_set_assignment::{
///     references, PermissionSetAssignmentField,
/// };
/// use busbar_sf_types::sobjects::user::UserField;
///
/// const GROUPS: &[GroupField<PermissionSetAssignmentField>] = &[
///     GroupField::new(&PermissionSetAssignmentField::PermissionSetId),
///     GroupField::of_parent(
///         &ParentField::new(references::Assignee, UserField::ProfileId),
///         "assignee_profile",
///     ),
/// ];
/// ```
///
/// A field of another object does not compile:
///
/// ```compile_fail,E0308
/// use busbar_sf_rest::GroupField;
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::user::UserField;
///
/// const GROUPS: &[GroupField<PermissionSetAssignmentField>] =
///     &[GroupField::new(&UserField::ProfileId)];
/// ```
///
/// Nor does a field of a parent of another object. `Assignee` is a parent of
/// `PermissionSetAssignment`, not of `User`:
///
/// ```compile_fail,E0271
/// use busbar_sf_rest::{GroupField, ParentField};
/// use busbar_sf_types::sobjects::permission_set_assignment::references;
/// use busbar_sf_types::sobjects::user::UserField;
///
/// const GROUPS: &[GroupField<UserField>] = &[GroupField::of_parent(
///     &ParentField::new(references::Assignee, UserField::ProfileId),
///     "assignee_profile",
/// )];
/// ```
#[must_use]
pub struct GroupField<F: RecordField> {
    /// The field.
    field: &'static dyn Column,
    /// The name of the member that holds the value; `None` for the API name of the field.
    pub(super) alias: Option<&'static str>,
    /// The object's field enum.
    object: PhantomData<fn() -> F>,
}

impl<F: RecordField> GroupField<F> {
    /// Returns the group by `field`, a field of the record.
    ///
    /// The org answers its value under the API name of the field, such as `PermissionSetId`.
    pub const fn new(field: &'static F) -> Self
    where
        F: Send + Sync,
    {
        Self {
            field,
            alias: None,
            object: PhantomData,
        }
    }

    /// Returns the group by `field`, a field of a parent.
    ///
    /// The org answers its value under `alias`, which follows the rules of
    /// [an alias](super::GroupedRecord#aliases).
    ///
    /// An org was observed to leave records out of such a group that it counts in a group by a
    /// field of the object and in [`Query::count`](super::Query::count): records of
    /// `FieldPermissions` and `ObjectPermissions`.
    pub const fn of_parent<Ref>(field: &'static ParentField<Ref>, alias: &'static str) -> Self
    where
        Ref: Reference,
        Ref::From: Record<Field = F>,
        ParentField<Ref>: Send + Sync,
    {
        Self {
            field,
            alias: Some(alias),
            object: PhantomData,
        }
    }

    /// Returns the field and the parent that has it.
    pub(super) fn selected(&self) -> SelectedField {
        self.field.selected()
    }

    /// Returns the name of the member that holds the value.
    pub(super) fn column(&self) -> &'static str {
        self.alias
            .unwrap_or_else(|| self.selected().descriptor.api_name)
    }
}

impl<F: RecordField> fmt::Display for GroupField<F> {
    /// Writes the field as a select list does, with its alias.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.selected().fmt(f)?;
        self.alias.map_or(Ok(()), |alias| write!(f, " {alias}"))
    }
}

impl<F: RecordField> Clone for GroupField<F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F: RecordField> Copy for GroupField<F> {}

impl<F: RecordField> fmt::Debug for GroupField<F> {
    /// Writes the path of the field and its alias.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupField")
            .field("field", &format_args!("{}", self.field.selected()))
            .field("alias", &self.alias)
            .finish()
    }
}
