//! Input requirements inspect the same decoded fields as a selection or
//! aggregation. Match state, optional digest and requested coverage carry over. Integer
//! scratch is reused after the reader checks all fields in the next row.
use super::unique::{Pairs, Unique};
use crate::plan::{
    ColumnCheck, Comparison, InputRange, Predicates, Purpose, RequiredField, RowRequirement,
};
use anyhow::{bail, ensure, Result};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, serde::Serialize)]
#[serde(untagged)]
pub(super) enum Value<'a> {
    Text(&'a str),
    Int(i64),
}

// A map visitor may receive fields in any order. The decoded strings can
// expire before the end of the row, so reuse one row's worth of text.
#[derive(Clone)]
enum Cell {
    Text(std::ops::Range<usize>),
    Int(i64),
}

struct SelectionDigest<'a> {
    rule: &'a crate::RequiredSelection,
    integers: crate::JsonIntegers,
    counted: bool,
    hash: Sha256,
    cells: Vec<Cell>,
    text: String,
}

impl<'a> SelectionDigest<'a> {
    fn new(filters: &'a Predicates) -> Option<Box<Self>> {
        let rule = filters.required_selection()?;
        Some(Box::new(Self {
            rule,
            integers: filters.input_integers,
            counted: filters.input_counted,
            hash: Sha256::new(),
            cells: vec![Cell::Int(0); rule.fields.len()],
            text: String::new(),
        }))
    }

    fn observe(&mut self, position: usize, value: Value<'_>) {
        self.cells[position] = match value {
            Value::Int(n) => Cell::Int(n),
            Value::Text(s) => {
                let start = self.text.len();
                self.text.push_str(s);
                Cell::Text(start..self.text.len())
            }
        };
    }

    fn end_row(&mut self) -> Result<()> {
        let cells = self.cells.iter().map(|cell| match cell {
            Cell::Int(n) => Value::Int(*n),
            Cell::Text(span) => Value::Text(&self.text[span.clone()]),
        });
        super::select::write_row(&mut self.hash, &self.rule.fields, cells, self.integers)?;
        self.text.clear();
        Ok(())
    }

    fn finish(mut self, rows: u64) -> Result<()> {
        // A selection over several files emits one count for the combined stream.
        if self.counted {
            super::select::write_count(&mut self.hash, rows)?;
        }
        ensure!(
            format!("{:x}", self.hash.finalize()) == self.rule.sha256.as_str(),
            "jsonl.require_selection: selection SHA-256 mismatch"
        );
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum State {
    Possible,
    Miss,
    Found,
}

// A false measure keeps the row. Only a row filter can discard it.
pub(super) struct RowResult {
    pub keep: bool,
    pub hit: bool,
}

pub(super) struct RequiredRows<'a> {
    fields: &'a [RequiredField],
    selection: Option<Box<SelectionDigest<'a>>>,
    unique: Option<Box<Unique>>,
    pub pairs: Option<Box<Pairs>>,
    rows: &'a [RowRequirement],
    ranges: &'a [InputRange],
    // One bit per expected integer. Absent for ordinary ranges.
    seen: Vec<Box<[u64]>>,
    comparisons: &'a [ColumnCheck],
    // Reused scratch. Both readers require each operand exactly once per
    // row, so no previous value can participate in the next comparison.
    integers: Vec<i64>,
    states: Vec<State>,
    pending: usize,
}

impl<'a> RequiredRows<'a> {
    // The compiled columns share the reader's existing field lookups. A
    // scan owns only its progress, independent of prior runs or bindings.
    pub fn new(
        filters: &'a Predicates,
        mut register: impl FnMut(&'a RequiredField, usize),
    ) -> Self {
        let rows = filters.required_rows();
        let fields = filters.required_fields();
        let ranges = filters.required_ranges();
        let mut seen = Vec::new();
        for (i, range) in ranges.iter().enumerate().filter(|(_, r)| r.complete) {
            let bounds = range.bounds.constants();
            // Bound at compilation or binding to at most MAX_ROWS values.
            let len = bounds.min.abs_diff(bounds.max) as usize + 1;
            seen.resize_with(i, Box::default);
            seen.push(vec![0; len.div_ceil(64)].into_boxed_slice());
        }
        let comparisons = filters.comparisons();
        for (slot, field) in fields.iter().enumerate() {
            register(field, slot);
        }
        Self {
            fields,
            selection: SelectionDigest::new(filters),
            unique: Unique::new(filters.identity(), filters.inventory_sha256()),
            pairs: Pairs::new(filters.pair_identity().len()),
            rows,
            ranges,
            seen,
            comparisons,
            integers: if comparisons.is_empty() {
                Vec::new()
            } else {
                vec![0; fields.len()]
            },
            states: vec![State::Possible; rows.len()],
            pending: rows.len(),
        }
    }

    // A comparison-only operand needs no other per-row bookkeeping.
    #[inline]
    pub fn record_int<E: serde::de::Error>(&mut self, slot: usize, value: i64) -> Result<(), E> {
        if !self.comparisons.is_empty()
            && self.selection.is_none()
            && self.unique.is_none()
            && self.pairs.is_none()
            && self.pending == 0
            && self.fields[slot].range.is_none()
        {
            self.integers[slot] = value;
            return Ok(());
        }
        self.observe(slot, Value::Int(value))
    }

    pub fn observe<E: serde::de::Error>(
        &mut self,
        slot: usize,
        actual: Value<'_>,
    ) -> Result<(), E> {
        let field = &self.fields[slot];
        if let Some(position) = field.selection {
            self.selection
                .as_mut()
                .expect("selection layout")
                .observe(position, actual);
        }
        if let Some(i) = field.unique {
            self.unique
                .as_mut()
                .expect("unique layout")
                .write(i, &field.name, actual)?;
        }
        if let Some(i) = field.pair {
            self.pairs
                .as_mut()
                .expect("pair layout")
                .index
                .write(i, &field.name, actual)?;
        }
        // Bounds apply to the entire stream, even after the last required row was found.
        if let Value::Int(n) = actual {
            if !self.comparisons.is_empty() {
                self.integers[slot] = n;
            }
            if let Some(i) = field.range {
                let range = &self.ranges[i];
                let bounds = range.bounds.constants();
                if !bounds.contains(n) {
                    return Err(E::custom(format_args!(
                        "jsonl.require_range: .{} outside required range",
                        field.name
                    )));
                }
                if range.complete {
                    let offset = n.abs_diff(bounds.min) as usize;
                    let word = &mut self.seen[i][offset / 64];
                    let bit = 1u64 << (offset % 64);
                    if *word & bit != 0 {
                        return Err(E::custom(format_args!(
                            "jsonl.require_range: duplicate .{} in complete interval",
                            field.name
                        )));
                    }
                    *word |= bit;
                }
            }
        }
        if self.pending == 0 {
            return Ok(());
        }
        for &(i, op, position) in &field.uses {
            if !matches!(self.states[i], State::Possible) {
                continue;
            }
            let matches = match (op, actual) {
                (Comparison::AtLeast, Value::Int(n)) => n >= self.rows[i].at_least[position].value,
                (Comparison::Above, Value::Int(n)) => n > self.rows[i].above[position].value,
                (Comparison::EqualsInt, Value::Int(n)) => {
                    n == self.rows[i].equals_int[position].value
                }
                (Comparison::Equals, Value::Text(text)) => {
                    text == self.rows[i].equals[position].value
                }
                _ => unreachable!("required field has one checked type"),
            };
            if !matches {
                self.states[i] = State::Miss;
            }
        }
        Ok(())
    }

    // The reader has already rejected missing, repeated or mistyped fields.
    // Never combine partial matches from different rows or different parts.
    pub fn end_row(&mut self, row: u64) -> Result<RowResult> {
        if let Some(check) = &mut self.selection {
            check.end_row()?;
        }
        if let Some(index) = &mut self.unique {
            index.finish(row)?;
        }
        let mut result = RowResult {
            keep: true,
            hit: true,
        };
        for &ColumnCheck {
            left,
            op,
            right,
            purpose,
        } in self.comparisons
        {
            if op.matches(self.integers[left], self.integers[right]) {
                continue;
            }
            match purpose {
                Purpose::Range => bail!(
                    "invalid record at row {row}: jsonl.require_range: .{} exceeds .{}",
                    self.fields[right].name,
                    self.fields[left].name
                ),
                Purpose::Required(i) => {
                    if matches!(self.states[i], State::Possible) {
                        self.states[i] = State::Miss;
                    }
                }
                Purpose::Filter => result.keep = false,
                Purpose::Measure => result.hit = false,
            }
        }
        if self.pending == 0 {
            return Ok(result);
        }
        for state in &mut self.states {
            match state {
                State::Found => (),
                State::Miss => *state = State::Possible,
                State::Possible => {
                    *state = State::Found;
                    self.pending -= 1;
                }
            }
        }
        Ok(result)
    }

    pub fn finish(&mut self, rows: u64) -> Result<()> {
        if let Some(index) = self.unique.take() {
            index.check_inventory()?;
        }
        if let Some(check) = self.selection.take() {
            check.finish(rows)?;
        }
        // Every row supplied one distinct in-range value. The pre-filter
        // row count now proves coverage without walking the bitmap.
        for range in self.ranges.iter().filter(|r| r.complete) {
            let bounds = range.bounds.constants();
            let expected = bounds.min.abs_diff(bounds.max) + 1;
            if rows != expected {
                bail!(
                    "jsonl.require_range: incomplete .{} interval, expected {expected} rows, got {rows}",
                    range.field
                );
            }
        }
        if let Some(i) = self.states.iter().position(|s| !matches!(s, State::Found)) {
            bail!("require_row {}: no input row matched all conditions", i + 1);
        }
        if let Some(pairs) = self.pairs.take() {
            pairs.finish()?;
        }
        Ok(())
    }
}
