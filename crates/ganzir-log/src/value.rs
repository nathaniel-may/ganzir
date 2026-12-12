//! The log's own tree, and how a serialized value becomes one.

use alloc::borrow::Cow;
use alloc::collections::BTreeSet;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use ganzir::REPLY_TOKEN;
use ganzir_run::InstanceId;
use serde::Serialize;

use crate::ser::{Raw, to_raw};
use crate::{Format, Head, LOG_FORMAT, PluginRef, roster_line, run_line};

/// Represents a field, list item or scalar in a log payload.
///
/// Build these values directly for adapter fields or obtain them through
/// [`Payload::from_serialize`]. Map and list entries retain their supplied
/// order during rendering.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `None` or `()`. Left out as a map's value; in a list, written `-` in
    /// text and `null` in JSON, so the other elements keep their indices.
    None,
    /// A boolean rendered as the literal `true` or `false`.
    Bool(bool),
    /// A signed number rendered in decimal, including its sign when negative.
    Int(i128),
    /// An unsigned number rendered in decimal across the full `u128` range.
    UInt(u128),
    /// A single-precision number, rendered in round-trip decimal form when finite.
    F32(f32),
    /// A double-precision number, rendered in round-trip decimal form when finite.
    F64(f64),
    /// A string, a `char`, or a unit variant's name.
    Str(String),
    /// Formatted field text, quoted in text output unless replaced by a digest.
    Quoted(String),
    /// A [`Reply`](ganzir::Reply)'s Request number.
    ///
    /// A lone Reply is removed from the payload fields when the record uses
    /// it as the RID or the head supplies the same RID. In a list its
    /// position is retained with the format's missing-value marker.
    Reply(u64),
    /// A sequence, a tuple, or bytes.
    List(Vec<Value>),
    /// A struct's fields, a map's entries, or one data variant (its name as
    /// the only key).
    ///
    /// [`Payload::from_serialize`] never builds a map with two equal keys.
    /// A map built by hand must keep its keys distinct too: the renderers
    /// write each entry whose value is not [`Value::None`] as given, so a
    /// repeated key with two such values becomes a repeated JSON member and
    /// a repeated text path.
    Map(Vec<(Key, Value)>),
}

/// Names a [`Value::Map`] entry by the one string both outputs render.
///
/// JSON writes the string as the member name and text as the path segment.
/// [`Payload::from_serialize`] converts each serialized map key to this
/// string: a string, `char` or unit variant is itself, a bool is `true` or
/// `false`, and an integer or a [`Reply`](ganzir::Reply) key is its decimal
/// form. Two keys of one map that convert to the same string fail with
/// [`Error::MapKey`].
///
/// # Examples
///
/// ```
/// use ganzir_log::Key;
///
/// let key = Key::from("port");
/// assert_eq!(key.as_str(), "port");
/// assert_eq!(Key::from(String::from("1")), Key::from("1"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(Cow<'static, str>);

impl Key {
    /// Returns the rendered name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&'static str> for Key {
    fn from(name: &'static str) -> Self {
        Key(Cow::Borrowed(name))
    }
}

impl From<String> for Key {
    fn from(name: String) -> Self {
        Key(Cow::Owned(name))
    }
}

/// Selects how a payload name appears in a log record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    /// No variant or struct name was reached: `-` in text, left out of
    /// JSON.
    None,
    /// A serialized variant or struct name.
    ///
    /// Text uses a bare name when it can be read unambiguously and quotes
    /// it otherwise.
    Ident(Cow<'static, str>),
    /// An adapter message or startup record name, always quoted in text.
    Text(String),
}

/// Holds a record's name and data fields for [`render`](crate::render).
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
    /// Extracts a record name and body from a serializable Message, Command or other value.
    ///
    /// The name is the last variant reached through newtype variants,
    /// newtype structs and `Some`, or the last struct name if no variant
    /// was reached. Descent stops at a [`Reply`](ganzir::Reply) or at a
    /// newtype variant named `Ok` or `Err` of an enum named `Result`.
    /// For that enum shape, `Ok` is transparent in the body and `Err`
    /// becomes a map entry named `err`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{Name, Payload};
    ///
    /// #[derive(serde::Serialize)]
    /// struct Started { workers: u8 }
    ///
    /// let payload = Payload::from_serialize(&Started { workers: 2 })?;
    /// assert_eq!(payload.name(), &Name::Ident("Started".into()));
    /// # Ok::<(), ganzir_log::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Error::Serialize`] for a serializer failure,
    /// [`Error::KeyType`] for a map key of an unsupported type,
    /// [`Error::MapKey`] when two keys of one map or two fields of one
    /// struct render as the same name, or [`Error::Reply`] for a malformed
    /// encoded Reply.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the supplied [`Serialize`] implementation.
    ///
    /// # Abort
    ///
    /// Sufficiently deep nesting can exhaust the thread's stack.
    pub fn from_serialize<T: Serialize + ?Sized>(value: &T) -> Result<Self, Error> {
        let raw = to_raw(value)?;
        descend(&raw)
    }

    /// Builds a payload from an adapter's message text and ordered fields.
    ///
    /// The name is [`Name::Text`] and the fields form a [`Value::Map`],
    /// in the given order. The fields are not checked: give each a
    /// distinct key, or two fields that both render repeat a name.
    /// See [`crate::render`] for an example that builds and renders an
    /// adapter line.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the supplied message text's conversion.
    pub fn adapter_line(message: impl Into<String>, fields: Vec<(Key, Value)>) -> Self {
        Self::new(Name::Text(message.into()), Value::Map(fields))
    }

    /// Pairs an explicit record name with its body for direct rendering.
    ///
    /// The body is not checked: every [`Value::Map`] in it must keep its
    /// keys distinct, or two entries that both render repeat a name.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{Name, Payload, Value};
    ///
    /// let payload = Payload::new(Name::Ident("Ready".into()), Value::None);
    /// assert_eq!(payload.body(), &Value::None);
    /// ```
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

    /// Returns the body used to render the record's payload fields.
    ///
    /// A [`Value::Map`]'s entries become fields. Other rendered values use
    /// the field name `value`. [`Value::None`] and a Reply promoted to the
    /// head contribute no field at the top level.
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
    /// A map key's type cannot be rendered as a name.
    ///
    /// Supported keys are strings, integers, bools, chars, unit variants,
    /// and Reply numbers. Newtypes and `Some` can wrap a supported key.
    KeyType,
    /// Two keys of one map, or two fields of one struct, render as this
    /// same name, such as the integer `1` and the string `"1"`.
    MapKey(String),
    /// An encoded [`Reply`](ganzir::Reply) held a value other than an integer fitting in `u64`.
    Reply,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Serialize(msg) => write!(f, "the value failed to serialize: {msg}"),
            Error::KeyType => {
                f.write_str("a map key is not a string, integer, bool or unit variant")
            }
            Error::MapKey(key) => {
                f.write_str("two map keys render as the same name ")?;
                let mut quoted = String::new();
                crate::scalar::json_str(&mut quoted, key);
                f.write_str(&quoted)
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
            let mut names = Names::default();
            let mut map = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let key = names.add(map_key(key)?)?;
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
    let mut names = Names::default();
    let mut map = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        let key = names.add(Key::from(*key))?;
        match normalize(value)? {
            Value::None => {}
            value => map.push((key, value)),
        }
    }
    Ok(Value::Map(map))
}

/// The names one map or struct has rendered so far.
#[derive(Default)]
struct Names(BTreeSet<Key>);

impl Names {
    /// Returns `key`, or [`Error::MapKey`] if an earlier key rendered the same.
    fn add(&mut self, key: Key) -> Result<Key, Error> {
        if self.0.insert(key.clone()) {
            Ok(key)
        } else {
            Err(Error::MapKey(key.0.into_owned()))
        }
    }
}

fn reply(inner: &Raw) -> Result<u64, Error> {
    match inner {
        Raw::UInt(n) => u64::try_from(*n).map_err(|_| Error::Reply),
        Raw::Int(n) => u64::try_from(*n).map_err(|_| Error::Reply),
        _ => Err(Error::Reply),
    }
}

/// Converts a serialized map key to its one rendered name.
fn map_key(raw: &Raw) -> Result<Key, Error> {
    match raw {
        Raw::Str(s) => Ok(Key::from(s.clone())),
        Raw::Char(c) => Ok(Key::from(c.to_string())),
        Raw::Bool(true) => Ok(Key::from("true")),
        Raw::Bool(false) => Ok(Key::from("false")),
        Raw::Int(n) => Ok(Key::from(n.to_string())),
        Raw::UInt(n) => Ok(Key::from(n.to_string())),
        Raw::UnitVariant { variant, .. } => Ok(Key::from(*variant)),
        Raw::NewtypeStruct { name, inner } if *name == REPLY_TOKEN => {
            reply(inner).map(|n| Key::from(n.to_string()))
        }
        Raw::NewtypeStruct { inner, .. } | Raw::Some(inner) => map_key(inner),
        _ => Err(Error::KeyType),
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
