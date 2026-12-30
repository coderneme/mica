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

impl RequiredLayout {
    // A column needs one more level than its lower bound for >, and
    // the same level suffices for >= or ==. Equality can raise either end.
    // These are relative ranks, never arithmetic on the input integers.
    fn cycle(&self, scope: Purpose) -> Option<Vec<ColumnCheck>> {
        let edges = self.comparisons.iter().filter(|c| {
            c.purpose == Purpose::Range
                || c.purpose == scope
                || (scope == Purpose::Measure && c.purpose == Purpose::Filter)
        });
        if self.comparisons.len() < 2
            || !edges.clone().any(|c| c.op == ColumnOp::Above)
            || edges.clone().nth(1).is_none()
        {
            return None;
        }

        // Without a strict cycle the longest necessary path is simple,
        // so at most N-1 passes can raise a rank among N columns.
        let mut ranks = vec![(0, None); self.fields.len()];
        let mut last = 0;
        for _ in 0..ranks.len() {
            let mut changed = None;
            for mut edge in edges.clone().copied() {
                if edge.op == ColumnOp::Equals && ranks[edge.left].0 > ranks[edge.right].0 {
                    std::mem::swap(&mut edge.left, &mut edge.right);
                }
                let needed = ranks[edge.right].0 + usize::from(edge.op == ColumnOp::Above);
                if needed > ranks[edge.left].0 {
                    ranks[edge.left] = (needed, Some(edge));
                    changed = Some(edge.left);
                }
            }
            last = changed?;
        }

        // Follow the reasons past any dependent columns into the cycle.
        // Start the diagnostic at a strict comparison from the script.
        for _ in 0..ranks.len() {
            last = ranks[last].1?.right;
        }
        let mut path = Vec::new();
        let mut at = last;
        loop {
            let edge = ranks[at].1?;
            path.push(edge);
            at = edge.right;
            if at == last {
                break;
            }
        }
        let strict = path.iter().position(|c| c.op == ColumnOp::Above)?;
        path.rotate_left(strict);
        Some(path)
    }

    // Look up the strict comparison only on failure. The left operand is
    // unique within a filter or one require_row, even after canonical sorting.
    #[cold]
    fn conflict(&self, source: &str, path: &[ColumnCheck]) -> Result<()> {
        use std::fmt::Write;
        let first = path[0];
        let field = &self.fields[first.left].name;
        let mut reason = format!(".{field}");
        for edge in path {
            let op = match edge.op {
                ColumnOp::Above => ">",
                ColumnOp::AtLeast => ">=",
                ColumnOp::Equals => "==",
            };
            write!(reason, " {op} .{}", self.fields[edge.right].name)?;
        }
        if path.iter().any(|c| c.purpose == Purpose::Range) {
            reason.push_str(" (including jsonl.require_range)");
        }
        let source = syntax::without_comments(source);
        let mut calls = Calls::new(&source, 1);
        let mut row = 0;
        while let Some(Call { head, args, .. }) = calls.next()? {
            let (op, start) = head
                .split_once('=')
                .map_or((head, 0), |(_, rhs)| (rhs.trim(), 1));
            if op == "jsonl.require_row" {
                if first.purpose == Purpose::Required(row) {
                    for (i, arg) in args.iter().enumerate().skip(start) {
                        if arg
                            .split(">")
                            .is_some_and(|(a, _)| a.text.strip_prefix('.') == Some(field))
                        {
                            bail!(
                                "line {}, argument {}: jsonl.require_row #{} cannot match: {reason}",
                                arg.line,
                                i + 1,
                                row + 1
                            );
                        }
                    }
                }
                row += 1;
            } else if first.purpose == Purpose::Filter && op == "jsonl.above" {
                if let Some(arg) = args
                    .get(start)
                    .filter(|a| a.text.strip_prefix('.') == Some(field))
                {
                    bail!(
                        "line {}, argument {}: row filter cannot match: {reason}",
                        arg.line,
                        start + 1
                    );
                }
            }
        }
        bail!("column comparisons cannot match: {reason}")
    }
}

impl Predicates {
    pub(super) fn check_pairs(&self, source: &str) -> Result<()> {
        let Some(r) = &self.required else {
            return Ok(());
        };
        // Ranges apply to every row. Two presence requirements may be
        // satisfied by different rows, and neither has to pass the filter.
        for scope in
            std::iter::once(Purpose::Filter).chain((0..r.require_rows.len()).map(Purpose::Required))
        {
            if let Some(path) = r.layout.cycle(scope) {
                return r.layout.conflict(source, &path);
            }
        }
        Ok(())
    }

    // Only the existing positive-hit checks use this fact. A zero-hit
    // count or share can still have a valid total or denominator.
    pub(super) fn excluded_measure(&self) -> Option<&'static str> {
        let path = self.required.as_ref()?.layout.cycle(Purpose::Measure)?;
        // A contradiction among the filters alone has its own diagnostic.
        if !path.iter().any(|c| c.purpose == Purpose::Measure) {
            return None;
        }
        Some(if path.iter().any(|c| c.purpose == Purpose::Range) {
            "jsonl.require_range"
        } else {
            "integer comparison"
        })
    }

    pub(crate) fn comparisons(&self) -> &[ColumnCheck] {
        self.required
            .as_ref()
            .map_or(&[], |r| &r.layout.comparisons)
    }

    // Positions are final only once all roles (including private bounds,
    // row requirements and the measure) have been registered. The compiled
    // layout is shared across bindings. Only scalar values can be rebound.
    pub(super) fn indexed(self, measure: Option<&CountIf>) -> Self {
        if self.required.is_none()
            && self.row.compare_int.is_empty()
            && !matches!(measure, Some(CountIf::CompareInt(_)))
        {
            return self;
        }
        self.index_fields(measure)
    }

    fn index_fields(mut self, measure: Option<&CountIf>) -> Self {
        let pair = match measure {
            Some(CountIf::CompareInt(pair)) => Some(pair),
            _ => None,
        };
        for test in self.row.compare_int.iter().chain(pair) {
            self.required.get_or_insert_default().register_pair(test);
        }
        let Some(r) = &mut self.required else {
            return self;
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
        self
    }
}
