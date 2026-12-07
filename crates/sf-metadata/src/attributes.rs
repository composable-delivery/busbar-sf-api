//! XML attributes added to the element of a value that does not declare them.

use serde::ser::{Error as _, Impossible, SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};

/// The name and the text of one attribute. The name is the serializer's field name of an
/// attribute: the attribute's name after `@`, such as `@xsi:type`.
pub(crate) type Attribute = (&'static str, &'static str);

/// A value whose element also carries `attributes`.
///
/// The value serializes as itself, with one more field for each attribute, written before
/// the value's own fields. Only a value that serializes as a structure or a map has an
/// element to carry them; any other value is a serialization error.
pub(crate) struct WithAttributes<'a, T: ?Sized> {
    pub(crate) attributes: &'a [Attribute],
    pub(crate) value: &'a T,
}

impl<T: Serialize + ?Sized> Serialize for WithAttributes<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(AttributeSerializer {
            attributes: self.attributes,
            inner: serializer,
        })
    }
}

/// A serializer that opens a structure or a map of `inner` and writes `attributes` into it
/// before the value's own fields.
struct AttributeSerializer<'a, S> {
    attributes: &'a [Attribute],
    inner: S,
}

impl<S: Serializer> AttributeSerializer<'_, S> {
    fn not_an_element<T>(what: &str) -> Result<T, S::Error> {
        Err(S::Error::custom(format_args!(
            "{what} has no element to carry attributes"
        )))
    }
}

/// Refuses each listed method of [`Serializer`], naming the kind of value it was given.
macro_rules! refuse {
    ($($method:ident($($argument:ty),*) -> $output:ty, $what:literal;)*) => {
        $(
            fn $method(self, $(_: $argument),*) -> Result<$output, S::Error> {
                Self::not_an_element($what)
            }
        )*
    };
}

impl<S: Serializer> Serializer for AttributeSerializer<'_, S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = Impossible<S::Ok, S::Error>;
    type SerializeTuple = Impossible<S::Ok, S::Error>;
    type SerializeTupleStruct = Impossible<S::Ok, S::Error>;
    type SerializeTupleVariant = Impossible<S::Ok, S::Error>;
    type SerializeMap = S::SerializeMap;
    type SerializeStruct = S::SerializeStruct;
    type SerializeStructVariant = Impossible<S::Ok, S::Error>;

    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, S::Error> {
        let mut structure = self
            .inner
            .serialize_struct(name, len + self.attributes.len())?;
        for (name, text) in self.attributes {
            structure.serialize_field(name, text)?;
        }
        Ok(structure)
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, S::Error> {
        let mut map = self
            .inner
            .serialize_map(len.map(|len| len + self.attributes.len()))?;
        for (name, text) in self.attributes {
            map.serialize_entry(name, text)?;
        }
        Ok(map)
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<S::Ok, S::Error> {
        value.serialize(self)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<S::Ok, S::Error> {
        Self::not_an_element("an enum variant")
    }

    refuse! {
        serialize_bool(bool) -> S::Ok, "a boolean";
        serialize_i8(i8) -> S::Ok, "a number";
        serialize_i16(i16) -> S::Ok, "a number";
        serialize_i32(i32) -> S::Ok, "a number";
        serialize_i64(i64) -> S::Ok, "a number";
        serialize_u8(u8) -> S::Ok, "a number";
        serialize_u16(u16) -> S::Ok, "a number";
        serialize_u32(u32) -> S::Ok, "a number";
        serialize_u64(u64) -> S::Ok, "a number";
        serialize_f32(f32) -> S::Ok, "a number";
        serialize_f64(f64) -> S::Ok, "a number";
        serialize_char(char) -> S::Ok, "a character";
        serialize_str(&str) -> S::Ok, "a text";
        serialize_bytes(&[u8]) -> S::Ok, "a byte string";
        serialize_none() -> S::Ok, "an absent value";
        serialize_unit() -> S::Ok, "a unit";
        serialize_unit_struct(&'static str) -> S::Ok, "a unit structure";
        serialize_unit_variant(&'static str, u32, &'static str) -> S::Ok, "an enum variant";
        serialize_seq(Option<usize>) -> Self::SerializeSeq, "a sequence";
        serialize_tuple(usize) -> Self::SerializeTuple, "a tuple";
        serialize_tuple_struct(&'static str, usize) -> Self::SerializeTupleStruct, "a tuple";
        serialize_tuple_variant(&'static str, u32, &'static str, usize)
            -> Self::SerializeTupleVariant, "an enum variant";
        serialize_struct_variant(&'static str, u32, &'static str, usize)
            -> Self::SerializeStructVariant, "an enum variant";
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct Site {
        #[serde(rename = "fullName")]
        full_name: &'static str,
    }

    const TYPE: &[Attribute] = &[("@xsi:type", "Site")];

    #[test]
    fn a_structure_carries_the_attributes_on_its_element() {
        let site = Site { full_name: "A&B" };
        let with = WithAttributes {
            attributes: TYPE,
            value: &site,
        };
        assert_eq!(
            quick_xml::se::to_string_with_root("metadata", &with).unwrap(),
            r#"<metadata xsi:type="Site"><fullName>A&amp;B</fullName></metadata>"#
        );
    }

    #[test]
    fn a_text_is_refused() {
        let with = WithAttributes {
            attributes: TYPE,
            value: "text",
        };
        let error = quick_xml::se::to_string_with_root("metadata", &with).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("a text has no element to carry attributes"),
            "{error}"
        );
    }
}
