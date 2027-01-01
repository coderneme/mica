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

impl InputRange {
    // Keep the proof and the scan in the same direction: left >= right.
    pub(super) fn comparisons(&self, mut at_least: impl FnMut(&str, &str)) {
        if let InputBound::Field { field } = &self.bounds.min {
            at_least(&self.field, field);
        }
        if let InputBound::Field { field } = &self.bounds.max {
            at_least(field, &self.field);
        }
    }
}

impl InputRequirements {
    pub(super) fn register_pair(&mut self, pair: &ColumnTest) {
        self.field(&pair.field, Kind::Int);
        self.field(&pair.other, Kind::Int);
    }
}

struct Level {
    least: i128,
    maximum: i64,
    via: Option<ColumnCheck>,
}

struct Conflict {
    start: usize,
    path: Vec<ColumnCheck>,
    // The least possible value and its ceiling. A cycle needs no literals.
    bounds: Option<(i128, i64)>,
}

impl RequiredLayout {
    fn conflict(
        &self,
        scope: Purpose,
        row: Option<&RowRequirement>,
        ranges: &[InputRange],
        hit: Option<(usize, IntegerBounds)>,
    ) -> Option<Conflict> {
        let edges = self.comparisons.iter().filter(|c| {
            c.purpose == Purpose::Range
                || c.purpose == scope
                || (scope == Purpose::Measure && c.purpose == Purpose::Filter)
        });
        let scalar = hit.is_some()
            || row.is_some_and(|r| {
                !r.at_least.is_empty() || !r.above.is_empty() || !r.equals_int.is_empty()
            });
        // Two bounds can disagree on a single column. With only column
        // relations, a contradiction needs a cycle with a strict edge.
        let bounded = (!ranges.is_empty() && scalar)
            || ((!ranges.is_empty() || scalar) && edges.clone().next().is_some());
        if !bounded
            && (self.comparisons.len() < 2
                || !edges.clone().any(|c| c.op == ColumnOp::Above)
                || edges.clone().nth(1).is_none())
        {
            return None;
        }

        // Start each column at its least allowed integer. A strict edge
        // needs one more, even between adjacent values or at i64::MAX.
        // Use wider scratch values only here, never in a plan or a report.
        let mut ranks: Vec<_> = self
            .fields
            .iter()
            .map(|field| {
                let mut low = row.map_or(i64::MIN, |r| r.floor(&field.name));
                let mut high = row.map_or(i64::MAX, |r| r.ceiling(&field.name));
                if let Some(i) = field.range {
                    let limits = ranges[i].bounds.constants();
                    low = low.max(limits.min);
                    high = high.min(limits.max);
                }
                Level {
                    least: i128::from(low),
                    maximum: high,
                    via: None,
                }
            })
            .collect();
        // A scalar hit narrows this witness only. Misses still contribute
        // to the ordinary sum or the denominator of an indicator.
        if let Some((slot, bounds)) = hit {
            let level = &mut ranks[slot];
            level.least = level.least.max(i128::from(bounds.min));
            level.maximum = level.maximum.min(bounds.max);
        }
        // Without a strict cycle the longest necessary path is simple.
        // After at most N-1 passes the least assignment satisfies all
        // comparisons. Check every ceiling, including isolated columns.
        let mut last = 0;
        for _ in 0..ranks.len() {
            let mut changed = None;
            for mut edge in edges.clone().copied() {
                if edge.op == ColumnOp::Equals && ranks[edge.left].least > ranks[edge.right].least {
                    std::mem::swap(&mut edge.left, &mut edge.right);
                }
                let needed = ranks[edge.right].least + i128::from(edge.op == ColumnOp::Above);
                if needed > ranks[edge.left].least {
                    ranks[edge.left].least = needed;
                    ranks[edge.left].via = Some(edge);
                    changed = Some(edge.left);
                }
            }
            let Some(column) = changed else {
                let start = ranks
                    .iter()
                    .position(|level| level.least > i128::from(level.maximum))?;
                let mut path = Vec::new();
                let mut at = start;
                while let Some(edge) = ranks[at].via {
                    path.push(edge);
                    at = edge.right;
                }
                return Some(Conflict {
                    start,
                    path,
                    bounds: Some((ranks[start].least, ranks[start].maximum)),
                });
            };
            last = column;
        }

        // Follow the reasons past any dependent columns into the cycle.
        // Start the diagnostic at a strict comparison from the script.
        for _ in 0..ranks.len() {
            last = ranks[last].via?.right;
        }
        let mut path = Vec::new();
        let mut at = last;
        loop {
            let edge = ranks[at].via?;
            path.push(edge);
            at = edge.right;
            if at == last {
                break;
            }
        }
        let strict = path.iter().position(|c| c.op == ColumnOp::Above)?;
        path.rotate_left(strict);
        Some(Conflict {
            start: path[0].left,
            path,
            bounds: None,
        })
    }

    fn uses_range(&self, conflict: &Conflict) -> bool {
        conflict.path.iter().any(|c| c.purpose == Purpose::Range)
            || (conflict.bounds.is_some()
                && (self.fields[conflict.start].range.is_some()
                    || conflict
                        .path
                        .iter()
                        .any(|c| self.fields[c.right].range.is_some())))
    }

    #[cold]
    fn explain(
        &self,
        source: &str,
        scope: Purpose,
        row: &RowRequirement,
        conflict: Conflict,
    ) -> Result<()> {
        use std::fmt::Write;
        let Conflict {
            start,
            ref path,
            bounds,
        } = conflict;
        let name = |i: usize| self.fields[i].name.as_str();
        let mut reason = format!(".{}", name(start));
        for edge in path {
            let op = match edge.op {
                ColumnOp::Above => ">",
                ColumnOp::AtLeast => ">=",
                ColumnOp::Equals => "==",
            };
            write!(reason, " {op} .{}", self.fields[edge.right].name)?;
        }
        if let Some((low, high)) = bounds {
            write!(
                reason,
                " needs .{} >= {low} but its maximum is {high}",
                name(start)
            )?;
        }
        if self.uses_range(&conflict) {
            reason.push_str(" (including jsonl.require_range)");
        }
        // Equality can propagate in either direction. Point at the field
        // on the left in the source, even when the proof ran backwards.
        let field = match path.iter().find(|c| c.purpose == scope) {
            Some(c)
                if c.op == ColumnOp::Equals
                    && !row
                        .compare_int
                        .iter()
                        .any(|t| t.field == name(c.left) && t.other == name(c.right)) =>
            {
                name(c.right)
            }
            Some(c) => name(c.left),
            None if row.equals_int.iter().any(|c| c.field == name(start)) => name(start),
            None => name(path.last().map_or(start, |c| c.right)),
        };
        let source = syntax::without_comments(source);
        let mut calls = Calls::new(&source, 1);
        let row_condition = row.targets(field);
        let mut row = 0;
        while let Some(Call { head, args, .. }) = calls.next()? {
            let (op, start) = head
                .split_once('=')
                .map_or((head, 0), |(_, rhs)| (rhs.trim(), 1));
            if op == "jsonl.require_range"
                && !row_condition
                && args
                    .get(start)
                    .is_some_and(|a| a.text.strip_prefix('.') == Some(field))
            {
                bail!(
                    "line {}, argument {}: input ranges cannot match: {reason}",
                    args[start].line,
                    start + 1
                );
            }
            if op == "jsonl.require_row" {
                if scope == Purpose::Required(row) {
                    for (i, arg) in args.iter().enumerate().skip(start) {
                        if arg
                            .split(">")
                            .or_else(|| arg.split("=="))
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
            } else if scope == Purpose::Filter
                && matches!(op, "jsonl.above" | "jsonl.at_least" | "jsonl.equals")
            {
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
        match scope {
            Purpose::Required(i) => bail!("jsonl.require_row #{} cannot match: {reason}", i + 1),
            _ => bail!("row filter cannot match: {reason}"),
        }
    }
}

impl Local {
    pub(super) fn check_pairs(&self, params: &Parameters, source: Option<&str>) -> Result<()> {
        let Some(filters) = self.input_filters() else {
            return Ok(());
        };
        let Some(r) = &filters.required else {
            return Ok(());
        };
        if r.layout.comparisons.is_empty() && r.require_ranges.is_empty() {
            return Ok(());
        }
        // Check fixed column relations once. Parameters can change the
        // interval proof, so ignore scalar placeholders until binding.
        let dynamic = params.dynamic_rows();
        if source.is_none() && !dynamic {
            return Ok(());
        }
        let bound = source.is_none() || !dynamic;
        let source = source.unwrap_or_default();
        // Ranges apply to every row. Distinct presence requirements and the
        // main filter need not have a common witness.
        let check = |scope, row: &RowRequirement| {
            r.layout
                .conflict(scope, bound.then_some(row), &r.require_ranges, None)
        };
        for (scope, row) in std::iter::once((Purpose::Filter, &*filters.row)).chain(
            r.require_rows
                .iter()
                .enumerate()
                .map(|(i, row)| (Purpose::Required(i), row)),
        ) {
            let Some(problem) = check(scope, row) else {
                continue;
            };
            // A union can contain keys found only in the prior period.
            // Its period equality changes, its column relations do not.
            if scope == Purpose::Filter && problem.bounds.is_some() {
                let prior = match self {
                    Local::Report(Plan {
                        query: Query::Records(cols),
                        ..
                    }) if cols.compares_union() => cols.prior_rows()?,
                    _ => None,
                };
                if prior.is_some_and(|row| check(scope, &row).is_none()) {
                    continue;
                }
            }
            return r.layout.explain(source, scope, row, problem);
        }
        Ok(())
    }
}

impl Predicates {
    // Only the existing positive-hit checks use this fact. A zero-hit
    // count or share can still have a valid total or denominator.
    pub(super) fn excluded_measure(
        &self,
        row: Option<&RowRequirement>,
        scalar: Option<(&str, IntegerBounds)>,
    ) -> Option<&'static str> {
        let r = self.required.as_ref()?;
        if r.layout.comparisons.is_empty() {
            return None;
        }
        let hit = if let Some((name, bounds)) = scalar {
            let slot = r
                .layout
                .fields
                .binary_search_by(|f| f.name.as_str().cmp(name))
                .ok()?;
            Some((slot, bounds))
        } else {
            None
        };
        let problem = r
            .layout
            .conflict(Purpose::Measure, row, &r.require_ranges, hit)?;
        // Report only conflicts involving the hit. A scalar sets a ceiling
        // at the start of the path or a floor at its other end.
        if let Some((slot, _)) = hit {
            let last = problem.path.last()?;
            if problem.bounds.is_none() || (problem.start != slot && last.right != slot) {
                return None;
            }
        } else if !problem.path.iter().any(|c| c.purpose == Purpose::Measure) {
            return None;
        }
        Some(if r.layout.uses_range(&problem) {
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
        let Some(r) = self.required.as_mut() else {
            return self;
        };
        // Resolve positions against the finished fields. Scalar ranges and
        // identity requirements need no writes to either shared structure.
        let layout = &r.layout;
        let mut comparisons = Vec::new();
        let slot = |name: &str| {
            layout
                .fields
                .binary_search_by(|f| f.name.as_str().cmp(name))
                .expect("comparison operands registered before indexing")
        };
        let mut emit = |a: &str, op, b: &str, purpose| {
            comparisons.push(ColumnCheck {
                left: slot(a),
                op,
                right: slot(b),
                purpose,
            });
        };
        for range in &r.require_ranges {
            range.comparisons(|a, b| emit(a, ColumnOp::AtLeast, b, Purpose::Range));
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
        if !comparisons.is_empty() {
            debug_assert!(layout.comparisons.is_empty());
            Arc::make_mut(&mut r.layout).comparisons = comparisons;
        }
        self
    }
}
