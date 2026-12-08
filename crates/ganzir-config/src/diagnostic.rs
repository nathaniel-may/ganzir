//! Captures Serde schema information while TOML deserializes a section.

use std::any::type_name;
use std::cell::Cell;

use serde::de::{
    DeserializeSeed, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor,
};

#[derive(Clone, Copy)]
pub(super) enum Hint {
    Expected(&'static str),
    Missing(&'static str),
}

/// Observes static schema metadata while forwarding to the original TOML
/// deserializer. Diagnostic types come from compiled Rust code.
pub(super) struct Observe<'a, T> {
    inner: T,
    hint: &'a Cell<Option<Hint>>,
}

impl<'a, T> Observe<'a, T> {
    pub(super) fn new(inner: T, hint: &'a Cell<Option<Hint>>) -> Self {
        Self { inner, hint }
    }
}

fn note_missing<T, E: std::fmt::Display>(
    result: Result<T, E>,
    fields: &[&'static str],
    hint: &Cell<Option<Hint>>,
) -> Result<T, E> {
    if let Err(error) = &result
        && hint.get().is_none()
    {
        let raw = error.to_string();
        if let Some(field) = fields.iter().copied().find(|field| {
            let missing = format!("missing field `{field}`");
            raw == missing
                || raw
                    .strip_prefix(&missing)
                    .is_some_and(|tail| tail.starts_with('\n'))
        }) {
            hint.set(Some(Hint::Missing(field)));
        }
    }
    result
}

macro_rules! deserialize {
    ($($method:ident $(($($param:ident: $ty:ty),+))?;)*) => {
        $(
            fn $method<V>(self, $($($param: $ty,)+)? visitor: V) -> Result<V::Value, Self::Error>
            where
                V: Visitor<'de>,
            {
                self.inner.$method($($($param,)+)? Observe::new(visitor, self.hint))
            }
        )*
    };
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Observe<'_, D> {
    type Error = D::Error;

    deserialize! {
        deserialize_any; deserialize_bool; deserialize_i8; deserialize_i16;
        deserialize_i32; deserialize_i64; deserialize_i128; deserialize_u8;
        deserialize_u16; deserialize_u32; deserialize_u64; deserialize_u128;
        deserialize_f32; deserialize_f64; deserialize_char; deserialize_str;
        deserialize_string; deserialize_bytes; deserialize_byte_buf;
        deserialize_option; deserialize_unit; deserialize_seq; deserialize_map;
        deserialize_identifier; deserialize_ignored_any;
        deserialize_unit_struct(name: &'static str);
        deserialize_newtype_struct(name: &'static str);
        deserialize_tuple(len: usize);
        deserialize_tuple_struct(name: &'static str, len: usize);
        deserialize_enum(name: &'static str, variants: &'static [&'static str]);
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        let result = self
            .inner
            .deserialize_struct(name, fields, Observe::new(visitor, self.hint));
        note_missing(result, fields, self.hint)
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }
}

macro_rules! visit_value {
    ($($method:ident($($param:ident: $ty:ty)?);)*) => {
        $(
            fn $method<E: serde::de::Error>(self, $($param: $ty)?) -> Result<Self::Value, E> {
                self.inner.$method($($param)?)
            }
        )*
    };
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Observe<'_, V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.expecting(formatter)
    }

    visit_value! {
        visit_bool(v: bool); visit_i8(v: i8); visit_i16(v: i16); visit_i32(v: i32);
        visit_i64(v: i64); visit_i128(v: i128); visit_u8(v: u8); visit_u16(v: u16);
        visit_u32(v: u32); visit_u64(v: u64); visit_u128(v: u128); visit_f32(v: f32);
        visit_f64(v: f64); visit_char(v: char); visit_str(v: &str);
        visit_borrowed_str(v: &'de str); visit_string(v: String); visit_bytes(v: &[u8]);
        visit_borrowed_bytes(v: &'de [u8]); visit_byte_buf(v: Vec<u8>);
        visit_none(); visit_unit();
    }

    fn visit_some<D: Deserializer<'de>>(self, inner: D) -> Result<Self::Value, D::Error> {
        self.inner.visit_some(Observe::new(inner, self.hint))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, inner: D) -> Result<Self::Value, D::Error> {
        self.inner
            .visit_newtype_struct(Observe::new(inner, self.hint))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, inner: A) -> Result<Self::Value, A::Error> {
        self.inner.visit_seq(Observe::new(inner, self.hint))
    }

    fn visit_map<A: MapAccess<'de>>(self, inner: A) -> Result<Self::Value, A::Error> {
        self.inner.visit_map(Observe::new(inner, self.hint))
    }

    fn visit_enum<A: EnumAccess<'de>>(self, inner: A) -> Result<Self::Value, A::Error> {
        self.inner.visit_enum(Observe::new(inner, self.hint))
    }
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Observe<'_, S> {
    type Value = S::Value;

    fn deserialize<D: Deserializer<'de>>(self, inner: D) -> Result<Self::Value, D::Error> {
        let child = Cell::new(None);
        let result = self.inner.deserialize(Observe::new(inner, &child));
        self.hint.set(result.as_ref().err().map(|_| {
            child
                .get()
                .unwrap_or(Hint::Expected(type_name::<S::Value>()))
        }));
        result
    }
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for Observe<'_, A> {
    type Error = A::Error;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Self::Error> {
        self.inner.next_element_seed(Observe::new(seed, self.hint))
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Observe<'_, A> {
    type Error = A::Error;

    fn next_key_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Self::Error> {
        self.inner.next_key_seed(seed)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<S::Value, Self::Error> {
        self.inner.next_value_seed(Observe::new(seed, self.hint))
    }

    fn next_entry_seed<K: DeserializeSeed<'de>, V: DeserializeSeed<'de>>(
        &mut self,
        key: K,
        value: V,
    ) -> Result<Option<(K::Value, V::Value)>, Self::Error> {
        self.inner
            .next_entry_seed(key, Observe::new(value, self.hint))
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

impl<'a, 'de, A: EnumAccess<'de>> EnumAccess<'de> for Observe<'a, A> {
    type Error = A::Error;
    type Variant = Observe<'a, A::Variant>;

    fn variant_seed<S: DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, Self::Variant), Self::Error> {
        let (variant, inner) = self.inner.variant_seed(seed)?;
        Ok((variant, Observe::new(inner, self.hint)))
    }
}

impl<'de, A: VariantAccess<'de>> VariantAccess<'de> for Observe<'_, A> {
    type Error = A::Error;

    fn unit_variant(self) -> Result<(), Self::Error> {
        self.inner.unit_variant()
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<S::Value, Self::Error> {
        self.inner
            .newtype_variant_seed(Observe::new(seed, self.hint))
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.inner
            .tuple_variant(len, Observe::new(visitor, self.hint))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        let result = self
            .inner
            .struct_variant(fields, Observe::new(visitor, self.hint));
        note_missing(result, fields, self.hint)
    }
}
