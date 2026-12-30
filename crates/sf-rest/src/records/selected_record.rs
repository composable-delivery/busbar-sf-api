//! [`SelectedRecord`].

use busbar_sf_types::sobjects::{Record, RecordField, SObjectApi, SObjectDescriptor};
use serde::de::DeserializeOwned;

use super::constant_text::is_same_text;
use super::SelectedField;

/// A type a [`Query`](super::Query) reads its records as: any [`Record`], or a
/// [`RecordWithParent`](super::RecordWithParent) around one.
///
/// The type alone decides what a query selects: the [`FIELDS`](Record::FIELDS) of each record
/// type in it. The compiler does not compare `FIELDS` with the members of a struct, so
/// [`Query`](super::Query) states the rule for a record type written by hand. No other type can
/// implement `SelectedRecord`.
pub trait SelectedRecord: DeserializeOwned + sealed::Selected {
    /// The enum of every field of the object whose records are read.
    type Field: RecordField;

    /// Returns the fields a query selects for this type, in the order it selects them: those of
    /// the record, then those of each parent.
    #[must_use]
    fn selected_fields() -> Vec<SelectedField> {
        Self::fields()
    }
}

impl<R: Record> SelectedRecord for R {
    type Field = <R as Record>::Field;
}

pub(super) mod sealed {
    use busbar_sf_types::sobjects::SObjectDescriptor;

    use super::{is_same_text, SelectedField};

    /// The relationship names of the parents of a selection, as a list a constant can hold.
    #[derive(Debug)]
    pub struct Parents {
        /// The relationship name of the outermost parent.
        pub(in super::super) name: &'static str,
        /// The parents inside it; `None` for the last.
        pub(in super::super) rest: Option<&'static Self>,
    }

    /// The object and the fields a query names; it seals
    /// [`SelectedRecord`](super::SelectedRecord).
    pub trait Selected {
        /// The facts of the object.
        const OBJECT: &'static SObjectDescriptor;
        /// Whether every record type of the selection has a field.
        const HAS_FIELDS: bool;
        /// Whether the fields of every record type of the selection are those of its object.
        const FIELDS_ARE_OF_OBJECT: bool;
        /// The parents; `None` for a record with none.
        const PARENTS: Option<&'static Parents>;

        /// Returns the fields of the record, then those of each parent, in the order selected.
        fn fields() -> Vec<SelectedField>;
    }

    impl Parents {
        /// Whether two of the parents have one relationship name.
        pub(in super::super) const fn repeat(list: Option<&'static Self>) -> bool {
            let mut list = list;
            while let Some(parent) = list {
                let mut inner = parent.rest;
                while let Some(other) = inner {
                    if is_same_text(parent.name, other.name) {
                        return true;
                    }
                    inner = other.rest;
                }
                list = parent.rest;
            }
            false
        }
    }
}

impl<R: Record> sealed::Selected for R {
    const OBJECT: &'static SObjectDescriptor = R::DESCRIPTOR;
    const HAS_FIELDS: bool = !R::FIELDS.is_empty();
    const FIELDS_ARE_OF_OBJECT: bool = {
        let of_fields = <<R::Field as RecordField>::Record as Record>::DESCRIPTOR;
        is_same_text(R::DESCRIPTOR.api_name, of_fields.api_name)
            && matches!(
                (R::DESCRIPTOR.api, of_fields.api),
                (SObjectApi::Rest, SObjectApi::Rest) | (SObjectApi::Tooling, SObjectApi::Tooling)
            )
    };
    const PARENTS: Option<&'static sealed::Parents> = None;

    fn fields() -> Vec<SelectedField> {
        R::FIELDS
            .iter()
            .map(|field| SelectedField {
                relationship_name: None,
                descriptor: field.descriptor(),
            })
            .collect()
    }
}
