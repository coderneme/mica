//! Group components stay typed until the table lookup. The table owns one
//! string per distinct group. Its byte order is also the tie-break order.
use crate::plan::{valid_key, GroupColumns, Kind, Selected};
use anyhow::{ensure, Context};
use serde::{Serialize, Serializer};
use serde_json::Value;
use smallvec::SmallVec;
use std::borrow::Cow;

// Decode a delivered key through its checked schema. In particular a
// decimal string in a text position stays text, even next to a wide ID.
pub(crate) fn reference_key(key: &Value, columns: &[Selected]) -> anyhow::Result<String> {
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
    Ok(join(&mut parts, &mut String::new()).into_owned())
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
    Ok(join(&mut parts, &mut String::new()).into_owned())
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

pub(super) fn join<'a>(parts: &mut [Part<'a>], scratch: &'a mut String) -> Cow<'a, str> {
    if let [Part::Text(text)] = parts {
        return std::mem::take(text);
    }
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
    Cow::Borrowed(scratch.as_str())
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
        let mut row = writer.serialize_map(Some(fields.len()))?;
        for &i in group.by_name() {
            row.serialize_entry(&fields[i].field, &Component(parts[i]))?;
        }
        row.end()?;
        bytes.push(b'\n');
        offsets.push(u32::try_from(bytes.len())?);
    }
    ensure!(
        super::unique::inventory_matches(&bytes, &offsets, expected)?,
        "jsonl.require_group_keys: qualifying group keys SHA-256 mismatch before the cutoff"
    );
    Ok(())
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
