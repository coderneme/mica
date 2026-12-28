//! Bind a small complete summary as data. The host approves its source
//! and period. Mica checks the shape, typed keys and required measures.
//! same_metric also checks the bound row filters and the value column.
use super::*;
use crate::{integers::WideField, stream::reference_key, ExpectedRequest, InputSha256};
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
    valid: fn(&U) -> bool,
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
            valid(&bound) && expected.is_none_or(|e| e[i] == bound),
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
    #[serde(flatten)]
    extra: BTreeMap<String, serde::de::IgnoredAny>,
}

// A hit adds [first, i64::MAX] to the sum, a miss adds [i64::MIN, first-1].
// Bound the unknown number of misses without assuming all amounts are positive.
// i128 covers a u32 count times either endpoint and the sum over GROUP_LIMIT keys.
fn rows_for_sum(count: u32, sum: i64, first: i128) -> Result<(i128, i128)> {
    const LOW: i128 = i64::MIN as i128;
    const HIGH: i128 = i64::MAX as i128;
    const IMPOSSIBLE: &str = "reference count_if is inconsistent with the group sum";
    let hits = i128::from(count);
    let total = i128::from(sum);
    ensure!(hits == 0 || first <= HIGH, IMPOSSIBLE);

    // A present key needs a row even when its count and sum are both zero.
    let mut least = i128::from(count == 0);
    let last_miss = first - 1;
    if total < hits * first {
        // Even the smallest hits need offsets. Round up the required refunds.
        least = least.max(1 + (hits * first - total - 1) / -LOW);
    } else if total > hits * HIGH {
        // With zero hits a positive total must come entirely from misses.
        ensure!(last_miss > 0, IMPOSSIBLE);
        least = 1 + (total - hits * HIGH - 1) / last_miss;
    }
    let most = if first == LOW {
        0
    } else if last_miss < 0 {
        // Every miss reduces even the largest possible total.
        (hits * HIGH - total) / -last_miss
    } else {
        i128::from(MAX_ROWS)
    };
    ensure!(least <= most, IMPOSSIBLE);
    Ok((hits + least, hits + most))
}

impl Report<'_> {
    fn check_metric(&self, cols: &Columns, compare_rows: bool, compare_value: bool) -> Result<()> {
        let original = cols.original_metric();
        let row = original.map_or(&cols.filters.row, |m| &m.row);
        let integer = |c: IntegerCondition| c.0;
        let field = |c: &Condition<i64>| identifier(&c.field);
        check_filter(
            "at_least",
            self.at_least,
            compare_rows.then_some(&row.at_least),
            integer,
            field,
        )?;
        check_filter(
            "above",
            self.above,
            compare_rows.then_some(&row.above),
            integer,
            |c| identifier(&c.field) && c.value != i64::MAX,
        )?;
        check_filter(
            "equals_int",
            self.equals_int,
            compare_rows.then_some(&row.equals_int),
            integer,
            field,
        )?;
        check_filter(
            "equals",
            self.equals,
            compare_rows.then_some(&row.equals),
            std::convert::identity,
            |c| identifier(&c.field) && c.value.len() <= TEXT_LIMIT,
        )?;
        check_filter(
            "compare_int",
            self.compare_int,
            compare_rows.then_some(&row.compare_int),
            std::convert::identity,
            |c| identifier(&c.field) && identifier(&c.other) && c.field != c.other,
        )?;
        ensure!(
            self.matched == self.rows
                || self.at_least.is_some()
                || self.above.is_some()
                || self.equals_int.is_some()
                || self.equals.is_some()
                || self.compare_int.is_some(),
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
        Ok(())
    }

    fn bind(
        self,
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
        if let Some(Named(bounds)) = self.require_groups {
            bounds.check_groups(self.groups)?;
        }
        for field in self.extra.keys() {
            ensure!(
                matches!(field.as_str(), "input_counted" | "input_integers" | "require_unique"
                    | "inventory_sha256" | "require_rows" | "require_ranges" | "require_selection")
                    || (field == "require_sum" && (self.sum_by.is_some() || self.group_by.is_some())),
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
        let original = cols.original_metric();
        let group = original.map_or(cols.aggregate.fields().0, |m| &m.group_by);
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
        // Only a constant cutoff on the reference's own summand bounds its sum.
        let first_hit = match &self.count_if {
            Some(CountIf::AtLeast(c)) if self.value.as_ref() == Some(&c.field) => {
                Some(i128::from(c.value))
            }
            Some(CountIf::Above(c)) if self.value.as_ref() == Some(&c.field) => {
                Some(i128::from(c.value) + 1)
            }
            _ => None,
        };
        let (mut minimum_rows, mut maximum_rows) = (0i128, 0i128);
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
            if let Some(n) = count {
                ensure!(
                    conditional || n > 0,
                    "an ordinary group count must be positive"
                );
                let (min, max) = match (sum, first_hit) {
                    (Some(s), Some(first)) => rows_for_sum(n, s, first)?,
                    _ => (i128::from(n.max(1)), i128::from(MAX_ROWS)),
                };
                minimum_rows += min;
                maximum_rows += max;
                if indicator {
                    ensure!(
                        sum.is_some_and(|s| (0..=i64::from(n)).contains(&s)),
                        "invalid reference indicator total"
                    );
                }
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
                values
                    .insert(reference_key(&key, group.columns())?, measures)
                    .is_none(),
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
        } else if has_count {
            ensure!(
                minimum_rows == matched,
                "reference counts disagree with matched rows"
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
                report.check_metric(self, compare_rows, compare_value)?;
                report.bind(self, &name, arg, &raw)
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
