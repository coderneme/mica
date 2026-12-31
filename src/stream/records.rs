//! Project only the columns named by the script. An unselected value never
//! becomes a JSON tree, and a group key is borrowed whenever possible.
use super::keys::{self, Part};
use super::required::{RequiredRows, Value};
use super::{valid_key, visit, IntTest, Source, SummaryBytes, Text, GROUP_LIMIT};
use crate::plan::{
    compare_ratios, Aggregate, Columns, CountIf, GroupColumns, GroupField, GroupLimit, GroupOrder,
    GroupThreshold, GroupUpperBound, InputBound, IntegerBounds, MeanBound, Measures, Plan,
    PriorValue, RankSource, RequiredField, SortField, TopRange,
};
use crate::{plan::Kind, GroupBound, JsonIntegers, MergedLimitExceeded, SplitTie};
use anyhow::{ensure, Context, Result};
use serde::{
    de::{Error, IgnoredAny, MapAccess, Visitor},
    Deserializer, Serialize,
};
use smallvec::SmallVec;
use std::{
    cmp::Ordering,
    fmt,
    num::{NonZeroU32, NonZeroUsize},
};

// The script is immutable. Reuse these per-scan slots across rows so even
// a failed predicate cannot hide a missing or duplicate field.
struct Check<'a, T> {
    field: &'a str,
    row: Option<T>,
    // Only one field can choose populations. Keep the value once per scan.
    paired: bool,
    measure: Option<T>,
    partial_count: bool,
    denominator: bool,
    // Bit i writes to the i-th threshold in the checked plan. One column
    // can supply more than one measure without being decoded twice.
    thresholds: u8,
    required: Option<usize>,
    identity: bool,
    seen: bool,
}

struct Checks<'a, T> {
    role: &'static str,
    // Grow only during setup. Every row then uses the same contiguous
    // slots, including scans with zero or one field of this type.
    slots: Vec<Check<'a, T>>,
}

impl<'a, T> Checks<'a, T> {
    fn new(role: &'static str) -> Self {
        Self {
            role,
            slots: Vec::new(),
        }
    }

    // Row, measure and presence checks can all use the same decoded field.
    fn slot(&mut self, field: &'a str) -> &mut Check<'a, T> {
        let index = match self.slots.binary_search_by(|c| c.field.cmp(field)) {
            Ok(i) => i,
            Err(i) => {
                self.slots.insert(
                    i,
                    Check {
                        field,
                        row: None,
                        paired: false,
                        measure: None,
                        partial_count: false,
                        denominator: false,
                        thresholds: 0,
                        required: None,
                        identity: false,
                        seen: false,
                    },
                );
                i
            }
        };
        &mut self.slots[index]
    }

    fn require(&mut self, field: &'a RequiredField, index: usize) {
        let check = self.slot(&field.name);
        check.required = Some(index);
        check.identity = field.unique.is_some() || field.pair.is_some();
    }

    fn read<E: Error>(&mut self, name: &str) -> Result<Option<&Check<'a, T>>, E> {
        let slot = match self.slots.as_mut_slice() {
            [] => return Ok(None),
            [slot] => {
                if slot.field != name {
                    return Ok(None);
                }
                slot
            }
            // Short lists fit a few comparisons. Keep binary search
            // for rules that check many fields on every row.
            slots if slots.len() <= 8 => {
                let Some(slot) = slots.iter_mut().find(|s| s.field == name) else {
                    return Ok(None);
                };
                slot
            }
            slots => {
                let Ok(i) = slots.binary_search_by(|slot| slot.field.cmp(name)) else {
                    return Ok(None);
                };
                &mut slots[i]
            }
        };
        if slot.seen {
            return Err(E::custom(format_args!(
                "duplicate {} field .{name}",
                if slot.identity { "identity" } else { self.role }
            )));
        }
        slot.seen = true;
        Ok(Some(slot))
    }

    fn finish<E: Error>(&mut self) -> Result<(), E> {
        for slot in &mut self.slots {
            if !slot.seen {
                return Err(E::custom(format_args!(
                    "missing {} field .{}",
                    if slot.identity { "identity" } else { self.role },
                    slot.field
                )));
            }
            slot.seen = false;
        }
        Ok(())
    }
}

struct Fields<'a> {
    integers: JsonIntegers,
    required: RequiredRows<'a>,
    columns: &'a [crate::plan::Selected],
    by_name: &'a [usize],
    key_only: bool,
    value: Option<&'a str>,
    numbers: Checks<'a, IntTest>,
    targets: Checks<'a, &'a str>,
    prior: Option<&'a PriorValue>,
    thresholds: Thresholds<'a>,
}

impl<'a> Fields<'a> {
    fn new(cols: &'a Columns) -> (Self, GroupOrder) {
        let (group, value) = cols.aggregate.fields();
        let mut numbers = Checks::new("integer");
        let mut targets = Checks::new("text filter");
        let prior = cols.prior().map(|(name, value)| {
            match value {
                PriorValue::Int(_) => numbers.slot(name).paired = true,
                PriorValue::Text(_) => targets.slot(name).paired = true,
            }
            value
        });
        let mut denominator = None;
        for (i, threshold) in cols.per_group.iter().enumerate() {
            if threshold.prior.is_some() || threshold.reference.is_some() {
                continue;
            }
            numbers.slot(threshold.field()).thresholds |= 1 << i;
            match &threshold.denominator {
                Some(InputBound::Field { field }) => numbers.slot(field).denominator = true,
                Some(InputBound::Integer(n)) => {
                    denominator = Some(
                        u32::try_from(*n)
                            .ok()
                            .and_then(NonZeroU32::new)
                            .expect("checked denominator"),
                    );
                }
                None => {}
            }
        }
        if let Some(name) = cols.aggregate.partial_count() {
            numbers.slot(name).partial_count = true;
        }
        for (name, filter) in IntTest::filters(&cols.filters.row) {
            numbers.slot(name).row = Some(filter);
        }
        for c in &cols.filters.row.equals {
            targets.slot(&c.field).row = Some(c.value.as_str());
        }
        let order = match &cols.aggregate {
            Aggregate::Group { measures, .. } => {
                match measures.test() {
                    Some(CountIf::AtLeast(c)) => {
                        numbers.slot(&c.field).measure = Some(IntTest::AtLeast(c.value))
                    }
                    Some(CountIf::Above(c)) => {
                        numbers.slot(&c.field).measure = Some(IntTest::Above(c.value))
                    }
                    Some(CountIf::EqualsInt(c)) => {
                        numbers.slot(&c.field).measure = Some(IntTest::Equals(c.value))
                    }
                    Some(CountIf::Equals(c)) => {
                        targets.slot(&c.field).measure = Some(c.value.as_str())
                    }
                    // Both columns are read through the compiled shared layout.
                    Some(CountIf::CompareInt(_)) | None => {}
                }
                measures.rank_by()
            }
            Aggregate::Count { .. } => GroupOrder::One(GroupField::Count),
            Aggregate::Sum { .. } => GroupOrder::One(GroupField::Sum),
            Aggregate::Max { .. } => GroupOrder::One(GroupField::Max),
        };
        let required = RequiredRows::new(&cols.filters, |field, slot| match field.kind {
            Kind::Int => numbers.require(field, slot),
            Kind::Text => targets.require(field, slot),
        });
        // A single text key cannot supply numeric checks. Text filters,
        // identities and required rows have registered their slots above.
        let key_only = match group.columns() {
            [col] if col.kind == Kind::Text => {
                !targets.slots.iter().any(|c| c.field == col.field.as_ref())
            }
            _ => false,
        };
        let fields = Self {
            integers: cols.filters.input_integers,
            required,
            columns: group.columns(),
            by_name: group.by_name(),
            key_only,
            value,
            numbers,
            targets,
            prior,
            thresholds: Thresholds {
                cols,
                values: [0; 3],
                denominator,
                prior_count: None,
                presence: None,
            },
        };

        (fields, order)
    }

    fn value_role(&self) -> &'static str {
        match self.thresholds.cols.aggregate {
            Aggregate::Max { .. } => "max",
            _ => "sum",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Period {
    Current,
    Prior,
    Other,
}

// A row can belong to a requested period yet fail another predicate.
// Track those decisions separately, independent of JSON member order.
struct Population {
    period: Period,
    keep: bool,
}

impl Population {
    fn mismatch(&mut self, paired: bool, is_prior: impl FnOnce() -> bool) {
        if paired {
            self.period = if is_prior() {
                Period::Prior
            } else {
                Period::Other
            };
        } else {
            self.keep = false;
        }
    }
}

// The reader supplies just the key slots this row needs. Borrowed text
// stays tied to the input line, not to the lifetime of the scan.
struct Row<'a, 'plan, 'de> {
    fields: &'a mut Fields<'plan>,
    key: &'a mut [Part<'de>],
}

impl<'de> Visitor<'de> for Row<'_, '_, 'de> {
    type Value = (Population, i64, u32);

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object with the fields selected by the script")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let Self { fields, key } = self;
        let columns = fields.columns;
        let mut amount = None;
        let mut population = Population {
            period: Period::Current,
            keep: true,
        };
        // A row contributes one, a comparison supplies 0 or 1, and a
        // partial supplies the number of observations behind its sum.
        let mut contribution = 1;
        while let Some(Text(name)) = map.next_key()? {
            let group = GroupColumns::lookup(columns, fields.by_name, &name);
            if group.is_some_and(|i| !matches!(key[i], Part::Missing)) {
                return Err(M::Error::custom(format_args!(
                    "duplicate grouping field .{name}"
                )));
            }
            let target = if fields.key_only && group.is_some() {
                None
            } else {
                let addend = fields.value == Some(name.as_ref());
                let numeric = fields.numbers.read::<M::Error>(&name)?;
                if numeric.is_some()
                    || addend
                    || group.is_some_and(|i| columns[i].kind == Kind::Int)
                {
                    let n = fields.integers.read(&mut map, &name)?;
                    if let Some(i) = group {
                        key[i] = Part::Int(n);
                    }
                    if let Some(test) = numeric {
                        let mut mask = test.thresholds;
                        while mask != 0 {
                            fields.thresholds.values[mask.trailing_zeros() as usize] = n;
                            mask &= mask - 1;
                        }
                        if test.denominator {
                            fields.thresholds.denominator =
                                Some(u32::try_from(n).ok().and_then(NonZeroU32::new).ok_or_else(
                                    || {
                                        M::Error::custom(format_args!(
                                            "per_group denominator .{name} must be 1..{}",
                                            u32::MAX
                                        ))
                                    },
                                )?);
                        }
                        if let Some(slot) = test.required {
                            fields.required.record_int::<M::Error>(slot, n)?;
                        }
                        if let Some(filter) = test.row {
                            if !filter.matches(n) {
                                population.mismatch(
                                    test.paired,
                                    || matches!(fields.prior, Some(PriorValue::Int(p)) if n == *p),
                                );
                            }
                        }
                        if let Some(filter) = test.measure {
                            contribution = u32::from(filter.matches(n));
                        }
                        if test.partial_count {
                            contribution =
                                u32::try_from(n).ok().filter(|v| *v != 0).ok_or_else(|| {
                                    M::Error::custom(format_args!(
                                        "totals count .{name} must be 1..{}",
                                        u32::MAX
                                    ))
                                })?;
                        }
                    }
                    if addend && amount.replace(n).is_some() {
                        return Err(M::Error::custom(format_args!(
                            "duplicate {} field",
                            fields.value_role()
                        )));
                    }
                    continue;
                }
                fields.targets.read::<M::Error>(&name)?
            };
            if target.is_none() && group.is_none() {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            let Text(text) = map.next_value()?;
            if let Some(test) = target {
                if let Some(slot) = test.required {
                    fields
                        .required
                        .observe::<M::Error>(slot, Value::Text(&text))?;
                }
                if let Some(wanted) = test.row {
                    if text != wanted {
                        population.mismatch(test.paired, || {
                            matches!(fields.prior, Some(PriorValue::Text(p)) if text == p.as_str())
                        });
                    }
                }
                if let Some(wanted) = test.measure {
                    contribution = u32::from(text == wanted);
                }
            }
            if let Some(i) = group {
                if !valid_key(&text) {
                    return Err(M::Error::custom(format_args!("invalid group name .{name}")));
                }
                key[i] = Part::Text(text);
            }
        }
        // A false comparison is a value. Check all required fields before filtering.
        let missing = |role: &str, field: &str| {
            M::Error::custom(format_args!("missing {role} field .{field}"))
        };
        if let Some(i) = key.iter().position(|part| matches!(part, Part::Missing)) {
            return Err(missing("grouping", &columns[i].field));
        }
        fields.numbers.finish::<M::Error>()?;
        fields.targets.finish::<M::Error>()?;
        let amount = match fields.value {
            Some(field) => amount.ok_or_else(|| missing(fields.value_role(), field))?,
            None => 1,
        };
        Ok((population, amount, contribution))
    }
}

// Only observed groups are emitted. Starting at zero would invent a
// larger observation for a group of refunds, including a lone i64::MIN.
#[derive(Clone, Copy)]
struct Peak(i64);

impl Default for Peak {
    fn default() -> Self {
        Self(i64::MIN)
    }
}

#[derive(Default, Clone, Copy)]
struct CountSum<C, T> {
    count: C,
    sum: T,
}

// Only paired scans allocate these slots. Presence cannot be inferred
// from a zero total, especially with refunds or a conditional count.
#[derive(Default)]
struct ComparisonGroup<T> {
    prior: T,
    seen_prior: bool,
    seen_current: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Presence {
    Both,
    CurrentOnly,
    PriorOnly,
}

impl<T> ComparisonGroup<T> {
    fn presence(&self) -> Presence {
        match (self.seen_current, self.seen_prior) {
            (true, true) => Presence::Both,
            (true, false) => Presence::CurrentOnly,
            (false, true) => Presence::PriorOnly,
            (false, false) => unreachable!("only matched keys have comparison slots"),
        }
    }
}

// MAX_ROWS signed 64-bit values always fit in i128. Range-check every
// finished sum, even when the group fails a minimum or falls outside top K.
fn checked_sum(sum: i128, cols: &Columns) -> Result<i64> {
    let sum = i64::try_from(sum).context("group sum outside signed 64-bit range")?;
    ensure!(
        cols.require_sum
            .as_ref()
            .is_none_or(|bounds| bounds.contains(sum)),
        "jsonl.require_range: group .sum outside required range"
    );
    Ok(sum)
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
enum Total {
    Count { count: u32 },
    Sum { sum: i64 },
    Max { max: i64 },
    Both { count: u32, sum: i64 },
}

impl Total {
    // Both populations must finish with valid totals. Group bounds
    // select only current candidates, never the baseline observations.
    fn meets_bounds(self, cols: &Columns) -> bool {
        let bounds = cols.bounds();
        match (self, &cols.aggregate) {
            (Self::Count { count }, Aggregate::Count { filter, .. }) => {
                filter
                    .min_total
                    .is_none_or(|min| min.matches(i64::from(count)))
                    && bounds
                        .max_count
                        .is_none_or(|max| max.matches(i64::from(count)))
            }
            (Self::Sum { sum }, Aggregate::Sum { filter, .. }) => {
                filter.min_total.is_none_or(|min| min.matches(sum))
                    && bounds.max_sum.is_none_or(|max| max.matches(sum))
            }
            (Self::Max { max }, Aggregate::Max { min_peak, .. }) => {
                min_peak.is_none_or(|min| min.matches(max))
                    && bounds.max_peak.is_none_or(|cap| cap.matches(max))
            }
            (
                Self::Both { count, sum },
                Aggregate::Group {
                    min_count,
                    min_sum,
                    min_mean,
                    ..
                },
            ) => {
                min_count.is_none_or(|min| min.matches(i64::from(count)))
                    && min_sum.is_none_or(|min| min.matches(sum))
                    && bounds
                        .max_count
                        .is_none_or(|max| max.matches(i64::from(count)))
                    && bounds.max_sum.is_none_or(|max| max.matches(sum))
                    && min_mean.is_none_or(|min| min.matches_mean(sum, count))
                    && bounds
                        .max_mean
                        .is_none_or(|max| max.matches_mean(sum, count))
            }
            _ => unreachable!("total matches the selected accumulator"),
        }
    }

    fn measure(self, field: GroupField) -> (i64, u32) {
        match (self, field) {
            (Self::Count { count } | Self::Both { count, .. }, GroupField::Count) => {
                (i64::from(count), 1)
            }
            (Self::Sum { sum } | Self::Both { sum, .. }, GroupField::Sum) => (sum, 1),
            (Self::Max { max }, GroupField::Max) => (max, 1),
            (Self::Both { count, sum }, GroupField::Mean) => (sum, count),
            _ => unreachable!("checked ranking uses a measure present in the group"),
        }
    }
}

// At most one reference for each of count, sum and mean. The scanner checks
// every selected column exactly once, so no slot can hold a previous row.
#[derive(Clone, Copy)]
struct Thresholds<'a> {
    cols: &'a Columns,
    values: [i64; 3],
    denominator: Option<NonZeroU32>,
    presence: Option<Presence>,
    prior_count: Option<u32>,
}

impl Thresholds<'_> {
    fn use_prior(&mut self, total: Total) {
        if self.cols.bounds().min_prior_count.is_some() {
            self.prior_count = Some(match total {
                Total::Count { count } | Total::Both { count, .. } => count,
                Total::Sum { .. } | Total::Max { .. } => unreachable!("checked prior count source"),
            });
        }
        for (i, rule) in self.cols.per_group.iter().enumerate() {
            if rule.prior.is_some() {
                let (n, d) = total.measure(rule.measure);
                self.values[i] = n;
                if rule.measure == GroupField::Mean {
                    self.denominator = NonZeroU32::new(d);
                }
            }
        }
    }

    fn check(&self, next: &Self, row: u64) -> Result<()> {
        ensure!(
            self.denominator == next.denominator,
            "row {row}: per_group denominator changed within a group"
        );
        if self.values != next.values {
            for (i, rule) in self.cols.per_group.iter().enumerate() {
                ensure!(
                    self.values[i] == next.values[i],
                    "row {row}: per_group(.{}) changed within a group",
                    rule.field()
                );
            }
        }
        Ok(())
    }

    fn bound(&self, slot: usize) -> MeanBound {
        let numerator = self.values[slot];
        match (self.cols.per_group[slot].measure, self.denominator) {
            (GroupField::Mean, Some(denominator)) => MeanBound::Ratio {
                numerator,
                denominator,
            },
            _ => MeanBound::Integer(numerator),
        }
    }

    fn resolved(&self) -> impl Iterator<Item = (&GroupThreshold, MeanBound)> {
        self.cols
            .per_group
            .iter()
            .enumerate()
            .map(|(i, rule)| (rule, self.bound(i)))
    }

    // The ranked reference is tested by scored() from the sign of the
    // same difference used for ordering. All other references apply here.
    fn meets_other_bounds(&self, total: Total) -> bool {
        let ranked = self.cols.rank_source.map(RankSource::index);
        self.cols.bounds().min_prior_count.is_none_or(|min| {
            self.prior_count
                .is_some_and(|count| min.matches(i64::from(count)))
        }) && self.cols.per_group.iter().enumerate().all(|(i, rule)| {
            ranked == Some(i) || rule.matches(total.measure(rule.measure), self.bound(i))
        })
    }

    fn validate(&self, hit_checked: &mut bool) -> Result<()> {
        let cols = self.cols;
        ensure!(
            cols.bounds().min_prior_count.is_none() || self.prior_count.is_some(),
            "missing prior group count"
        );
        for (i, (rule, n)) in self.resolved().enumerate() {
            if rule.reference.is_some() {
                continue; // The report supplied checked observations, including maxima.
            }
            if cols.growth_index() == Some(i) {
                rule.check_growth_base(n)?;
            }
            if rule.prior.is_some() {
                continue; // Observed values can equal the domain maximum.
            }
            cols.validate_threshold(rule, n, hit_checked)
                .with_context(|| format!("per_group threshold .{}", rule.field()))?;
        }
        Ok(())
    }
}

impl Serialize for Thresholds<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.resolved().map(|(rule, n)| (rule.measure, n)))
    }
}

// Keep the observation next to the current count. Only the selected items
// need this view, so a ranking still borrows a single pointer per item.
fn evidence<S: serde::Serializer>(
    t: &Option<&Thresholds<'_>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Evidence<'a> {
        thresholds: &'a Thresholds<'a>,
        #[serde(skip_serializing_if = "Option::is_none")]
        prior_count: Option<u32>,
    }
    t.map(|thresholds| Evidence {
        thresholds,
        prior_count: thresholds.prior_count,
    })
    .serialize(serializer)
}

// The aggregate table owns each key until the summary has been encoded.
// Two rankings may refer to the same group without copying the key.
#[derive(Clone, Copy, Serialize)]
struct Item<'a, S = ()> {
    #[serde(serialize_with = "keys::serialize")]
    key: &'a str,
    #[serde(flatten)]
    total: Total,
    #[serde(
        flatten,
        skip_serializing_if = "Option::is_none",
        serialize_with = "evidence"
    )]
    thresholds: Option<&'a Thresholds<'a>>,
    // Ordinary rankings use (). Only derived rankings retain a sort key.
    #[serde(skip)]
    score: S,
}

struct Ranking<'a, S = ()> {
    items: Vec<Item<'a, S>>,
    order: SortFields,
    // RejectSplitTies needs only the existence of an excluded peer.
    split: bool,
}

#[derive(Clone, Copy)]
struct SortFields {
    primary: SortField,
    secondary: Option<SortField>,
    rank_source: Option<RankSource>,
}

// Subtract the reference from the current value before division. The
// resulting numerator fits in 96 bits. For a growth rate the denominator
// can take 95 bits too, so two cross products need not fit in u128.
type Score = (u128, u128);

fn compare_scores((mut x, mut n): Score, (mut y, mut m): Score) -> Ordering {
    if n == m {
        return x.cmp(&y);
    }
    if let (Some(left), Some(right)) = (x.checked_mul(m), y.checked_mul(n)) {
        return left.cmp(&right);
    }
    // Compare whole units. If both have a nonzero remainder, taking
    // reciprocals reverses the order and strictly reduces each divisor.
    let mut flipped = false;
    loop {
        let whole = (x / n).cmp(&(y / m));
        let (r, s) = (x % n, y % m);
        if whole != Ordering::Equal || r == 0 || s == 0 {
            let result = whole.then_with(|| r.cmp(&s));
            return if flipped { result.reverse() } else { result };
        }
        (x, n) = (n, r);
        (y, m) = (m, s);
        flipped = !flipped;
    }
}

impl<'a> Item<'a> {
    fn scored(self, cols: &Columns, source: RankSource) -> Option<(Item<'a, Score>, bool)> {
        let thresholds = self.thresholds.expect("checked per_group ranking");
        let index = source.index();
        let rule = &cols.per_group[index];
        let (actual, count) = self.total.measure(rule.measure);
        let (base, scale) = thresholds.bound(index).parts();
        let delta = i128::from(actual) * i128::from(scale) - i128::from(base) * i128::from(count);
        if !rule.bound.accepts(delta.cmp(&0)) {
            return None;
        }
        // Resolve direction before taking the magnitude. An overspend
        // must never become positive headroom, even at the i64 endpoints.
        let increased = delta > 0;
        let delta = delta.unsigned_abs();
        let count = u128::from(count);
        let meets = |minimum: &GroupBound<MeanBound>, score| {
            let (n, d) = minimum.value().parts();
            minimum.accepts(compare_scores(score, (n as u128, u128::from(d))))
        };
        let distance = (delta, count * u128::from(scale));
        let minimum = match source {
            RankSource::Headroom(_) => cols.bounds().min_headroom.as_ref(),
            _ => cols.bounds().min_excess.as_ref(),
        };
        if minimum.is_some_and(|min| !meets(min, distance)) {
            return None;
        }
        let score = match source {
            RankSource::Changes | RankSource::Excess(_) | RankSource::Headroom(_) => distance,
            RankSource::GrowthRate(_) => {
                let rate = (delta, count * base as u128);
                if cols
                    .bounds()
                    .min_growth_rate
                    .as_ref()
                    .is_some_and(|min| !meets(min, rate))
                {
                    return None;
                }
                rate
            }
        };
        Some((
            Item {
                key: self.key,
                total: self.total,
                thresholds: self.thresholds,
                score,
            },
            increased,
        ))
    }
}

trait SortValue: Copy {
    fn compare(order: SortFields, a: &Item<Self>, b: &Item<Self>) -> Ordering;
}

impl SortValue for Score {
    fn compare(_: SortFields, a: &Item<Self>, b: &Item<Self>) -> Ordering {
        compare_scores(b.score, a.score)
    }
}

impl SortValue for () {
    fn compare(order: SortFields, a: &Item, b: &Item) -> Ordering {
        // Change only the comparison of the requested measure. Negating
        // a sum could overflow, reversing a whole list would reverse keys.
        let by = |sort: SortField| {
            let field = sort.field();
            let cmp = compare_ratios(a.total.measure(field), b.total.measure(field));
            match sort {
                SortField::Asc(_) => cmp,
                SortField::Desc(_) => cmp.reverse(),
            }
        };
        by(order.primary).then_with(|| order.secondary.map_or(Ordering::Equal, by))
    }
}

impl SortFields {
    // A deterministic key order must never change membership of a tie.
    fn rank<S: SortValue>(self, a: &Item<S>, b: &Item<S>) -> Ordering {
        S::compare(self, a, b).then_with(|| a.key.cmp(b.key))
    }
}

impl<'a, S: SortValue> Ranking<'a, S> {
    fn new(
        primary: SortField,
        secondary: Option<SortField>,
        source: Option<RankSource>,
        capacity: usize,
    ) -> Self {
        Self {
            items: Vec::with_capacity(capacity),
            order: SortFields {
                primary,
                secondary,
                rank_source: source,
            },
            split: false,
        }
    }

    fn offer(&mut self, item: Item<'a, S>, limit: GroupLimit) {
        let k = match limit {
            GroupLimit::All => {
                self.items.push(item);
                return;
            }
            GroupLimit::Top(k) | GroupLimit::WithTies(k) | GroupLimit::RejectSplitTies(k) => k,
        };
        // The sorted prefix is always the ordinary top K. The optional tail
        // contains only peers of its last entry, in arbitrary key order.
        if self.items.len() < k {
            let pos = self
                .items
                .partition_point(|prev| self.order.rank(prev, &item).is_lt());
            self.items.insert(pos, item);
            return;
        }
        // Once full, any strictly worse score can be discarded with one
        // comparison. A lower key only decides which peer goes in the prefix.
        let cutoff = self.items[k - 1];
        let score = S::compare(self.order, &item, &cutoff);
        if score.is_gt() {
            return;
        }
        let peer = if score.is_eq() && item.key >= cutoff.key {
            item
        } else {
            let pos =
                self.items[..k - 1].partition_point(|prev| self.order.rank(prev, &item).is_lt());
            self.items.copy_within(pos..k - 1, pos + 1);
            self.items[pos] = item;
            if matches!(limit, GroupLimit::Top(_)) {
                return;
            }
            if score.is_lt()
                && (pos == k - 1 || S::compare(self.order, &cutoff, &self.items[k - 1]).is_ne())
            {
                // All peers of the old cutoff are now strictly below it.
                self.items.truncate(k);
                self.split = false;
                return;
            }
            cutoff
        };
        match limit {
            GroupLimit::WithTies(_) => self.items.push(peer),
            GroupLimit::RejectSplitTies(_) => self.split = true,
            GroupLimit::Top(_) | GroupLimit::All => {}
        }
    }

    fn finish(&mut self, limit: GroupLimit) -> Result<&[Item<'a, S>]> {
        match limit {
            GroupLimit::All => self.items.sort_unstable_by(|a, b| self.order.rank(a, b)),
            // A tie earlier in the scan can move below the final cutoff.
            GroupLimit::RejectSplitTies(k) if self.split => {
                return Err(SplitTie {
                    limit: k,
                    primary: self.order.primary.field(),
                    secondary: self.order.secondary.map(SortField::field),
                    by_excess: matches!(self.order.rank_source, Some(RankSource::Excess(_))),
                    by_headroom: matches!(self.order.rank_source, Some(RankSource::Headroom(_))),
                    by_growth_rate: matches!(
                        self.order.rank_source,
                        Some(RankSource::GrowthRate(_))
                    ),
                }
                .into());
            }
            GroupLimit::WithTies(k) if self.items.len() > k => {
                self.items[k..].sort_unstable_by(|a, b| a.key.cmp(b.key));
            }
            _ => {}
        }
        Ok(&self.items)
    }
}

#[derive(Serialize)]
struct MergedItem<'a> {
    #[serde(flatten)]
    item: &'a Item<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    count_position: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sum_position: Option<NonZeroUsize>,
}

fn merge_rankings<'a>(
    count: &'a [Item<'a>],
    sum: &'a [Item<'a>],
    groups: usize,
    max_groups: usize,
) -> Result<Vec<MergedItem<'a>>> {
    let mut out = Vec::with_capacity(groups.min(count.len() + sum.len()));
    for (i, item) in count.iter().enumerate() {
        out.push(MergedItem {
            item,
            count_position: NonZeroUsize::new(i + 1),
            sum_position: None,
        });
    }
    // Both lists borrow the same checked totals. The finished count order
    // (including any cutoff peers) already indexes each complete key.
    let by_count = SortFields {
        primary: SortField::Desc(GroupField::Count),
        secondary: None,
        rank_source: None,
    };
    for (i, item) in sum.iter().enumerate() {
        let sum_position = NonZeroUsize::new(i + 1);
        match count.binary_search_by(|other| by_count.rank(other, item)) {
            Ok(j) => out[j].sum_position = sum_position,
            Err(_) => out.push(MergedItem {
                item,
                count_position: None,
                sum_position,
            }),
        }
    }
    if out.len() > max_groups {
        return Err(MergedLimitExceeded {
            max_groups,
            selected: out.len(),
        }
        .into());
    }
    Ok(out)
}

// Preserve the exact operands for both an individual change and the
// comparison of pooled means. QuoteWide also covers the wider products.
#[derive(Serialize)]
#[serde(untagged)]
enum ChangeValue {
    Integer(i128),
    Ratio { numerator: i128, denominator: i128 },
}

#[derive(Default, Serialize)]
struct Contribution {
    groups: usize,
    delta: i128,
}

#[derive(Default, Serialize)]
struct ByPresence {
    both: Contribution,
    current_only: Contribution,
    prior_only: Contribution,
}

impl ByPresence {
    fn add(&mut self, presence: Presence, delta: i128) {
        let part = match presence {
            Presence::Both => &mut self.both,
            Presence::CurrentOnly => &mut self.current_only,
            Presence::PriorOnly => &mut self.prior_only,
        };
        part.groups += 1;
        part.delta += delta;
    }
}

#[derive(Serialize)]
struct Overall {
    groups: usize,
    current: ChangeValue,
    reference: ChangeValue,
    delta: ChangeValue,
    // Sums and counts are additive. Adding group means would discard
    // the observation weights and may even reverse the direction.
    #[serde(skip_serializing_if = "Option::is_none")]
    increases: Option<i128>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decreases: Option<i128>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by_presence: Option<ByPresence>,
}

impl Overall {
    fn changed(&self) -> bool {
        // A zero-valued entry or exit can change membership with empty lists.
        if self
            .by_presence
            .as_ref()
            .is_some_and(|p| p.current_only.groups != 0 || p.prior_only.groups != 0)
        {
            return true;
        }
        match self.delta {
            ChangeValue::Integer(n) | ChangeValue::Ratio { numerator: n, .. } => n != 0,
        }
    }
}

// At most 2,048 groups of i64 sums and u32 counts. Pooled sums fit in
// 75 signed bits, pooled counts in 43 unsigned bits and each cross
// difference in 119 signed bits. No additional key table or input pass.
#[derive(Default)]
struct ChangeTotals {
    groups: usize,
    current: CountSum<i128, i128>,
    reference: CountSum<i128, i128>,
    increases: i128,
    by_presence: Option<ByPresence>,
}

impl ChangeTotals {
    fn add(&mut self, actual: (i64, u32), base: (i64, u32), presence: Option<Presence>) {
        self.groups += 1;
        self.current.sum += i128::from(actual.0);
        self.current.count += i128::from(actual.1);
        self.reference.sum += i128::from(base.0);
        self.reference.count += i128::from(base.1);
        let delta = i128::from(actual.0) - i128::from(base.0);
        self.increases += delta.max(0);
        if let Some(by_presence) = &mut self.by_presence {
            by_presence.add(presence.expect("union group has a presence"), delta);
        }
    }

    fn finish(self, field: GroupField) -> Result<Overall> {
        let (now, old) = (self.current, self.reference);
        if field == GroupField::Mean {
            ensure!(
                now.count > 0 && old.count > 0,
                "overall mean needs observations on both sides after group filters"
            );
            let mean = |t: CountSum<i128, i128>| ChangeValue::Ratio {
                numerator: t.sum,
                denominator: t.count,
            };
            Ok(Overall {
                groups: self.groups,
                current: mean(now),
                reference: mean(old),
                delta: ChangeValue::Ratio {
                    numerator: now.sum * old.count - old.sum * now.count,
                    denominator: now.count * old.count,
                },
                increases: None,
                decreases: None,
                by_presence: None,
            })
        } else {
            let delta = now.sum - old.sum;
            Ok(Overall {
                groups: self.groups,
                current: ChangeValue::Integer(now.sum),
                reference: ChangeValue::Integer(old.sum),
                delta: ChangeValue::Integer(delta),
                increases: Some(self.increases),
                decreases: Some(delta - self.increases),
                by_presence: self.by_presence,
            })
        }
    }
}

// These two lists draw from disjoint populations. The combined group
// count alone cannot tell the host which side lost entries at the cutoff.
#[derive(Default, Clone, Copy, Serialize)]
struct ChangeCounts {
    increases: usize,
    decreases: usize,
}

enum Candidate {
    Ordinary,
    Increase,
    Decrease,
}

// Choose the representation once per scan. In particular, the normal
// top-K path retains neither a second list nor any rational sort keys.
enum Rankings<'a> {
    One(Ranking<'a>),
    ByChange(RankSource, Ranking<'a, Score>),
    Changes {
        increases: Ranking<'a, Score>,
        decreases: Ranking<'a, Score>,
        counts: ChangeCounts,
    },
    Two {
        count: Ranking<'a>,
        sum: Ranking<'a>,
        shared: Option<usize>,
    },
}

impl<'a> Rankings<'a> {
    fn new(order: GroupOrder, source: Option<RankSource>, capacity: usize) -> Self {
        let rank = |field| Ranking::new(SortField::Desc(field), None, None, capacity);
        match order {
            GroupOrder::Changes(field)
            | GroupOrder::ChangesWithOverall(field)
            | GroupOrder::ChangesOverUnion(field) => {
                // The two directions use the existing exact difference and
                // cutoff rules, including the direction on a split tie.
                let list = |by| Ranking::new(SortField::Desc(field), None, Some(by), capacity);
                Self::Changes {
                    increases: list(RankSource::Excess(0)),
                    decreases: list(RankSource::Headroom(0)),
                    counts: ChangeCounts::default(),
                }
            }
            GroupOrder::Excess(field)
            | GroupOrder::Headroom(field)
            | GroupOrder::GrowthRate(field) => Self::ByChange(
                source.expect("checked per_group ranking"),
                Ranking::new(SortField::Desc(field), None, source, capacity),
            ),
            GroupOrder::Separate | GroupOrder::Merged { .. } => Self::Two {
                count: rank(GroupField::Count),
                sum: rank(GroupField::Sum),
                shared: match order {
                    GroupOrder::Merged { max_groups } => Some(usize::from(max_groups)),
                    _ => None,
                },
            },
            _ => {
                let (primary, secondary) = order.sort_fields().expect("single ranking");
                Self::One(Ranking::new(primary, secondary, None, capacity))
            }
        }
    }

    fn change_counts(&self) -> Option<ChangeCounts> {
        match self {
            Self::Changes { counts, .. } => Some(*counts),
            _ => None,
        }
    }

    // Count each group that met all criteria, including those below K.
    fn offer(&mut self, item: Item<'a>, cols: &Columns, limit: GroupLimit) -> Option<Candidate> {
        match self {
            Self::ByChange(source, ranking) => {
                let (scored, _) = item.scored(cols, *source)?;
                ranking.offer(scored, limit);
            }
            Self::Changes {
                increases,
                decreases,
                counts,
            } => {
                let (scored, increased) = item.scored(cols, RankSource::Changes)?;
                if increased {
                    counts.increases += 1;
                    increases.offer(scored, limit);
                    return Some(Candidate::Increase);
                } else {
                    counts.decreases += 1;
                    decreases.offer(scored, limit);
                    return Some(Candidate::Decrease);
                }
            }
            Self::One(only) => only.offer(item, limit),
            Self::Two { count, sum, .. } => {
                count.offer(item, limit);
                sum.offer(item, limit);
            }
        }
        Some(Candidate::Ordinary)
    }

    fn finish(&mut self, limit: GroupLimit, groups: usize) -> Result<Ranked<'_>> {
        Ok(match self {
            Self::One(r) => Ranked::One(r.finish(limit)?),
            Self::ByChange(_, r) => Ranked::ByChange(r.finish(limit)?),
            Self::Changes {
                increases,
                decreases,
                ..
            } => {
                let mean = increases.order.primary.field() == GroupField::Mean;
                Ranked::Changes {
                    increases: ChangeList {
                        items: increases.finish(limit).context("changes: increases")?,
                        mean,
                        sign: 1,
                    },
                    decreases: ChangeList {
                        items: decreases.finish(limit).context("changes: decreases")?,
                        mean,
                        sign: -1,
                    },
                }
            }
            Self::Two { count, sum, shared } => {
                let (count, sum) = (count.finish(limit)?, sum.finish(limit)?);
                match shared {
                    Some(cap) => Ranked::Merged(merge_rankings(count, sum, groups, *cap)?),
                    None => Ranked::Separate { count, sum },
                }
            }
        })
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum Ranked<'a> {
    One(&'a [Item<'a>]),
    ByChange(&'a [Item<'a, Score>]),
    Changes {
        increases: ChangeList<'a>,
        decreases: ChangeList<'a>,
    },
    Separate {
        count: &'a [Item<'a>],
        sum: &'a [Item<'a>],
    },
    Merged(Vec<MergedItem<'a>>),
}

// Even two safe JSON integers can differ by more than 2^53. Emit the
// signed score already used to rank each selected item. For a mean the
// cross difference fits i128 and the two u32 denominators multiply into u64.
struct ChangeList<'a> {
    items: &'a [Item<'a, Score>],
    mean: bool,
    sign: i128,
}

impl Serialize for ChangeList<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Entry<'a> {
            #[serde(flatten)]
            item: &'a Item<'a, Score>,
            delta: ChangeValue,
            #[serde(skip_serializing_if = "Option::is_none")]
            presence: Option<Presence>,
        }
        serializer.collect_seq(self.items.iter().map(|item| {
            let numerator = self.sign * item.score.0 as i128;
            let delta = if self.mean {
                ChangeValue::Ratio {
                    numerator,
                    denominator: item.score.1 as i128,
                }
            } else {
                ChangeValue::Integer(numerator)
            };
            Entry {
                item,
                delta,
                presence: item.thresholds.and_then(|t| t.presence),
            }
        }))
    }
}

// The denominator is common to every candidate. Resolve each endpoint
// once, keeping the original fractions and total for the host.
#[derive(Serialize)]
#[serde(transparent)]
struct Share {
    whole: i64,
    #[serde(skip)]
    allowed: IntegerBounds,
}

impl Share {
    fn new(
        whole: i64,
        lower: Option<GroupBound<MeanBound>>,
        upper: Option<GroupUpperBound<MeanBound>>,
    ) -> Self {
        // 0 <= n <= d <= u32::MAX. Even whole * n + d fits in i128.
        // Strict lower 1 and strict upper 0 were rejected before reading.
        let scale = |value: MeanBound| {
            let (n, d) = value.parts();
            (i128::from(whole) * i128::from(n), i128::from(d))
        };
        let min = lower.map_or(0, |bound| {
            let (n, d) = scale(bound.value());
            match bound {
                GroupBound::AtLeast(_) => (n + d - 1) / d,
                GroupBound::Above(_) => n / d + 1,
            }
        });
        let max = upper.map_or(i128::from(whole), |bound| {
            let (n, d) = scale(bound.value());
            match bound {
                GroupUpperBound::AtMost(_) => n / d,
                GroupUpperBound::Below(_) => (n - 1) / d,
            }
        });
        // Both endpoints are in 0..=whole. A valid fractional interval
        // can contain no integer for this input, in which case min > max.
        Self {
            whole,
            allowed: IntegerBounds {
                min: min as i64,
                max: max as i64,
            },
        }
    }
}

// Resolve denominators from finished current groups. This includes groups
// below other cutoffs and nets refunds inside each group, even across parts.
#[derive(Serialize)]
struct ShareTotals {
    #[serde(skip_serializing_if = "Option::is_none")]
    total_count: Option<Share>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_sum: Option<Share>,
}

impl ShareTotals {
    fn collect(cols: &Columns, groups: &mut dyn Iterator<Item = Result<Total>>) -> Result<Self> {
        let bounds = cols.bounds();
        let mut total_count = bounds.has_count_share().then_some(0_i64);
        let mut total_sum = bounds.has_sum_share().then_some(0_i64);
        for group in groups {
            let group = group?;
            if let Some(count) = &mut total_count {
                // At most GROUP_LIMIT groups of u32::MAX observations.
                *count += group.measure(GroupField::Count).0;
            }
            if let Some(sum) = &mut total_sum {
                let part = group.measure(GroupField::Sum).0;
                ensure!(
                    part >= 0,
                    "share(.sum) needs a nonnegative final sum for every matching group"
                );
                *sum = sum
                    .checked_add(part)
                    .context("share(.sum) total exceeds the signed 64-bit maximum")?;
            }
        }
        ensure!(
            total_count != Some(0),
            "share(.count) needs a positive total count across matching groups"
        );
        ensure!(
            total_sum != Some(0),
            "share(.sum) needs a positive total sum across matching groups"
        );
        Ok(Self {
            total_count: total_count
                .map(|n| Share::new(n, bounds.min_count_share, bounds.max_count_share)),
            total_sum: total_sum.map(|n| Share::new(n, bounds.min_sum_share, bounds.max_sum_share)),
        })
    }

    fn accepts(&self, group: Total) -> bool {
        self.total_count
            .as_ref()
            .is_none_or(|s| s.allowed.contains(group.measure(GroupField::Count).0))
            && self
                .total_sum
                .as_ref()
                .is_none_or(|s| s.allowed.contains(group.measure(GroupField::Sum).0))
    }
}

// Reuse the denominator from before filtering. With integer-valued items
// an inclusive fractional interval may contain no possible integer total.
fn list_interval(range: TopRange, shares: Option<&ShareTotals>) -> Option<IntegerBounds> {
    Some(match range {
        TopRange::Mean(_) => return None, // Its denominator depends on the entries chosen.
        TopRange::Count(b) | TopRange::Sum(b) => b,
        TopRange::CountShare(b) | TopRange::SumShare(b) => {
            let denominator = match range {
                TopRange::CountShare(_) => shares?.total_count.as_ref()?,
                _ => shares?.total_sum.as_ref()?,
            };
            Share::new(
                denominator.whole,
                Some(GroupBound::AtLeast(b.min)),
                Some(GroupUpperBound::AtMost(b.max)),
            )
            .allowed
        }
    })
}

// Fold shares into integer bounds before waiting. A mean still needs
// the actual count at reply time, even when combined with a share.
#[derive(Default, Serialize)]
struct SelectedLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<IntegerBounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sum: Option<IntegerBounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mean: Option<IntegerBounds<MeanBound>>,
}

impl SelectedLimits {
    fn resolve(
        ranges: &[TopRange],
        shares: Option<&ShareTotals>,
        available: &ListTotals,
    ) -> Result<Self> {
        let mut limits = Self::default();
        for &range in ranges {
            let (slot, name) = match range {
                TopRange::Mean(b) => {
                    ensure!(
                        available.reaches_min && available.reaches_max,
                        "selected(.mean) outside the available range"
                    );
                    limits.mean = Some(b);
                    continue;
                }
                TopRange::Count(_) | TopRange::CountShare(_) => {
                    (&mut limits.count, "selected(.count)")
                }
                TopRange::Sum(_) | TopRange::SumShare(_) => (&mut limits.sum, "selected(.sum)"),
            };
            let interval = list_interval(range, shares)
                .with_context(|| format!("{name} share needs a positive total"))?;
            let bounds = slot.get_or_insert(interval);
            bounds.min = bounds.min.max(interval.min);
            bounds.max = bounds.max.min(interval.max);
            ensure!(
                bounds.min <= bounds.max,
                "no integer satisfies the bounds on {name}"
            );
        }
        // Reject impossible extremes before creating a waiting job. No
        // subset search: the submitted positions still need validation.
        if let Some(b) = limits.count {
            ensure!(
                b.min <= available.count,
                "selected(.count) exceeds all available counts"
            );
            ensure!(
                limits.mean.is_none() || b.max > 0,
                "selected(.mean) needs a positive selected(.count)"
            );
        }
        if let Some(b) = limits.sum {
            ensure!(
                i128::from(b.min) <= available.positive && i128::from(b.max) >= available.negative,
                "selected(.sum) outside the available range"
            );
        }
        Ok(limits)
    }
}

// Only the final list knows the cutoff peers and the union of two rankings.
// Keep charges and refunds separate: a subset can exceed the net sum.
#[derive(Default)]
struct ListTotals {
    count: i64,
    positive: i128,
    negative: i128,
    reaches_min: bool,
    reaches_max: bool,
}

impl ListTotals {
    fn collect(top: &Ranked<'_>, selected: &[TopRange]) -> Self {
        let mut all = Self::default();
        let mean = selected.iter().find_map(|range| match range {
            TopRange::Mean(b) => Some(b),
            _ => None,
        });
        let mut add = |total| {
            if let Total::Count { count: n } | Total::Both { count: n, .. } = total {
                all.count += i64::from(n);
            }
            if let Total::Sum { sum: s } | Total::Both { sum: s, .. } = total {
                all.positive += i128::from(s.max(0));
                all.negative += i128::from(s.min(0));
            }
            // A weighted mean lies between the individual means. Different
            // entries can supply the two endpoints, even if none fits alone.
            if let (Some(b), Total::Both { count, sum }) = (mean, total) {
                all.reaches_min =
                    all.reaches_min || GroupBound::AtLeast(b.min).matches_mean(sum, count);
                all.reaches_max =
                    all.reaches_max || GroupUpperBound::AtMost(b.max).matches_mean(sum, count);
            }
        };
        match top {
            Ranked::One(items) => items.iter().for_each(|i| add(i.total)),
            Ranked::ByChange(items) => items.iter().for_each(|i| add(i.total)),
            Ranked::Merged(items) => items.iter().for_each(|i| add(i.item.total)),
            Ranked::Separate { .. } | Ranked::Changes { .. } => {
                unreachable!("list ranges require one list")
            }
        }
        all
    }
}

// Emit only requested measures. An unrequested total may exceed i64.
#[derive(Default, Serialize)]
struct TopTotals {
    #[serde(skip_serializing_if = "Option::is_none")]
    top_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_sum: Option<i128>,
}

impl TopTotals {
    fn check(all: &ListTotals, ranges: &[TopRange], shares: Option<&ShareTotals>) -> Result<Self> {
        let mut totals = Self::default();
        let sum = all.positive + all.negative;
        for &range in ranges {
            let value = match range {
                TopRange::Mean(b) => {
                    ensure!(all.count > 0, "top(.mean) needs a positive combined count");
                    ensure!(
                        b.contains_mean(sum, all.count),
                        "jsonl.require_range: top(.mean) outside required range"
                    );
                    totals.top_count = Some(all.count);
                    totals.top_sum = Some(sum);
                    continue;
                }
                TopRange::Count(_) | TopRange::CountShare(_) => {
                    totals.top_count = Some(all.count);
                    all.count
                }
                TopRange::Sum(_) | TopRange::SumShare(_) => {
                    let amount =
                        i64::try_from(sum).context("top(.sum) outside signed 64-bit range")?;
                    totals.top_sum = Some(sum);
                    amount
                }
            };
            let bounds = list_interval(range, shares).with_context(|| {
                format!(
                    "{} needs a positive total across matching groups",
                    range.name()
                )
            })?;
            ensure!(
                bounds.contains(value),
                "jsonl.require_range: {} outside required range",
                range.name()
            );
        }
        Ok(totals)
    }
}

#[derive(Serialize)]
struct Criteria<'a> {
    #[serde(flatten)]
    cols: &'a Columns,
    #[serde(flatten)]
    shares: Option<ShareTotals>,
    #[serde(flatten)]
    top_totals: Option<TopTotals>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_limits: Option<SelectedLimits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prior_matched: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_pairs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    change_counts: Option<ChangeCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overall: Option<Overall>,
    // Keep existing top-K summaries byte-for-byte compatible.
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<GroupLimit>,
}

fn report_limit(limit: GroupLimit, order: GroupOrder) -> Option<GroupLimit> {
    (!matches!(limit, GroupLimit::Top(_))
        || matches!(order, GroupOrder::Merged { .. })
        || order.change_field().is_some())
    .then_some(limit)
}

// Use the same empty ranking and field encodings as the final report.
// Omit totals and other fields that can only increase its size.
#[cold]
pub(super) fn check_minimum(
    cols: &Columns,
    integers: JsonIntegers,
    limit: GroupLimit,
) -> Result<()> {
    // Only grouped measures can have more than one list or a
    // nonstandard cutoff field. All single aggregates emit [].
    let order = match &cols.aggregate {
        Aggregate::Group { measures, .. } => measures.rank_by(),
        _ => GroupOrder::One(GroupField::Count),
    };
    let mut rankings = Rankings::new(order, cols.rank_source, 0);
    let criteria = Criteria {
        cols,
        shares: None,
        top_totals: None,
        selected_limits: None,
        prior_matched: cols.prior().map(|_| 0),
        input_pairs: cols.filters.pair_before_filter().then_some(0),
        change_counts: rankings.change_counts(),
        overall: None,
        limit: report_limit(limit, order),
    };
    // A counted stream ends with at least ["rows",0].
    let input = super::Input {
        rows: 0,
        bytes: if cols.filters.input_counted { 10 } else { 0 },
    };
    let mut report = input.finish(0, 0, rankings.finish(limit, 0)?, criteria);
    report.output_integers = integers;
    let counter = SummaryBytes {
        bytes: None,
        integers,
        remaining: super::MAX_SUMMARY,
    };
    let mut encoder = serde_json::Serializer::with_formatter(counter, integers);
    match report.serialize(&mut encoder) {
        Err(e) if e.is_io() => {
            anyhow::bail!("bound criteria and minimum report fields exceed the 8 KiB summary limit")
        }
        result => result.map_err(Into::into),
    }
}

pub(super) fn summarize(
    reader: &mut dyn Source,
    cols: &Columns,
    plan: &Plan,
    out: SummaryBytes<'_>,
) -> Result<super::Outcome> {
    match &cols.aggregate {
        Aggregate::Count { .. } => reduce(
            reader,
            cols,
            plan,
            out,
            |count: &mut u32, _, _| *count += 1,
            |count| Ok(Total::Count { count }),
        ),
        Aggregate::Sum { .. } => reduce(
            reader,
            cols,
            plan,
            out,
            |sum: &mut i128, value, _| *sum += i128::from(value),
            |n| {
                Ok(Total::Sum {
                    sum: checked_sum(n, cols)?,
                })
            },
        ),
        Aggregate::Max { .. } => reduce(
            reader,
            cols,
            plan,
            out,
            |peak: &mut Peak, value, _| peak.0 = peak.0.max(value),
            |Peak(max)| Ok(Total::Max { max }),
        ),
        Aggregate::Group { measures, .. } => {
            let finish = |count, sum| {
                let sum = checked_sum(sum, cols)?;
                Ok(Total::Both { count, sum })
            };
            // Choose the accumulator once per scan. Both indicator counters
            // are bounded by MAX_ROWS across all parts, including misses.
            match measures {
                Measures::Indicator { .. } => reduce(
                    reader,
                    cols,
                    plan,
                    out,
                    |pair: &mut CountSum<u32, u32>, _, hit| {
                        pair.count += 1;
                        pair.sum += hit;
                    },
                    |pair| finish(pair.count, i128::from(pair.sum)),
                ),
                // Even MAX_ROWS partials of u32::MAX observations fit in u64.
                // Check the combined count before filtering or truncating.
                Measures::Column { .. } | Measures::Totals { .. } => reduce(
                    reader,
                    cols,
                    plan,
                    out,
                    |pair: &mut CountSum<u64, i128>, value, contribution| {
                        pair.count += u64::from(contribution);
                        pair.sum += i128::from(value);
                    },
                    |pair| {
                        let count = u32::try_from(pair.count)
                            .context("combined .count exceeds 4294967295")?;
                        finish(count, pair.sum)
                    },
                ),
            }
        }
    }
}

// Historical bounds depend on the checked keys and measures, never on
// the type of the live accumulator. Share this step across reductions.
fn apply_references(
    cols: &Columns,
    groups: &keys::GroupKeys,
    bounds: &mut [Thresholds<'_>],
) -> Result<()> {
    // Resolve the slots once per report. A mean, sum and count from the
    // same argument share one key lookup, including the sample-size test.
    for (i, rule) in cols.per_group.iter().enumerate() {
        let Some(reference) = &rule.reference else {
            continue;
        };
        if cols.per_group[..i]
            .iter()
            .any(|r| r.field() == rule.field())
        {
            continue;
        }
        ensure!(
            groups.len() == reference.groups,
            "per_group({}): expected {} matching groups, found {}",
            rule.field(),
            reference.groups,
            groups.len()
        );
        let slots: SmallVec<[usize; 3]> = (i..cols.per_group.len())
            .filter(|&j| cols.per_group[j].field() == rule.field())
            .collect();
        for (key, slot) in groups.iter() {
            let thresholds = &mut bounds[slot];
            let measures = reference.get(key).with_context(|| {
                format!(
                    "per_group({}): no reference for a matching group",
                    rule.field()
                )
            })?;
            if cols.bounds().min_prior_count.is_some() {
                thresholds.prior_count = measures.count();
            }
            for &j in &slots {
                let bound = measures
                    .bound(cols.per_group[j].measure)
                    .context("missing checked reference measure")?;
                thresholds.values[j] = bound.parts().0;
                if let MeanBound::Ratio { denominator, .. } = bound {
                    thresholds.denominator = Some(denominator);
                }
            }
        }
    }
    Ok(())
}

fn reduce<T: Default + Copy>(
    reader: &mut dyn Source,
    cols: &Columns,
    plan: &Plan,
    out: SummaryBytes<'_>,
    add: impl Fn(&mut T, i64, u32),
    finish: impl Fn(T) -> Result<Total>,
) -> Result<super::Outcome> {
    // Each scan uses one key table. Both populations use the same key
    // and the same group limit, independent of input and part order.
    // Slots are append-only. Pruning keys after the scan leaves existing
    // slots intact, including any prior observations and per-group bounds.
    let mut groups = keys::GroupKeys::default();
    let mut aggregates = Vec::new();
    let mut bounds = Vec::new();
    let mut comparisons: Vec<ComparisonGroup<T>> = Vec::new();
    let mut matched = 0;
    let mut prior_matched = 0;
    let only_key = cols.named_key().map(|(_, key)| key);
    let (mut fields, order) = Fields::new(cols);
    let paired = fields.prior.is_some();
    let pair_before_filter = cols.filters.pair_before_filter();
    // The compiled requirements also include cross-column filters and hits.
    let has_requirements = cols.filters.has_requirements();
    let has_bounds = !cols.per_group.is_empty();
    let width = fields.columns.len();
    let mut scratch = String::new();
    let input = visit(reader, cols.filters.input_counted, |line, n| {
        let mut de = serde_json::Deserializer::from_str(line);
        // Keep short tuples on the stack. Only the active slots take part
        // in missing-field checks and in the key sent to the group table.
        let mut single;
        let mut local;
        let mut wide;
        let parts = if width == 1 {
            single = Part::Missing;
            std::slice::from_mut(&mut single)
        } else if width <= GroupColumns::INLINE {
            local = [const { Part::Missing }; GroupColumns::INLINE];
            &mut local[..width]
        } else {
            wide = vec![Part::Missing; width];
            wide.as_mut_slice()
        };
        let (population, amount, contribution) = (&mut de)
            .deserialize_map(Row {
                fields: &mut fields,
                key: parts,
            })
            .with_context(|| format!("invalid record at row {n}"))?;
        de.end().with_context(|| format!("extra data at row {n}"))?;
        let compared = if has_requirements {
            fields.required.end_row(n)?
        } else {
            super::required::RowResult {
                keep: true,
                hit: true,
            }
        };
        let keep = population.keep
            && compared.keep
            && only_key
                .is_none_or(|wanted| matches!(&parts[0], Part::Text(text) if text == wanted));
        if population.period != Period::Other && (keep || pair_before_filter) {
            let key = keys::join(parts, &mut scratch);
            let count = if compared.hit { contribution } else { 0 };
            let slot = groups.slot(key)?;
            let first = slot == aggregates.len();
            if first {
                aggregates.push(T::default());
                if has_bounds {
                    bounds.push(fields.thresholds);
                    if paired {
                        comparisons.push(ComparisonGroup::default());
                    }
                }
            }
            let total = &mut aggregates[slot];
            if !has_bounds {
                add(total, amount, count);
                matched += 1;
            } else {
                let thresholds = &mut bounds[slot];
                if let Some(pairs) = &mut fields.required.pairs {
                    // The first excess group can appear before the limit check.
                    const { assert!(GROUP_LIMIT <= u32::MAX as usize) };
                    pairs.observe(n, slot as u32, population.period == Period::Prior)?;
                }
                if keep && population.period == Period::Prior {
                    let group = &mut comparisons[slot];
                    group.seen_prior = true;
                    add(&mut group.prior, amount, count);
                    prior_matched += 1;
                } else if keep {
                    if paired {
                        let group = &mut comparisons[slot];
                        if !group.seen_current {
                            // A prior or filtered row may have created the key.
                            // Only matching current rows can set column minima.
                            group.seen_current = true;
                            thresholds.values = fields.thresholds.values;
                            thresholds.denominator = fields.thresholds.denominator;
                        }
                    }
                    // A new slot already holds this row's bounds.
                    if !first {
                        thresholds.check(&fields.thresholds, n)?;
                    }
                    add(total, amount, count);
                    matched += 1;
                }
            }
            ensure!(
                slot < GROUP_LIMIT,
                "too many distinct groups (max {GROUP_LIMIT})"
            );
        } else if let Some(pairs) = &mut fields.required.pairs {
            pairs.skip();
        }
        Ok(())
    })?;
    let input_pairs = if pair_before_filter {
        Some(
            fields
                .required
                .pairs
                .as_ref()
                .expect("checked pair identity")
                .len(),
        )
    } else {
        None
    };
    fields.required.finish(input.rows)?;
    if paired {
        if let Some(pairs) = input_pairs {
            ensure!(
                pairs > 0,
                "jsonl.require_pairs: no input pairs in the two requested periods"
            );
            // Reuse the checked key slots. A group with no qualifying rows
            // on either side must never enter a ranking or a denominator.
            groups.retain(|slot| {
                let group = &comparisons[slot];
                group.seen_prior || group.seen_current
            });
        }
        if !pair_before_filter || !matches!(order, GroupOrder::ChangesOverUnion(_)) {
            ensure!(
                matched != 0 && prior_matched != 0,
                "same_metric needs matching rows for both current and prior values"
            );
        }
        for (_, slot) in groups.iter() {
            let thresholds = &mut bounds[slot];
            let group = &comparisons[slot];
            if matches!(order, GroupOrder::ChangesOverUnion(_)) {
                // Additive accumulators start at zero. Preserve the independent
                // presence flags even when a refund or count_if gives zero.
                thresholds.presence = Some(group.presence());
            } else {
                ensure!(
                    group.seen_current && group.seen_prior,
                    "same_metric needs identical current and prior group keys"
                );
            }
            thresholds.use_prior(finish(group.prior).context("invalid same_metric prior total")?);
        }
    }
    drop(comparisons);
    if has_bounds {
        apply_references(cols, &groups, &mut bounds)?;
    }
    let totals = || {
        groups
            .iter()
            .map(|(key, slot)| (key, aggregates[slot], bounds.get(slot)))
    };
    // Only share filters need a second walk over the existing group table.
    // No input replay or extra per-key storage. Empty input has no shares.
    let shares = if cols.bounds().has_shares() && matched != 0 {
        Some(ShareTotals::collect(
            cols,
            &mut totals().map(|(_, n, _)| finish(n)),
        )?)
    } else {
        None
    };
    // Groups can have different thresholds but share one bound hit
    // predicate. Check its feasibility only when a group requires a hit.
    let mut hit_checked = false;
    let mut items = totals().map(move |(key, n, thresholds)| {
        if let Some(t) = thresholds {
            t.validate(&mut hit_checked)?;
        }
        Ok(Item {
            key,
            total: finish(n)?,
            thresholds,
            score: (),
        })
    });
    let scan = Scan {
        input,
        matched,
        prior_matched: paired.then_some(prior_matched),
        input_pairs,
        order,
        shares,
        distinct: groups.len(),
    };
    rank(cols, plan, out, scan, &mut items)
}

struct Scan {
    input: super::Input,
    matched: u64,
    prior_matched: Option<u32>,
    input_pairs: Option<usize>,
    order: GroupOrder,
    shares: Option<ShareTotals>,
    distinct: usize,
}

// Keep the row loop specialized for its accumulator. From here on all
// rankings consume checked totals and borrow keys from the original table.
fn rank<'a>(
    cols: &Columns,
    plan: &Plan,
    out: SummaryBytes<'_>,
    scan: Scan,
    totals: &mut dyn Iterator<Item = Result<Item<'a>>>,
) -> Result<super::Outcome> {
    let Scan {
        input,
        matched,
        prior_matched,
        input_pairs,
        order,
        shares,
        distinct,
    } = scan;
    let limit = plan.limit;
    let capacity = match limit {
        GroupLimit::Top(k) | GroupLimit::WithTies(k) | GroupLimit::RejectSplitTies(k) => {
            k.min(distinct)
        }
        GroupLimit::All => 0,
    };
    let mut rankings = Rankings::new(order, cols.rank_source, capacity);
    let mut overall = match order {
        GroupOrder::ChangesWithOverall(field) => Some((field, ChangeTotals::default())),
        GroupOrder::ChangesOverUnion(field) => Some((
            field,
            ChangeTotals {
                by_presence: Some(ByPresence::default()),
                ..Default::default()
            },
        )),
        _ => None,
    };
    let mut groups = 0;
    let rules = cols.bounds();
    // Borrow keys from the group table only when the host needs an inventory.
    let mut qualifying = rules.group_keys_sha256.as_ref().map(|_| Vec::new());
    let sides = rules.change_keys_sha256.as_deref();
    let mut rising = sides
        .and_then(|s| s.increases.as_ref())
        .map(|pin| (pin, Vec::new()));
    let mut falling = sides
        .and_then(|s| s.decreases.as_ref())
        .map(|pin| (pin, Vec::new()));
    // A share check on the finished list needs a denominator, but does
    // not impose an extra predicate on each candidate.
    let group_shares = shares.as_ref().filter(|_| cols.bounds().has_group_shares());
    for item in totals {
        let item = item?;
        let Item {
            key,
            total,
            thresholds,
            ..
        } = item;
        if !total.meets_bounds(cols)
            || thresholds.is_some_and(|t| !t.meets_other_bounds(total))
            || group_shares.is_some_and(|s| !s.accepts(total))
        {
            continue;
        }
        // Include both observations of every eligible group before
        // removing equal scores or applying either list's cutoff.
        if let Some((field, totals)) = &mut overall {
            let thresholds = thresholds.expect("checked changes reference");
            let reference = thresholds.bound(RankSource::Changes.index());
            totals.add(
                total.measure(*field),
                reference.parts(),
                thresholds.presence,
            );
        }
        if let Some(candidate) = rankings.offer(item, cols, limit) {
            groups += 1;
            if let Some(keys) = &mut qualifying {
                keys.push(key);
            }
            // Use the exact comparison already made for the ranking.
            let side = match candidate {
                Candidate::Increase => &mut rising,
                Candidate::Decrease => &mut falling,
                Candidate::Ordinary => continue,
            };
            if let Some((_, keys)) = side {
                keys.push(key);
            }
        }
    }
    let change_counts = rankings.change_counts();
    if let Some(bounds) = rules.require_groups {
        bounds.check_groups(groups)?;
    }
    if let (Some(expected), Some(keys)) = (&rules.group_keys_sha256, qualifying) {
        keys::check_group_keys(cols.aggregate.fields().0, keys, expected.as_str())?;
    }
    for (name, side) in [(".increases", rising), (".decreases", falling)] {
        if let Some((pin, keys)) = side {
            keys::check_group_keys(cols.aggregate.fields().0, keys, pin.as_str())
                .with_context(|| format!("jsonl.require_group_keys on {name}"))?;
        }
    }
    let top = rankings.finish(limit, groups)?;
    let mut top_totals = None;
    let mut selected_limits = None;
    if !rules.require_top.is_empty() || !rules.require_selected.is_empty() {
        let all = ListTotals::collect(&top, &rules.require_selected);
        if !rules.require_top.is_empty() {
            top_totals = Some(TopTotals::check(&all, &rules.require_top, shares.as_ref())?);
        }
        if groups != 0 && !rules.require_selected.is_empty() {
            let limits = SelectedLimits::resolve(&rules.require_selected, shares.as_ref(), &all)?;
            if rules
                .require_selected
                .iter()
                .any(|r| matches!(r, TopRange::CountShare(_) | TopRange::SumShare(_)))
            {
                selected_limits = Some(limits);
            }
        }
    }
    let overall = overall.map(|(field, t)| t.finish(field)).transpose()?;
    let overall_changed = overall.as_ref().is_some_and(Overall::changed);
    let criteria = Criteria {
        cols,
        shares,
        top_totals,
        selected_limits,
        prior_matched,
        input_pairs,
        change_counts,
        overall,
        limit: report_limit(limit, order),
    };
    input
        .finish(matched, groups, top, criteria)
        .encode(plan, out, overall_changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{compile, Query};
    const SCRIPT: &str = include_str!("../../examples/files.mica");

    fn run(source: &str, data: &str) -> Result<serde_json::Value> {
        let p = compile(source)?;
        let Query::Records(_) = &p.query else {
            panic!("expected a records query")
        };
        let (json, _) =
            crate::stream::read_counted(&mut data.as_bytes(), &p, JsonIntegers::Numbers)?;
        Ok(serde_json::from_str(&json)?)
    }

    #[test]
    fn indicator_checks_misses_and_skipped_rows() -> Result<()> {
        use serde_json::json;
        let script = r#"jsonl.require_row(.code == 0)
jsonl.at_least(.code, 0)
jsonl.group_by(.app, indicator(.code == 1), .mean, with_ties(1))"#;
        let data = r#"{"app":"c","code":0}
{"app":"a","code":1}
{"app":"b","code":0}
{"app":"a","code":0}
{"app":"b","code":1}
{"app":"b","code":1}
{"app":"b","code":0}
{"app":"a","code":-1}"#;
        let report = run(script, data)?;
        assert_eq!(report["matched"], 7);
        assert_eq!(report["groups"], 3);
        assert_eq!(
            report["top"],
            json!([
                {"key":"a","sum":1,"count":2}, {"key":"b","sum":2,"count":4}
            ])
        );
        let check = format!("{script}\njsonl.require_range(.sum, 1, 2)\njsonl.at_least(.mean, 1)");
        assert!(run(&check, data)
            .unwrap_err()
            .to_string()
            .contains("group .sum"));
        let filtered =
            "jsonl.equals(.app, \"a\")\njsonl.group_by(.app, indicator(.code == 1), .mean, all)";
        for bad in [
            r#"{"app":"c"}"#,
            r#"{"app":"c","code":"0"}"#,
            r#"{"app":"c","code":0,"code":0}"#,
        ] {
            assert!(run(filtered, &format!("{data}\n{bad}")).is_err());
        }

        // The first row satisfies the presence check. Later comparisons
        // still need fresh operands even when JSON members change order.
        let fees = r#"jsonl.require_row(.paid == 8)
jsonl.require_range(.paid,0,.limit)
jsonl.at_least(.cap,.minimum)
jsonl.group_by(.app,indicator(.paid > .cap),.mean,all)"#;
        let rows = r#"{"app":"x","paid":8,"limit":10,"cap":6,"minimum":1}
{"minimum":1,"\u0063ap":9,"limit":10,"paid":9,"app":"x"}
{"paid":2,"app":"x","limit":3,"minimum":7,"cap":5}"#;
        let report = run(fees, rows)?;
        assert_eq!(report["top"], json!([{"key":"x","count":2,"sum":1}]));
        // A filtered row still has to pass the input contract.
        for invalid in [
            rows.replace("\"limit\":3", "\"limit\":1"),
            rows.replace("\"cap\":5", "\"cap\":5,\"\\u0063ap\":5"),
            rows.replace("\"minimum\":7,", ""),
            rows.replace("\"paid\":2", "\"paid\":\"2\""),
        ] {
            let error = run(fees, &invalid).unwrap_err().to_string();
            assert!(error.contains("row 3"), "{error}");
        }
        Ok(())
    }

    #[test]
    fn group_keys_stay_local_to_each_row() -> Result<()> {
        use serde_json::json;
        let data = r#"{"tool":"a\u002cb","id":-4,"team":"dev","zone":"x","n":5}
{"zone":"x","n":-2,"team":"dev","tool":"a,b","id":-4}
{"n":1,"team":"dev","tool":"b","id":0,"zone":"x"}"#;
        for (fields, key) in [
            (".tool", json!("a,b")),
            (".id:int", json!(-4)),
            ("[.tool,.id:int]", json!(["a,b", -4])),
            (
                "[.team,.tool,.id:int,.zone]",
                json!(["dev", "a,b", -4, "x"]),
            ),
        ] {
            let source = format!("jsonl.sum_by({fields},.n,1)");
            let report = run(&source, data)?;
            assert_eq!(report["groups"], 2);
            assert_eq!(report["top"], json!([{"key":key,"sum":3}]));
            for (bad, reason) in [
                (r#"{"n":0}"#, "missing grouping field"),
                (
                    r#"{"n":0,"tool":"a","\u0074ool":"b","id":1,"id":2}"#,
                    "duplicate grouping field",
                ),
            ] {
                let message = run(&source, &format!("{data}\n{bad}")).unwrap_err();
                let expected = format!("invalid record at row 4: {reason}");
                assert!(format!("{message:#}").contains(&expected), "{message:#}");
            }
        }
        // A text key can also be a predicate or part of a required row.
        // Both spellings of the escaped key must follow these checks.
        let filter = "jsonl.equals(.tool,\"b\")\njsonl.sum_by(.tool,.n,1)";
        let only = run(filter, data)?;
        assert_eq!(only["top"], json!([{"key":"b","sum":1}]));
        let required = "jsonl.require_row(.tool == \"a,b\",.n == 5)\njsonl.sum_by(.tool,.n,1)";
        assert_eq!(run(required, data)?["top"], json!([{"key":"a,b","sum":3}]));
        assert!(run(&required.replace("a,b", "missing"), data).is_err());
        for query in ["jsonl.sum_by(.tool,.n,1)", filter] {
            let err = run(query, r#"{"tool":" ","n":0}"#).unwrap_err();
            assert!(format!("{err:#}").contains("invalid group name .tool"));
        }
        // Revisit earlier keys before and after the small directory fills.
        // Equal byte lengths, common prefixes and escapes must not alias.
        let changes = r#"{"k":"aa","n":5}
{"k":"a","n":2}
{"k":"ab","n":3}
{"k":"ba","n":4}
{"k":"\u0061a","n":1}
{"k":"bb","n":10}
{"k":"a","n":9}
{"k":"ba","n":-2}
{"k":"\u0062b","n":-3}"#;
        let groups = run("jsonl.sum_by(.k,.n,all)", changes)?;
        assert_eq!(
            groups["top"],
            json!([
                {"key":"a","sum":11}, {"key":"bb","sum":7}, {"key":"aa","sum":6},
                {"key":"ab","sum":3}, {"key":"ba","sum":2}
            ])
        );

        // Exercise table growth and offsets beyond 64 KiB. Revisit the
        // first and last groups with escaped text and reversed field order.
        use std::fmt::Write;
        let tool = "茶".repeat(42);
        let mut rows = String::new();
        for id in 0..512 {
            writeln!(rows, r#"{{"tool":"{tool}","id":{id},"n":1}}"#)?;
        }
        let escaped = "\\u8336".repeat(42);
        for (id, n) in [(0, 2), (511, 3)] {
            writeln!(rows, r#"{{"n":{n},"id":{id},"tool":"{escaped}"}}"#)?;
        }
        let report = run("jsonl.sum_by([.tool,.id:int],.n,2)", &rows)?;
        assert_eq!(report["groups"], 512);
        assert_eq!(
            report["top"],
            json!([{"key":[tool,511],"sum":4},{"key":[tool,0],"sum":3}])
        );
        Ok(())
    }

    #[test]
    fn missing_fields() {
        let src = r#"jsonl.at_least(.ms, 50)
jsonl.equals(.stage, "check")
jsonl.sum_by(.tool, .units, 3)"#;
        let shared = src.replace(".ms", ".units").replace(".stage", ".tool");
        let first = r#"{"ms":60,"stage":"check","tool":"check","units":55}"#;
        // Missing fields are checked in a fixed order even on a nonmatching row.
        for (script, row, reason) in [
            (src, r#"{"extra":"unused"}"#, "grouping field .tool"),
            (src, r#"{"tool":"a"}"#, "integer field .ms"),
            (src, r#"{"tool":"a","ms":0}"#, "text filter field .stage"),
            (
                src,
                r#"{"tool":"a","ms":0,"stage":"other"}"#,
                "sum field .units",
            ),
            (&shared, r#"{"units":0}"#, "grouping field .tool"),
            (&shared, r#"{"tool":"a"}"#, "integer field .units"),
        ] {
            let error = run(script, &format!("{first}\n{row}")).unwrap_err();
            assert_eq!(
                format!("{error:#}"),
                format!(
                    "invalid record at row 2: missing {reason} at line 1 column {}",
                    row.len()
                )
            );
        }
        let none = run(&shared, r#"{"tool":"a","units":0}"#).unwrap();
        assert_eq!(none["matched"], 0);
    }

    #[test]
    fn combined_filters() {
        let src = include_str!("../../examples/slow-checks.mica");
        let data = r#"{"stage":"check","duration_ms":50,"tool":"a","units":2}
{"units":-2,"tool":"a","duration_ms":51,"stage":"ch\u0065ck"}
{"stage":"check","duration_ms":49,"tool":"a","units":100}
{"stage":"compile","duration_ms":50,"tool":"b","units":100}"#;
        let sum = src.replace("count_by(slow, .tool", "sum_by(slow, .tool, .units");
        let result = run(&sum, data).unwrap();
        assert_eq!(result["matched"], 2);
        assert_eq!(result["top"], serde_json::json!([{"key":"a","sum":0}]));
        let shared = sum.replace(".tool, .units", ".stage, .duration_ms");
        assert_eq!(
            run(&shared, data).unwrap()["top"],
            serde_json::json!([{"key":"check","sum":101}])
        );
        let named = src.replace(
            "count_by(slow, .tool, 5)",
            r#"count_value(slow, .tool, "a")"#,
        );
        assert_eq!(
            run(&named, data).unwrap()["top"],
            serde_json::json!([{"key":"a","count":2}])
        );
        assert_eq!(
            run(&named.replace("\"a\"", "\"b\""), data).unwrap()["matched"],
            0
        );

        // A failed comparison must not hide a missing, repeated or mistyped column.
        for bad in [
            r#"{"stage":"other","tool":"x","units":0}"#,
            r#"{"duration_ms":0,"tool":"x","units":0}"#,
            r#"{"stage":"other","duration_ms":null,"tool":"x","units":0}"#,
            r#"{"duration_ms":0,"stage":0,"tool":"x","units":0}"#,
            r#"{"duration_ms":0,"stage":"a","st\u0061ge":"b","tool":"x","units":0}"#,
            r#"{"stage":"other","duration_ms":0,"duration_ms":1,"tool":"x","units":0}"#,
            r#"{"stage":"other","duration_ms":0,"units":0}"#,
            r#"{"stage":"other","duration_ms":0,"tool":"x"}"#,
        ] {
            let err = run(&sum, &format!("{data}\n{bad}")).unwrap_err();
            assert!(err.to_string().contains("row 5"), "{err}");
        }
    }

    #[test]
    fn cutoff_changes_discard_only_obsolete_peers() {
        // Start with a long tie in reverse key order. Improve the cutoff
        // first on the secondary field, then on the primary one.
        let keys: Vec<_> = (0..40).rev().map(|n| format!("k{n:02}")).collect();
        let limit = GroupLimit::WithTies(3);
        let mut ranking = Ranking {
            items: Vec::with_capacity(3),
            split: false,
            order: SortFields {
                primary: SortField::Desc(GroupField::Sum),
                secondary: Some(SortField::Desc(GroupField::Count)),
                rank_source: None,
            },
        };
        let guarded = GroupLimit::RejectSplitTies(3);
        let mut fixed = Ranking {
            items: Vec::with_capacity(3),
            split: false,
            order: ranking.order,
        };
        let mut reference = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let (sum, count) = match i {
                0..=26 => (8, 1),
                27..=31 => (8, 2),
                32..=36 => (9, 1),
                37 => (7, 9),
                _ => (10, 1),
            };
            let item = Item {
                key,
                total: Total::Both { count, sum },
                thresholds: None,
                score: (),
            };
            ranking.offer(item, limit);
            fixed.offer(item, guarded);
            reference.push((sum, count, key.as_str()));
            reference.sort_by_key(|&(sum, count, key)| (std::cmp::Reverse((sum, count)), key));
            let (s, c, _) = reference[2.min(i)];
            let wanted = reference.iter().take_while(|&&(a, b, _)| (a, b) >= (s, c));
            assert_eq!(ranking.items.len(), wanted.count(), "after group {i}");
            assert_eq!(fixed.split, ranking.items.len() > 3, "after group {i}");
            assert_eq!(fixed.items.capacity(), 3);
            assert!(fixed
                .items
                .iter()
                .map(|v| v.key)
                .eq(reference.iter().take(3).map(|v| v.2)));
            assert!(ranking
                .items
                .iter()
                .take(3)
                .map(|v| v.key)
                .eq(reference.iter().take(3).map(|v| v.2)));
        }
        assert!(fixed.finish(guarded).is_err());
        let top = ranking.finish(limit).unwrap();
        assert_eq!(top.len(), 7);
        assert!(top
            .iter()
            .map(|v| v.key)
            .eq(reference.iter().take(7).map(|v| v.2)));
    }

    #[test]
    fn bounded_ranking_matches_full_sort() -> Result<()> {
        let mut data = String::new();
        let mut reference = Vec::new();
        for i in (0..37).rev() {
            let key = format!("task-{i}");
            let n = 1 + i % 5;
            for _ in 0..n {
                data.push_str(&format!("{{\"k\":\"{key}\",\"n\":1}}\n"));
            }
            reference.push((key, n));
        }
        reference.sort_by_key(|(key, n)| (std::cmp::Reverse(*n), key.clone()));
        for (op, field) in [("count_by(.k", "count"), ("sum_by(.k, .n", "sum")] {
            for limit in [1, 3, 20] {
                for minimum in [None, Some(2), Some(5), Some(6)] {
                    let mut src = format!("jsonl.{op}, {limit})");
                    if let Some(n) = minimum {
                        src.push_str(&format!("\njsonl.at_least(.{field}, {n})"));
                    }
                    let report = run(&src, &data)?;
                    let qualifying = reference.iter().filter(|(_, n)| *n >= minimum.unwrap_or(0));
                    assert_eq!(report["groups"], qualifying.clone().count());
                    let actual = report["top"].as_array().unwrap().iter().map(|item| {
                        (
                            item["key"].as_str().unwrap().to_owned(),
                            item[field].as_i64().unwrap(),
                        )
                    });
                    assert!(actual.eq(qualifying.take(limit).cloned()), "{src}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn counting_does_not_filter_rows_or_skip_validation() -> Result<()> {
        let data = r#"{"k":"a","v":5,"m":2,"s":"yes"}
{"k":"a","v":-1,"m":3,"s":"no"}
{"k":"z","v":8,"m":1,"s":"no"}"#;
        let src = "jsonl.at_least(.m, 1)\njsonl.group_by(.k, .v, .count, 2, count_if(.m >= 2))";
        let report = run(src, data)?;
        assert_eq!(report["matched"], 3);
        assert_eq!(report["groups"], 2);
        assert_eq!(
            report["top"],
            serde_json::json!([
                {"key":"a","count":2,"sum":4},{"key":"z","count":0,"sum":8}
            ])
        );
        let by_sum = src.replace(".count,", ".sum,");
        assert_eq!(run(&by_sum, data)?["top"][0]["key"], "z");
        let by_text = src.replace(".m >= 2", r#".s == "yes""#);
        let one = run(&by_text, data)?;
        assert_eq!(
            one["top"][0],
            serde_json::json!({"key":"a","count":1,"sum":4})
        );
        let same = format!("jsonl.equals(.s, \"yes\")\n{by_text}");
        assert_eq!(run(&same, data)?["matched"], 1);
        for bad in [
            r#"{"k":"b","v":0,"m":0}"#,
            r#"{"k":"b","v":0,"m":0,"s":2}"#,
            r#"{"k":"b","v":0,"m":0,"s":"no","\u0073":"yes"}"#,
        ] {
            let err = run(&by_text, &format!("{data}\n{bad}")).unwrap_err();
            assert!(err.to_string().contains("row 4"), "{err}");
        }
        let overflow = format!("{data}\n{{\"k\":\"z\",\"v\":9223372036854775807,\"m\":1}}");
        let err = run(&format!("{src}\njsonl.at_least(.count, 1)"), &overflow).unwrap_err();
        assert!(err.to_string().contains("outside signed 64-bit range"));
        Ok(())
    }

    #[test]
    fn rank_by_one_measure_and_validate_both() -> Result<()> {
        let data = r#"{"k":"z","v":4}
{"k":"a","v":3}
{"k":"z","v":-1}
{"k":"b","v":4}
{"k":"b","v":1}
{"k":"b","v":-3}"#;
        let by_sum = "jsonl.at_least(.v, -1)\njsonl.group_by(.k, .v, .sum, 2)";
        let by_count = by_sum.replace(".sum,", ".count,");
        let report = run(by_sum, data)?;
        assert_eq!(report["groups"], 3);
        assert_eq!(report["matched"], 5);
        // a wins the tie with z despite its smaller count.
        assert_eq!(
            report["top"],
            serde_json::json!([
                {"key":"b","count":2,"sum":5},{"key":"a","count":1,"sum":3}
            ])
        );
        let report = run(&by_count, data)?;
        assert_eq!(
            report["top"],
            serde_json::json!([
                {"key":"b","count":2,"sum":5},{"key":"z","count":2,"sum":3}
            ])
        );
        let filtered = "jsonl.group_by(.k, .v, .count, 1)\njsonl.at_least(.count, 3)";
        let extra = r#"{"k":"x","v":9223372036854775807}
{"k":"x","v":1}"#;
        let bad = format!("{data}\n{extra}");
        let err = run(filtered, &bad).unwrap_err();
        assert!(err.to_string().contains("outside signed 64-bit range"));
        let adjusted = format!("{bad}\n{{\"k\":\"x\",\"v\":-1}}");
        let report = run(filtered, &adjusted)?;
        assert_eq!(report["groups"], 2);
        // b wins the count tie with x even though x has the largest possible sum.
        assert_eq!(
            report["top"],
            serde_json::json!([{"key":"b","count":3,"sum":2}])
        );
        assert!(run(filtered, &format!("{adjusted}\n{{\"k\":\"x\"}}")).is_err());
        Ok(())
    }

    #[test]
    fn validate_even_excluded_totals() {
        let script = "jsonl.sum_by(.key, .units, 1)\njsonl.at_least(.sum, -2)";
        let data = r#"{"key":"a","units":-2}
{"key":"b","units":-4}
{"key":"b","units":1}"#;
        let report = run(script, data).unwrap();
        assert_eq!(report["groups"], 1);
        assert_eq!(report["top"], serde_json::json!([{"key":"a","sum":-2}]));
        let extra = r#"{"key":"b","units":-9223372036854775808}"#;
        let err = run(script, &format!("{data}\n{extra}")).unwrap_err();
        assert!(err.to_string().contains("outside signed 64-bit range"));
        let bad = r#"{"key":"b"}"#;
        let err = run(script, &format!("{data}\n{bad}")).unwrap_err();
        assert!(err.to_string().contains("row 4"));
    }

    #[test]
    fn sum_value_before_ranking() {
        let src = r#"jsonl.at_least(.n, -3)
jsonl.equals(.phase, "check")
jsonl.sum_value(.name, .n, "a, b")"#;
        let data = r#"{"name":"a, b","phase":"check","n":3}
{"name":"a, \u0062","phase":"check","n":-3}
{"name":"a, b","phase":"check","n":-4}
{"name":"a, b","phase":"other","n":7}
{"name":"other","phase":"check","n":9}"#;
        let hit = run(src, data).unwrap();
        assert_eq!(hit["matched"], 2);
        assert_eq!(hit["groups"], 1);
        assert_eq!(hit["top"], serde_json::json!([{"key":"a, b","sum":0}]));
        let miss = run(&src.replace("a, b", "absent"), data).unwrap();
        assert_eq!(miss["only_key"], "absent");
        assert_eq!(miss["matched"], 0);
        assert_eq!(miss["groups"], 0);
        assert_eq!(miss["top"], serde_json::json!([]));

        // Only selected amounts accumulate, but each row must still be well typed.
        let large = r#"{"name":"other","phase":"check","n":9223372036854775807}"#;
        let more = format!("{data}\n{large}");
        assert_eq!(run(src, &more).unwrap()["top"], hit["top"]);
        assert!(run(&src.replace("a, b", "other"), &more).is_err());
        for bad in [
            r#"{"name":"other","phase":"check"}"#,
            r#"{"name":"other","phase":"check","n":"3"}"#,
            r#"{"name":"other","phase":"check","n":0,"n":1}"#,
        ] {
            assert!(run(src, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sum_by_size() {
        let data = include_str!("../../examples/files.jsonl");
        let script = include_str!("../../examples/size.mica");
        let a = run(script, data).unwrap();
        assert_eq!(
            a,
            serde_json::json!({
                "rows":6, "matched":4, "groups":3, "input_bytes":data.len(),
                "sum_by":"extension", "value":"bytes", "at_least":{"field":"bytes","value":1024},
                "top":[{"key":"map","sum":8192},{"key":"js","sum":6144},{"key":"css","sum":1024}]
            })
        );
        let other = data.replace("4096", "8192");
        assert_eq!(run(SCRIPT, data).unwrap(), run(SCRIPT, &other).unwrap());
        let b = run(script, &other).unwrap();
        assert_eq!(b["top"][0], serde_json::json!({"key":"js","sum":10240}));
        let empty = run(&script.replace("1024", "8193"), data).unwrap();
        assert_eq!(empty["top"], serde_json::json!([]));
        assert_eq!(empty["matched"], 0);
        let same_key = script.replace(
            "at_least(rows, .bytes, 1024)",
            r#"equals(rows, .extension, "css")"#,
        );
        assert_eq!(run(&same_key, data).unwrap()["top"][0]["sum"], 1984);
        let gate = script.replace(".bytes, 1024", ".n, 1");
        let row = r#"{"n":1,"bytes":-3,"extension":"js"}"#;
        assert_eq!(run(&gate, row).unwrap()["top"][0]["sum"], -3);
        for bad in [
            r#"{"n":0,"extension":"js"}"#,
            r#"{"n":0,"extension":"js","bytes":0.5}"#,
            r#"{"n":0,"extension":"js","bytes":null}"#,
            r#"{"n":0,"extension":"js","bytes":1,"b\u0079tes":2}"#,
            r#"{"n":0,"extension":"js","bytes":9223372036854775808}"#,
            r#"{"n":1,"extension":0,"bytes":4}"#,
        ] {
            assert!(run(&gate, &format!("{row}\n{bad}"))
                .unwrap_err()
                .to_string()
                .contains("row 2"));
        }
        assert!(run(script, r#"{"bytes":2,"bytes":3,"extension":"js"}"#).is_err());
    }

    #[test]
    fn sum_range_and_ties() {
        let script = "r = jsonl.read(run)\ns = jsonl.sum_by(r, .k, .v, 1)\nreturn report(run, s)";
        let row = |k: &str, v: i64| format!("{{\"k\":\"{k}\",\"v\":{v}}}\n");
        let zeros = row("b", 1) + &row("b", -1) + &row("a", 0) + &row("c", -2);
        let report = run(script, &zeros).unwrap();
        assert_eq!(report["matched"], 4);
        assert_eq!(report["groups"], 3);
        assert_eq!(report["top"], serde_json::json!([{"key":"a","sum":0}]));
        let max = row("x", i64::MAX) + &row("x", 1);
        assert!(run(script, &max).is_err());
        let restored = max + &row("x", -1);
        assert_eq!(run(script, &restored).unwrap()["top"][0]["sum"], i64::MAX);
        let net = "jsonl.group_by(.k, .v, .sum, 1, count_if(.v >= 1))\njsonl.at_least(.sum, 1)";
        let edge = 1_i64 << 53;
        let charge = row("x", edge + 1);
        let refund = row("x", -edge);
        for data in [charge.clone() + &refund, refund + &charge] {
            assert_eq!(
                run(net, &data).unwrap()["top"],
                serde_json::json!([{"key":"x","count":1,"sum":1}])
            );
        }
        assert_eq!(
            run(net, &restored).unwrap()["top"],
            serde_json::json!([{"key":"x","count":2,"sum":i64::MAX}])
        );
        let min = row("x", i64::MIN);
        assert_eq!(run(script, &min).unwrap()["top"][0]["sum"], i64::MIN);
        let hidden = row("b", 1) + &min + &row("x", -1);
        assert!(run(script, &hidden)
            .unwrap_err()
            .to_string()
            .contains("group sum"));
    }

    #[test]
    fn counts_before_limit() {
        let data = include_str!("../../examples/files.jsonl");
        let two = run(&SCRIPT.replace("3)", "2)"), data).unwrap();
        assert_eq!(
            two,
            serde_json::json!({"rows":6,"matched":4,"groups":3,
            "top":[{"key":"js","count":2},{"key":"css","count":1}],
            "count_by":"extension","at_least":{"field":"bytes","value":1024},
            "input_bytes":data.len()})
        );
        let empty = run(&SCRIPT.replace("1024", "8193"), data).unwrap();
        assert_eq!(empty["groups"], 0);
        assert_eq!(empty["matched"], 0);
        let src = "r = jsonl.read(run)\ns = jsonl.count_by(r, .status, 1)\nreturn report(run, s)";
        let all = run(src, include_str!("../../examples/ci.jsonl")).unwrap();
        assert_eq!(all["matched"], 6);
        assert_eq!(all["top"], serde_json::json!([{"key":"failed","count":4}]));
        assert!(all.get("at_least").is_none());
    }

    #[test]
    fn text_matches() {
        let src = include_str!("../../examples/skipped.mica");
        let data = r#"{"status":"skipped","signature":"b","extra":{"status":"passed"}}
{"signature":"a","status":"sk\u0069pped"}
{"status":"Skipped","signature":"c"}
{"status":" skipped","signature":"d"}
{"status":"","signature":"e"}"#;
        let s = run(&src.replace("5)", "1)"), data).unwrap();
        assert_eq!(
            s,
            serde_json::json!({"rows":5, "matched":2, "groups":2, "input_bytes":data.len(),
            "top":[{"key":"a","count":1}],"count_by":"signature","equals":{"field":"status","value":"skipped"}})
        );
        let blank = run(&src.replace("\"skipped\"", "\"\""), data).unwrap();
        assert_eq!(blank["top"], serde_json::json!([{"key":"e","count":1}]));
        let same = src.replace(".signature", ".status");
        let v = run(&same, include_str!("../../examples/ci.jsonl")).unwrap();
        assert_eq!(v["top"], serde_json::json!([{"key":"skipped","count":1}]));
        assert!(run(&same, data).is_err()); // Blank grouping key even on a nonmatch.
        for bad in [
            r#"{"signature":"test"}"#,
            r#"{"status":"passed"}"#,
            r#"{"status":null,"signature":"x"}"#,
            r#"{"status":0,"signature":"x"}"#,
            r#"{"status":"passed","signature":0}"#,
            r#"{"status":"passed","st\u0061tus":"skipped","signature":"x"}"#,
        ] {
            let err = run(src, &format!("{data}\n{bad}")).unwrap_err();
            assert!(err.to_string().contains("row 6"), "{bad}");
        }
    }

    #[test]
    fn count_value_before_ranking() {
        let src = include_str!("../../examples/publish.mica");
        let data = include_str!("../../examples/six.jsonl");
        let plain = include_str!("../../examples/skipped.mica");
        let other = data.replace("publish", "preview");
        assert_eq!(run(plain, data).unwrap(), run(plain, &other).unwrap());
        let both = format!("{data}{data}");
        let s = run(src, &both).unwrap();
        assert_eq!(
            s,
            serde_json::json!({"rows":12, "matched":2, "groups":1,
            "input_bytes":both.len(), "top":[{"key":"publish","count":2}],
            "count_by":"signature","only_key":"publish","equals":{"field":"status","value":"skipped"}})
        );
        let none = run(src, &other).unwrap();
        assert_eq!(none["only_key"], "publish");
        assert_eq!(none["matched"], 0);
        assert_eq!(none["groups"], 0);
        assert_eq!(none["top"], serde_json::json!([]));

        let css = SCRIPT.replace(
            "count_by(large, .extension, 3)",
            r#"count_value(large, .extension, "css")"#,
        );
        assert_eq!(
            run(&css, include_str!("../../examples/files.jsonl")).unwrap()["matched"],
            1
        );
        let same = src.replace(r#".signature, "publish""#, r#".status, "skipped""#);
        assert_eq!(run(&same, data).unwrap()["matched"], 6);
        let unfiltered =
            "r = jsonl.read(run)\nx = jsonl.count_value(r, .k, \"a, 跳\")\nreturn report(run, x)";
        assert_eq!(
            run(unfiltered, r#"{"k":"a, \u8df3"}"#).unwrap()["matched"],
            1
        );
        for invalid in [
            r#"{"status":"passed","signature":false}"#,
            r#"{"status":"passed","signature":" "}"#,
            r#"{"status":"passed"}"#,
            r#"{"signature":"other","status":0}"#,
            r#"{"signature":"other","signature":"publish","status":"skipped"}"#,
        ] {
            assert!(run(src, invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn selected_columns_only() {
        let data = r#"{"note":[true,{"bytes":0}],"extension":"构建","bytes":-1}
{"bytes":0,"\u0065xtension":"\u6784\u5efa"}
{"bytes":-2,"extension":"ignore"}"#;
        let v = run(&SCRIPT.replace("1024", "-1"), data).unwrap();
        assert_eq!(v["top"], serde_json::json!([{"key":"构建","count":2}]));
        // The amount is also a comparison operand. A later, filtered
        // record cannot reuse or overwrite an earlier row's limit.
        let rule =
            "jsonl.equals(.team,\"a\")\njsonl.above(.bytes,.cap)\njsonl.sum_by(.team,.bytes,1)";
        let good = r#"{"cap":3,"team":"a","bytes":4}"#;
        for tail in [
            r#"{"team":"b","bytes":5}"#,
            r#"{"team":"b","bytes":5,"cap":3,"\u0063ap":4}"#,
        ] {
            let err = run(rule, &format!("{good}\n{tail}")).unwrap_err();
            assert!(err.to_string().contains("row 2"), "{err:#}");
        }
        let next = r#"{"team":"a","bytes":9,"cap":10}"#;
        let report = run(rule, &format!("{good}\n{next}")).unwrap();
        assert_eq!(report["top"], serde_json::json!([{"key":"a","sum":4}]));
        // Both selected fields are required even for a filtered row.
        for bad in [
            r#"{"bytes":0}"#,
            r#"{"extension":"js"}"#,
            r#"{"extension":"js","bytes":"1024"}"#,
            r#"{"bytes":0,"extension":false}"#,
            r#"{"extension":"js","bytes":1,"bytes":2}"#,
            r#"{"extension":"js","bytes":0,"extension":"css"}"#,
            r#"{"extension":" ","bytes":0}"#,
            r#"{"extension":"js","bytes":0} {}"#,
        ] {
            let input = format!("{data}\n{bad}");
            assert!(
                run(SCRIPT, &input)
                    .unwrap_err()
                    .to_string()
                    .contains("row 4"),
                "{bad}"
            );
        }
    }
}
