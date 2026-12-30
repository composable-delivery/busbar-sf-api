//! [`BuildQueryError`].

use busbar_sf_types::declared_enum::DeclaredEnum;
use busbar_sf_types::sobjects::{SObjectDescriptor, SObjectFieldDescriptor};

use super::{AggregateFunction, SelectedField};

/// An error returned when a query has a clause the facts of its object forbid.
///
/// It is returned while the query is built, so no request is sent.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::{BuildQueryError, Query, QueryField};
/// use busbar_sf_types::sobjects::apex_class::{ApexClass, ApexClassField};
/// use busbar_sf_types::sobjects::RecordField;
///
/// let refused = Query::<ApexClass>::new().matching(ApexClassField::Body.is_null());
/// let Err(BuildQueryError::NotFilterable { field, .. }) = refused else {
///     panic!("a class body cannot be filtered on");
/// };
/// assert_eq!(field.descriptor, ApexClassField::Body.descriptor());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BuildQueryError {
    /// A condition on a field whose descriptor says it is not filterable.
    #[error("{}.{field} cannot be filtered on", object.api_name)]
    #[non_exhaustive]
    NotFilterable {
        /// The object whose records the condition narrows.
        object: &'static SObjectDescriptor,
        /// The field of the condition, of the object or of its parent.
        field: SelectedField,
    },
    /// An order by a field whose descriptor says it is not sortable.
    #[error("{}.{} cannot be sorted by", object.api_name, field.api_name)]
    #[non_exhaustive]
    NotSortable {
        /// The object the field belongs to.
        object: &'static SObjectDescriptor,
        /// The field of the order.
        field: &'static SObjectFieldDescriptor,
    },
    /// A condition that a field is in a list, with no value in the list, which SOQL cannot write.
    #[error("{}.{field} is compared with an empty list", object.api_name)]
    #[non_exhaustive]
    EmptyList {
        /// The object whose records the condition narrows.
        object: &'static SObjectDescriptor,
        /// The field of the condition, of the object or of its parent.
        field: SelectedField,
    },
    /// A field compared with a value of a type the field does not hold, by the table of
    /// [`Literal`](super::Literal).
    #[error(
        "{}.{field} is of type {} and is compared with a value of another type",
        object.api_name, field.descriptor.field_type.as_str()
    )]
    #[non_exhaustive]
    WrongValueType {
        /// The object whose records the condition narrows.
        object: &'static SObjectDescriptor,
        /// The field of the condition, of the object or of its parent.
        field: SelectedField,
    },
    /// A semi-join by a field, of the query or of its [`Subquery`](super::Subquery), whose type
    /// is neither `id` nor `reference`.
    #[error("{}.{} holds no record ID, so a semi-join cannot use it", object.api_name, field.api_name)]
    #[non_exhaustive]
    NotAnId {
        /// The object the field belongs to.
        object: &'static SObjectDescriptor,
        /// The field of the semi-join.
        field: &'static SObjectFieldDescriptor,
    },
    /// A semi-join of two fields that hold the IDs of no common object, such as the ID of a user
    /// among the IDs of permission sets.
    #[error(
        "{}.{} and {}.{} hold the IDs of different objects, so a semi-join cannot compare them",
        object.api_name, field.api_name, subquery_object.api_name, subquery_field.api_name
    )]
    #[non_exhaustive]
    IdsOfDifferentObjects {
        /// The object of the query.
        object: &'static SObjectDescriptor,
        /// The field of the query.
        field: &'static SObjectFieldDescriptor,
        /// The object of the [`Subquery`](super::Subquery).
        subquery_object: &'static SObjectDescriptor,
        /// The field the subquery selects.
        subquery_field: &'static SObjectFieldDescriptor,
    },
    /// A group by a field whose descriptor says it is not groupable.
    #[error("{}.{field} cannot be grouped by", object.api_name)]
    #[non_exhaustive]
    NotGroupable {
        /// The object whose records are grouped.
        object: &'static SObjectDescriptor,
        /// The group field, of the object or of its parent.
        field: SelectedField,
    },
    /// An aggregate of a field of a type its function does not take, as
    /// [`AggregateFunction`](super::AggregateFunction) states.
    ///
    /// An org can refuse others: a descriptor does not state whether a field is aggregatable.
    #[error(
        "{}.{field} is of type {}, which {function} does not take",
        object.api_name, field.descriptor.field_type.as_str()
    )]
    #[non_exhaustive]
    NotAggregatable {
        /// The object whose records are grouped.
        object: &'static SObjectDescriptor,
        /// The aggregated field, of the object or of its parent.
        field: SelectedField,
        /// The function of the aggregate.
        function: AggregateFunction,
    },
    /// A field listed twice among the group fields of a grouped record.
    #[error("{}.{field} is grouped by twice", object.api_name)]
    #[non_exhaustive]
    GroupedTwice {
        /// The object whose records are grouped.
        object: &'static SObjectDescriptor,
        /// The group field, of the object or of its parent.
        field: SelectedField,
    },
    /// A column of a grouped record that no member of its type reads.
    #[error("no member of the grouped record of {} reads the column {column}", object.api_name)]
    #[non_exhaustive]
    ColumnNotRead {
        /// The object whose records are grouped.
        object: &'static SObjectDescriptor,
        /// The alias of the column, or the API name of a group field without one.
        column: &'static str,
    },
    /// NaN or an infinity given as a [`FiniteNumber`](super::FiniteNumber).
    #[error("the number is not finite")]
    NotFinite,
}
