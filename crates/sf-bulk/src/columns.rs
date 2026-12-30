//! [`Columns`]: the columns of the results of a query job, and a record read from a row of them.

use std::cell::Cell;
use std::fmt;
use std::ops::Range;
use std::slice;

use busbar_sf_rest::{SelectedField, SelectedRecord};
use busbar_sf_types::sobjects::FieldType;
use serde::de::value::StrDeserializer;
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, Visitor};
use serde::forward_to_deserialize_any;

use crate::csv_rows::CsvRow;
use crate::error::{Error, ErrorKind, Result};

/// The columns of the results of a query: its fields, in the order of the query.
#[derive(Debug)]
pub(crate) struct Columns {
    /// The field of each column.
    fields: Vec<SelectedField>,
    /// The number of columns of the record itself, which come first.
    of_record: usize,
    /// The columns of each parent.
    parents: Vec<ParentColumns>,
}

/// The columns of one parent.
#[derive(Debug)]
struct ParentColumns {
    /// The relationship name of the parent.
    relationship_name: &'static str,
    /// The places of its columns.
    columns: Range<usize>,
}

impl Columns {
    /// Returns the columns of a query of `R`.
    pub(crate) fn of<R: SelectedRecord>() -> Self {
        let fields = R::selected_fields();
        let mut of_record = 0;
        let mut parents: Vec<ParentColumns> = Vec::new();
        for (index, field) in fields.iter().enumerate() {
            let next = index + 1;
            match (field.relationship_name, parents.last_mut()) {
                (None, _) => of_record = next,
                (Some(name), Some(parent)) if parent.relationship_name == name => {
                    parent.columns.end = next;
                }
                (Some(relationship_name), _) => parents.push(ParentColumns {
                    relationship_name,
                    columns: index..next,
                }),
            }
        }
        Self {
            fields,
            of_record,
            parents,
        }
    }

    /// Checks that `header` names the columns, in their order.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::UnexpectedColumn`] for the first column that differs.
    pub(crate) fn check_header(&self, header: Option<CsvRow<'_>>) -> Result<()> {
        let named = header.map_or(0, CsvRow::len);
        for index in 0..named.max(self.fields.len()) {
            let expected = self.fields.get(index).copied();
            let found = header.and_then(|header| header.value(index));
            let is_expected = match (expected, found) {
                (Some(field), Some(name)) => field.to_string().as_bytes() == name,
                _ => false,
            };
            if !is_expected {
                return Err(Error::new(ErrorKind::UnexpectedColumn {
                    expected,
                    found: found.map(|name| String::from_utf8_lossy(name).into_owned()),
                }));
            }
        }
        Ok(())
    }

    /// Returns the record of `row`, the record at `position` of the whole results.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::UnreadableRecord`] when `R` does not read a value of the row.
    pub(crate) fn read<R: DeserializeOwned>(&self, row: CsvRow<'_>, position: u64) -> Result<R> {
        let unreadable = |column: Option<usize>| {
            Error::new(ErrorKind::UnreadableRecord {
                position,
                field: column.and_then(|column| self.fields.get(column).copied()),
            })
        };
        if row.len() != self.fields.len() {
            return Err(unreadable(None));
        }
        let being_read = Cell::new(None);
        let members = Members {
            row: RowOfColumns {
                columns: self,
                row,
                being_read: &being_read,
            },
            own: 0..self.of_record,
            parents: self.parents.iter(),
            value: None,
        };
        R::deserialize(members).map_err(|_| unreadable(being_read.get()))
    }
}

/// The reason a value is not read. It says nothing, so that no error holds a value of an org.
#[derive(Debug, thiserror::Error)]
#[error("the value cannot be read")]
struct Unreadable;

impl serde::de::Error for Unreadable {
    fn custom<T: fmt::Display>(_message: T) -> Self {
        Self
    }
}

/// A row with its columns.
#[derive(Clone, Copy)]
struct RowOfColumns<'r> {
    /// The columns.
    columns: &'r Columns,
    /// The values.
    row: CsvRow<'r>,
    /// The column whose value is being read; `None` between two values.
    being_read: &'r Cell<Option<usize>>,
}

/// The members of a record, or of a parent, as a JSON answer to the same query has them: a
/// member for each field, and one for each parent.
struct Members<'r> {
    /// The row.
    row: RowOfColumns<'r>,
    /// The columns of the fields left.
    own: Range<usize>,
    /// The parents left; none for the members of a parent.
    parents: slice::Iter<'r, ParentColumns>,
    /// The value of the member whose name was read last.
    value: Option<Member<'r>>,
}

/// The value of one member.
enum Member<'r> {
    /// That of a field, in the column at this place.
    Field(usize),
    /// The parent with these columns.
    Parent(&'r ParentColumns),
}

impl<'de> MapAccess<'de> for Members<'_> {
    type Error = Unreadable;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> std::result::Result<Option<K::Value>, Unreadable> {
        let (name, value) = if let Some(column) = self.own.next() {
            let field = self.row.columns.fields.get(column).ok_or(Unreadable)?;
            (field.descriptor.api_name, Member::Field(column))
        } else if let Some(parent) = self.parents.next() {
            (parent.relationship_name, Member::Parent(parent))
        } else {
            return Ok(None);
        };
        self.value = Some(value);
        seed.deserialize(StrDeserializer::new(name)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        match self.value.take().ok_or(Unreadable)? {
            Member::Field(column) => {
                self.row.being_read.set(Some(column));
                let value = seed.deserialize(self.row.field_value(column)?)?;
                self.row.being_read.set(None);
                Ok(value)
            }
            Member::Parent(parent) => seed.deserialize(ParentValue {
                row: self.row,
                parent,
            }),
        }
    }
}

impl<'de> Deserializer<'de> for Members<'_> {
    type Error = Unreadable;

    fn deserialize_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        visitor.visit_map(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}

/// The value of a parent: none when every column of it is empty.
struct ParentValue<'r> {
    /// The row.
    row: RowOfColumns<'r>,
    /// The columns of the parent.
    parent: &'r ParentColumns,
}

impl<'de> Deserializer<'de> for ParentValue<'_> {
    type Error = Unreadable;

    fn deserialize_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        let columns = self.parent.columns.clone();
        if self.row.row.is_empty_at(columns.clone()) {
            return visitor.visit_none();
        }
        visitor.visit_some(Members {
            row: self.row,
            own: columns,
            parents: [].iter(),
            value: None,
        })
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}

/// The value of a field, in the form a JSON answer gives it by the type of the field.
struct FieldValue<'r> {
    /// The text of the value.
    text: &'r str,
    /// The type of the field.
    field_type: FieldType,
}

impl<'r> RowOfColumns<'r> {
    /// Returns the value of the field in the column at `column`.
    fn field_value(self, column: usize) -> std::result::Result<FieldValue<'r>, Unreadable> {
        let field = self.columns.fields.get(column).ok_or(Unreadable)?;
        let value = self.row.value(column).ok_or(Unreadable)?;
        Ok(FieldValue {
            text: std::str::from_utf8(value).map_err(|_| Unreadable)?,
            field_type: field.descriptor.field_type,
        })
    }
}

impl<'de> Deserializer<'de> for FieldValue<'_> {
    type Error = Unreadable;

    fn deserialize_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        match (self.field_type, self.text) {
            (_, "") => visitor.visit_unit(),
            (FieldType::Boolean, "true") => visitor.visit_bool(true),
            (FieldType::Boolean, "false") => visitor.visit_bool(false),
            (FieldType::Boolean, _) => Err(Unreadable),
            (
                FieldType::Int
                | FieldType::Long
                | FieldType::Double
                | FieldType::Currency
                | FieldType::Percent,
                digits,
            ) => {
                // The parser of a JSON answer, so a number is read as it is there.
                let number: serde_json::Number =
                    serde_json::from_str(digits).map_err(|_| Unreadable)?;
                number.deserialize_any(visitor).map_err(|_| Unreadable)
            }
            (_, text) => visitor.visit_str(text),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        if self.text.is_empty() {
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> std::result::Result<V::Value, Unreadable> {
        visitor.visit_enum(StrDeserializer::new(self.text))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}
