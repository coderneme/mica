//! Check fixed group bounds and the references supplied by each group's
//! rows or the corresponding key in a complete reference report.
use super::*;

// Smallest integer change satisfying a score cutoff. Check the input
// limit by cross multiplication first, so the product below fits in i64
// (at most MAX_ROWS * u32::MAX), even for a wide rate numerator.
fn count_delta(min: GroupBound<MeanBound>, scale: u32, score: &str) -> Result<i64> {
    ensure!(
        min.matches_mean(i64::from(MAX_ROWS), scale),
        "count change required by {score} cannot exceed {MAX_ROWS} input rows"
    );
    let (n, d) = min.value().parts();
    let product = n * i64::from(scale);
    let divisor = i64::from(d);
    let round_up = product % divisor != 0 || matches!(min, GroupBound::Above(_));
    Ok(product / divisor + i64::from(round_up))
}

// A hit can constrain a repeated observation within one group. Pairing
// instead shares the object identity across two distinct periods.
#[derive(Clone, Copy)]
enum ValueScope<'a> {
    Group(Option<&'a CountIf>),
    Both(&'a str, Option<&'a CountIf>),
    Pair(&'a str),
}

/// A resolved slot in the group's checked array of at most three bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RankSource {
    // The reference in changes(...) always occupies the first slot.
    Changes,
    Excess(u8),
    Headroom(u8),
    GrowthRate(u8),
}

impl RankSource {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Changes => 0,
            Self::Excess(index) | Self::Headroom(index) | Self::GrowthRate(index) => {
                usize::from(index)
            }
        }
    }
}

/// The one equality value selecting the comparison rows in the same input.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PriorValue {
    Int(i64),
    Text(String),
}

/// Compare with one named reference. A bare name keeps the original
/// inclusive lower-bound format. An upper bound always names its operator.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceBound {
    /// Keep either direction, excluding equality.
    Different(Box<str>),
    Above(Box<str>),
    Below(Box<str>),
    AtMost(Box<str>),
    #[serde(untagged)]
    AtLeast(Box<str>),
}

impl ReferenceBound {
    fn new(op: &str, field: Box<str>) -> Self {
        match op {
            "changes" => Self::Different(field),
            "jsonl.at_least" => Self::AtLeast(field),
            "jsonl.above" => Self::Above(field),
            "jsonl.at_most" => Self::AtMost(field),
            "jsonl.below" => Self::Below(field),
            _ => unreachable!("checked group comparison"),
        }
    }

    pub fn is_upper(&self) -> bool {
        matches!(self, Self::AtMost(_) | Self::Below(_))
    }

    pub(crate) fn accepts(&self, cmp: Ordering) -> bool {
        match self {
            Self::Different(_) => cmp.is_ne(),
            Self::Above(_) => cmp.is_gt(),
            Self::AtLeast(_) => cmp.is_ge(),
            Self::Below(_) => cmp.is_lt(),
            Self::AtMost(_) => cmp.is_le(),
        }
    }
}

/// Compare a finished measure with a reference shared by all matching
/// rows of its group. The column names are fixed when checking the script.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GroupThreshold {
    pub measure: GroupField,
    /// Column, numerator, `$name` of a report, or the equality field for `prior`.
    pub bound: ReferenceBound,
    /// Only a mean can use a reference denominator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denominator: Option<InputBound>,
    /// Set only for a bound report argument.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<GroupReference>,
    /// The comparison group uses this value instead of the current equality.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prior: Option<Box<PriorValue>>,
}

impl GroupThreshold {
    pub fn field(&self) -> &str {
        use ReferenceBound::*;
        match &self.bound {
            Different(name) | Above(name) | AtLeast(name) | Below(name) | AtMost(name) => name,
        }
    }

    pub(crate) fn denominator_field(&self) -> Option<&str> {
        match &self.denominator {
            Some(InputBound::Field { field }) => Some(field),
            _ => None,
        }
    }

    pub(crate) fn matches(&self, actual: (i64, u32), reference: MeanBound) -> bool {
        self.bound
            .accepts(compare_ratios(actual, reference.parts()))
    }

    pub(crate) fn check_growth_base(&self, value: MeanBound) -> Result<()> {
        ensure!(
            value.parts().0 > 0,
            "growth_rate({}) needs a positive per_group reference",
            self.measure.name()
        );
        Ok(())
    }
}

fn check_interval(
    name: &str,
    min: GroupBound<MeanBound>,
    max: GroupUpperBound<MeanBound>,
) -> Result<()> {
    let cmp = compare_ratios(min.value().parts(), max.value().parts());
    ensure!(
        cmp.is_lt() || (min.accepts(cmp) && max.accepts(cmp)),
        "no value satisfies both bounds on {name}"
    );
    Ok(())
}

impl BoundTarget {
    fn check_fraction(self, value: MeanBound) -> Result<()> {
        let (n, d) = value.parts();
        ensure!(
            (0..=i64::from(d)).contains(&n),
            "{} must be between 0 and 1",
            self.name()
        );
        Ok(())
    }
}

impl ComparisonBounds {
    pub(super) fn integer_maximum(
        &mut self,
        field: GroupField,
    ) -> &mut Option<GroupUpperBound<i64>> {
        match field {
            GroupField::Count => &mut self.max_count,
            GroupField::Sum => &mut self.max_sum,
            GroupField::Max => &mut self.max_peak,
            GroupField::Mean => unreachable!("the mean has an exact rational bound"),
        }
    }
}

impl IntegerBounds<MeanBound> {
    // At most 2,048 groups with i64 sums and u32 counts. Both products
    // fit i128 even when a combined sum or count exceeds one group's type.
    pub(crate) fn contains_mean(self, sum: i128, count: i64) -> bool {
        let compare = |bound: MeanBound| {
            let (n, d) = bound.parts();
            (sum * i128::from(d)).cmp(&(i128::from(n) * i128::from(count)))
        };
        count > 0 && !compare(self.min).is_lt() && !compare(self.max).is_gt()
    }
}

/// One inclusive check on the delivered list or its selected entries.
/// A share uses the corresponding total over all matching current groups.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TopRange {
    Count(IntegerBounds),
    Sum(IntegerBounds),
    /// The sum of the entries' totals divided by their combined count.
    Mean(IntegerBounds<MeanBound>),
    CountShare(IntegerBounds<MeanBound>),
    SumShare(IntegerBounds<MeanBound>),
}

// Each measure occurs at most once. Integer checks are already in the
// format needed by a resumed reviewer, so they need no second wire copy.
pub(super) fn selected_ranges<S: serde::Serializer>(
    ranges: &[TopRange],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut fields = serializer.serialize_map(Some(ranges.len()))?;
    for range in ranges {
        match range {
            TopRange::Count(b) => fields.serialize_entry("count", b)?,
            TopRange::Sum(b) => fields.serialize_entry("sum", b)?,
            TopRange::Mean(b) => fields.serialize_entry("mean", b)?,
            TopRange::CountShare(b) => fields.serialize_entry("count_share", b)?,
            TopRange::SumShare(b) => fields.serialize_entry("sum_share", b)?,
        }
    }
    fields.end()
}

impl TopRange {
    // A zero upper bound forces the list to be empty. A positive share
    // can also round down to zero, checked later with the actual total.
    pub(super) fn check_count(scope: ListScope, ranges: &[Self]) -> Result<()> {
        if ranges.iter().any(|r| matches!(r, Self::Mean(_))) {
            ensure!(
                !ranges.iter().any(|r| match r {
                    Self::Count(b) => b.max == 0,
                    Self::CountShare(b) => b.max.parts().0 == 0,
                    _ => false,
                }),
                "{}(.mean) needs a positive combined count",
                scope.name()
            );
        }
        Ok(())
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Count(_) => "top(.count)",
            Self::Sum(_) => "top(.sum)",
            Self::Mean(_) => "top(.mean)",
            Self::CountShare(_) => "share(top(.count))",
            Self::SumShare(_) => "share(top(.sum))",
        }
    }

    fn label(self, scope: ListScope) -> &'static str {
        if scope == ListScope::Top {
            return self.name();
        }
        match self {
            Self::Count(_) => "selected(.count)",
            Self::Sum(_) => "selected(.sum)",
            Self::Mean(_) => "selected(.mean)",
            Self::CountShare(_) => "share(selected(.count))",
            Self::SumShare(_) => "share(selected(.sum))",
        }
    }

    pub(super) fn validate(self, index: ListIndex, params: Option<&Parameters>) -> Result<()> {
        let name = self.label(index.scope);
        match self {
            Self::Count(bounds) | Self::Sum(bounds) => {
                // RangeTarget already compared fixed integer endpoints.
                ensure!(
                    !matches!(self, Self::Count(_)) || (bounds.min >= 0 && bounds.max >= 0),
                    "{name} needs nonnegative bounds"
                );
                if params.is_none() {
                    bounds.validate(name, false)?;
                }
            }
            Self::CountShare(bounds) | Self::SumShare(bounds) | Self::Mean(bounds) => {
                let mean = matches!(self, Self::Mean(_));
                let (lo, hi) = if mean {
                    (
                        BoundTarget::ListMeanMin(index),
                        BoundTarget::ListMeanMax(index),
                    )
                } else {
                    (
                        BoundTarget::ListShareMin(index),
                        BoundTarget::ListShareMax(index),
                    )
                };
                let fixed = |target| !params.is_some_and(|p| p.dynamic_bound(target));
                let (known_min, known_max) = (fixed(lo), fixed(hi));
                if known_min && !mean {
                    lo.check_fraction(bounds.min)?;
                }
                if known_max && !mean {
                    hi.check_fraction(bounds.max)?;
                }
                if known_min && known_max {
                    check_interval(
                        name,
                        GroupBound::AtLeast(bounds.min),
                        GroupUpperBound::AtMost(bounds.max),
                    )?;
                }
            }
        }
        Ok(())
    }
}

impl Columns {
    pub(crate) fn bounds(&self) -> &ComparisonBounds {
        static EMPTY: ComparisonBounds = ComparisonBounds {
            min_prior_count: None,
            min_growth_rate: None,
            min_excess: None,
            min_headroom: None,
            min_count_share: None,
            min_sum_share: None,
            max_count_share: None,
            max_sum_share: None,
            max_count: None,
            max_sum: None,
            max_peak: None,
            max_mean: None,
            require_groups: None,
            group_keys_sha256: None,
            change_keys_sha256: None,
            require_top: Vec::new(),
            require_selected: Vec::new(),
        };
        self.comparison.as_deref().unwrap_or(&EMPTY)
    }

    // Validate each endpoint independently at compile time. An unbound
    // parameter temporarily holds 1, so only compare endpoints after binding.
    pub(super) fn check_group_limits(&self, bounds: IntegerBounds) -> Result<()> {
        ensure!(
            [bounds.min, bounds.max]
                .into_iter()
                .all(|v| (0..=GROUP_LIMIT as i64).contains(&v)),
            "jsonl.require_range on .groups needs bounds from 0 to {GROUP_LIMIT}"
        );
        ensure!(
            self.named_key().is_none() || bounds.min <= 1,
            "a named key can supply at most one group"
        );
        Ok(())
    }

    pub(super) fn require_list_range(
        &mut self,
        scope: ListScope,
        field: Arg<'_>,
        share: bool,
        [min, max]: [Arg<'_>; 2],
        first: usize,
        params: &mut Parameters,
    ) -> Result<()> {
        let n = field.line;
        let name = scope.name();
        if scope == ListScope::Selected {
            params.selected_at.get_or_insert(n);
        }
        if let Aggregate::Group { measures, .. } = &self.aggregate {
            ensure!(
                measures.rank_by().change_field().is_none(),
                "line {n}: {name} needs one ranking, changes returns increases and decreases"
            );
            ensure!(
                measures.rank_by() != GroupOrder::Separate,
                "line {n}: {name} needs one ranking, use merged(max_groups) to count each key once"
            );
        }
        ensure!(
            !share || self.named_key().is_none(),
            "line {n}: share needs all matching keys, use count_by or sum_by"
        );
        let measure = match (field.text, &self.aggregate) {
            (".count", Aggregate::Count { .. } | Aggregate::Group { .. }) => GroupField::Count,
            (".sum", Aggregate::Sum { .. } | Aggregate::Group { .. }) => GroupField::Sum,
            (".mean", Aggregate::Group { measures, .. }) => {
                ensure!(!share, "line {n}, argument {first}: share needs a count or sum, use {name}(.mean) for a combined mean");
                ensure!(!matches!(measures, Measures::Column { count_if: Some(_), .. }),
                    "line {n}, argument {first}: {MEAN_WITH_COUNT_IF}");
                GroupField::Mean
            }
            _ => bail!("line {n}, argument {first}: {name} needs a computed .count or .sum, or .mean from group_by"),
        };
        let ranges = scope.ranges_mut(self.comparison.get_or_insert_default());
        let index = ListIndex {
            scope,
            at: ranges.len(),
        };
        let count = measure == GroupField::Count;
        let range = if measure == GroupField::Mean {
            TopRange::Mean(IntegerBounds {
                min: MeanBound::parse(min, first + 1, BoundTarget::ListMeanMin(index), params)?,
                max: MeanBound::parse(max, first + 2, BoundTarget::ListMeanMax(index), params)?,
            })
        } else if share {
            let bounds = IntegerBounds {
                min: MeanBound::parse(min, first + 1, BoundTarget::ListShareMin(index), params)?,
                max: MeanBound::parse(max, first + 2, BoundTarget::ListShareMax(index), params)?,
            };
            if count {
                TopRange::CountShare(bounds)
            } else {
                TopRange::SumShare(bounds)
            }
        } else {
            let bounds = RangeTarget::List(index)
                .parse(
                    if count { "count" } else { "sum" },
                    [min, max],
                    first + 1,
                    None,
                    false,
                    params,
                )?
                .constants();
            if count {
                TopRange::Count(bounds)
            } else {
                TopRange::Sum(bounds)
            }
        };
        ensure!(
            !ranges
                .iter()
                .any(|r| std::mem::discriminant(r) == std::mem::discriminant(&range)),
            "line {n}: duplicate jsonl.require_range on {}",
            range.label(scope)
        );
        range
            .validate(index, Some(params))
            .map_err(|e| anyhow::anyhow!("line {n}: {e}"))?;
        ranges.push(range);
        TopRange::check_count(scope, ranges).map_err(|e| anyhow::anyhow!("line {n}: {e}"))?;
        if share
            || measure == GroupField::Mean
            || matches!(range, TopRange::Count(b) | TopRange::Sum(b) if b.min > 0)
        {
            // A row filter can rule out every hit of an indicator or count_if.
            self.check_measures(Some(params))
                .map_err(|e| anyhow::anyhow!("line {n}: {e}"))?;
        }
        Ok(())
    }

    pub(super) fn check_share_bounds(&self, params: Option<&Parameters>) -> Result<()> {
        use BoundTarget::{CountShare, MaxCountShare, MaxSumShare, SumShare};
        let bounds = self.bounds();
        let fixed = |target| !params.is_some_and(|p| p.dynamic_bound(target));
        for (low, high, min, max) in [
            (
                CountShare,
                MaxCountShare,
                bounds.min_count_share,
                bounds.max_count_share,
            ),
            (
                SumShare,
                MaxSumShare,
                bounds.min_sum_share,
                bounds.max_sum_share,
            ),
        ] {
            let min = min.filter(|_| fixed(low));
            if let Some(bound) = min {
                low.check_fraction(bound.value())?;
                ensure!(bound.matches_mean(1, 1), "{} cannot exceed 1", low.name());
            }
            if let Some(bound) = max.filter(|_| fixed(high)) {
                high.check_fraction(bound.value())?;
                ensure!(
                    bound.matches_mean(0, 1),
                    "{} cannot be below 0",
                    high.name()
                );
                // Without a conditional count each group has at least one observation.
                ensure!(
                    high != MaxCountShare
                        || bound.value().parts().0 != 0
                        || self.aggregate.count_if().is_some(),
                    "share(.count) cannot be zero without count_if"
                );
                if let Some(min) = min {
                    check_interval(high.name(), min, bound)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn set_maximum(
        &mut self,
        field: GroupField,
        strict: bool,
        value: Arg<'_>,
        position: usize,
        params: &mut Parameters,
    ) -> Result<()> {
        let line = value.line;
        let bounds = self.comparison.get_or_insert_default();
        let duplicate = || {
            format!(
                "line {line}: duplicate group upper bound for {}",
                field.name()
            )
        };
        if field == GroupField::Mean {
            ensure!(bounds.max_mean.is_none(), duplicate());
            let top = MeanBound::parse(value, position, BoundTarget::MaxMean, params)?;
            bounds.max_mean = Some(GroupUpperBound::new(strict, top));
        } else {
            let slot = bounds.integer_maximum(field);
            ensure!(slot.is_none(), duplicate());
            let raw = params.operand(value.text, line, position, || Slot::Maximum(field))?;
            *slot = Some(GroupUpperBound::new(
                strict,
                upper_bound(raw, line, position)?,
            ));
        }
        Ok(())
    }

    // A parameter placeholder is not a bound. Check each fixed endpoint
    // now, and compare both again after all arguments have been bound.
    pub(super) fn check_maxima(&self, params: Option<&Parameters>) -> Result<()> {
        let bounds = self.bounds();
        let (min_sum, min_mean, min_peak) = match &self.aggregate {
            Aggregate::Count { .. } => (None, None, None),
            Aggregate::Sum { filter, .. } => (filter.min_total, None, None),
            Aggregate::Max { min_peak, .. } => (None, None, *min_peak),
            Aggregate::Group {
                min_sum, min_mean, ..
            } => (*min_sum, *min_mean, None),
        };
        for (field, lower, upper, floor) in [
            (
                GroupField::Count,
                self.aggregate.minimum_count(),
                bounds.max_count,
                i64::from(self.aggregate.count_if().is_none()),
            ),
            (GroupField::Sum, min_sum, bounds.max_sum, i64::MIN),
            (GroupField::Max, min_peak, bounds.max_peak, i64::MIN),
        ] {
            let Some(max) = upper.filter(|_| !params.is_some_and(|p| p.dynamic_upper(field)))
            else {
                continue;
            };
            ensure!(
                max.matches(floor),
                "{} cannot be below {floor}",
                field.name()
            );
            if let Some(min) = lower.filter(|_| !params.is_some_and(|p| p.dynamic_minimum(field))) {
                // A strict lower bound at i64::MAX was already rejected.
                let first = min.value() + i64::from(matches!(min, GroupBound::Above(_)));
                ensure!(
                    max.matches(first),
                    "no integer satisfies both bounds on {}",
                    field.name()
                );
            }
        }
        let fixed = |target| !params.is_some_and(|p| p.dynamic_bound(target));
        if let Some(max) = bounds.max_mean.filter(|_| fixed(BoundTarget::MaxMean)) {
            ensure!(
                max.matches_mean(i64::MIN, 1),
                ".mean cannot be below the signed 64-bit minimum"
            );
            if let Some(min) = min_mean.filter(|_| fixed(BoundTarget::Mean)) {
                check_interval(".mean", min, max)?;
            }
        }
        Ok(())
    }

    pub(super) fn set_prior_count(
        &mut self,
        strict: bool,
        raw: &str,
        line: usize,
        position: usize,
    ) -> Result<()> {
        let value = lower_bound(raw, line, position)?;
        let minimum = GroupBound::new(strict, value);
        ensure!(value >= 0 && minimum.matches(i64::from(MAX_ROWS)),
            "line {line}, argument {position}: .prior_count needs a nonnegative lower bound reachable within {MAX_ROWS} rows");
        self.comparison.get_or_insert_default().min_prior_count = Some(minimum);
        Ok(())
    }

    // A threshold column (including a ratio denominator) is not a count
    // of past observations. Multiple measures can share one population.
    pub(super) fn check_prior_source(&self) -> Result<()> {
        let mut sources = self
            .per_group
            .iter()
            .filter(|t| t.prior.is_some() || t.field().starts_with('$'));
        let first = sources.next().context(
            "needs same_metric on a prior period or a complete reference report with counts",
        )?;
        ensure!(
            sources.all(|t| t.field() == first.field()),
            "ambiguous prior count, use one prior period or one reference report"
        );
        ensure!(
            first.prior.is_none() || !matches!(self.aggregate, Aggregate::Sum { .. }),
            "use group_by to retain the prior count when comparing sums in one input"
        );
        ensure!(
            !matches!(self.aggregate, Aggregate::Max { .. }),
            "max_by does not supply .prior_count"
        );
        Ok(())
    }

    // A repeated hit needs at least one identity component that can vary
    // within the group. An equality in count_if or indicator fixes a column
    // only for that measure's hits, never for the other rows in the group.
    pub(super) fn check_repetition(
        &self,
        measure: &str,
        minimum: GroupBound<i64>,
        hit: Option<&CountIf>,
    ) -> Result<()> {
        self.check_capacity(measure, minimum, ValueScope::Group(hit))
    }

    fn check_capacity(
        &self,
        measure: &str,
        minimum: GroupBound<i64>,
        scope: ValueScope<'_>,
    ) -> Result<()> {
        if minimum.matches(1) {
            return Ok(());
        }
        // A pair ID can recur in the other period. Only input-wide
        // identities and complete intervals constrain the combined sample.
        let paired = if matches!(scope, ValueScope::Group(_)) {
            self.filters.pair_identity()
        } else {
            &[]
        };
        for (op, identity) in [
            ("jsonl.require_unique", self.filters.identity()),
            ("jsonl.require_pairs", paired),
        ] {
            if identity.is_empty() {
                continue;
            }
            // The product is an upper bound even if columns are correlated.
            // Stop as soon as this check cannot exclude the requested count.
            let mut possible = 1i64;
            for (i, column) in identity.iter().enumerate() {
                // Given the preceding columns, an alias contributes no
                // further choices to the composite identity.
                let choices = self.value_limit(&column.field, scope, &identity[..i]);
                possible = possible.saturating_mul(choices);
                if minimum.matches(possible) {
                    break;
                }
            }
            if !minimum.matches(possible) {
                let fields: Vec<_> = identity.iter().map(|c| c.field.as_ref()).collect();
                let fields = fields.join(", .");
                if possible == 1 {
                    bail!("{measure} cannot exceed 1 per group: the group key and equalities fix {op} identity .{fields}");
                }
                bail!("{measure} cannot exceed {possible} per group: check the ranges on {op} identity .{fields}");
            }
        }
        for range in self.filters.required_ranges().iter().filter(|r| r.complete) {
            let possible = self.value_limit(&range.field, scope, &[]);
            ensure!(
                minimum.matches(possible),
                "{measure} cannot exceed {possible} per group: jsonl.require_range with complete allows each .{} only once",
                range.field
            );
        }
        Ok(())
    }

    // Both periods share one scan limit. This is a feasibility check on
    // the rule, independent of how many samples the actual input contains.
    pub(super) fn check_sample_sizes(&self, params: Option<&Parameters>) -> Result<()> {
        let Some((period, _)) = self.prior() else {
            return Ok(()); // A separate report has its own input budget.
        };
        // Even without a minimum on .prior_count each period must have
        // a matching row. Its conditional count may still be zero.
        let prior = self
            .bounds()
            .min_prior_count
            .unwrap_or(GroupBound::AtLeast(0));
        let conditional = self.aggregate.count_if();
        let smallest = i64::from(conditional.is_none());
        let floor = |bound: GroupBound<i64>| {
            bound.value() + i64::from(matches!(bound, GroupBound::Above(_)))
        };
        let mut previous = floor(prior).max(smallest);
        let mut current = self
            .aggregate
            .minimum_count()
            .map_or(smallest, floor)
            .max(smallest);
        for (i, rule) in self.per_group.iter().enumerate() {
            if rule.measure == GroupField::Count && rule.prior.is_some() {
                // Only the ranked count uses these cutoffs. A sum ranked
                // alongside a count comparison has different units.
                if let Some(source) = self.rank_source.filter(|rank| rank.index() == i) {
                    let bound = |minimum: Option<GroupBound<MeanBound>>, target| {
                        minimum.filter(|_| !params.is_some_and(|p| p.dynamic_bound(target)))
                    };
                    let limits = self.bounds();
                    if matches!(source, RankSource::GrowthRate(_)) {
                        // Even count_if needs a positive growth denominator.
                        previous = previous.max(1);
                        if let Some(rate) = bound(limits.min_growth_rate, BoundTarget::GrowthRate) {
                            let change = count_delta(rate, previous as u32, ".growth_rate")?;
                            current = current.max(previous + change);
                        }
                    }
                    if let Some(min) = bound(limits.min_excess, BoundTarget::Excess) {
                        current = current.max(previous + count_delta(min, 1, ".excess")?);
                    }
                    if let Some(min) = bound(limits.min_headroom, BoundTarget::Headroom) {
                        previous = previous.max(current + count_delta(min, 1, ".headroom")?);
                    }
                }
                match rule.bound {
                    ReferenceBound::Different(_) => (),
                    ReferenceBound::Above(_) => current = current.max(previous + 1),
                    ReferenceBound::AtLeast(_) => current = current.max(previous),
                    ReferenceBound::Below(_) => previous = previous.max(current + 1),
                    ReferenceBound::AtMost(_) => previous = previous.max(current),
                }
            }
        }
        if let Some(test) = conditional.filter(|_| previous > 0) {
            let rows = self.prior_rows()?.context("missing prior rows")?;
            if let Some((name, op)) = self.excluded_on(&rows, test, None) {
                bail!(".prior_count cannot be positive, {op} and count_if disagree on .{name} in the prior period");
            }
        }
        if previous > current && self.paired_measure(GroupField::Count) {
            current = previous;
        }
        if let Some(test) = conditional.filter(|_| current > 0) {
            if let Some((name, op)) = self.excluded_on(&self.filters.row, test, None) {
                bail!(".count cannot be positive: {op} and count_if disagree on .{name}");
            }
        }
        // A comparison can raise either period's minimum even without
        // an explicit lower bound on that count.
        if self.aggregate.partial_count().is_none() {
            if previous > 1 {
                self.check_repetition(".prior_count", GroupBound::AtLeast(previous), conditional)?;
            }
            if current > 1 {
                self.check_repetition(".count", GroupBound::AtLeast(current), conditional)?;
            }
        }
        ensure!(
            self.bounds()
                .max_count
                .is_none_or(|max| max.matches(current)),
            "current count upper bound conflicts with the required prior count or change, need at least {current}"
        );
        let (past, now) = (previous.max(1), current.max(1));
        if !self.compares_union() && self.aggregate.partial_count().is_none() {
            // The same group must have observations in both periods. With
            // zero required hits, the one necessary row can be a miss.
            let hits = conditional.filter(|_| previous > 0 && current > 0);
            self.check_capacity(
                "prior and current samples together",
                GroupBound::AtLeast(past + now),
                ValueScope::Both(period, hits),
            )?;
        }
        let required = if self.filters.pair_identity().is_empty() {
            past + now
        } else {
            2 * past.max(now)
        };
        ensure!(required <= i64::from(MAX_ROWS),
            "prior and current counts require at least {required} rows in one input (max {MAX_ROWS})");
        Ok(())
    }

    pub(crate) fn prior(&self) -> Option<(&str, &PriorValue)> {
        self.per_group
            .iter()
            .find_map(|rule| rule.prior.as_deref().map(|prior| (rule.field(), prior)))
    }

    pub(super) fn check_pair_identity(&self) -> Result<()> {
        let identity = self.filters.pair_identity();
        if identity.is_empty() {
            return Ok(());
        }
        let (name, _) = self
            .prior()
            .context("jsonl.require_pairs needs same_metric(.field == value) on the same input")?;
        ensure!(
            !identity.iter().any(|c| c.field.as_ref() == name),
            "jsonl.require_pairs cannot include the period field .{name}"
        );
        let unique = self.filters.identity();
        ensure!(
            unique.is_empty() || unique.iter().any(|c| !self.fixed_in_pair(&c.field, name)),
            "jsonl.require_unique would reject every pair, include .{name} in the unique identity"
        );
        for rule in &self.per_group {
            if rule.prior.is_some() && !rule.bound.accepts(Ordering::Equal) {
                ensure!(
                    !self.paired_measure(rule.measure),
                    "jsonl.require_pairs: {} cannot differ from its prior value, check the pair identity, group key and shared filters",
                    rule.measure.name()
                );
            }
        }
        Ok(())
    }

    // Follow exact equalities in either direction. Only matched pairs
    // share row predicates. Input ranges hold even before filtering.
    fn fixed_in_pair(&self, name: &str, period: &str) -> bool {
        self.value_limit(name, ValueScope::Pair(period), self.filters.pair_identity()) == 1
    }

    fn value_limit(&self, name: &str, scope: ValueScope<'_>, known: &[Selected]) -> i64 {
        let (period, hit, matched) = match scope {
            ValueScope::Pair(period) => (Some(period), None, !self.filters.pair_before_filter()),
            ValueScope::Group(hit) => (None, hit, true),
            ValueScope::Both(period, hit) => (Some(period), hit, true),
        };
        let (group, _) = self.aggregate.fields();
        let row = &self.filters.row;
        let ranges = self.filters.required_ranges();
        let fixed = |field: &str| {
            group.kind(field).is_some()
                || known.iter().any(|c| c.field.as_ref() == field)
                || matches!(hit, Some(CountIf::Equals(c)) if c.field == field)
                || matches!(hit, Some(CountIf::EqualsInt(c)) if c.field == field)
                || (matched
                    && (coverage::value(&row.equals, field).is_some()
                        || coverage::value(&row.equals_int, field).is_some()))
        };
        // The current and prior predicates select different period values.
        if period == Some(name) {
            return 2;
        }
        let comparison = match hit {
            Some(CountIf::CompareInt(c)) if c.op == ColumnOp::Equals => Some(c),
            _ => None,
        };
        // Only follow exact aliases. Keep the common single-column case
        // allocation free, even when its value is range constrained.
        let mut seen = Vec::new();
        let mut choices = i64::MAX;
        let (mut low, mut high) = (i64::MIN, i64::MAX);
        let mut field = name;
        let mut i = 0;
        loop {
            if fixed(field) {
                return 1;
            }
            let mut tie = |left, right| {
                let other = if field == left {
                    right
                } else if field == right {
                    left
                } else {
                    return;
                };
                if Some(other) == period {
                    choices = 2;
                } else if other != name && !seen.contains(&other) {
                    seen.push(other);
                }
            };
            if matched {
                for test in &row.compare_int {
                    if test.op == ColumnOp::Equals {
                        tie(test.field.as_str(), test.other.as_str());
                    }
                }
            }
            if let Some(c) = comparison {
                tie(&c.field, &c.other);
            }
            for range in ranges {
                if range.field == field {
                    let b = range.bounds.constants();
                    low = low.max(b.min);
                    high = high.min(b.max);
                }
                if let InputBound::Field { field: other } = &range.bounds.min {
                    if range.bounds.min == range.bounds.max {
                        tie(&range.field, other);
                    }
                }
            }
            let Some(&next) = seen.get(i) else { break };
            field = next;
            i += 1;
        }
        // Let range validation diagnose inverted endpoints. Saturation
        // stays above every admissible count, including the full i64 domain.
        if low > high {
            return i64::MAX;
        }
        choices.min(high.saturating_sub(low).saturating_add(1))
    }

    // A pair has the same identity and full group key on both sides.
    // Pairing before the filters can still let just one observation through.
    fn paired_measure(&self, measure: GroupField) -> bool {
        let ids = self.filters.pair_identity();
        if ids.is_empty() {
            return false;
        }
        let Some((period, _)) = self.prior() else {
            return false;
        };
        let (group, value) = self.aggregate.fields();
        let paired =
            |name: &str| group.kind(name).is_some() || ids.iter().any(|c| c.field.as_ref() == name);
        let row = &self.filters.row;
        if self.filters.pair_before_filter()
            && (row
                .equals
                .iter()
                .any(|c| c.field != period && !paired(&c.field))
                || row
                    .equals_int
                    .iter()
                    .any(|c| c.field != period && !paired(&c.field))
                || row
                    .at_least
                    .iter()
                    .chain(&row.above)
                    .any(|c| !paired(&c.field))
                || row
                    .compare_int
                    .iter()
                    .any(|c| !paired(&c.field) || !paired(&c.other)))
        {
            return false;
        }

        let fixed = |name: &str| self.fixed_in_pair(name, period);
        let same_hit = |test: &CountIf| {
            fixed(test.field())
                && match test {
                    CountIf::CompareInt(c) => fixed(&c.other),
                    _ => true,
                }
        };
        if measure == GroupField::Count {
            return self.aggregate.count_if().is_none_or(same_hit);
        }
        match &self.aggregate {
            Aggregate::Group {
                measures: Measures::Indicator { indicator, .. },
                ..
            } => same_hit(indicator),
            _ => value.is_some_and(fixed),
        }
    }

    // Resolve the ranked measure first. Never use stand-in numerator or
    // denominator values to prove that a cutoff is impossible.
    pub(super) fn check_score_bounds(&self, params: Option<&Parameters>) -> Result<()> {
        let Some(source) = self.rank_source else {
            return Ok(());
        };
        let rule = &self.per_group[source.index()];
        let fixed = |target| !params.is_some_and(|p| p.dynamic_bound(target));
        let (target, minimum) = match source {
            RankSource::Changes => return Ok(()),
            RankSource::Headroom(_) => (BoundTarget::Headroom, &self.bounds().min_headroom),
            _ => (BoundTarget::Excess, &self.bounds().min_excess),
        };
        let difference = minimum.as_ref().filter(|_| fixed(target));
        if let Some(minimum) = difference {
            if rule.measure == GroupField::Mean
                && (matches!(
                    &self.aggregate,
                    Aggregate::Group {
                        measures: Measures::Indicator { .. },
                        ..
                    }
                ) || params.is_some_and(|p| p.partial_share == Some(true))
                    || self
                        .original_metric()
                        .is_some_and(|m| m.indicator.is_some()))
            {
                Self::validate_share(*minimum, None)
                    .map_err(|e| anyhow::anyhow!("{} of a share: {e}", target.name()))?;
                let (n, d) = minimum.value().parts();
                ensure!(
                    !matches!(source, RankSource::GrowthRate(_)) || n < i64::from(d),
                    ".excess cannot reach 1 for a share with a positive growth_rate reference"
                );
            }
        }
        if rule.prior.is_some() {
            let rate = self
                .bounds()
                .min_growth_rate
                .as_ref()
                .filter(|_| fixed(BoundTarget::GrowthRate));
            for (field, minimum) in [(target.name(), difference), (".growth_rate", rate)] {
                ensure!(
                    minimum.is_none_or(|bound| bound.matches_mean(0, 1))
                        || !self.paired_measure(rule.measure),
                    "jsonl.require_pairs: {field} of {} cannot be positive when the measure is fixed across periods",
                    rule.measure.name()
                );
            }
        }
        Ok(())
    }

    // One comparison population supplies every requested measure. Check
    // parameter values only after binding, never against placeholders.
    pub(super) fn check_prior(&self) -> Result<()> {
        let Some((name, prior)) = self.prior() else {
            return Ok(());
        };
        let row = &self.filters.row;
        let equal = match prior {
            PriorValue::Int(n) => row
                .equals_int
                .iter()
                .any(|c| c.field == name && c.value == *n),
            PriorValue::Text(s) => row.equals.iter().any(|c| c.field == name && c.value == *s),
        };
        ensure!(
            !equal,
            "same_metric needs distinct current and prior values for .{name}"
        );
        for rule in &self.per_group {
            if let Some(other) = rule.prior.as_deref() {
                ensure!(
                    other == prior,
                    "same_metric needs one prior value for .{name} across measures"
                );
            }
        }
        Ok(())
    }

    pub(super) fn resolve_rank(&mut self, line: usize, position: usize) -> Result<()> {
        let Aggregate::Group { measures, .. } = &self.aggregate else {
            bail!("expected a grouped measure")
        };
        let slot = |field: GroupField, op: &str, upper: bool| -> Result<u8> {
            let index = self
                .per_group
                .iter()
                .position(|rule| rule.measure == field && rule.bound.is_upper() == upper);
            let name = field.name();
            Ok(index.with_context(|| {
                let required = if upper { "below or at_most" } else { "above or at_least" };
                format!("line {line}, argument {position}: {op}({name}) needs {required} on {name} with per_group(...) or same_metric(...)")
            })? as u8)
        };
        self.rank_source = Some(match measures.rank_by() {
            GroupOrder::Excess(field) => RankSource::Excess(slot(field, "excess", false)?),
            GroupOrder::Headroom(field) => RankSource::Headroom(slot(field, "headroom", true)?),
            GroupOrder::GrowthRate(field) => {
                RankSource::GrowthRate(slot(field, "growth_rate", false)?)
            }
            _ => bail!("expected a ranking with a per-group reference"),
        });
        Ok(())
    }

    pub(crate) fn growth_index(&self) -> Option<usize> {
        match self.rank_source {
            Some(RankSource::GrowthRate(i)) => Some(usize::from(i)),
            _ => None,
        }
    }

    fn prior_equality(
        &self,
        expression: Arg<'_>,
        position: usize,
        lookup: Lookup<'_>,
        params: &mut Parameters,
    ) -> Result<(String, PriorValue)> {
        let row = &self.filters.row;
        let expected = "same_metric($prior) or same_metric(.field == value)";
        let test = Fields {
            filters: &self.filters,
            lookup,
        }
        .comparison(
            expression,
            position,
            "same_metric equality",
            expected,
            params,
            |op, _| Slot::Prior(self.per_group.len(), op.kind()),
        )?;
        let line = expression.line;
        let (field, prior, present) = match test {
            CountIf::EqualsInt(c) => {
                let found = row.equals_int.iter().any(|p| p.field == c.field);
                (c.field, PriorValue::Int(c.value), found)
            }
            CountIf::Equals(c) => {
                let found = row.equals.iter().any(|p| p.field == c.field);
                (c.field, PriorValue::Text(c.value), found)
            }
            _ => bail!("line {line}, argument {position}: expected {expected} with an integer or text value"),
        };
        ensure!(
            present,
            "line {line}, argument {position}: same_metric needs a current jsonl.equals on .{field} of the same type"
        );
        ensure!(
            self.aggregate.fields().0.kind(&field).is_none(),
            "line {line}, argument {position}: grouping by .{field} would separate the two same_metric values"
        );
        if let Some((name, _)) = self.prior() {
            ensure!(
                name == field,
                "line {line}, argument {position}: use the same comparison field .{name} across measures"
            );
        }
        Ok((field, prior))
    }

    pub(super) fn group_threshold(
        &self,
        measure: GroupField,
        op: &str,
        arg: Arg<'_>,
        position: usize,
        lookup: Lookup<'_>,
        params: &mut Parameters,
    ) -> Result<Option<GroupThreshold>> {
        let (arg, same_metric) = if let Some(bound) = arg.inside("per_group(", ')') {
            (bound, false)
        } else if let Some(report) = arg.inside("same_metric(", ')') {
            ensure!(
                self.aggregate.partial_count().is_none()
                    || (params.partial_share.is_some() && report.text.starts_with('$')),
                "line {}, argument {position}: same_metric requires original observations or checked partial receipts with a complete reference report",
                arg.line
            );
            if !report.text.starts_with('$') {
                let (field, prior) = self.prior_equality(report, position, lookup, params)?;
                return Ok(Some(GroupThreshold {
                    measure,
                    bound: ReferenceBound::new(op, field.into()),
                    denominator: None,
                    reference: None,
                    prior: Some(Box::new(prior)),
                }));
            }
            (report, true)
        } else {
            return Ok(None);
        };
        if arg.text.starts_with('$') {
            let name = params.operand(arg.text, arg.line, position, || {
                Slot::GroupReport(same_metric.then_some(measure))
            })?;
            return Ok(Some(GroupThreshold {
                measure,
                bound: ReferenceBound::new(op, name.into()),
                denominator: None,
                reference: None,
                prior: None,
            }));
        }
        // Only original observations and complete reports above supply
        // weights. A per-row ratio may use an arbitrary scale.
        if op == "changes" {
            ensure!(
                !matches!(&self.aggregate, Aggregate::Group { measures, .. }
                    if measures.rank_by() == GroupOrder::ChangesWithOverall(GroupField::Mean)),
                "line {}, argument {position}: overall mean needs observation counts from same_metric(...) or a complete report",
                arg.line
            );
        }
        let column = |arg: Arg<'_>| -> Result<Box<str>> {
            let name = Fields {
                filters: &self.filters,
                lookup,
            }
            .get(arg, position, "per-group threshold", Kind::Int)?;
            let text_test = matches!(&self.aggregate, Aggregate::Group { measures, .. }
                if matches!(measures.test(), Some(CountIf::Equals(c)) if c.field == name));
            ensure!(
                !text_test && self.aggregate.fields().0.kind(&name) != Some(Kind::Text),
                "line {}, argument {position}: .{name} cannot be both text and integer",
                arg.line
            );
            Ok(name.into_boxed_str())
        };
        let (name, denominator) = if let Some(ratio) = arg.inside("ratio(", ')') {
            ensure!(
                measure == GroupField::Mean,
                "line {}, argument {position}: per_group(ratio(...)) needs .mean",
                arg.line
            );
            let (a, b) = MeanBound::operands(ratio, position)?;
            let name = column(a)?;
            let denominator = if b.text.starts_with('.') {
                let field = column(b)?;
                ensure!(field != name, "line {}, argument {position}: expected distinct numerator and denominator columns", b.line);
                InputBound::Field { field }
            } else {
                let raw = params.operand(b.text, b.line, position, || {
                    Slot::GroupDenominator(self.per_group.len())
                })?;
                InputBound::Integer(i64::from(
                    MeanBound::denominator(raw, b.line, position)?.get(),
                ))
            };
            (name, Some(denominator))
        } else {
            (column(arg)?, None)
        };
        Ok(Some(GroupThreshold {
            measure,
            bound: ReferenceBound::new(op, name),
            denominator,
            reference: None,
            prior: None,
        }))
    }

    // A group's own reference can be at the domain maximum, just like
    // an observation from a prior report. Validate the value inclusively.
    // The original strictness still decides whether this group qualifies.
    pub(crate) fn validate_threshold(
        &self,
        rule: &GroupThreshold,
        value: MeanBound,
        hit_checked: &mut bool,
    ) -> Result<()> {
        let measure = rule.measure;
        let indicator = matches!(
            self.aggregate,
            Aggregate::Group {
                measures: Measures::Indicator { .. },
                ..
            }
        );
        if measure == GroupField::Mean {
            if indicator {
                Self::validate_share(GroupBound::AtLeast(value), Some(rule.field()))?;
            }
        } else if rule.bound.is_upper() || matches!(rule.bound, ReferenceBound::Different(_)) {
            // Zero can exclude this group. A cap larger than the input
            // budget can allow every observation of this group.
            let role = if rule.bound.is_upper() {
                "upper bound"
            } else {
                "comparison"
            };
            ensure!(
                (matches!(measure, GroupField::Sum | GroupField::Max) && !indicator)
                    || value.parts().0 >= 0,
                "expected a nonnegative per_group {role} on {}",
                measure.name()
            );
        } else {
            self.validate_integer_minimum(measure, GroupBound::AtLeast(value.parts().0))?;
        }
        // Only a lower bound can demand a positive hit. Equality to zero
        // in changes(...) simply leaves this group out of both lists.
        if !*hit_checked
            && matches!(
                rule.bound,
                ReferenceBound::Above(_) | ReferenceBound::AtLeast(_)
            )
            && !rule.matches((0, 1), value)
        {
            let test = match (&self.aggregate, measure) {
                (_, GroupField::Count) => self.aggregate.count_if(),
                (
                    Aggregate::Group {
                        measures: Measures::Indicator { indicator, .. },
                        ..
                    },
                    GroupField::Mean | GroupField::Sum,
                ) => Some(indicator.as_ref()),
                _ => None,
            };
            if let Some(test) = test {
                if let Some((name, op)) = self.excluded_on(&self.filters.row, test, None) {
                    bail!(
                        "a positive result is impossible: {op} and the measure disagree on .{name}"
                    );
                }
                *hit_checked = true;
            }
        }
        Ok(())
    }
}
