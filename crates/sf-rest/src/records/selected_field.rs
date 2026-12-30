//! [`SelectedField`].

use std::fmt;

use busbar_sf_types::sobjects::SObjectFieldDescriptor;

/// One field a [`Query`](super::Query) selects or compares: a field of the record, or one of a
/// parent.
///
/// [`SelectedRecord::selected_fields`](super::SelectedRecord::selected_fields) returns those
/// a record type selects, and [`BuildQueryError`](super::BuildQueryError) names the field of a
/// refused condition by one. Its [`Display`](fmt::Display) form is the path SOQL and the header line of a
/// query job's results write, such as `AssigneeId` or `Assignee.Username`.
///
/// # Examples
///
/// ```no_run
/// use busbar_sf_rest::{RecordWithParent, SelectedRecord};
/// use busbar_sf_types::sobjects::permission_set::PermissionSet;
/// use busbar_sf_types::sobjects::permission_set_assignment::{references, PermissionSetAssignment};
///
/// type AssignmentOfSet =
///     RecordWithParent<PermissionSetAssignment, references::PermissionSet, PermissionSet>;
///
/// let of_parent = AssignmentOfSet::selected_fields()
///     .into_iter()
///     .filter(|field| field.relationship_name == Some("PermissionSet"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SelectedField {
    /// The relationship name of the parent that has the field; `None` for a field of the record
    /// itself.
    pub relationship_name: Option<&'static str>,
    /// The facts of the field.
    pub descriptor: &'static SObjectFieldDescriptor,
}

impl fmt::Display for SelectedField {
    /// Writes the path of the field from the object of the query.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(parent) = self.relationship_name {
            write!(f, "{parent}.")?;
        }
        f.write_str(self.descriptor.api_name)
    }
}
