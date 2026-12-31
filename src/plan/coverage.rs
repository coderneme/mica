//! A selection may narrow the input only if it keeps every row the next
//! script can use. Compare the bound predicates, never a sample of the input.
use super::*;

pub(super) fn value<'a, T>(terms: &'a [Condition<T>], field: &str) -> Option<&'a T> {
    // RowRequirement::add keeps each list in field order across bindings.
    let i = terms
        .binary_search_by(|c| c.field.as_str().cmp(field))
        .ok()?;
    Some(&terms[i].value)
}

// Traverse only comparisons on this row. A strict path proves
// both > and >=. Revisit a field if we only knew >= before.
pub(super) fn reaches(tests: &[ColumnTest], from: &str, to: &str, strict: bool) -> bool {
    let mut paths = vec![(from, false)];
    let mut i = 0;
    while let Some(&(field, greater)) = paths.get(i) {
        i += 1;
        for test in tests {
            let next = if test.field == field {
                test.other.as_str()
            } else if test.op == ColumnOp::Equals && test.other == field {
                test.field.as_str()
            } else {
                continue;
            };
            let greater = greater || test.op == ColumnOp::Above;
            if next == to && (!strict || greater) {
                return true;
            }
            if !paths.contains(&(next, greater)) {
                paths.push((next, greater));
            }
        }
    }
    false
}

impl ColumnOp {
    // For a monotone comparison both extreme assignments must agree.
    // Equality is certain only for two identical singleton intervals.
    pub(super) fn outcome(self, left: IntegerBounds, right: IntegerBounds) -> Option<bool> {
        if self == ColumnOp::Equals {
            return if left.max < right.min || right.max < left.min {
                Some(false)
            } else if left.min == left.max && right.min == right.max {
                Some(true)
            } else {
                None
            };
        }
        let all = self.matches(left.min, right.max);
        (all == self.matches(left.max, right.min)).then_some(all)
    }
}

pub(super) enum Uncovered<'a> {
    Filter(&'static str, &'a str),
    Comparison(&'a ColumnTest),
}

impl RowRequirement {
    pub(super) fn unrestricted(&self) -> bool {
        self.equals.is_empty()
            && self.equals_int.is_empty()
            && self.above.is_empty()
            && self.compare_int.is_empty()
            && self.at_least.iter().all(|c| c.value == i64::MIN)
    }

    pub(super) fn floor(&self, field: &str) -> i64 {
        // Above MAX is rejected on every row predicate, also after binding.
        if let Some(n) = value(&self.above, field) {
            return n + 1;
        }
        value(&self.at_least, field)
            .or_else(|| value(&self.equals_int, field))
            .copied()
            .unwrap_or(i64::MIN)
    }

    pub(super) fn ceiling(&self, field: &str) -> i64 {
        value(&self.equals_int, field).copied().unwrap_or(i64::MAX)
    }

    pub(super) fn excludes_hit(&self, field: &str, hit: IntegerBounds) -> Option<&'static str> {
        if value(&self.equals_int, field).is_some_and(|n| !hit.contains(*n)) {
            Some("jsonl.equals")
        } else if value(&self.above, field).is_some_and(|n| *n >= hit.max) {
            Some("jsonl.above")
        } else if value(&self.at_least, field).is_some_and(|n| *n > hit.max) {
            Some("jsonl.at_least")
        } else {
            None
        }
    }

    // Each field is on the left at most once per predicate. Follow
    // that chain to its bound, counting strict integer steps. A cycle
    // of ties has no constant and needs at most one pass per edge.
    fn implied_bounds<'a>(&'a self, mut field: &'a str) -> Option<IntegerBounds> {
        let mut gap = 0;
        let mut equal = true;
        for _ in &self.compare_int {
            let Ok(i) = self
                .compare_int
                .binary_search_by(|c| c.field.as_str().cmp(field))
            else {
                break;
            };
            let step = &self.compare_int[i];
            gap += i64::from(step.op == ColumnOp::Above);
            equal &= step.op == ColumnOp::Equals;
            field = &step.other;
        }
        // A lower bound travels through every step. Only a chain of
        // equalities carries the upper bound back to the original field.
        Some(IntegerBounds {
            min: self.floor(field).checked_add(gap)?,
            max: if equal { self.ceiling(field) } else { i64::MAX },
        })
    }

    fn implies_pair(&self, need: &ColumnTest) -> bool {
        !self.compare_int.is_empty()
            && reaches(
                &self.compare_int,
                &need.field,
                &need.other,
                need.op == ColumnOp::Above,
            )
            && (need.op != ColumnOp::Equals
                || reaches(&self.compare_int, &need.other, &need.field, false))
    }

    // The downstream conjunction must imply every upstream predicate.
    // A named aggregate selects a single text key before counting matches.
    // An indicator's misses contribute to its denominator. No group
    // condition (count_if, indicator or minimum) can narrow these rows.
    pub(super) fn uncovered(
        &self,
        downstream: &Self,
        key: Option<(&str, &str)>,
        limits: &[Condition<IntegerBounds>],
    ) -> Option<Uncovered<'_>> {
        for c in &self.equals {
            if value(&downstream.equals, &c.field) != Some(&c.value)
                && key != Some((&c.field, &c.value))
            {
                return Some(Uncovered::Filter("equals", &c.field));
            }
        }
        // Use the same bound for a constant threshold and for either
        // operand of a column comparison. Never infer a limit from a sample.
        let bounds = |name: &str| {
            limits
                .iter()
                .find(|b| b.field == name)
                .map(|b| b.value)
                .or_else(|| downstream.implied_bounds(name))
        };
        for (name, op, terms) in [
            ("equals", ColumnOp::Equals, &self.equals_int),
            ("at_least", ColumnOp::AtLeast, &self.at_least),
            ("above", ColumnOp::Above, &self.above),
        ] {
            for c in terms {
                if !bounds(&c.field)
                    .is_some_and(|b| op.matches(b.min, c.value) && op.matches(b.max, c.value))
                {
                    return Some(Uncovered::Filter(name, &c.field));
                }
            }
        }
        self.compare_int
            .iter()
            .find(|c| {
                !downstream.implies_pair(c)
                    && bounds(&c.field)
                        .zip(bounds(&c.other))
                        .and_then(|(left, right)| c.op.outcome(left, right))
                        != Some(true)
            })
            .map(Uncovered::Comparison)
    }

    fn covers(
        &self,
        downstream: &Self,
        key: Option<(&str, &str)>,
        ranges: &[InputRange],
        needed: impl std::fmt::Display,
    ) -> Result<()> {
        match self.uncovered(downstream, key, &[]) {
            None => Ok(()),
            Some(_) if !ranges.is_empty() && self.covered_with_ranges(downstream, key, ranges) => {
                Ok(())
            }
            Some(Uncovered::Filter(op, field)) => {
                bail!("upstream jsonl.{op} on .{field} may discard {needed}")
            }
            Some(Uncovered::Comparison(c)) => bail!(
                "upstream comparison of .{} and .{} may discard {needed}",
                c.field,
                c.other
            ),
        }
    }
}

impl Columns {
    // Use exactly the same prior population for upstream coverage and
    // conditional counts. The current period equality must be replaced.
    pub(super) fn prior_rows(&self) -> Result<Option<RowRequirement>> {
        let Some((name, prior)) = self.prior() else {
            return Ok(None);
        };
        let mut rows = (*self.filters.row).clone();
        match prior {
            PriorValue::Int(n) => {
                rows.equals_int
                    .iter_mut()
                    .find(|c| c.field == name)
                    .context("missing current integer equality")?
                    .value = *n;
            }
            PriorValue::Text(s) => {
                rows.equals
                    .iter_mut()
                    .find(|c| c.field == name)
                    .context("missing current text equality")?
                    .value
                    .clone_from(s);
            }
        }
        Ok(Some(rows))
    }

    // A partial always describes at least one observation. Do not turn a
    // filter or presence test outside that domain into an empty decision.
    pub(super) fn check_partial_count(&self) -> Result<()> {
        let Some(name) = self.aggregate.partial_count() else {
            return Ok(());
        };
        let domain = 1..=i64::from(u32::MAX);
        let compatible = |row: &RowRequirement| {
            value(&row.equals_int, name).is_none_or(|n| domain.contains(n))
                && row.floor(name) <= *domain.end()
        };
        ensure!(
            compatible(&self.filters.row)
                && self.filters.required_rows().iter().all(compatible)
                && self.filters.required_ranges().iter().all(|r| {
                    let bounds = r.bounds.constants();
                    r.field != name
                        || (bounds.max >= *domain.start() && bounds.min <= *domain.end())
                }),
            "input condition conflicts with totals count .{name} (1..{})",
            u32::MAX
        );
        Ok(())
    }
}

impl Local {
    fn consumer(&self) -> (&Predicates, Option<(&str, &str)>) {
        match self {
            Self::Rows(rows) => (&rows.filters, None),
            Self::Report(Plan {
                query: Query::Records(cols),
                ..
            }) => (&cols.filters, cols.named_key()),
            _ => unreachable!("a selection can only feed a typed JSONL script"),
        }
    }

    pub(super) fn check_identity(&self, upstream: &[Selected]) -> Result<()> {
        ensure!(
            self.consumer().0.inventory_sha256().is_none(),
            "upstream filtering may hide rows from downstream inventory, preserve all input rows"
        );
        // Uniqueness runs before downstream filters. Moving the same check
        // before upstream filtering protects even duplicates outside the query.
        let required = self.consumer().0.identity();
        ensure!(
            required.is_empty()
                || (required.len() == upstream.len() && required.iter().all(|c| upstream.contains(c))),
            "upstream filtering may hide duplicates from downstream jsonl.require_unique, check the same identity before filtering"
        );
        Ok(())
    }

    pub(super) fn check_matches(
        &self,
        upstream: &RowRequirement,
        ranges: &[InputRange],
    ) -> Result<()> {
        let (filters, key) = self.consumer();
        // A row dropped upstream could be the only out-of-range row.
        // Check every original value against equal or tighter bounds.
        if let Self::Report(Plan {
            query: Query::Records(cols),
            ..
        }) = self
        {
            // An upstream selection must keep both populations, even
            // when the current key set happens to match the remaining keys.
            if let Some(rows) = cols.prior_rows()? {
                if filters.pair_before_filter() {
                    // Any row in either period can be the only counterpart
                    // of a matching row or expose a duplicate identity.
                    let (field, _) = cols.prior().expect("prior rows have a period");
                    for side in [&*filters.row, &rows] {
                        let period = RowRequirement {
                            equals: side
                                .equals
                                .iter()
                                .filter(|c| c.field == field)
                                .cloned()
                                .collect(),
                            equals_int: side
                                .equals_int
                                .iter()
                                .filter(|c| c.field == field)
                                .cloned()
                                .collect(),
                            ..Default::default()
                        };
                        upstream.covers(
                            &period,
                            None,
                            ranges,
                            "jsonl.require_pairs before filtering",
                        )?;
                    }
                } else {
                    upstream.covers(&rows, key, ranges, "same_metric comparison rows")?;
                }
            }
            let counts = cols.aggregate.partial_count().map(|n| ("totals count", n));
            let bases = cols
                .per_group
                .iter()
                .filter_map(GroupThreshold::denominator_field)
                .map(|n| ("per_group denominator", n));
            for (role, name) in counts.into_iter().chain(bases) {
                ensure!(
                    ranges.iter().any(|r| {
                        let bounds = r.bounds.constants();
                        r.field == name && bounds.min >= 1 && bounds.max <= i64::from(u32::MAX)
                    }),
                    "upstream filtering may hide an invalid {role} on .{name}, check jsonl.require_range(.{name}, 1, {}) before filtering", u32::MAX
                );
            }
        }
        for need in filters.required_ranges() {
            ensure!(
                !need.complete,
                "upstream filtering may drop required .{} values or hide duplicates, check the complete interval before filtering",
                need.field
            );
            // A different column could be less restrictive on a discarded
            // row. Only identical selectors prove a required column bound.
            let covered = ranges.iter().any(|r| {
                r.field == need.field
                    && match &need.bounds.min {
                        InputBound::Integer(n) => r.bounds.constants().min >= *n,
                        bound => &r.bounds.min == bound,
                    }
                    && match &need.bounds.max {
                        InputBound::Integer(n) => r.bounds.constants().max <= *n,
                        bound => &r.bounds.max == bound,
                    }
            });
            ensure!(
                covered,
                "upstream filtering may hide a violation of jsonl.require_range on .{}, check the same or tighter bounds before filtering",
                need.field
            );
        }
        upstream.covers(&filters.row, key, ranges, "downstream matches")?;
        // Each required row is independent of the main query and of the
        // other requirements. It must survive even if it cannot be counted.
        for (i, row) in filters.required_rows().iter().enumerate() {
            upstream.covers(
                row,
                None,
                ranges,
                format_args!("downstream jsonl.require_row #{}", i + 1),
            )?;
        }
        Ok(())
    }
}
