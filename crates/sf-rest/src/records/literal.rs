//! [`Literal`] and [`OrderedValue`].

use busbar_sf_client::security::soql;
use busbar_sf_types::record_id::RecordId;
use busbar_sf_types::sobjects::{
    DateTime, FieldType, ListedValue, Picklist, SObjectDescriptor, SObjectFieldDescriptor,
};
use jiff::civil::Date;

use super::{BuildQueryError, FiniteNumber, SelectedField};

/// A value a field is compared with, as a query writes it.
///
/// It is made only from a typed value: the type a generated record holds the field in, or
/// [`FiniteNumber`] for a field it holds as an `f64`. Text is escaped when the query is written,
/// so no text can end the literal it is in.
///
/// | From | Compared with a field of type |
/// |---|---|
/// | [`RecordId`] | `id`, `reference` |
/// | `&str`, `String` | `string`, `textarea`, `url`, `email`, `phone`, `combobox`, `multipicklist`, `encryptedstring`; `picklist` with no listed values |
/// | `i32`, `u32`, `i64` | `int`, `long`, `double`, `currency`, `percent` |
/// | [`FiniteNumber`], for a number with a fraction | `int`, `long`, `double`, `currency`, `percent` |
/// | `bool` | `boolean` |
/// | [`jiff::civil::Date`] | `date` |
/// | [`DateTime`] | `datetime` |
/// | [`Picklist`], as a record holds it | `picklist` and `multipicklist` that list the value |
///
/// The compiler does not check that the value suits the field: the variants of a field enum are
/// values of one type. A query refuses any other pairing with
/// [`BuildQueryError::WrongValueType`](super::BuildQueryError::WrongValueType). A field of type
/// `anyType` takes every value, and one of type `time` none.
///
/// # Examples
///
/// ```
/// use busbar_sf_rest::Literal;
/// use busbar_sf_types::sobjects::apex_class::ApexClassStatusValue;
/// use busbar_sf_types::sobjects::Picklist;
///
/// let text = Literal::from("O'Brien");
/// let status = Literal::from(Picklist::Listed(ApexClassStatusValue::Active));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Literal {
    /// The value.
    value: Value,
}

/// The value of a [`Literal`], by the kind of field it is compared with.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Value {
    /// The ID of a record.
    Id(RecordId),
    /// Text, not escaped.
    Text(String),
    /// A whole number.
    Integer(i64),
    /// A number with a fraction.
    Fraction(FiniteNumber),
    /// `true` or `false`.
    Boolean(bool),
    /// A calendar date.
    Date(Date),
    /// An instant.
    DateTime(DateTime),
    /// A value the type of a picklist lists.
    Listed(&'static str),
    /// The text of a picklist value its type does not list, not escaped.
    Unlisted(String),
}

impl Literal {
    /// Checks that `field`, in a condition on the records of `object`, takes a value of this type.
    pub(super) fn check(
        &self,
        object: &'static SObjectDescriptor,
        field: SelectedField,
    ) -> Result<(), BuildQueryError> {
        if self.value.suits(field.descriptor) {
            Ok(())
        } else {
            Err(BuildQueryError::WrongValueType { object, field })
        }
    }

    /// Returns the value as SOQL writes it, quoted and escaped where it is text.
    pub(crate) fn soql(&self) -> String {
        match &self.value {
            Value::Id(id) => Self::quoted(id.as_str()),
            Value::Text(text) | Value::Unlisted(text) => Self::quoted(text),
            Value::Listed(text) => Self::quoted(text),
            Value::Integer(number) => number.to_string(),
            // `f64` is written without an exponent, which SOQL does not read.
            Value::Fraction(number) => f64::from(*number).to_string(),
            Value::Boolean(value) => value.to_string(),
            Value::Date(date) => date.to_string(),
            Value::DateTime(at) => at.to_string(),
        }
    }

    /// Returns `text` as a SOQL string literal.
    fn quoted(text: &str) -> String {
        format!("'{}'", soql::escape_string(text))
    }
}

impl Value {
    /// Whether a generated record holds `field` in the type this value was made from.
    fn suits(&self, field: &SObjectFieldDescriptor) -> bool {
        match field.field_type {
            FieldType::Id | FieldType::Reference => matches!(self, Self::Id(_)),
            FieldType::Boolean => matches!(self, Self::Boolean(_)),
            FieldType::String
            | FieldType::TextArea
            | FieldType::Combobox
            | FieldType::Url
            | FieldType::Email
            | FieldType::Phone
            | FieldType::EncryptedString => matches!(self, Self::Text(_)),
            FieldType::Picklist => match self {
                Self::Text(_) => field.picklist_values.is_empty(),
                _ => self.is_value_of(field),
            },
            // The text of several values, joined by `;`, is one value of such a field.
            FieldType::MultiPicklist => matches!(self, Self::Text(_)) || self.is_value_of(field),
            FieldType::Int
            | FieldType::Long
            | FieldType::Double
            | FieldType::Currency
            | FieldType::Percent => matches!(self, Self::Integer(_) | Self::Fraction(_)),
            FieldType::Date => matches!(self, Self::Date(_)),
            FieldType::DateTime => matches!(self, Self::DateTime(_)),
            FieldType::AnyType => true,
            FieldType::Time
            | FieldType::Base64
            | FieldType::Address
            | FieldType::Location
            | FieldType::ComplexValue
            | FieldType::Json => false,
        }
    }

    /// Whether this is a picklist value that `field` lists, or one no type lists.
    fn is_value_of(&self, field: &SObjectFieldDescriptor) -> bool {
        match self {
            Self::Listed(value) => field.picklist_values.contains(value),
            Self::Unlisted(_) => true,
            _ => false,
        }
    }
}

impl From<RecordId> for Literal {
    fn from(id: RecordId) -> Self {
        Self {
            value: Value::Id(id),
        }
    }
}

impl From<&str> for Literal {
    fn from(text: &str) -> Self {
        Self {
            value: Value::Text(text.to_owned()),
        }
    }
}

impl From<String> for Literal {
    fn from(text: String) -> Self {
        Self {
            value: Value::Text(text),
        }
    }
}

impl From<i32> for Literal {
    fn from(number: i32) -> Self {
        Self {
            value: Value::Integer(number.into()),
        }
    }
}

impl From<u32> for Literal {
    fn from(number: u32) -> Self {
        Self {
            value: Value::Integer(number.into()),
        }
    }
}

impl From<i64> for Literal {
    fn from(number: i64) -> Self {
        Self {
            value: Value::Integer(number),
        }
    }
}

/// The number is written in plain decimal notation, never with an exponent.
impl From<FiniteNumber> for Literal {
    fn from(number: FiniteNumber) -> Self {
        Self {
            value: Value::Fraction(number),
        }
    }
}

impl From<bool> for Literal {
    fn from(value: bool) -> Self {
        Self {
            value: Value::Boolean(value),
        }
    }
}

impl From<Date> for Literal {
    fn from(date: Date) -> Self {
        Self {
            value: Value::Date(date),
        }
    }
}

impl From<DateTime> for Literal {
    fn from(at: DateTime) -> Self {
        Self {
            value: Value::DateTime(at),
        }
    }
}

impl<V: ListedValue> From<Picklist<V>> for Literal {
    fn from(value: Picklist<V>) -> Self {
        let value = match value {
            Picklist::Listed(value) => Value::Listed(value.as_str()),
            Picklist::Unrecognized(text) => Value::Unlisted(text.into()),
        };
        Self { value }
    }
}

/// A value that has an order, which [`less_than`](super::QueryField::less_than) and the other
/// ordered comparisons take.
///
/// Every type a [`Literal`] is made from has one, except `bool`.
///
/// # Examples
///
/// A boolean has no order, so this does not compile:
///
/// ```compile_fail,E0277
/// use busbar_sf_rest::QueryField;
/// use busbar_sf_types::sobjects::permission_set_assignment::PermissionSetAssignmentField;
///
/// let condition = PermissionSetAssignmentField::IsActive.greater_than(false);
/// ```
pub trait OrderedValue: Into<Literal> {}

impl OrderedValue for RecordId {}
impl OrderedValue for &str {}
impl OrderedValue for String {}
impl OrderedValue for i32 {}
impl OrderedValue for u32 {}
impl OrderedValue for i64 {}
impl OrderedValue for FiniteNumber {}
impl OrderedValue for Date {}
impl OrderedValue for DateTime {}
impl<V: ListedValue> OrderedValue for Picklist<V> {}
