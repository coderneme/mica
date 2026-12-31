//! Bind a small complete summary as data. The host approves its source
//! and period. Mica checks the shape, typed keys and required measures.
//! same_metric also checks the bound row filters and the value column.
use super::*;
use crate::{integers::WideField, stream::ReferenceKey, ExpectedRequest, InputSha256};
use serde::{
    de::{value::MapAccessDeserializer, DeserializeSeed, MapAccess, Visitor},
    Deserializer,
};
use serde_json::{value::RawValue, Value};
use std::collections::BTreeMap;

/// Identity of the exact summary bytes and size of the checked key set.
/// Only the selected thresholds travel with individual ranked groups.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GroupReference {
    pub sha256: InputSha256,
    pub groups: usize,
    /// This measure also checks the row selection and any value column.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub same_metric: bool,
    /// If present, the host resolved this exact job and request from its store.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Box<ExpectedRequest>>,
    #[serde(skip)]
    values: Arc<BTreeMap<String, MeasuresByKey>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct MeasuresByKey {
    // A hit count of zero still belongs to a present group.
    count: Option<u32>,
    // The bound report supplies either sums or maxima. Check the
    // requested measure and every item before sharing this slot.
    amount: Option<i64>,
}

impl MeasuresByKey {
    pub(crate) fn count(&self) -> Option<u32> {
        self.count
    }

    pub(crate) fn bound(&self, measure: GroupField) -> Option<MeanBound> {
        Some(match measure {
            GroupField::Count => MeanBound::Integer(self.count?.into()),
            GroupField::Sum | GroupField::Max => MeanBound::Integer(self.amount?),
            GroupField::Mean => MeanBound::Ratio {
                numerator: self.amount?,
                denominator: NonZeroU32::new(self.count?)?,
            },
        })
    }
}

impl GroupReference {
    pub(crate) fn get(&self, key: &str) -> Option<&MeasuresByKey> {
        self.values.get(key)
    }
}

// Deserialize fixed fields directly, so duplicate key, sum, count or
// grouping declarations cannot silently take their last value.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn sum<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    WideField("sum").deserialize(d).map(Some)
}

fn peak<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    WideField("max").deserialize(d).map(Some)
}

// Serde also accepts positional arrays for structs. In a forwarded report
// [key, sum, count] can look just like [key, count, sum], even after checking
// the total count. Keep the original map so duplicate fields stay visible.
pub(crate) struct Named<T>(pub(crate) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Named<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Fields<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Fields<T> {
            type Value = Named<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object with named report fields")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Named)
            }
        }
        d.deserialize_map(Fields(std::marker::PhantomData))
    }
}

fn named<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Named::deserialize(d).map(|v| v.0)
}

// Read a predicate as typed fields as well. Going through a JSON object
// would silently discard an earlier duplicate field or comparison value.
fn integer_condition<'de, D: Deserializer<'de>>(d: D) -> Result<Condition<i64>, D::Error> {
    let Condition { field, value }: Condition<Value> = named(d)?;
    let value = WideField("value")
        .deserialize(value)
        .map_err(serde::de::Error::custom)?;
    Ok(Condition { field, value })
}

#[derive(Deserialize)]
struct IntegerCondition(#[serde(deserialize_with = "integer_condition")] Condition<i64>);

// A row filter can explain rows != matched only if it is a nonempty,
// typed condition from the report format. per_group allows a different
// selection. same_metric additionally compares every bound operand.
fn check_filter<T: serde::de::DeserializeOwned, U: PartialEq>(
    name: &str,
    raw: Option<&RawValue>,
    expected: Option<&[U]>,
    decode: fn(T) -> U,
    mut valid: impl FnMut(U) -> bool,
) -> Result<()> {
    let mismatch = || match expected {
        Some(_) => format!("same_metric requires matching {name} row filters"),
        None => format!("invalid reference {name} row filters"),
    };
    let Some(raw) = raw else {
        ensure!(expected.is_none_or(<[_]>::is_empty), mismatch());
        return Ok(());
    };
    let many;
    let items = if raw.get().starts_with('[') {
        many = serde_json::from_str::<Vec<&RawValue>>(raw.get()).with_context(mismatch)?;
        ensure!(many.len() >= 2, mismatch());
        &many[..]
    } else {
        std::slice::from_ref(&raw)
    };
    ensure!(expected.is_none_or(|e| e.len() == items.len()), mismatch());
    for (i, item) in items.iter().enumerate() {
        ensure!(item.get().starts_with('{'), mismatch());
        let bound = decode(serde_json::from_str(item.get()).with_context(mismatch)?);
        ensure!(
            expected.is_none_or(|e| e[i] == bound) && valid(bound),
            mismatch()
        );
    }
    Ok(())
}

// This encoding belongs only to quote_wide reports.
#[derive(Deserialize)]
#[serde(remote = "CountIf", rename_all = "snake_case")]
enum MeasureTest {
    AtLeast(#[serde(deserialize_with = "integer_condition")] Condition<i64>),
    Above(#[serde(deserialize_with = "integer_condition")] Condition<i64>),
    Equals(#[serde(deserialize_with = "named")] Condition<String>),
    EqualsInt(#[serde(deserialize_with = "integer_condition")] Condition<i64>),
    CompareInt(#[serde(deserialize_with = "named")] ColumnTest),
}

fn measure_test<'de, D: Deserializer<'de>>(d: D) -> Result<Option<CountIf>, D::Error> {
    MeasureTest::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    key: Value,
    #[serde(default, deserialize_with = "present")]
    count: Option<u32>,
    #[serde(default, deserialize_with = "sum")]
    sum: Option<i64>,
    #[serde(default, deserialize_with = "peak")]
    max: Option<i64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Keys {
    Text(String),
    Texts(Vec<String>),
    Column(Named<Selected>),
    Columns(Vec<Named<Selected>>),
}

// Decode the exact grouping carried by a waiting report. Numeric columns
// require type information on *every* component. Never infer types by
// inspecting the digits in a delivered key.
pub(crate) fn review_columns(summary: &Value) -> Result<Vec<Selected>> {
    let mut fields = ["count_by", "sum_by", "max_by", "group_by"]
        .into_iter()
        .filter_map(|name| summary.get(name));
    let layout = fields.next().context("missing grouping fields")?;
    ensure!(fields.next().is_none(), "ambiguous grouping fields");
    decode_columns(layout)
}

pub(super) fn decode_columns(layout: &Value) -> Result<Vec<Selected>> {
    let text = |name: String| Selected {
        field: name.into(),
        kind: Kind::Text,
    };
    let keys = Keys::deserialize(layout).context("invalid grouping fields")?;
    let typed = matches!(keys, Keys::Column(_) | Keys::Columns(_));
    let cols = match keys {
        Keys::Text(name) => vec![text(name)],
        Keys::Texts(names) => names.into_iter().map(text).collect(),
        Keys::Column(col) => vec![col.0],
        Keys::Columns(cols) => cols.into_iter().map(|col| col.0).collect(),
    };
    ensure!(
        !cols.is_empty()
            && layout.is_array() == (cols.len() > 1)
            && typed == cols.iter().any(|c| c.kind == Kind::Int),
        "invalid grouping layout"
    );
    let mut names = std::collections::HashSet::new();
    ensure!(
        cols.iter()
            .all(|c| identifier(&c.field) && names.insert(c.field.as_ref())),
        "invalid or duplicate grouping field"
    );
    Ok(cols)
}

impl Keys {
    // require_unique lists typed fields in canonical name order, even for
    // one column. A hidden field can distinguish two rows in the same group.
    fn identity_positions(&self, group: &GroupColumns) -> Result<Option<Vec<usize>>> {
        let Keys::Columns(fields) = self else {
            bail!("reference require_unique needs named identity fields");
        };
        ensure!(!fields.is_empty(), "empty reference require_unique");
        let mut positions = Vec::new();
        let mut previous = None;
        for Named(field) in fields {
            let name = field.field.as_ref();
            ensure!(
                identifier(name) && previous.is_none_or(|p| p < name),
                "invalid or unsorted reference identity field"
            );
            previous = Some(name);
            if let Some(i) = group.position(name) {
                ensure!(
                    field.kind == group.columns()[i].kind,
                    "reference identity type mismatch for .{name}"
                );
                positions.push(i);
            }
        }
        Ok((positions.len() == fields.len()).then_some(positions))
    }

    // Mirror GroupColumns::serialize. Resolve the whole layout once,
    // without rebuilding either side as a JSON value.
    fn matches(&self, group: &GroupColumns) -> bool {
        let cols = group.columns();
        match (self, cols, group.needs_key_types()) {
            (Self::Text(name), [col], false) => name == col.field.as_ref(),
            (Self::Texts(names), [_, _, ..], false) => names
                .iter()
                .map(String::as_str)
                .eq(cols.iter().map(|c| c.field.as_ref())),
            (Self::Column(col), [expected], true) => &col.0 == expected,
            (Self::Columns(keys), [_, _, ..], true) => keys.iter().map(|c| &c.0).eq(cols),
            _ => false,
        }
    }
}

// Preserve column endpoints. A delivered composite key may contain both sides.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequiredRange<'a> {
    #[serde(default, deserialize_with = "present")]
    field: Option<String>,
    #[serde(borrow)]
    min: &'a RawValue,
    #[serde(borrow)]
    max: &'a RawValue,
    #[serde(default, deserialize_with = "present")]
    complete: Option<bool>,
}

impl RequiredRange<'_> {
    fn constants(&self, mut at_least: impl FnMut(&str, &str)) -> Result<IntegerBounds> {
        let column = self
            .field
            .as_deref()
            .filter(|_| self.complete != Some(true));
        let min = endpoint(self.min, "min", column, i64::MIN, &mut at_least)?;
        let max = endpoint(self.max, "max", column, i64::MAX, |field, max| {
            at_least(max, field)
        })?;
        ensure!(min <= max, "reference range minimum exceeds maximum");
        Ok(IntegerBounds { min, max })
    }
}

fn endpoint(
    raw: &RawValue,
    side: &'static str,
    column: Option<&str>,
    open: i64,
    compare: impl FnOnce(&str, &str),
) -> Result<i64> {
    if let Some(owner) = column.filter(|_| raw.get().starts_with('{')) {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Field {
            field: String,
        }
        let Named(other) = serde_json::from_str::<Named<Field>>(raw.get())?;
        ensure!(
            identifier(&other.field) && other.field != owner,
            "invalid reference range column"
        );
        compare(owner, &other.field);
        return Ok(open);
    }
    Ok(WideField(side).deserialize(&mut serde_json::Deserializer::from_str(raw.get()))?)
}

// A requirement describes one row. Decode it with the same predicates as
// the row filters, which describe every contributing row.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Predicates<'a> {
    #[serde(default, borrow, deserialize_with = "present")]
    at_least: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    above: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    equals: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    equals_int: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    compare_int: Option<&'a RawValue>,
}

impl Predicates<'_> {
    fn is_empty(&self) -> bool {
        self.at_least.is_none()
            && self.above.is_none()
            && self.equals.is_none()
            && self.equals_int.is_none()
            && self.compare_int.is_none()
    }
}

#[derive(Deserialize)]
struct Report<'a> {
    rows: u32,
    matched: u32,
    groups: usize,
    limit: String,
    #[serde(default, deserialize_with = "present")]
    require_groups: Option<Named<IntegerBounds>>,
    #[serde(default, deserialize_with = "present")]
    group_keys_sha256: Option<String>,
    top: Vec<Named<Item>>,
    output_integers: JsonIntegers,
    input_bytes: u64,
    #[serde(default, deserialize_with = "present")]
    sum_by: Option<Keys>,
    #[serde(default, deserialize_with = "present")]
    max_by: Option<Keys>,
    #[serde(default, deserialize_with = "present")]
    count_by: Option<Keys>,
    #[serde(default, deserialize_with = "present")]
    group_by: Option<Keys>,
    #[serde(default, deserialize_with = "present")]
    value: Option<String>,
    #[serde(default, deserialize_with = "present")]
    rank_by: Option<GroupOrder>,
    #[serde(default, deserialize_with = "measure_test")]
    indicator: Option<CountIf>,
    #[serde(default, deserialize_with = "measure_test")]
    count_if: Option<CountIf>,
    // Keep borrowed bytes for typed validation with field-specific errors.
    #[serde(default, borrow, deserialize_with = "present")]
    at_least: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    above: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    equals: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    equals_int: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    compare_int: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    require_sum: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    require_ranges: Option<&'a RawValue>,
    #[serde(default, deserialize_with = "present")]
    require_unique: Option<Keys>,
    #[serde(default, deserialize_with = "crate::parts::expected_digest")]
    inventory_sha256: Option<InputSha256>,
    #[serde(default, borrow, deserialize_with = "present")]
    require_rows: Option<Vec<&'a RawValue>>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde::de::IgnoredAny>,
}

const BAD_SUM: &str = "reference sum is inconsistent with the row filters and matched rows";

// A variable threshold can make the same amount a hit in one row and
// a miss in another. Only amounts certain to hit are excluded from misses.
struct HitAmounts {
    possible: IntegerBounds,
    certain: Option<IntegerBounds>,
}

impl HitAmounts {
    fn fixed(hit: IntegerBounds) -> Self {
        Self {
            possible: hit,
            certain: Some(hit),
        }
    }
}

// A fixed equality leaves a single excluded amount. The outer
// bounds already constrain the total for this many misses.
#[inline(never)]
fn misses_fit(low: i128, high: i128, skip: i128, residual: i128, misses: i128) -> bool {
    if high - low == 2 {
        return (residual - misses * low) % 2 == 0;
    }
    if misses == 1 {
        return residual != skip;
    }
    // Start with endpoints and at most one intermediate amount.
    // If it is excluded, shift a unit to or from another endpoint.
    // Only a total one unit from an edge can prevent both shifts.
    !(skip == low + 1 && residual == misses * low + 1
        || skip == high - 1 && residual == misses * high - 1)
}

// The number of rows is missing from sum_by and from conditional counts.
// Reserve the known hits before bounding the number of remaining rows.
fn rows_for_sum(
    count: u32,
    sum: i128,
    bounds: IntegerBounds,
    hit: Option<HitAmounts>,
    rows: RowBudget,
) -> Result<(i128, i128, i128, bool)> {
    let mut low = i128::from(bounds.min);
    let mut high = i128::from(bounds.max);
    let mut excluded = None;
    let mut residual_max = sum;
    let mut residual_min = residual_max;
    let (hits, error) = if let Some(hit) = hit {
        let n = i128::from(count);
        let first = low.max(i128::from(hit.possible.min));
        let last = high.min(i128::from(hit.possible.max));
        let reason = "reference count_if is inconsistent with the group sum";
        ensure!(n == 0 || first <= last, reason);
        residual_max -= n * first;
        residual_min -= n * last;
        if let Some(hit) = hit.certain {
            if low < first && last < high {
                // Only a fixed equality can cut the interval in two.
                excluded = Some(first);
            }
            if hit.contains(bounds.min) {
                low = i128::from(hit.max) + 1;
            }
            if hit.contains(bounds.max) {
                high = i128::from(hit.min) - 1;
            }
        }
        (n, reason)
    } else {
        (0, BAD_SUM)
    };
    // A complete group needs at least one row. After subtracting
    // required amounts, zero remaining rows is also a valid answer.
    let mut least = i128::from(count.max(rows.min)) - hits;
    let mut most = i128::from(rows.max) - hits;
    if high < low {
        most = most.min(0);
    }

    // Each inequality is factor * remaining_rows <= limit. Euclidean
    // division rounds down for a positive factor and up for a negative
    // factor. Widen before multiplying or negating either signed endpoint.
    for (factor, limit) in [(low, residual_max), (-high, -residual_min)] {
        match factor.cmp(&0) {
            std::cmp::Ordering::Greater => most = most.min(limit.div_euclid(factor)),
            std::cmp::Ordering::Less => least = least.max(limit.div_euclid(factor)),
            std::cmp::Ordering::Equal => ensure!(limit >= 0, error),
        }
    }
    // A lower bound on the smallest odd increase from the minimum.
    let mut odd_step = 1;
    let mut can_shrink = true;
    if let Some(skip) = excluded {
        ensure!(least <= most, error);
        let fits = |n| misses_fit(low, high, skip, residual_max, n);
        // With only two even endpoints, every residual must be even.
        if high - low == 2 && low & 1 == 0 {
            ensure!(residual_max & 1 == 0, error);
        }
        least += i128::from(!fits(least));
        if !fits(most) {
            // If zero is a miss, any shorter solution could be padded.
            ensure!(low > 0 || high < 0 || skip == 0, error);
            most -= 1;
        }
        // Feasible sizes can have a gap at either end. For example,
        // without 2, charges in 1..=4 can total 4 in one, two or four
        // rows, but never in three.
        can_shrink = least < most && fits(most - 1);
        if least < most && !fits(least + 1) {
            // Two remaining values differ by two. If an extra row
            // fails, every odd increase fails. With a wider range,
            // only rule out an increase of one.
            odd_step = if high - low == 2 { i128::MAX } else { 3 };
        }
    }
    ensure!(least <= most, error);
    Ok((hits + least, hits + most, odd_step, can_shrink))
}

const UNBOUNDED: IntegerBounds = IntegerBounds {
    min: i64::MIN,
    max: i64::MAX,
};

// If n is known, the other n - 1 contributions bound any one row.
// A maximum caps every value but determines it only in a singleton.
fn possible_amount(
    mut bounds: IntegerBounds,
    size: Option<u32>,
    sum: Option<i64>,
    max: Option<i64>,
) -> IntegerBounds {
    if let Some(peak) = max {
        bounds.max = peak;
        if size == Some(1) {
            bounds.min = peak;
        }
    } else if let (Some(n), Some(total)) = (size, sum) {
        let other = i128::from(n) - 1;
        let remaining = |n: i64| i128::from(total) - other * i128::from(n);
        let low = remaining(bounds.max);
        let high = remaining(bounds.min);
        bounds.min = bounds.min.max(i64::try_from(low).unwrap_or(i64::MIN));
        bounds.max = bounds.max.min(i64::try_from(high).unwrap_or(i64::MAX));
    }
    bounds
}

impl CountIf {
    fn hit_amounts(
        &self,
        group: &GroupColumns,
        key: &ReferenceKey<'_>,
        checks: &RowChecks,
        value: &str,
    ) -> Result<Option<HitAmounts>> {
        let Self::CompareInt(test) = self else {
            return Ok(self
                .hit_bounds()
                .filter(|_| self.field() == value)
                .map(HitAmounts::fixed));
        };
        let left = test.field == value;
        if !left && test.other != value {
            return Ok(None);
        }
        let other = checks.operand(group, key, if left { &test.other } else { &test.field })?;
        if test.op == ColumnOp::Equals {
            return Ok(Some(HitAmounts {
                possible: other,
                certain: (other.min == other.max).then_some(other),
            }));
        }

        // For x > y use the lowest y for possible hits and the highest
        // y for certain hits. Reverse the endpoints when summing y.
        let step = i64::from(test.op == ColumnOp::Above);
        let over = |n: i64| {
            Some(IntegerBounds {
                min: n.checked_add(step)?,
                ..UNBOUNDED
            })
        };
        let under = |n: i64| {
            Some(IntegerBounds {
                max: n.checked_sub(step)?,
                ..UNBOUNDED
            })
        };
        let (possible, certain) = if left {
            (over(other.min), over(other.max))
        } else {
            (under(other.max), under(other.min))
        };
        // An impossible hit has already been rejected by outcome.
        Ok(possible.map(|possible| HitAmounts { possible, certain }))
    }

    // Only prove a hit or miss if every contributing row agrees.
    fn outcome(
        &self,
        group: &GroupColumns,
        key: &ReferenceKey<'_>,
        checks: &RowChecks,
        value: Option<&str>,
        amount: IntegerBounds,
    ) -> Result<Option<bool>> {
        let limits = |name: &str| -> Result<IntegerBounds> {
            if value == Some(name) {
                return Ok(amount);
            }
            checks.operand(group, key, name)
        };
        if let Some(hit) = checks.fixed_hit {
            return Ok(Some(hit));
        }
        if let Self::Equals(c) = self {
            return group
                .position(&c.field)
                .map(|i| Ok(key.text(i)? == c.value))
                .transpose();
        }
        let left = limits(self.field())?;
        let Self::CompareInt(c) = self else {
            let Some(hit) = self.hit_bounds() else {
                return Ok(Some(false));
            };
            return Ok(if hit.min <= left.min && left.max <= hit.max {
                Some(true)
            } else if hit.max < left.min || hit.min > left.max {
                Some(false)
            } else {
                None
            });
        };
        let right = limits(&c.other)?;
        Ok(c.op.outcome(left, right))
    }
}

// A prior input range applies to every row, including rows omitted by
// the filters. Check each required row against those same ranges.
#[derive(Default)]
struct RowTerms {
    row: RowRequirement,
    limits: Vec<Condition<IntegerBounds>>,
    links: Vec<ColumnTest>,
    complete: Vec<usize>,
}

// Resolve the named constraints once per conjunction. Only the key and
// the possible contribution of one row vary between groups.
#[derive(Default)]
struct RowChecks {
    text: Vec<Condition<String>>,
    fields: Vec<Condition<IntegerBounds>>,
    initial: Vec<(IntegerBounds, Option<usize>)>,
    edges: Vec<(usize, ColumnOp, usize)>,
    amount: Option<usize>,
    fixed_hit: Option<bool>,
}

struct RequiredRow {
    index: usize,
    checks: RowChecks,
    only: Option<OnlyGroup>,
}

#[derive(Clone, Copy)]
struct RowBudget {
    min: u32,
    max: u32,
}

impl RowBudget {
    fn exact(n: u32) -> Self {
        Self { min: n, max: n }
    }

    fn population(self) -> Option<u32> {
        (self.min == self.max).then_some(self.min)
    }

    fn misses(self, hits: u32) -> Self {
        Self {
            min: self.min.saturating_sub(hits),
            max: self.max.saturating_sub(hits),
        }
    }
}

struct OnlyGroup {
    index: usize,
    rows: RowBudget,
    outcome: Option<(bool, RowBudget)>,
    contribution: Option<Contribution>,
}

struct Contribution {
    amount: i64,
    total: i64,
    bounds: IntegerBounds,
    // The test and reported count when the amount alone decides a hit.
    hits: Option<(IntegerBounds, u32)>,
}

impl Contribution {
    fn remaining_rows(
        &self,
        previous: i128,
        used_hits: u32,
        available: RowBudget,
    ) -> Option<RowBudget> {
        let rest = i128::from(self.total) - previous - i128::from(self.amount);
        let (count, hit) = match self.hits {
            Some((test, count)) => {
                let used = used_hits + u32::from(test.contains(self.amount));
                (count.checked_sub(used)?, Some(HitAmounts::fixed(test)))
            }
            None => (0, None),
        };
        let (min, max, ..) = rows_for_sum(count, rest, self.bounds, hit, available).ok()?;
        // Both endpoints lie in the supplied row budget.
        Some(RowBudget {
            min: min as u32,
            max: max as u32,
        })
    }
}

// One record can satisfy any number of declarations. Different exact
// values of the same field, however, need separate records. Charge them
// to a group only after ruling out every other group.
#[cold]
fn check_required(rows: &[RequiredRow], mut spare: u32, mut excess: i128) -> Result<()> {
    #[derive(PartialEq)]
    enum Exact<'a> {
        Text(&'a str),
        Int(i64),
    }
    // Each entry keeps the group's tightened row bounds at that point.
    // Different fields can share rows. Charge only the change in bounds.
    let mut seen = Vec::new();
    for row in rows {
        let index = row.index;
        let Some(group) = &row.only else {
            bail!("reference require_row {index} cannot match any reported group");
        };
        let checks = &row.checks;
        // Deduplicate independently for the whole group, hits and misses.
        // The same value may have been seen with an unknown outcome.
        let all = Some((None, group.rows));
        let subset = group.outcome.map(|(hit, n)| (Some(hit), n));
        // Preserve an exact hit-count diagnostic ahead of a deduction
        // from other groups when the population is unknown.
        let budgets = if group.rows.population().is_some() {
            [all, subset]
        } else {
            [subset, all]
        };
        for (hit, budget) in budgets.into_iter().flatten() {
            let mut note = |field, value, part: Option<&Contribution>| -> Result<()> {
                let mut needed = 1;
                let mut previous = 0i128;
                let mut used_hits = 0;
                let part = part.filter(|_| hit.is_none());
                let hits = part.and_then(|p| p.hits);
                let mut current = group.rows;
                for &(other, side, name, ref seen_value, after) in &seen {
                    if group.index != other {
                        continue;
                    }
                    current = after;
                    if hit == side && field == name {
                        if &value == seen_value {
                            return Ok(());
                        }
                        needed += 1;
                        if let Exact::Int(n) = seen_value {
                            previous += i128::from(*n);
                            used_hits += u32::from(hits.is_some_and(|(test, _)| test.contains(*n)));
                        }
                    }
                }
                // A hit budget is exact. A miss or a whole-group budget
                // may grow by the rows already reserved plus unused rows.
                let reserved = current.min - group.rows.min;
                let free = spare.min(current.max - current.min);
                let size = budget.max.min(budget.min + reserved + free);
                let kind = match hit {
                    Some(true) => "hits",
                    Some(false) => "misses",
                    None => "rows",
                };
                let bound = if budget.population().is_some() {
                    ""
                } else {
                    "at most "
                };
                ensure!(
                    needed <= size,
                    "reference require_row {index} needs {needed} {kind} for distinct .{field} values in one group, found {bound}{size}"
                );
                let after = if let Some(part) = part {
                    // Reserve each distinct amount once. The remaining sum
                    // can require more rows or rule out extra rows.
                    let available = RowBudget {
                        min: current.min.saturating_sub(needed),
                        max: size - needed,
                    };
                    let rest = part.remaining_rows(previous, used_hits, available)
                        .with_context(|| format!(
                            "reference require_row {index} cannot fit all required .{field} values in group sum {}",
                            part.total
                        ))?;
                    RowBudget {
                        min: needed + rest.min,
                        max: needed + rest.max,
                    }
                } else {
                    let extra = needed.saturating_sub(budget.min);
                    RowBudget {
                        min: current.min.max(group.rows.min + extra),
                        ..current
                    }
                };
                spare -= after.min - current.min;
                excess -= i128::from(current.max - after.max);
                ensure!(
                    excess >= 0,
                    "reference require_row {index} leaves too few places for all matched rows"
                );
                seen.push((group.index, hit, field, value, after));
                Ok(())
            };
            for c in &checks.text {
                note(c.field.as_str(), Exact::Text(&c.value), None)?;
            }
            // A later group may have overwritten the scratch bounds.
            for (i, (c, (b, _))) in checks.fields.iter().zip(&checks.initial).enumerate() {
                if let Some(part) = group
                    .contribution
                    .as_ref()
                    .filter(|_| checks.amount == Some(i))
                {
                    note(c.field.as_str(), Exact::Int(part.amount), Some(part))?;
                } else if b.min == b.max {
                    note(c.field.as_str(), Exact::Int(b.min), None)?;
                }
            }
        }
    }
    Ok(())
}

const BAD_KEY: &str = "reference key contradicts a row filter or input range";

fn at_least(left: &str, right: &str) -> ColumnTest {
    ColumnTest {
        field: left.into(),
        op: ColumnOp::AtLeast,
        other: right.into(),
    }
}

impl RowRequirement {
    // Only the producer's input checks hold on every discarded row.
    // Reuse the reference proof for one downstream population at a time.
    pub(super) fn covered_with_ranges(
        &self,
        downstream: &Self,
        key: Option<(&str, &str)>,
        ranges: &[InputRange],
    ) -> bool {
        let mut row = downstream.clone();
        let mut checks = RowChecks::default();
        for range in ranges {
            checks.restrict(&range.field, range.bounds.constants());
            range.comparisons(|a, b| row.compare_int.push(at_least(a, b)));
        }
        checks.add(&row);
        checks.propagate() && self.uncovered(&row, key, &checks.fields).is_none()
    }
}

impl RowChecks {
    fn slot(&mut self, field: &str) -> usize {
        if let Some(i) = self.fields.iter().position(|c| c.field == field) {
            return i;
        }
        self.fields.push(Condition {
            field: field.into(),
            value: UNBOUNDED,
        });
        self.fields.len() - 1
    }

    fn restrict(&mut self, field: &str, range: IntegerBounds) {
        let i = self.slot(field);
        let b = &mut self.fields[i].value;
        b.min = b.min.max(range.min);
        b.max = b.max.min(range.max);
    }

    fn add(&mut self, row: &RowRequirement) {
        for (op, terms) in [
            (ColumnOp::Equals, &row.equals_int),
            (ColumnOp::Above, &row.above),
            (ColumnOp::AtLeast, &row.at_least),
        ] {
            for c in terms {
                self.restrict(
                    &c.field,
                    IntegerBounds {
                        min: c.value + i64::from(op == ColumnOp::Above),
                        max: if op == ColumnOp::Equals {
                            c.value
                        } else {
                            i64::MAX
                        },
                    },
                );
            }
        }
        for c in &row.compare_int {
            let left = self.slot(&c.field);
            let right = self.slot(&c.other);
            self.edges.push((left, c.op, right));
        }
    }

    // Transfer both bounds through unreported columns. A feasible
    // assignment needs at most one pass per edge. Any further
    // tightening after that implies a strict cycle.
    fn propagate(&mut self) -> bool {
        for _ in 0..=self.edges.len() {
            let mut changed = false;
            for &(left, op, right) in &self.edges {
                let a = self.fields[left].value;
                let b = self.fields[right].value;
                let step = i64::from(op == ColumnOp::Above);
                let Some(min) = b.min.checked_add(step) else {
                    return false;
                };
                let Some(max) = a.max.checked_sub(step) else {
                    return false;
                };
                let low = a.min.max(min);
                let high = b.max.min(max);
                self.fields[left].value.min = low;
                self.fields[right].value.max = high;
                if op == ColumnOp::Equals {
                    self.fields[left].value.max = high;
                    self.fields[right].value.min = low;
                }
                changed |= a != self.fields[left].value || b != self.fields[right].value;
            }
            if !changed {
                return self.fields.iter().all(|c| c.value.min <= c.value.max);
            }
        }
        false
    }

    fn bounds(&self, name: &str) -> IntegerBounds {
        self.fields
            .iter()
            .find(|c| c.field == name)
            .map_or(UNBOUNDED, |c| c.value)
    }

    fn operand(
        &self,
        group: &GroupColumns,
        key: &ReferenceKey<'_>,
        name: &str,
    ) -> Result<IntegerBounds> {
        let Some(i) = group.position(name) else {
            return Ok(self.bounds(name));
        };
        let n = key.integer(i)?;
        Ok(IntegerBounds { min: n, max: n })
    }

    fn group_bounds(
        &mut self,
        group: &GroupColumns,
        key: &ReferenceKey<'_>,
        mut amount: IntegerBounds,
    ) -> Result<Option<IntegerBounds>> {
        for c in &self.text {
            let Some(i) = group.position(&c.field) else {
                continue;
            };
            if key.text(i)? != c.value {
                return Ok(None);
            }
        }
        // Reset all fields, including any intermediate bounds inferred
        // while checking a different group.
        for (field, &(initial, index)) in self.fields.iter_mut().zip(&self.initial) {
            field.value = if let Some(i) = index {
                let n = key.integer(i)?;
                if !initial.contains(n) {
                    return Ok(None);
                }
                IntegerBounds { min: n, max: n }
            } else {
                initial
            };
        }
        if let Some(i) = self.amount {
            let b = &mut self.fields[i].value;
            b.min = b.min.max(amount.min);
            b.max = b.max.min(amount.max);
        }
        if !self.propagate() {
            return Ok(None);
        }
        if let Some(i) = self.amount {
            amount = self.fields[i].value;
        }
        Ok(Some(amount))
    }
}

// Coverage looks up operands by field. Preserve that ordering even
// if the host forwarded a conjunction in a different order.
fn remember<T>(terms: &mut Vec<T>, item: T, field: fn(&T) -> &str) {
    let mut index = terms.len();
    while index > 0 && field(&terms[index - 1]) > field(&item) {
        index -= 1;
    }
    terms.insert(index, item);
}

impl Report<'_> {
    fn check_metric(
        &self,
        cols: &Columns,
        compare_rows: bool,
        compare_value: bool,
    ) -> Result<RowTerms> {
        let original = cols.original_metric();
        let group = original.map_or(cols.aggregate.fields().0, |m| &m.group_by);
        let row = original.map_or(&cols.filters.row, |m| &m.row);
        let filters = Predicates {
            at_least: self.at_least,
            above: self.above,
            equals: self.equals,
            equals_int: self.equals_int,
            compare_int: self.compare_int,
        };
        let checks = self.row_checks(
            group,
            &filters,
            compare_rows.then_some(row),
            self.require_ranges,
        )?;
        ensure!(
            self.matched == self.rows || !filters.is_empty(),
            "reference without row filters reports {} matches for {} rows, pass the original summary with its filters",
            self.matched, self.rows
        );
        if compare_value {
            let value = match original {
                Some(m) => m.value.as_deref(),
                None => cols.aggregate.fields().1,
            };
            if let Some(field) = value {
                ensure!(
                    self.value.as_deref() == Some(field),
                    "same_metric requires the same {} column .{field}",
                    if self.max_by.is_some() { "max" } else { "sum" }
                );
            }
        }
        Ok(checks)
    }

    fn row_checks(
        &self,
        group: &GroupColumns,
        filters: &Predicates<'_>,
        expected: Option<&RowRequirement>,
        ranges: Option<&RawValue>,
    ) -> Result<RowTerms> {
        let mut terms = RowTerms::default();
        let row = &mut terms.row;
        let integer = |c: IntegerCondition| c.0;
        for (name, raw, expected, op) in [
            (
                "at_least",
                filters.at_least,
                expected.map(|row| row.at_least.as_slice()),
                ColumnOp::AtLeast,
            ),
            (
                "above",
                filters.above,
                expected.map(|row| row.above.as_slice()),
                ColumnOp::Above,
            ),
            (
                "equals_int",
                filters.equals_int,
                expected.map(|row| row.equals_int.as_slice()),
                ColumnOp::Equals,
            ),
        ] {
            check_filter(name, raw, expected, integer, |c| {
                if !identifier(&c.field) || (op == ColumnOp::Above && c.value == i64::MAX) {
                    return false;
                }
                let target = match op {
                    ColumnOp::Equals => &mut row.equals_int,
                    ColumnOp::Above => &mut row.above,
                    ColumnOp::AtLeast => &mut row.at_least,
                };
                remember(target, c, |c| &c.field);
                true
            })?;
        }
        check_filter(
            "equals",
            filters.equals,
            expected.map(|row| row.equals.as_slice()),
            std::convert::identity,
            |c| {
                if !identifier(&c.field) || c.value.len() > TEXT_LIMIT {
                    return false;
                }
                remember(&mut row.equals, c, |c| &c.field);
                true
            },
        )?;
        check_filter(
            "compare_int",
            filters.compare_int,
            expected.map(|row| row.compare_int.as_slice()),
            std::convert::identity,
            |c| {
                if !identifier(&c.field) || !identifier(&c.other) || c.field == c.other {
                    return false;
                }
                remember(&mut row.compare_int, c, |c| &c.field);
                true
            },
        )?;
        if let Some(raw) = ranges {
            let ranges = serde_json::from_str::<Vec<&RawValue>>(raw.get())?;
            ensure!(!ranges.is_empty(), "empty reference require_ranges");
            for item in ranges {
                let Named(range) = serde_json::from_str::<Named<RequiredRange>>(item.get())?;
                let field = range
                    .field
                    .as_deref()
                    .context("reference input range needs a field")?;
                let limits = range.constants(|a, b| terms.links.push(at_least(a, b)))?;
                ensure!(
                    range.complete != Some(true)
                        || limits.min.abs_diff(limits.max).checked_add(1)
                            == Some(u64::from(self.rows)),
                    "reference complete range on .{field} disagrees with input rows"
                );
                if range.complete == Some(true) {
                    terms.complete.extend(group.position(field));
                }
                ensure!(
                    identifier(field) && !terms.limits.iter().any(|c| c.field == field),
                    "invalid or duplicate reference range field"
                );
                terms.limits.push(Condition {
                    field: range.field.expect("checked range name"),
                    value: limits,
                });
            }
        }
        Ok(terms)
    }

    fn compile_checks(
        &self,
        group: &GroupColumns,
        mut terms: RowTerms,
        filters: Option<&RowRequirement>,
    ) -> Option<RowChecks> {
        let row = &mut terms.row;
        if row.compare_int.is_empty() {
            row.compare_int = terms.links;
        } else {
            row.compare_int.append(&mut terms.links);
        }
        let mut checks = RowChecks {
            fields: terms.limits,
            ..RowChecks::default()
        };
        checks.add(row);
        if let Some(filters) = filters {
            // Input ranges apply before selection. Only a row that must be
            // present in the filtered set constrains the visible groups.
            if self.matched < self.rows {
                // Impossible requirements remain pending and cannot be
                // witnessed by any group. Only a possible hidden row is exempt.
                if checks.propagate() && filters.uncovered(row, None, &checks.fields).is_some() {
                    return None;
                }
            } else {
                checks.add(filters);
                row.compare_int.extend_from_slice(&filters.compare_int);
            }
        }
        let test = self.indicator.as_ref().or(self.count_if.as_ref());
        checks.text = terms.row.equals;
        if let Some(CountIf::Equals(t)) = test {
            if let Some(v) = coverage::value(&checks.text, &t.field) {
                checks.fixed_hit = Some(t.value == *v);
            }
        }
        for (i, c) in checks.fields.iter().enumerate() {
            if self.value.as_deref() == Some(&c.field) {
                checks.amount = Some(i);
            }
            checks.initial.push((c.value, group.position(&c.field)));
        }
        let relations = terms.row.compare_int;
        if let Some(CountIf::CompareInt(c)) = test.filter(|_| !relations.is_empty()) {
            let ge = |a: &str, b: &str, strict| coverage::reaches(&relations, a, b, strict);
            let (a, b) = (c.field.as_str(), c.other.as_str());
            checks.fixed_hit = match c.op {
                ColumnOp::Above if ge(a, b, true) => Some(true),
                ColumnOp::Above if ge(b, a, false) => Some(false),
                ColumnOp::AtLeast if ge(a, b, false) => Some(true),
                ColumnOp::AtLeast if ge(b, a, true) => Some(false),
                ColumnOp::Equals if ge(a, b, true) || ge(b, a, true) => Some(false),
                ColumnOp::Equals if ge(a, b, false) && ge(b, a, false) => Some(true),
                _ => None,
            };
        }
        Some(checks)
    }

    // A discarded row may satisfy a declaration unless the declaration
    // itself implies every historical filter. Check each one independently.
    fn required(&self, group: &GroupColumns, terms: &RowTerms) -> Result<Vec<RequiredRow>> {
        let mut pending = Vec::new();
        let Some(rows) = &self.require_rows else {
            return Ok(pending);
        };
        ensure!(
            self.rows != 0 && !rows.is_empty(),
            "reference require_rows needs input rows and conditions"
        );
        for (i, raw) in rows.iter().enumerate() {
            let Named(row) = serde_json::from_str::<Named<Predicates>>(raw.get())?;
            ensure!(!row.is_empty(), "empty reference require_row {}", i + 1);
            let mut required = self.row_checks(group, &row, None, None)?;
            required.limits = terms.limits.clone();
            required.links = terms.links.clone();
            if let Some(checks) = self.compile_checks(group, required, Some(&terms.row)) {
                pending.push(RequiredRow {
                    index: i + 1,
                    checks,
                    only: None,
                });
            }
        }
        Ok(pending)
    }

    fn bind(
        self,
        mut terms: RowTerms,
        cols: &Columns,
        name: &str,
        arg: &params::Argument<'_>,
        raw: &str,
    ) -> Result<GroupReference> {
        ensure!(
            self.limit == "all"
                && self.output_integers == JsonIntegers::QuoteWide
                && self.groups == self.top.len()
                && self.groups <= GROUP_LIMIT
                && self.groups <= self.matched as usize
                && (self.groups == 0) == (self.matched == 0)
                && self.matched <= self.rows
                && self.rows <= MAX_ROWS
                && (u64::from(self.rows)..=crate::stream::MAX_INPUT).contains(&self.input_bytes),
            "per_group needs a complete all report with quote_wide and consistent counts"
        );
        // A reference must keep every group, including zero-hit groups.
        let original = cols.original_metric();
        let group = original.map_or(cols.aggregate.fields().0, |m| &m.group_by);
        let mut pending = self.required(group, &terms)?;
        let required = pending.len() as u32;
        let complete = std::mem::take(&mut terms.complete);
        let mut checks = self
            .compile_checks(group, terms, None)
            .expect("all contributing rows match");
        if let Some(Named(bounds)) = self.require_groups {
            bounds.check_groups(self.groups)?;
        }
        for field in self.extra.keys() {
            ensure!(
                matches!(field.as_str(), "input_counted" | "input_integers" | "require_selection"),
                "unsupported reference field {field}, use a single ranking without group filters or totals"
            );
        }
        let value = self.value.as_deref().is_some_and(identifier);
        let indicator = self.indicator.is_some();
        let conditional = self.count_if.is_some();
        if let Some(test) = &self.count_if {
            ensure!(
                self.group_by.is_some() && !indicator && cols.aggregate.count_if() == Some(test),
                "reference count_if must match the current test"
            );
        }
        let (keys, has_count, has_sum, has_max) = match (
            self.count_by,
            self.sum_by,
            self.max_by,
            self.group_by,
            self.rank_by,
        ) {
            (Some(k), None, None, None, None) if self.value.is_none() && !indicator => {
                (k, true, false, false)
            }
            (None, Some(k), None, None, None) if value && !indicator => (k, false, true, false),
            (None, None, Some(k), None, None) if value && !indicator => (k, false, false, true),
            (None, None, None, Some(k), Some(rank))
                if (value && !indicator) || (self.value.is_none() && indicator) =>
            {
                rank.check_single("reference needs a single ranking")?;
                ensure!(!conditional || !rank.uses_mean(), "{MEAN_WITH_COUNT_IF}");
                (k, true, true, false)
            }
            _ => bail!("expected a complete count_by, sum_by, max_by or group_by reference"),
        };
        let sum_range = if let Some(raw) = self.require_sum {
            let Named(range) = serde_json::from_str::<Named<RequiredRange>>(raw.get())?;
            ensure!(
                has_sum && range.field.is_none() && range.complete.is_none(),
                "reference require_sum needs group sums and fixed bounds"
            );
            Some(range.constants(|_, _| {})?)
        } else {
            None
        };
        ensure!(
            keys.matches(group),
            "reference grouping must match names, order and types"
        );
        let expected = match &cols.aggregate {
            Aggregate::Group {
                measures: Measures::Indicator { indicator, .. },
                ..
            } => Some(indicator.as_ref()),
            _ => original.and_then(|m| m.indicator.as_deref()),
        };
        ensure!(
            self.indicator.as_ref() == expected,
            "reference indicator must match the current test"
        );
        let missing_test = !conditional && cols.aggregate.count_if().is_some();
        if cols.bounds().min_prior_count.is_some() {
            ensure!(
                has_count,
                ".prior_count needs a count_by or group_by reference with counts"
            );
            ensure!(
                !missing_test,
                ".prior_count cannot compare count_if with an unconditional reference count"
            );
        }
        for rule in cols.per_group.iter().filter(|t| t.field() == name) {
            ensure!(
                rule.measure != GroupField::Count || !missing_test,
                "cannot compare count_if with an unconditional reference count"
            );
            ensure!(
                match rule.measure {
                    GroupField::Mean => has_count && has_sum && !conditional,
                    GroupField::Count => has_count,
                    GroupField::Sum => has_sum,
                    GroupField::Max => has_max,
                },
                "reference does not supply the requested measure"
            );
        }
        let growth_rule = cols
            .growth_index()
            .map(|i| &cols.per_group[i])
            .filter(|rule| rule.field() == name);
        // A cross-metric comparison can use a different summand today.
        // Only the reference's own value column fixes a historical amount.
        let value_key = self.value.as_deref().and_then(|v| group.position(v));
        let test = self.indicator.as_ref().or(self.count_if.as_ref());
        let group_size = if self.groups == 1 {
            Some(self.matched)
        } else if self.groups == self.matched as usize {
            Some(1)
        } else {
            None
        };
        let group_rows = group_size.map_or(
            RowBudget {
                min: 1,
                max: MAX_ROWS,
            },
            RowBudget::exact,
        );
        let (mut minimum_rows, mut maximum_rows) = (0i128, 0i128);
        let mut min_odd_step = i128::MAX;
        let mut can_shrink_one = false;
        let mut values = BTreeMap::new();
        for Named(Item {
            key,
            count,
            sum,
            max,
        }) in self.top
        {
            ensure!(
                count.is_some() == has_count
                    && sum.is_some() == has_sum
                    && max.is_some() == has_max,
                "reference item does not match report measures"
            );
            if let (Some(range), Some(total)) = (sum_range, sum) {
                ensure!(range.contains(total), "reference sum outside require_sum");
            }
            let key = ReferenceKey::decode(&key, group.columns())?;
            let mut known = UNBOUNDED;
            if let Some(i) = value_key {
                let n = key.integer(i)?;
                known = IntegerBounds { min: n, max: n };
            }
            let bounds = checks.group_bounds(group, &key, known)?.context(BAD_KEY)?;
            let restricted = bounds.min != i64::MIN || bounds.max != i64::MAX;
            let hit = match test {
                Some(t) => {
                    // With one matched row per group its sum is the row value.
                    // An indicator's sum is a hit count, never a row value.
                    let amount = if conditional && group_size == Some(1) {
                        let n = sum.context("missing reference sum")?;
                        IntegerBounds { min: n, max: n }
                    } else {
                        bounds
                    };
                    t.outcome(group, &key, &checks, self.value.as_deref(), amount)?
                }
                None => None,
            };
            if let (true, Some(hit)) = (conditional, hit) {
                ensure!(
                    (count != Some(0)) == hit,
                    "reference count_if contradicts the group key or row constraints"
                );
            }
            if let Some(peak) = max {
                ensure!(
                    bounds.contains(peak),
                    "reference max is inconsistent with the row filters"
                );
            }
            // If every row hits, the conditional count is the exact group size.
            let population = count.filter(|_| !conditional || hit == Some(true));
            let mut fixed_hits = None;
            let (least, most, odd_step, can_shrink) = if let Some(n) = population {
                ensure!(n > 0, "an ordinary group count must be positive");
                if indicator {
                    ensure!(
                        sum.is_some_and(|s| (0..=i64::from(n)).contains(&s)),
                        "invalid reference indicator total"
                    );
                    if let Some(hit) = hit {
                        ensure!(
                            sum == Some(if hit { i64::from(n) } else { 0 }),
                            "reference indicator contradicts the group key or row constraints"
                        );
                    }
                } else if let Some(s) = sum.filter(|_| restricted) {
                    let min = i128::from(n) * i128::from(bounds.min);
                    let max = i128::from(n) * i128::from(bounds.max);
                    ensure!((min..=max).contains(&i128::from(s)), BAD_SUM);
                }
                (i128::from(n), i128::from(n), 1, false)
            } else if let Some(s) = sum {
                let n = count.unwrap_or(0);
                let hit_range = match (&self.count_if, self.value.as_deref()) {
                    (Some(test), Some(value)) => test.hit_amounts(group, &key, &checks, value)?,
                    _ => None,
                };
                if restricted || hit_range.is_some() {
                    fixed_hits = hit_range
                        .as_ref()
                        .filter(|hit| hit.certain == Some(hit.possible))
                        .map(|hit| (hit.possible, n));
                    rows_for_sum(n, i128::from(s), bounds, hit_range, group_rows)?
                } else {
                    (i128::from(n.max(1)), i128::from(MAX_ROWS), 1, true)
                }
            } else {
                // Even a maximum without a count needs a witness.
                (1, i128::from(MAX_ROWS), 1, true)
            };
            if least < most {
                min_odd_step = min_odd_step.min(odd_step);
                can_shrink_one |= can_shrink;
            }
            minimum_rows += least;
            maximum_rows += most;
            if !pending.is_empty() {
                // Respect a known population, including one row per key.
                // Keep the wide bounds for the totals checked below.
                let rows = if let Some(n) = group_size {
                    RowBudget::exact(n)
                } else {
                    let matched = i128::from(self.matched);
                    RowBudget {
                        min: least.min(matched) as u32,
                        // Keep the same upper bound used in maximum_rows.
                        // The shared spare rows already cap this group's size.
                        max: most as u32,
                    }
                };
                // Only a proven population can fix the number of terms
                // in the sum. A ceiling alone is not sufficient.
                let size = rows.population();
                let amount = possible_amount(bounds, size, sum.filter(|_| !indicator), max);
                let hits = if indicator {
                    sum.map(|s| s as u32)
                } else {
                    count
                };
                pending.retain_mut(|row| {
                    let Ok(Some(limits)) = row.checks.group_bounds(group, &key, amount) else {
                        return true;
                    };
                    // Hits consume places even when we have only an
                    // upper bound on the total number of rows.
                    let outcome = if let (Some(test), Some(hits)) = (test, hits) {
                        match test.outcome(group, &key, &row.checks, self.value.as_deref(), limits)
                        {
                            Ok(Some(true)) => Some((true, RowBudget::exact(hits))),
                            Ok(Some(false)) => Some((false, rows.misses(hits))),
                            Ok(None) => None,
                            Err(_) => return true,
                        }
                    } else {
                        None
                    };
                    if outcome.is_some_and(|(_, available)| available.max == 0) {
                        return true;
                    }
                    // No group is forced if a second key can also supply this row.
                    if row.only.is_some() {
                        return false;
                    }
                    // Save a forced amount before the next key overwrites
                    // the scratch bounds. An indicator sum counts hits.
                    let contribution = if limits.min == limits.max && row.checks.amount.is_some() {
                        sum.filter(|_| !indicator).map(|total| Contribution {
                            amount: limits.min,
                            hits: fixed_hits,
                            total,
                            bounds,
                        })
                    } else {
                        None
                    };
                    let outcome = outcome.filter(|&(_, available)| available.min < required);
                    // Keep only limits that could rule out a combination.
                    if rows.min >= required && contribution.is_none() && outcome.is_none() {
                        return false;
                    }
                    row.only = Some(OnlyGroup {
                        index: values.len(),
                        rows,
                        outcome,
                        contribution,
                    });
                    true
                });
            }
            // A historical observation can be at the domain maximum.
            // A prior 100% share can never increase, but it must not
            // prevent another key's increase from being reported.
            let measures = MeasuresByKey {
                count,
                amount: sum.or(max),
            };
            if let Some(rule) = growth_rule {
                let base = measures
                    .bound(rule.measure)
                    .context("missing growth rate measure")?;
                rule.check_growth_base(base)?;
            }
            ensure!(
                values.insert(key.into_key(), measures).is_none(),
                "duplicate reference key"
            );
        }
        let matched = i128::from(self.matched);
        if conditional {
            ensure!(
                minimum_rows <= matched,
                "reference count_if needs at least {minimum_rows} matched rows, found {matched}"
            );
            ensure!(
                matched <= maximum_rows,
                "reference count_if permits at most {maximum_rows} matched rows, found {matched}"
            );
            // An odd surplus requires at least one group to absorb an odd increase.
            // If the total falls one short of the combined maxima,
            // one group must be able to give up exactly one row.
            let spare = matched - minimum_rows;
            ensure!(
                (spare % 2 == 0 || spare >= min_odd_step)
                    && (maximum_rows - matched != 1 || can_shrink_one),
                "reference count_if group sums and counts cannot fit {matched} matched rows"
            );
        } else if has_count {
            ensure!(
                minimum_rows == matched,
                "reference counts disagree with matched rows"
            );
        } else if has_sum {
            ensure!((minimum_rows..=maximum_rows).contains(&matched), BAD_SUM);
        }
        if !pending.is_empty() {
            check_required(
                &pending,
                (matched - minimum_rows) as u32,
                maximum_rows - matched,
            )?;
        }
        // A visible identity permits only one matching row per group,
        // even when another key column splits equal identities across groups.
        let check = |positions: &[usize], digest: Option<&str>| -> Result<()> {
            ensure!(
                self.groups == self.matched as usize,
                "reference identity requires one matched row per group"
            );
            if positions.len() == group.columns().len() && digest.is_none() {
                // Full keys have already been checked by the reference map.
                return Ok(());
            }
            ensure!(
                crate::stream::key_inventory_matches(
                    group,
                    positions,
                    &mut values.keys().map(String::as_str),
                    digest
                )?,
                "reference inventory SHA-256 mismatch"
            );
            Ok(())
        };
        for i in complete {
            check(&[i], None)?;
        }
        if let Some(identity) = self.require_unique {
            let positions = identity.identity_positions(group)?;
            // All rows contribute to the input inventory, including those
            // omitted by a filter. Empty input has a known empty inventory.
            if self.rows == 0 || positions.is_some() {
                let digest = self
                    .inventory_sha256
                    .as_ref()
                    .filter(|_| self.rows == self.matched);
                check(
                    positions.as_deref().unwrap_or_default(),
                    digest.map(InputSha256::as_str),
                )?;
            }
        } else {
            ensure!(
                self.inventory_sha256.is_none(),
                "reference inventory needs require_unique"
            );
        }
        if let Some(expected) = self.group_keys_sha256 {
            crate::stream::check_group_keys(group, values.keys().map(String::as_str), &expected)?;
        }
        Ok(GroupReference {
            sha256: arg.sha256(raw),
            receipt: arg.receipt().cloned().map(Box::new),
            groups: self.groups,
            same_metric: false,
            values: Arc::new(values),
        })
    }
}

impl Columns {
    // One load, decode and immutable index per parameter, including when
    // several measures refer to the same previous report.
    pub(super) fn bind_group_report(
        &mut self,
        name: &str,
        arg: &params::Argument<'_>,
        same_metric: impl Fn(GroupField) -> bool,
    ) -> Result<()> {
        let name = format!("${name}");
        let raw = arg
            .report()
            .with_context(|| format!("cannot load reference for {name}"))?;
        let reference = serde_json::from_str::<Report>(&raw)
            .context("expected a complete Mica summary")
            .and_then(|report| {
                let compare_value = same_metric(GroupField::Sum)
                    || same_metric(GroupField::Mean)
                    || same_metric(GroupField::Max);
                let compare_rows = compare_value || same_metric(GroupField::Count);
                let checks = report.check_metric(self, compare_rows, compare_value)?;
                report.bind(checks, self, &name, arg, &raw)
            })
            .with_context(|| format!("invalid value for {name}"))?;
        for rule in &mut self.per_group {
            if rule.field() == name {
                rule.reference = Some(GroupReference {
                    same_metric: same_metric(rule.measure),
                    ..reference.clone()
                });
            }
        }
        Ok(())
    }
}
