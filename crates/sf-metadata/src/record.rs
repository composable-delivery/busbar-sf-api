//! One component in the `result` of `readMetadata`, read only as the type its element states.

use std::fmt;

use busbar_sf_types::traits::MetadataType;
use serde::de::value::StringDeserializer;
use serde::de::{DeserializeSeed, Error as _, IntoDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

/// The deserializer's name of the attribute that states the type of a record's element.
///
/// The element states it as `xsi:type`; the deserializer names an attribute by its local
/// name after `@`.
const TYPE_ATTRIBUTE: &str = "@type";

/// A component of the type `T` whose element states `T`'s Metadata API type name in its
/// `xsi:type` attribute.
///
/// The org writes the name without a prefix, as in `xsi:type="RemoteSiteSetting"`. A name
/// with a prefix, as in `ns:RemoteSiteSetting`, is compared by the part after the prefix.
/// An element that states another type, or no type, is a deserialization error, so the
/// elements of one type are never read into the fields of another.
#[derive(Debug)]
pub(crate) struct Record<T>(pub(crate) T);

impl<'de, T: MetadataType> Deserialize<'de> for Record<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(RecordDeserializer {
            inner: deserializer,
            expected: T::METADATA_TYPE_NAME,
        })
        .map(Record)
    }
}

/// A deserializer of a record's element that gives the component's visitor the element's
/// content through [`RecordFields`].
struct RecordDeserializer<D> {
    inner: D,
    expected: &'static str,
}

impl<D> RecordDeserializer<D> {
    fn not_a_structure<'de, T>(what: &str) -> Result<T, D::Error>
    where
        D: Deserializer<'de>,
    {
        Err(D::Error::custom(format_args!(
            "a record of readMetadata is read as a structure, not as {what}"
        )))
    }
}

/// Refuses each listed method of [`Deserializer`], naming the kind of value it reads.
macro_rules! refuse {
    ($($method:ident($($argument:ty),*), $what:literal;)*) => {
        $(
            fn $method<V: Visitor<'de>>(
                self,
                $(_: $argument,)*
                _visitor: V,
            ) -> Result<V::Value, D::Error> {
                Self::not_a_structure($what)
            }
        )*
    };
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for RecordDeserializer<D> {
    type Error = D::Error;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.inner.deserialize_struct(
            name,
            fields,
            RecordVisitor {
                inner: visitor,
                expected: self.expected,
            },
        )
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.inner.deserialize_map(RecordVisitor {
            inner: visitor,
            expected: self.expected,
        })
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }

    refuse! {
        deserialize_any(), "any value";
        deserialize_bool(), "a boolean";
        deserialize_i8(), "a number";
        deserialize_i16(), "a number";
        deserialize_i32(), "a number";
        deserialize_i64(), "a number";
        deserialize_u8(), "a number";
        deserialize_u16(), "a number";
        deserialize_u32(), "a number";
        deserialize_u64(), "a number";
        deserialize_f32(), "a number";
        deserialize_f64(), "a number";
        deserialize_char(), "a character";
        deserialize_str(), "a text";
        deserialize_string(), "a text";
        deserialize_bytes(), "a byte string";
        deserialize_byte_buf(), "a byte string";
        deserialize_option(), "an optional value";
        deserialize_unit(), "a unit";
        deserialize_unit_struct(&'static str), "a unit structure";
        deserialize_newtype_struct(&'static str), "a newtype structure";
        deserialize_seq(), "a sequence";
        deserialize_tuple(usize), "a tuple";
        deserialize_tuple_struct(&'static str, usize), "a tuple";
        deserialize_enum(&'static str, &'static [&'static str]), "an enum";
        deserialize_identifier(), "an identifier";
        deserialize_ignored_any(), "an ignored value";
    }
}

/// The component's visitor, given the element's content through [`RecordFields`].
struct RecordVisitor<V> {
    inner: V,
    expected: &'static str,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for RecordVisitor<V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.expecting(formatter)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<V::Value, A::Error> {
        self.inner.visit_map(RecordFields {
            map,
            expected: self.expected,
            type_stated: false,
        })
    }
}

/// The attributes and elements of a record's element, without its `xsi:type` attribute.
///
/// The attribute's value is compared with `expected` when it is reached, and its absence is
/// refused when the content ends.
struct RecordFields<A> {
    map: A,
    expected: &'static str,
    type_stated: bool,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for RecordFields<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        let mut key = self.map.next_key::<String>()?;
        while key.as_deref() == Some(TYPE_ATTRIBUTE) {
            let stated = self.map.next_value::<String>()?;
            let local_name = stated.rsplit_once(':').map_or(&*stated, |(_, local)| local);
            if local_name != self.expected {
                return Err(A::Error::custom(format_args!(
                    "a record of readMetadata is of the type {stated}, not {}",
                    self.expected
                )));
            }
            self.type_stated = true;
            key = self.map.next_key()?;
        }

        match key {
            Some(key) => {
                let key: StringDeserializer<A::Error> = key.into_deserializer();
                seed.deserialize(key).map(Some)
            }
            None if self.type_stated => Ok(None),
            None => Err(A::Error::custom(format_args!(
                "a record of readMetadata states no type in xsi:type, and {} was asked for",
                self.expected
            ))),
        }
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, A::Error> {
        self.map.next_value_seed(seed)
    }

    fn size_hint(&self) -> Option<usize> {
        self.map.size_hint()
    }
}
