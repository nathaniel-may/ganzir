//! A map's keys and the map type that keeps them distinct.

use alloc::borrow::Cow;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;
use core::hash::{Hash, Hasher};

use crate::value::{Error, Value};

/// Names a [`Map`] entry, and remembers how text writes it.
///
/// A key's identity is its JSON member name, [`Key::as_str`]: keys are
/// equal, ordered and hashed by that name alone, so `Key::from(1u128)` and
/// `Key::from("1")` are the same key. Text writes a key made from a string
/// as a path segment, JSON-quoted when it isn't bare, contains a `.`, or
/// reads as an integer or a bool. It writes a key made from an integer or a
/// bool bare.
///
/// # Examples
///
/// ```
/// use ganzir_log::Key;
///
/// assert_eq!(Key::from("port").as_str(), "port");
/// assert_eq!(Key::from(true).as_str(), "true");
/// assert_eq!(Key::from(1u128), Key::from("1"));
/// ```
#[derive(Debug, Clone)]
pub struct Key {
    name: Cow<'static, str>,
    text: KeyText,
}

/// How text writes a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyText {
    /// A string key: quoted when it isn't bare, contains a `.`, or reads
    /// as an integer or a bool.
    Str,
    /// An integer or bool key: always bare.
    Bare,
}

impl Key {
    /// Returns the key's JSON member name, by which keys are compared.
    pub fn as_str(&self) -> &str {
        &self.name
    }

    /// Whether text writes the key bare, as an integer or bool key.
    pub(crate) fn is_bare(&self) -> bool {
        self.text == KeyText::Bare
    }

    fn bare(name: String) -> Self {
        Key {
            name: Cow::Owned(name),
            text: KeyText::Bare,
        }
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        self.name.cmp(&other.name)
    }
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

impl From<&'static str> for Key {
    fn from(name: &'static str) -> Self {
        Key {
            name: Cow::Borrowed(name),
            text: KeyText::Str,
        }
    }
}

impl From<String> for Key {
    fn from(name: String) -> Self {
        Key {
            name: Cow::Owned(name),
            text: KeyText::Str,
        }
    }
}

impl From<bool> for Key {
    fn from(b: bool) -> Self {
        Key {
            name: Cow::Borrowed(if b { "true" } else { "false" }),
            text: KeyText::Bare,
        }
    }
}

impl From<i128> for Key {
    fn from(n: i128) -> Self {
        Key::bare(n.to_string())
    }
}

impl From<u128> for Key {
    fn from(n: u128) -> Self {
        Key::bare(n.to_string())
    }
}

/// Holds a struct's fields or a map's entries, no two with the same key.
///
/// Entries keep their insertion order, which is the order both outputs
/// write them in. Keys are compared by their JSON member name
/// ([`Key::as_str`]), so no rendered object repeats a member and no text
/// path from the payload repeats.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Error, Key, Map, Value};
///
/// let mut map = Map::new();
/// map.insert(Key::from(1u128), Value::Str("one".into()))?;
/// assert_eq!(
///     map.insert(Key::from("1"), Value::Str("also one".into())),
///     Err(Error::MapKey("1".into())),
/// );
/// assert_eq!(map.len(), 1);
/// # Ok::<(), Error>(())
/// ```
#[derive(Clone, Default)]
pub struct Map {
    entries: Vec<(Key, Value)>,
    /// Positions in `entries`, sorted by key name.
    sorted: Vec<usize>,
}

impl Map {
    /// Creates an empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an entry, or refuses a key whose name the map already holds.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MapKey`] with the key's name when an entry already
    /// has a key with that name, whatever the values. The map is unchanged.
    pub fn insert(&mut self, key: Key, value: Value) -> Result<(), Error> {
        self.insert_with(key, || Ok(value))
    }

    /// Sets the value for the key's name: replaces the value of the entry
    /// that already has that name, in its position and with its key, or
    /// appends a new entry.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{Key, Map, Value};
    ///
    /// let mut map = Map::new();
    /// map.set(Key::from("a"), Value::UInt(1));
    /// map.set(Key::from("b"), Value::UInt(2));
    /// map.set(Key::from("a"), Value::UInt(3));
    /// let names: Vec<_> = map.iter().map(|(key, _)| key.as_str()).collect();
    /// assert_eq!(names, ["a", "b"]);
    /// assert_eq!(map.get("a"), Some(&Value::UInt(3)));
    /// ```
    pub fn set(&mut self, key: Key, value: Value) {
        match self.find(key.as_str()) {
            Ok(at) => {
                if let Some((_, earlier)) = self.entries.get_mut(at) {
                    *earlier = value;
                }
            }
            Err(at) => {
                self.sorted.insert(at, self.entries.len());
                self.entries.push((key, value));
            }
        }
    }

    /// Returns the value whose key has this name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        let at = self.find(name).ok()?;
        self.entries.get(at).map(|(_, value)| value)
    }

    /// Returns the value whose key has this name, for changing in place.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        let at = self.find(name).ok()?;
        self.entries.get_mut(at).map(|(_, value)| value)
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the map has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates over the entries in insertion order.
    pub fn iter(&self) -> core::slice::Iter<'_, (Key, Value)> {
        self.entries.iter()
    }

    /// The entry position holding `name`, or where its position would sort.
    fn find(&self, name: &str) -> Result<usize, usize> {
        self.sorted
            .binary_search_by(|&at| {
                self.entries
                    .get(at)
                    .map_or(Ordering::Less, |(key, _)| key.as_str().cmp(name))
            })
            .map(|found| self.sorted.get(found).copied().unwrap_or(found))
    }

    /// Appends an entry whose value `value` builds, checking the key's name
    /// first, so a repeated name is reported before anything in its value.
    pub(crate) fn insert_with(
        &mut self,
        key: Key,
        value: impl FnOnce() -> Result<Value, Error>,
    ) -> Result<(), Error> {
        match self.find(key.as_str()) {
            Ok(_) => Err(Error::MapKey(key.as_str().into())),
            Err(at) => {
                let value = value()?;
                self.sorted.insert(at, self.entries.len());
                self.entries.push((key, value));
                Ok(())
            }
        }
    }

    /// The map without its [`Value::None`] entries, which neither output
    /// writes. Called after every key is inserted, so a key repeated by an
    /// entry that is dropped is still refused.
    pub(crate) fn without_none(mut self) -> Self {
        self.entries
            .retain(|(_, value)| !matches!(value, Value::None));
        self.reindex();
        self
    }

    /// Builds a map from entries the caller knows are distinct.
    pub(crate) fn from_distinct(entries: Vec<(Key, Value)>) -> Self {
        let mut map = Map {
            entries,
            sorted: Vec::new(),
        };
        map.reindex();
        map
    }

    /// Rebuilds `sorted` from `entries`.
    fn reindex(&mut self) {
        let entries = &self.entries;
        let mut sorted: Vec<usize> = (0..entries.len()).collect();
        sorted.sort_by(|&a, &b| match (entries.get(a), entries.get(b)) {
            (Some((a, _)), Some((b, _))) => a.cmp(b),
            _ => Ordering::Equal,
        });
        self.sorted = sorted;
    }

    /// A map of one entry, which cannot repeat a key.
    pub(crate) fn one(key: Key, value: Value) -> Self {
        Map {
            entries: alloc::vec![(key, value)],
            sorted: alloc::vec![0],
        }
    }
}

impl TryFrom<Vec<(Key, Value)>> for Map {
    type Error = Error;

    /// Builds a map from entries in order.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MapKey`] with the first repeated key's name.
    fn try_from(entries: Vec<(Key, Value)>) -> Result<Self, Error> {
        let mut map = Map {
            entries: Vec::with_capacity(entries.len()),
            sorted: Vec::with_capacity(entries.len()),
        };
        for (key, value) in entries {
            map.insert(key, value)?;
        }
        Ok(map)
    }
}

impl PartialEq for Map {
    /// Maps are equal when they hold equal entries in the same order.
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl fmt::Debug for Map {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(&self.entries).finish()
    }
}

impl<'a> IntoIterator for &'a Map {
    type Item = &'a (Key, Value);
    type IntoIter = core::slice::Iter<'a, (Key, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}
