//! [`MemberNames`]: the names of the members a type deserializes.

use std::fmt;

use serde::de::{self, DeserializeOwned, Deserializer, Visitor};
use serde::forward_to_deserialize_any;

/// A deserializer that holds no value and ends with the names of the members it is asked for.
///
/// A derived `Deserialize` of a struct states them. One with a flattened member does not.
pub(super) struct MemberNames;

impl MemberNames {
    /// Returns the names of the members `T` reads; `None` when `T` does not state them.
    pub(super) fn of<T: DeserializeOwned>() -> Option<&'static [&'static str]> {
        match T::deserialize(Self) {
            Err(Ended::Named(names)) => Some(names),
            Ok(_) | Err(Ended::Unnamed) => None,
        }
    }
}

/// The end of a [`MemberNames`], an error because there is no value to read.
#[derive(Debug, thiserror::Error)]
pub(super) enum Ended {
    /// The type asked for a struct of members with these names.
    #[error("the members are {0:?}")]
    Named(&'static [&'static str]),
    /// The type asked for something else.
    #[error("the type states no members")]
    Unnamed,
}

impl de::Error for Ended {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self::Unnamed
    }
}

impl<'de> Deserializer<'de> for MemberNames {
    type Error = Ended;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Ended> {
        Err(Ended::Unnamed)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Ended> {
        Err(Ended::Named(fields))
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Ended> {
        visitor.visit_newtype_struct(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}
