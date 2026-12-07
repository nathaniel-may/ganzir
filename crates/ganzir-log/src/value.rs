//! The log's own tree, and how a serialized value becomes one.

use alloc::borrow::Cow;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use ganzir::REPLY_TOKEN;
use ganzir_run::InstanceId;
use serde::Serialize;

use crate::ser::{Raw, to_raw};
use crate::{Format, Head, LOG_FORMAT, PluginRef, roster_line, run_line};

/// A value in a payload, after the log's rules have been applied: newtypes
/// unwrapped, `Ok` and `Some` transparent, `Err` as the key `err`, and data
/// variants as keys.
///
/// Adapter lines also use these values for their `tracing` fields.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `None` or `()`. Left out as a map's value; in a list, written `-` in
    /// text and `null` in JSON, so the other elements keep their indices.
    None,
    /// `true` or `false`.
    Bool(bool),
    /// A signed integer, written raw.
    Int(i128),
    /// An unsigned integer, written raw.
    UInt(u128),
    /// An `f32`, in its shortest round-trip decimal form.
    F32(f32),
    /// An `f64`, in its shortest round-trip decimal form.
    F64(f64),
    /// A string, a `char`, or a unit variant's name.
    Str(String),
    /// Text from a tracing field recorded through its formatting interface.
    Quoted(String),
    /// A `Reply`'s Request number, found by `REPLY_TOKEN`. One alone in a
    /// payload becomes the line's RID and leaves the tail.
    Reply(u64),
    /// A sequence, a tuple, or bytes.
    List(Vec<Value>),
    /// A struct's fields, a map's entries, or one data variant (its name as
    /// the only key).
    Map(Vec<(Key, Value)>),
}

/// A [`Value::Map`] key: a field or variant name, or a map's scalar key.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    /// A field name, a variant name, or a string key.
    Str(Cow<'static, str>),
    /// A boolean key.
    Bool(bool),
    /// A signed integer key.
    Int(i128),
    /// An unsigned integer key.
    UInt(u128),
}

impl From<&'static str> for Key {
    fn from(name: &'static str) -> Self {
        Key::Str(Cow::Borrowed(name))
    }
}

/// A line's NAME.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    /// No variant or struct name was reached: `-` in text, left out of
    /// JSON.
    None,
    /// The innermost variant reached through the wrappers, or else the
    /// struct's name. Written bare.
    Ident(Cow<'static, str>),
    /// An adapter line's message text, or the log's own line's name.
    /// JSON-quoted in text.
    Text(String),
}

/// What a record carries: its NAME and the value its tail is written from.
#[derive(Debug, Clone, PartialEq)]
pub struct Payload {
    name: Name,
    body: Value,
    startup: Option<Startup>,
}

#[derive(Debug, Clone, PartialEq)]
enum Startup {
    Run,
    Roster(Vec<(usize, String)>),
}

impl Payload {
    /// Builds a log payload from a serializable value such as a Message or Command.
    ///
    /// NAME's descent starts at the top and passes through every newtype
    /// variant, newtype struct and `Some`. NAME is the last variant passed
    /// or reached, or else the last struct's name. Descent stops at a
    /// `Result`'s `Ok` or `Err` and at a `Reply`. The value's fields from
    /// that point on are the tail.
    ///
    /// # Errors
    ///
    /// [`Error::Serialize`] when `value`'s `Serialize` impl fails,
    /// [`Error::MapKey`] when a map key has an unsupported representation,
    /// and [`Error::Reply`] when the newtype identified by [`REPLY_TOKEN`]
    /// does not contain a Request number representable as `u64`.
    pub fn from_serialize<T: Serialize + ?Sized>(value: &T) -> Result<Self, Error> {
        let raw = to_raw(value)?;
        descend(&raw)
    }

    /// An adapter line's payload: its message text as NAME, and its fields
    /// as the tail.
    pub fn adapter_line(message: impl Into<String>, fields: Vec<(Key, Value)>) -> Self {
        Self::new(Name::Text(message.into()), Value::Map(fields))
    }

    /// A payload from its parts.
    pub fn new(name: Name, body: Value) -> Self {
        Self {
            name,
            body,
            startup: None,
        }
    }

    pub(crate) fn run(instance: InstanceId) -> Self {
        Self {
            startup: Some(Startup::Run),
            ..Self::adapter_line(
                "run",
                vec![
                    (Key::from("instance"), Value::Str(instance.to_string())),
                    (Key::from("log-format"), Value::UInt(LOG_FORMAT.into())),
                ],
            )
        }
    }

    pub(crate) fn roster(plugins: Vec<(usize, String)>) -> Self {
        let labels = plugins
            .iter()
            .map(|(id, name)| Value::Str(alloc::format!("{id}:{name}")))
            .collect();
        Self {
            startup: Some(Startup::Roster(plugins)),
            ..Self::adapter_line("roster", vec![(Key::from("plugins"), Value::List(labels))])
        }
    }

    pub(crate) fn startup_line(&self, format: Format, head: &Head<'_>) -> Option<String> {
        let instance = head.instance?;
        match self.startup.as_ref()? {
            Startup::Run => Some(run_line(format, head.time_ms, instance)),
            Startup::Roster(plugins) => {
                let labels: Vec<_> = plugins
                    .iter()
                    .map(|(order, name)| PluginRef {
                        order: *order,
                        name,
                    })
                    .collect();
                Some(roster_line(format, head.time_ms, instance, &labels))
            }
        }
    }

    /// The payload's NAME.
    pub fn name(&self) -> &Name {
        &self.name
    }

    /// The value the tail is written from. A [`Value::Map`]'s entries are
    /// the tail's keys; any other value is written under the key `value`.
    pub fn body(&self) -> &Value {
        &self.body
    }
}

/// Why a payload could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The value's `Serialize` impl failed, with its message.
    Serialize(String),
    /// A map key cannot be represented as a path segment.
    ///
    /// Supported keys are strings, integers, bools, chars, unit variants,
    /// and Reply numbers. Newtypes and `Some` can wrap a supported key.
    MapKey,
    /// A newtype named `REPLY_TOKEN` held something other than a Request
    /// number.
    Reply,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Serialize(msg) => write!(f, "the value failed to serialize: {msg}"),
            Error::MapKey => {
                f.write_str("a map key is not a string, integer, bool or unit variant")
            }
            Error::Reply => f.write_str("a Reply does not hold a Request number"),
        }
    }
}

impl core::error::Error for Error {}

fn is_result(name: &str, variant: &str) -> bool {
    name == "Result" && (variant == "Ok" || variant == "Err")
}

fn descend(raw: &Raw) -> Result<Payload, Error> {
    let mut variant: Option<&'static str> = None;
    let mut strukt: Option<&'static str> = None;
    let mut node = raw;
    let body = loop {
        match node {
            Raw::NewtypeVariant {
                name,
                variant: v,
                inner,
            } if !is_result(name, v) => {
                variant = Some(v);
                node = inner;
            }
            Raw::NewtypeStruct { name, inner } if *name != REPLY_TOKEN => {
                strukt = Some(name);
                node = inner;
            }
            Raw::Some(inner) => node = inner,
            Raw::UnitVariant { variant: v, .. } => {
                variant = Some(v);
                break Value::None;
            }
            Raw::StructVariant { variant: v, fields } => {
                variant = Some(v);
                break fields_value(fields)?;
            }
            Raw::TupleVariant { variant: v, elems } => {
                variant = Some(v);
                break list(elems)?;
            }
            Raw::Struct { name, fields } => {
                strukt = Some(name);
                break fields_value(fields)?;
            }
            Raw::UnitStruct(name) => {
                strukt = Some(name);
                break Value::None;
            }
            Raw::TupleStruct { name, elems } => {
                strukt = Some(name);
                break list(elems)?;
            }
            other => break normalize(other)?,
        }
    };
    let name = match variant.or(strukt) {
        Some(name) => Name::Ident(Cow::Borrowed(name)),
        None => Name::None,
    };
    Ok(Payload::new(name, body))
}

fn normalize(raw: &Raw) -> Result<Value, Error> {
    Ok(match raw {
        Raw::Unit | Raw::UnitStruct(_) | Raw::None => Value::None,
        Raw::Some(inner) => normalize(inner)?,
        Raw::Bool(b) => Value::Bool(*b),
        Raw::Int(n) => Value::Int(*n),
        Raw::UInt(n) => Value::UInt(*n),
        Raw::F32(x) => Value::F32(*x),
        Raw::F64(x) => Value::F64(*x),
        Raw::Char(c) => Value::Str(c.to_string()),
        Raw::Str(s) => Value::Str(s.clone()),
        Raw::Bytes(bytes) => Value::List(bytes.iter().map(|b| Value::UInt((*b).into())).collect()),
        Raw::UnitVariant { variant, .. } => Value::Str((*variant).into()),
        Raw::NewtypeStruct { name, inner } if *name == REPLY_TOKEN => Value::Reply(reply(inner)?),
        Raw::NewtypeStruct { inner, .. } => normalize(inner)?,
        Raw::NewtypeVariant {
            name,
            variant,
            inner,
        } => match (is_result(name, variant), *variant) {
            (true, "Ok") => normalize(inner)?,
            (true, _) => {
                let err = match normalize(inner)? {
                    Value::None => Value::Map(Vec::new()),
                    err => err,
                };
                Value::Map(vec![(Key::from("err"), err)])
            }
            (false, _) => match normalize(inner)? {
                Value::None => Value::Str((*variant).into()),
                value => Value::Map(vec![(Key::from(*variant), value)]),
            },
        },
        Raw::Seq(elems) | Raw::TupleStruct { elems, .. } => list(elems)?,
        Raw::TupleVariant { variant, elems } => {
            Value::Map(vec![(Key::from(*variant), list(elems)?)])
        }
        Raw::Map(entries) => {
            let mut map = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let key = map_key(key)?;
                match normalize(value)? {
                    Value::None => {}
                    value => map.push((key, value)),
                }
            }
            Value::Map(map)
        }
        Raw::Struct { fields, .. } => fields_value(fields)?,
        Raw::StructVariant { variant, fields } => {
            Value::Map(vec![(Key::from(*variant), fields_value(fields)?)])
        }
    })
}

fn list(elems: &[Raw]) -> Result<Value, Error> {
    elems
        .iter()
        .map(normalize)
        .collect::<Result<_, _>>()
        .map(Value::List)
}

fn fields_value(fields: &[(&'static str, Raw)]) -> Result<Value, Error> {
    let mut map = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        match normalize(value)? {
            Value::None => {}
            value => map.push((Key::from(*key), value)),
        }
    }
    Ok(Value::Map(map))
}

fn reply(inner: &Raw) -> Result<u64, Error> {
    match inner {
        Raw::UInt(n) => u64::try_from(*n).map_err(|_| Error::Reply),
        Raw::Int(n) => u64::try_from(*n).map_err(|_| Error::Reply),
        _ => Err(Error::Reply),
    }
}

fn map_key(raw: &Raw) -> Result<Key, Error> {
    match raw {
        Raw::Str(s) => Ok(Key::Str(Cow::Owned(s.clone()))),
        Raw::Char(c) => Ok(Key::Str(Cow::Owned(c.to_string()))),
        Raw::Bool(b) => Ok(Key::Bool(*b)),
        Raw::Int(n) => Ok(Key::Int(*n)),
        Raw::UInt(n) => Ok(Key::UInt(*n)),
        Raw::UnitVariant { variant, .. } => Ok(Key::from(*variant)),
        Raw::NewtypeStruct { name, inner } if *name == REPLY_TOKEN => {
            reply(inner).map(|n| Key::UInt(n.into()))
        }
        Raw::NewtypeStruct { inner, .. } | Raw::Some(inner) => map_key(inner),
        _ => Err(Error::MapKey),
    }
}

/// How many `Reply`s `value` holds, and the first one's number.
pub(crate) fn replies(value: &Value) -> (usize, Option<u64>) {
    match value {
        Value::Reply(n) => (1, Some(*n)),
        Value::List(items) => items
            .iter()
            .fold((0, None), |acc, item| add(acc, replies(item))),
        Value::Map(entries) => entries
            .iter()
            .fold((0, None), |acc, (_, item)| add(acc, replies(item))),
        _ => (0, None),
    }
}

fn add(a: (usize, Option<u64>), b: (usize, Option<u64>)) -> (usize, Option<u64>) {
    (a.0.saturating_add(b.0), a.1.or(b.1))
}

/// The line's RID, and whether the payload's one `Reply` leaves the tail.
///
/// The head's RID wins. A single `Reply` becomes the RID when the head has
/// none, and leaves the tail when it is the RID. With several, RID is the
/// head's or `-`, and each stays in the tail.
pub(crate) fn rid_rule(head: Option<u64>, body: &Value) -> (Option<u64>, bool) {
    match (head, replies(body)) {
        (Some(rid), (1, Some(reply))) => (Some(rid), rid == reply),
        (Some(rid), _) => (Some(rid), false),
        (None, (1, Some(reply))) => (Some(reply), true),
        (None, _) => (None, false),
    }
}
