//! Group components stay typed until the table lookup. The table owns one
//! copy per distinct group. Its byte order is also the tie-break order.
use crate::plan::{valid_key, GroupColumns, Kind, Selected};
use anyhow::{ensure, Context};
use serde::{Serialize, Serializer};
use serde_json::Value;
use smallvec::SmallVec;
use std::borrow::Cow;

// Reallocation of the shared text buffer preserves all UTF-8 byte ranges.
// A slot stays fixed when a comparison removes an inactive group.
#[derive(Default)]
pub(super) struct GroupKeys {
    table: hashbrown::HashTable<GroupKey>,
    hash: std::hash::RandomState,
    text: String,
    // End offsets in insertion order, only used while the table is small.
    ends: [u32; 4],
}

struct GroupKey {
    start: u32,
    len: u16,
    slot: u16,
}

impl GroupKey {
    fn range(&self) -> std::ops::Range<usize> {
        let start = self.start as usize;
        start..start + self.len as usize
    }

    fn bytes<'a>(&self, text: &'a str) -> &'a [u8] {
        &text.as_bytes()[self.range()]
    }
}

impl GroupKeys {
    // Insert only during the scan. A slot also indexes any per-group
    // thresholds or prior-period observations, independently of table order.
    pub(super) fn slot(&mut self, key: &str) -> anyhow::Result<usize> {
        use hashbrown::hash_table::Entry;
        use std::hash::{BuildHasher, Hasher};
        // Each lookup hashes a single already encoded key. Rehash the
        // exact same bytes when the table grows.
        let hash = |bytes: &[u8]| {
            let mut state = self.hash.build_hasher();
            state.write(bytes);
            state.finish()
        };
        let next = self.table.len();
        // A handful of short keys can be compared directly in the shared
        // text. Use the same table for all insertions and for larger scans.
        if let Some(ends) = self.ends.get(..next) {
            let mut start = 0;
            for (slot, &end) in ends.iter().enumerate() {
                let end = end as usize;
                if &self.text.as_bytes()[start..end] == key.as_bytes() {
                    return Ok(slot);
                }
                start = end;
            }
        }
        let entry = self.table.entry(
            hash(key.as_bytes()),
            |k| k.bytes(&self.text) == key.as_bytes(),
            |k| hash(k.bytes(&self.text)),
        );
        match entry {
            Entry::Occupied(e) => Ok(e.get().slot as usize),
            Entry::Vacant(e) => {
                // A grouped integer needs at least six input bytes (name,
                // colon, digit and delimiter) for at most 18 encoded bytes.
                // Text does not grow. Allow the first excess slot so row
                // checks still precede the group limit error.
                const {
                    assert!(super::ROW_LIMIT * 3 <= u16::MAX as usize);
                    assert!(super::GROUP_LIMIT <= u16::MAX as usize);
                }
                let stored = GroupKey {
                    start: u32::try_from(self.text.len())?,
                    len: u16::try_from(key.len())?,
                    slot: u16::try_from(next)?,
                };
                self.text.push_str(key);
                if let Some(end) = self.ends.get_mut(next) {
                    *end = u32::try_from(self.text.len())?;
                }
                e.insert(stored);
                Ok(next)
            }
        }
    }

    pub(super) fn len(&self) -> usize {
        self.table.len()
    }

    pub(super) fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        self.table.retain(|k| keep(k.slot as usize));
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, usize)> {
        self.table
            .iter()
            .map(|k| (&self.text[k.range()], k.slot as usize))
    }
}

// Decode a delivered key through its checked schema. In particular a
// decimal string in a text position stays text, even next to a wide ID.
pub(crate) struct ReferenceKey<'a>(Parts<'a>);

impl<'a> ReferenceKey<'a> {
    pub(crate) fn decode(key: &'a Value, columns: &[Selected]) -> anyhow::Result<Self> {
        use crate::integers::WideField;
        use serde::de::DeserializeSeed;
        let values = if columns.len() == 1 {
            std::slice::from_ref(key)
        } else {
            key.as_array()
                .context("expected a composite reference key")?
                .as_slice()
        };
        ensure!(values.len() == columns.len(), "wrong reference key width");
        let mut parts = Parts::new();
        for (c, v) in columns.iter().zip(values) {
            parts.push(match c.kind {
                Kind::Text => Part::Text(Cow::Borrowed(
                    v.as_str()
                        .filter(|s| valid_key(s))
                        .context("invalid text reference key")?,
                )),
                Kind::Int => Part::Int(WideField(&c.field).deserialize(v)?),
            });
        }
        Ok(Self(parts))
    }

    pub(crate) fn integer(&self, index: usize) -> anyhow::Result<i64> {
        match self.0[index] {
            Part::Int(n) => Ok(n),
            _ => anyhow::bail!("expected an integer reference key component"),
        }
    }

    pub(crate) fn text(&self, index: usize) -> anyhow::Result<&str> {
        match &self.0[index] {
            Part::Text(s) => Ok(s),
            _ => anyhow::bail!("expected a text reference key component"),
        }
    }

    pub(crate) fn into_key(self) -> String {
        // Keep the assembled key without copying the joined bytes.
        let mut joined = String::new();
        join_parts(&self.0, &mut joined);
        joined
    }
}

pub(crate) fn reference_key(key: &Value, columns: &[Selected]) -> anyhow::Result<String> {
    Ok(ReferenceKey::decode(key, columns)?.into_key())
}

// Unlike a quote_wide report, an independently chosen key uses native
// signed integers. A decimal text value never silently becomes an ID.
pub(crate) fn named_key(key: &Value, columns: &[Selected]) -> anyhow::Result<String> {
    let fields = key
        .as_object()
        .context("expected a key with named fields")?;
    ensure!(
        fields.len() == columns.len(),
        "expected exactly the grouping fields"
    );
    let mut parts = Parts::new();
    for c in columns {
        let value = fields
            .get(c.field.as_ref())
            .with_context(|| format!("missing .{}", c.field))?;
        parts.push(match c.kind {
            Kind::Text => Part::Text(Cow::Borrowed(
                value
                    .as_str()
                    .filter(|s| valid_key(s))
                    .with_context(|| format!("expected text for .{}", c.field))?,
            )),
            Kind::Int => Part::Int(
                value
                    .as_i64()
                    .with_context(|| format!("expected a signed integer for .{}", c.field))?,
            ),
        });
    }
    Ok(ReferenceKey(parts).into_key())
}

#[derive(Clone)]
pub(super) enum Part<'a> {
    Missing,
    Text(Cow<'a, str>),
    Int(i64),
}

type Parts<'a> = SmallVec<[Part<'a>; 3]>;

// valid_key rejects control characters. NUL sorts before every allowed
// text byte, including when one component is a prefix of another. The
// second marker distinguishes an integer from its quoted JSON rendering.
const SEPARATOR: char = '\0';
const INTEGER: char = '\u{1}';

#[inline]
pub(super) fn join<'a>(parts: &'a [Part<'_>], scratch: &'a mut String) -> &'a str {
    // The lookup borrows this row. Only a new group copies the key.
    match parts {
        [Part::Text(text)] => text,
        _ => join_parts(parts, scratch),
    }
}

fn join_parts<'a>(parts: &[Part<'_>], scratch: &'a mut String) -> &'a str {
    scratch.clear();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            scratch.push(SEPARATOR);
        }
        match part {
            Part::Text(s) => scratch.push_str(s),
            Part::Int(n) => {
                // Sign flip and big-endian hex preserve signed order. Write
                // both digits of each byte, including leading zeroes.
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let mut key = [INTEGER as u8; 17];
                for (pair, byte) in key[1..]
                    .chunks_exact_mut(2)
                    .zip((n ^ i64::MIN).to_be_bytes())
                {
                    pair[0] = HEX[(byte >> 4) as usize];
                    pair[1] = HEX[(byte & 15) as usize];
                }
                scratch.push_str(std::str::from_utf8(&key).expect("ASCII group key"));
            }
            Part::Missing => unreachable!("the reader checked all key components"),
        }
    }
    scratch.as_str()
}

struct Component<'a>(&'a str);

impl Serialize for Component<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(hex) = self.0.strip_prefix(INTEGER) {
            let ordered = u64::from_str_radix(hex, 16).map_err(serde::ser::Error::custom)?;
            serializer.serialize_i64(ordered as i64 ^ i64::MIN)
        } else {
            serializer.serialize_str(self.0)
        }
    }
}

// Keys enter this check once per qualifying group, independent of the order
// of the input, the hash table, the ranking and the declared tuple layout.
// Use the original field names and exact decimal integers, even for a
// quote_wide report. Field names are checked ASCII identifiers.
pub(crate) fn check_group_keys<'a>(
    group: &GroupColumns,
    keys: impl IntoIterator<Item = &'a str>,
    expected: &str,
) -> anyhow::Result<()> {
    ensure!(
        key_inventory_matches(
            group,
            group.by_name(),
            &mut keys.into_iter(),
            Some(expected)
        )?,
        "jsonl.require_group_keys: qualifying group keys SHA-256 mismatch before the cutoff"
    );
    Ok(())
}

// A report may expose every identity field in a different order, or
// include more columns. Encode just the requested positions in name order.
pub(crate) fn key_inventory_matches(
    group: &GroupColumns,
    positions: &[usize],
    keys: &mut dyn Iterator<Item = &str>,
    expected: Option<&str>,
) -> anyhow::Result<bool> {
    use serde::ser::SerializeMap;
    let fields = group.columns();
    let mut bytes = Vec::new();
    let mut offsets = vec![0];
    let mut parts = SmallVec::<[&str; 3]>::new();
    for key in keys {
        parts.clear();
        parts.extend(key.split(SEPARATOR));
        ensure!(parts.len() == fields.len(), "wrong group key width");
        let mut writer = serde_json::Serializer::new(&mut bytes);
        let mut row = writer.serialize_map(Some(positions.len()))?;
        for &i in positions {
            row.serialize_entry(&fields[i].field, &Component(parts[i]))?;
        }
        row.end()?;
        bytes.push(b'\n');
        offsets.push(u32::try_from(bytes.len())?);
    }
    super::unique::inventory_matches(&bytes, &offsets, expected, positions.len() < fields.len())
}

// Decode only delivered keys. The caller's integer formatter also applies
// to each component in a mixed key.
pub(super) fn serialize<S: Serializer>(key: &str, serializer: S) -> Result<S::Ok, S::Error> {
    if key.contains(SEPARATOR) {
        serializer.collect_seq(key.split(SEPARATOR).map(Component))
    } else {
        Component(key).serialize(serializer)
    }
}
