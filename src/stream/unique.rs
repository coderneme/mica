//! Scan-local identity checks. Neither the keys nor the index cross a wait.
use super::required::Value;
use anyhow::{ensure, Context, Result};
use hashbrown::{hash_table::Entry, HashTable};
use serde::de::Error;
use std::hash::{BuildHasher, RandomState};

pub(super) struct Unique {
    parts: Vec<Vec<u8>>,
    bytes: Vec<u8>,
    offsets: Vec<u32>,
    seen: HashTable<u32>,
    hasher: RandomState,
}

impl Unique {
    pub fn new(width: usize) -> Option<Box<Self>> {
        (width != 0).then(|| Box::new(Self::index(width)))
    }

    fn index(width: usize) -> Self {
        Self {
            parts: vec![Vec::new(); width],
            bytes: Vec::new(),
            offsets: vec![0],
            seen: HashTable::new(),
            hasher: RandomState::new(),
        }
    }

    // Both readers require every selected field exactly once. The checked
    // layout supplies its type and position, even when it has other roles.
    pub fn write<E: Error>(&mut self, slot: usize, name: &str, value: Value<'_>) -> Result<(), E> {
        let part = &mut self.parts[slot];
        debug_assert!(part.is_empty());
        match value {
            Value::Int(n) => part.extend(n.to_le_bytes()),
            Value::Text(s) => {
                if s.trim().is_empty() {
                    return Err(E::custom(format_args!("blank identity field .{name}")));
                }
                // Length prefixes keep arbitrary text components unambiguous.
                part.extend((s.len() as u32).to_le_bytes());
                part.extend_from_slice(s.as_bytes());
            }
        }
        Ok(())
    }

    // The table stores a one-based slot per distinct key. A second
    // occurrence reuses the first slot and keeps no extra identity bytes.
    fn intern(&mut self) -> Result<u32> {
        for part in &mut self.parts {
            debug_assert!(!part.is_empty());
            self.bytes.append(part);
        }
        let n = u32::try_from(self.offsets.len())?;
        self.offsets
            .push(u32::try_from(self.bytes.len()).context("identity index too large")?);
        let key = |n: u32| {
            let i = n as usize;
            &self.bytes[self.offsets[i - 1] as usize..self.offsets[i] as usize]
        };
        let hash = |&n: &u32| self.hasher.hash_one(key(n));
        // A hash match alone never makes two rows equal.
        match self
            .seen
            .entry(hash(&n), |&prior| key(prior) == key(n), hash)
        {
            Entry::Occupied(first) => {
                self.offsets.pop();
                self.bytes.truncate(self.offsets[n as usize - 1] as usize);
                Ok(*first.get())
            }
            Entry::Vacant(slot) => {
                slot.insert(n);
                Ok(n)
            }
        }
    }

    // For whole-input uniqueness, the slot is the first row number.
    pub fn finish(&mut self, row: u64) -> Result<()> {
        let first = self.intern()?;
        ensure!(
            u64::from(first) == row,
            "duplicate identity at rows {first} and {row}"
        );
        Ok(())
    }
}

struct Pair {
    group: u32,
    current: u32,
    prior: u32,
}

pub(super) struct Pairs {
    pub index: Unique,
    slots: Vec<Pair>,
}

impl Pairs {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn new(width: usize) -> Option<Box<Self>> {
        (width != 0).then(|| {
            Box::new(Self {
                index: Unique::index(width),
                slots: Vec::new(),
            })
        })
    }

    pub fn skip(&mut self) {
        for part in &mut self.index.parts {
            part.clear();
        }
    }

    // The existing comparison slot identifies the full, typed group key.
    // Both row numbers stay set after matching so a third row still fails.
    pub fn observe(&mut self, row: u64, group: u32, prior: bool) -> Result<()> {
        let i = self.index.intern()? as usize - 1;
        if i == self.slots.len() {
            self.slots.push(Pair {
                group,
                current: 0,
                prior: 0,
            });
        }
        let pair = &mut self.slots[i];
        let (same, other) = if prior {
            (&mut pair.prior, pair.current)
        } else {
            (&mut pair.current, pair.prior)
        };
        ensure!(
            *same == 0,
            "jsonl.require_pairs: duplicate identity in one period at rows {same} and {row}"
        );
        ensure!(
            pair.group == group,
            "jsonl.require_pairs: identity changed groups at rows {other} and {row}"
        );
        *same = u32::try_from(row)?;
        Ok(())
    }

    pub fn finish(&self) -> Result<()> {
        for pair in &self.slots {
            ensure!(
                pair.prior != 0,
                "jsonl.require_pairs: no prior match for row {}",
                pair.current
            );
            ensure!(
                pair.current != 0,
                "jsonl.require_pairs: no current match for row {}",
                pair.prior
            );
        }
        Ok(())
    }
}
