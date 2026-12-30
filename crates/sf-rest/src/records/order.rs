//! [`Order`].

use std::fmt;
use std::marker::PhantomData;

use busbar_sf_types::sobjects::{RecordField, SObjectFieldDescriptor};

use super::BuildQueryError;

/// An order of the records of the object whose fields are `F`, by one field.
///
/// [`ascending`](super::QueryField::ascending) and
/// [`descending`](super::QueryField::descending) make one from a field, and
/// [`Query::ordered_by`](super::Query::ordered_by) takes it.
#[derive(Clone)]
#[must_use]
pub struct Order<F: RecordField> {
    /// The field.
    field: &'static SObjectFieldDescriptor,
    /// Which end of the field's values comes first.
    direction: Direction,
    /// The object's field enum.
    object: PhantomData<fn() -> F>,
}

/// Which end of a field's values comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    /// `ASC`: the least value.
    Ascending,
    /// `DESC`: the greatest value.
    Descending,
}

impl<F: RecordField> Order<F> {
    /// Returns the order by `field` that begins with the end `direction` names.
    pub(super) fn new(field: F, direction: Direction) -> Self {
        Self {
            field: field.descriptor(),
            direction,
            object: PhantomData,
        }
    }

    /// Checks that the records can be ordered by the field.
    pub(super) fn check(&self) -> Result<(), BuildQueryError> {
        if self.field.sortable {
            Ok(())
        } else {
            Err(BuildQueryError::NotSortable {
                object: F::object(),
                field: self.field,
            })
        }
    }

    /// Returns the order as SOQL writes it.
    pub(super) fn soql(&self) -> String {
        let direction = match self.direction {
            Direction::Ascending => "ASC",
            Direction::Descending => "DESC",
        };
        format!("{} {direction}", self.field.api_name)
    }
}

impl<F: RecordField> fmt::Debug for Order<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Order")
            .field("field", &self.field.api_name)
            .field("direction", &self.direction)
            .finish()
    }
}
