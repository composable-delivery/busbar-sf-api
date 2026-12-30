//! [`GroupedRecord`].

use busbar_sf_types::sobjects::RecordField;
use serde::de::DeserializeOwned;

use super::{Aggregate, GroupField};

/// A type a [`GroupedQuery`](super::GroupedQuery) reads its records as: one record for each group
/// of the records of an object.
///
/// The type states the fields it groups by and the values the org computes over each group. Each
/// is a member of the record the org answers, so the type deserializes a field of the record from
/// its API name and every other column from its alias.
///
/// [`GroupedQuery::new`](super::GroupedQuery::new) refuses a column that no member of the struct
/// reads, such as one with a misspelt alias. It knows the members from a derived `Deserialize`, but
/// not those of a type with a flattened member or with a `Deserialize` that asks for a map. A
/// member that no column answers is an error when a record is read, except an `Option` one, which
/// is read as `None`.
///
/// # More than one answer
///
/// A read of more than one answer goes on from the last value of one group field: the first in
/// [`GROUPS`](Self::GROUPS) that the org can filter on and sort by and that is of type `id`,
/// `reference`, `int`, `long`, `date` or `datetime`. The records are read in its order. Of several
/// such fields, give the one with the most values first.
///
/// No read goes on from a field of another type, such as `string` or `picklist`. An org groups
/// text by case and compares it in a condition without, so the groups of a key that differs from
/// the last one only in case would be given twice. The order of a picklist is not verified. When
/// every group field is of such a type, the groups come in no stated order, and the read ends with
/// an error when one answer is full.
///
/// # Aliases
///
/// An alias begins with a letter, holds letters, digits and single underscores, and does not end
/// with an underscore. It is no reserved word of SOQL, not `expr` alone or with a number, which an
/// org keeps for an aggregate with no alias, no other alias of the type, no name of a
/// field of the object and not `attributes`, a member of every record, in any case. An alias that
/// breaks a rule does not compile where [`GroupedQuery::new`](super::GroupedQuery::new) names the
/// type.
///
/// # Examples
///
/// The number of users of each permission set, with the latest change to its assignments:
///
/// ```
/// use busbar_sf_rest::{Aggregate, GroupField, GroupedQuery, GroupedRecord};
/// use busbar_sf_types::record_id::RecordId;
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
/// use busbar_sf_types::sobjects::DateTime;
/// use serde::Deserialize;
///
/// /// The users of one permission set.
/// #[derive(Debug, Deserialize)]
/// struct SetUsers {
///     /// `PermissionSetId`.
///     #[serde(rename = "PermissionSetId")]
///     permission_set: Option<RecordId>,
///     /// `COUNT_DISTINCT(AssigneeId)`.
///     users: u64,
///     /// `MAX(SystemModstamp)`.
///     last_change: Option<DateTime>,
/// }
///
/// impl GroupedRecord for SetUsers {
///     type Field = PermissionSetAssignmentField;
///     const GROUPS: &'static [GroupField<Self::Field>] =
///         &[GroupField::new(&PermissionSetAssignmentField::PermissionSetId)];
///     const AGGREGATES: &'static [Aggregate<Self::Field>] = &[
///         Aggregate::count_distinct(&PermissionSetAssignmentField::AssigneeId, "users"),
///         Aggregate::max(&PermissionSetAssignmentField::SystemModstamp, "last_change"),
///     ];
/// }
/// ```
pub trait GroupedRecord: DeserializeOwned {
    /// The enum of every field of the object whose records are grouped.
    type Field: RecordField;

    /// The fields the records are grouped by, in the order of `GROUP BY`; empty for one group of
    /// every record.
    const GROUPS: &'static [GroupField<Self::Field>];

    /// The values the org computes over the records of each group; empty for the values of the
    /// group fields alone.
    const AGGREGATES: &'static [Aggregate<Self::Field>];
}
