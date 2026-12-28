//! A comparison reads two signed integers from the same complete record.
//! Keep the column names in approvals and only positions in the scan loop.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnOp {
    AtLeast,
    Above,
    Equals,
}

impl ColumnOp {
    pub fn matches(self, left: i64, right: i64) -> bool {
        match self {
            Self::AtLeast => left >= right,
            Self::Above => left > right,
            Self::Equals => left == right,
        }
    }
}

/// Both operands are named integer columns. Their roles are ordered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnTest {
    pub field: String,
    pub op: ColumnOp,
    pub other: String,
}

impl ColumnTest {
    // Only reason about this pair. For example a > b conflicts with
    // b >= a, while a >= b and b >= a can both hold at equality.
    fn conflicts(&self, left: &str, op: ColumnOp, right: &str) -> bool {
        use ColumnOp::{Above, Equals};
        if self.field == left && self.other == right {
            return matches!((self.op, op), (Above, Equals) | (Equals, Above));
        }
        self.field == right && self.other == left && (self.op == Above || op == Above)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Range,
    Required(usize),
    Filter,
    Measure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColumnCheck {
    pub left: usize,
    pub op: ColumnOp,
    pub right: usize,
    pub purpose: Purpose,
}

impl InputRequirements {
    pub(super) fn register_pair(&mut self, pair: &ColumnTest) {
        self.field(&pair.field, Kind::Int);
        self.field(&pair.other, Kind::Int);
    }
}

impl Predicates {
    pub(super) fn excludes_pair(
        &self,
        row: &RowRequirement,
        test: &ColumnTest,
    ) -> Option<&'static str> {
        for range in self.required_ranges() {
            if let InputBound::Field { field } = &range.bounds.min {
                if test.conflicts(&range.field, ColumnOp::AtLeast, field) {
                    return Some("jsonl.require_range");
                }
            }
            if let InputBound::Field { field } = &range.bounds.max {
                if test.conflicts(field, ColumnOp::AtLeast, &range.field) {
                    return Some("jsonl.require_range");
                }
            }
        }
        row.compare_int
            .iter()
            .any(|p| test.conflicts(&p.field, p.op, &p.other))
            .then_some("integer comparison")
    }

    fn check_pairs(&self, row: &RowRequirement, role: impl std::fmt::Display) -> Result<()> {
        for pair in &row.compare_int {
            if let Some(why) = self.excludes_pair(row, pair) {
                bail!(
                    "{role}: comparison of .{} and .{} conflicts with {why}",
                    pair.field,
                    pair.other
                );
            }
        }
        Ok(())
    }

    pub(crate) fn comparisons(&self) -> &[ColumnCheck] {
        self.required
            .as_ref()
            .map_or(&[], |r| &r.layout.comparisons)
    }

    // Positions are final only once all roles (including private bounds,
    // row requirements and the measure) have been registered. The compiled
    // layout is shared across bindings. Only scalar values can be rebound.
    pub(super) fn indexed(self, measure: Option<&CountIf>) -> Result<Self> {
        if self.required.is_none()
            && self.row.compare_int.is_empty()
            && !matches!(measure, Some(CountIf::CompareInt(_)))
        {
            return Ok(self);
        }
        self.index_fields(measure)
    }

    fn index_fields(mut self, measure: Option<&CountIf>) -> Result<Self> {
        self.check_pairs(&self.row, "row filter")?;
        for (i, row) in self.required_rows().iter().enumerate() {
            self.check_pairs(row, format_args!("jsonl.require_row #{}", i + 1))?;
        }
        let pair = match measure {
            Some(CountIf::CompareInt(pair)) => Some(pair),
            _ => None,
        };
        for test in self.row.compare_int.iter().chain(pair) {
            self.required.get_or_insert_default().register_pair(test);
        }
        let Some(r) = &mut self.required else {
            return Ok(self);
        };
        let layout = Arc::make_mut(&mut r.layout);
        let slot = |name: &str| {
            layout
                .fields
                .binary_search_by(|f| f.name.as_str().cmp(name))
                .expect("comparison operands registered before indexing")
        };
        let mut emit = |a: &str, op, b: &str, purpose| {
            layout.comparisons.push(ColumnCheck {
                left: slot(a),
                op,
                right: slot(b),
                purpose,
            });
        };
        for range in &r.require_ranges {
            if let InputBound::Field { field } = &range.bounds.min {
                emit(&range.field, ColumnOp::AtLeast, field, Purpose::Range);
            }
            if let InputBound::Field { field } = &range.bounds.max {
                emit(field, ColumnOp::AtLeast, &range.field, Purpose::Range);
            }
        }
        let mut compare =
            |test: &ColumnTest, purpose| emit(&test.field, test.op, &test.other, purpose);
        for (i, row) in r.require_rows.iter().enumerate() {
            for test in &row.compare_int {
                compare(test, Purpose::Required(i));
            }
        }
        for test in &self.row.compare_int {
            compare(test, Purpose::Filter);
        }
        if let Some(test) = pair {
            compare(test, Purpose::Measure);
        }
        Ok(self)
    }
}
