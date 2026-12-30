//! [`GroupKey`]: the group field of a grouped record that a whole read goes on from.

use std::fmt;

use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::{DateTime, FieldType, SObjectFieldDescriptor};
use jiff::civil::Date;
use serde::de::{DeserializeOwned, DeserializeSeed, Error as _, IgnoredAny, MapAccess, Visitor};
use serde::Deserializer;

use super::{GroupedRecord, Literal, SelectedField};

/// The group field a read goes on from: the first one that has a [`KeyType`].
#[derive(Debug, Clone, Copy)]
pub(super) struct GroupKey {
    /// The field.
    pub(super) field: SelectedField,
    /// The name of the member that holds its value.
    column: &'static str,
    /// The type of its values.
    value_type: KeyType,
}

/// A type of field whose values a read goes on from.
///
/// Text is not among them: an org groups text by case and compares it in a condition without, so
/// `>=` gives again the groups of a key that differs from the last one only in case. It is not
/// verified that an org sorts a picklist in the order its conditions compare it in.
#[derive(Debug, Clone, Copy)]
enum KeyType {
    /// `id` and `reference`.
    Id,
    /// `int` and `long`.
    Integer,
    /// `date`.
    Date,
    /// `datetime`.
    DateTime,
}

impl GroupKey {
    /// Returns the group field a read of `G` goes on from; `None` when it has no such field.
    pub(super) fn of<G: GroupedRecord>() -> Option<Self> {
        G::GROUPS.iter().find_map(|group| {
            let field = group.selected();
            Some(Self {
                field,
                column: group.column(),
                value_type: KeyType::of(field.descriptor)?,
            })
        })
    }
}

impl KeyType {
    /// Returns the type of the values of `field`; `None` when no read goes on from it.
    fn of(field: &SObjectFieldDescriptor) -> Option<Self> {
        if !field.filterable || !field.sortable {
            return None;
        }
        match field.field_type {
            FieldType::Id | FieldType::Reference => Some(Self::Id),
            FieldType::Int | FieldType::Long => Some(Self::Integer),
            FieldType::Date => Some(Self::Date),
            FieldType::DateTime => Some(Self::DateTime),
            _ => None,
        }
    }

    /// Reads the value of the member `members` is at.
    fn value<'de, A: MapAccess<'de>>(self, members: &mut A) -> Result<Option<Literal>, A::Error> {
        /// Reads a value held as a `T`.
        fn held<'de, T, A>(members: &mut A) -> Result<Option<Literal>, A::Error>
        where
            T: DeserializeOwned + Into<Literal>,
            A: MapAccess<'de>,
        {
            Ok(members.next_value::<Option<T>>()?.map(Into::into))
        }

        match self {
            Self::Id => held::<RecordId, A>(members),
            Self::Integer => held::<i64, A>(members),
            Self::Date => held::<Date, A>(members),
            Self::DateTime => held::<DateTime, A>(members),
        }
    }
}

/// Reads the value of the field from one group; `None` for a group with no value.
impl<'de> DeserializeSeed<'de> for GroupKey {
    type Value = Option<Literal>;

    fn deserialize<D: Deserializer<'de>>(self, group: D) -> Result<Self::Value, D::Error> {
        group.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for GroupKey {
    type Value = Option<Literal>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a group with the member {}", self.column)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<Self::Value, A::Error> {
        let mut key = None;
        while let Some(name) = members.next_key::<String>()? {
            if name == self.column {
                key = Some(self.value_type.value(&mut members)?);
            } else {
                members.next_value::<IgnoredAny>()?;
            }
        }
        key.ok_or_else(|| A::Error::missing_field(self.column))
    }
}
