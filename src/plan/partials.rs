//! Check a complete group report and the program that combines disjoint
//! reports. A host can also supply approved reports directly from its store.
use super::reference::Named;
use super::*;
use crate::integers::WideField;
use crate::{input::Source, stream, ExpectedRequest, PartialList};
use serde::de::DeserializeSeed;
use serde::{ser::SerializeMap, Serializer};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    io::{Read, Write},
};

// Positional names also work when a producer groups by sum or count.
fn key_position(name: &str, width: usize) -> Option<usize> {
    if width == 1 {
        return (name == "key").then_some(0);
    }
    let digits = name.strip_prefix("key")?;
    if !digits.as_bytes().first()?.is_ascii_digit() || digits.starts_with('0') {
        return None;
    }
    let index = digits.parse::<usize>().ok()?.checked_sub(1)?;
    (index < width).then_some(index)
}

// Bind the complete layout once, including on an empty first report.
// A partial match of names is not enough when two fields have one type.
fn check_keys(source: &[Selected], target: &[Selected]) -> Result<()> {
    ensure!(
        source.len() == target.len(),
        "group by every partial key in order (.key for one, .key1, .key2, ... for several) or use all original fields"
    );
    let positional = target
        .iter()
        .enumerate()
        .all(|(i, c)| key_position(&c.field, target.len()) == Some(i));
    for (i, (original, column)) in source.iter().zip(target).enumerate() {
        ensure!(
            positional || original.field == column.field,
            "group by every partial key in order: expected .{} at position {}, found .{}",
            original.field,
            i + 1,
            column.field
        );
        ensure!(
            original.kind == column.kind,
            "type mismatch for partial .{}",
            column.field
        );
    }
    Ok(())
}

// A separately approved reference describes the original metric and
// filters, even when the receiver chooses positional key names.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct OriginalMetric {
    pub group_by: GroupColumns,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indicator: Option<Box<CountIf>>,
    #[serde(flatten)]
    pub row: RowFilter,
}

impl Columns {
    pub(super) fn original_metric(&self) -> Option<&OriginalMetric> {
        match &self.aggregate {
            Aggregate::Group {
                measures: Measures::Totals { totals, .. },
                ..
            } => totals.from_partials.as_deref(),
            _ => None,
        }
    }

    pub(super) fn check_partial_share(&self, params: Option<&Parameters>) -> Result<()> {
        self.check_share(params)?;
        if let Aggregate::Group {
            min_sum: Some(min), ..
        } = &self.aggregate
        {
            ensure!(
                min.matches(i64::from(u32::MAX)),
                "combined indicator .sum cannot exceed the maximum .count"
            );
        }
        Ok(())
    }
}

pub fn prepare_from_partials(source: &str, producer: &Local) -> Result<Prepared> {
    let Local::Report(Plan {
        query: Query::Records(cols),
        wait: false,
        limit: GroupLimit::All,
        output_integers,
    }) = producer
    else {
        bail!("partial producer needs a synchronous jsonl.group_by with limit all");
    };
    ensure!(
        *output_integers == JsonIntegers::QuoteWide,
        "partial producer must end with jsonl.report(\"quote_wide\")"
    );
    ensure!(
        cols.per_group.is_empty(),
        "partial producer must retain every group, remove per_group filters"
    );
    ensure!(
        cols.bounds().require_top.is_empty(),
        "apply top ranges after combining partials"
    );
    ensure!(
        !cols.bounds().has_shares(),
        "partial producer must retain every group, apply share after combining partials"
    );
    ensure!(
        !cols.bounds().has_maxima(),
        "partial producer must retain every group, apply upper bounds after combining partials"
    );
    let Aggregate::Group {
        group_by,
        measures,
        min_count: None,
        min_sum: None,
        min_mean: None,
    } = &cols.aggregate
    else {
        bail!("partial producer needs jsonl.group_by without group filters");
    };
    measures
        .rank_by()
        .check_single("partial producer needs a single ranking")?;
    let share = match measures {
        Measures::Indicator { .. } => true,
        Measures::Column { count_if: None, .. } => false,
        _ => bail!("partial producer needs original observation counts, remove count_if or totals"),
    };
    let keys = group_by.columns();
    let lookup = |name: &str| match name {
        "sum" | "count" => Some(Kind::Int),
        _ => key_position(name, keys.len())
            .map(|i| keys[i].kind)
            .or_else(|| group_by.kind(name)),
    };
    let mut next = Prepared::parse_with_partials(source, Some(&lookup), Some(share))?;
    let Local::Report(plan) = &mut next.local else {
        bail!("combine partial reports with jsonl.group_by and totals(.sum, .count)");
    };
    let Query::Records(Columns {
        aggregate:
            Aggregate::Group {
                measures: Measures::Totals { totals, .. },
                ..
            },
        per_group,
        ..
    }) = &mut plan.query
    else {
        bail!("combine partial reports with jsonl.group_by and totals(.sum, .count)");
    };
    if !per_group.is_empty() {
        totals.from_partials = Some(Box::new(OriginalMetric {
            group_by: group_by.clone(),
            value: cols.aggregate.fields().1.map(Into::into),
            indicator: measures.test().cloned().map(Box::new),
            row: cols.filters.row.clone(),
        }));
    }
    // Keep the bound rule, including the summand, key names and row
    // filters. Compute its wire representation once per checked pair.
    let mut rule: Map<String, Value> =
        serde_json::from_str(&JsonIntegers::QuoteWide.encode(producer)?)?;
    rule.remove("wait");
    totals.producer = Some(Arc::new(rule));
    let (receiver, target) = consumer(plan)?;
    check_keys(keys, target)?;
    if share {
        receiver.check_partial_share(Some(&next.params))?;
    }
    Ok(next)
}

impl Plan {
    #[doc(hidden)]
    pub fn needs_partial_receipts(&self) -> bool {
        matches!(&self.query, Query::Records(cols) if cols.original_metric().is_some())
    }
}

// Both the paired check and an independent submission by receipt must
// validate the consumer, even when every report has an empty ranking.
pub(crate) fn accepts_partials(plan: &Plan) -> bool {
    matches!(&plan.query, Query::Records(c) if c.aggregate.partial_count().is_some())
        && consumer(plan).is_ok()
}

fn consumer(plan: &Plan) -> Result<(&Columns, &[Selected])> {
    let Query::Records(receiver) = &plan.query else {
        bail!("combine partial reports with jsonl.group_by and totals(.sum, .count)");
    };
    ensure!(
        receiver.filters.input_counted
            && receiver.filters.input_integers == JsonIntegers::QuoteWide,
        "partial consumer needs jsonl.read(\"quote_wide\", \"counted\")"
    );
    ensure!(
        receiver.filters.row.is_empty(),
        "filter groups after combining partial reports, remove row filters"
    );
    // Each bound must come from an independent report. A segment's own
    // sum, count or key is not a budget or a prior observation.
    ensure!(
        receiver.per_group.is_empty()
            || (receiver.original_metric().is_some()
                && receiver
                    .per_group
                    .iter()
                    .all(|rule| rule.field().starts_with('$'))),
        "per_group on partial receipts needs a checked producer and a complete reference report"
    );
    let Aggregate::Group {
        group_by,
        measures: Measures::Totals { totals, .. },
        ..
    } = &receiver.aggregate
    else {
        bail!("combine partial reports with jsonl.group_by and totals(.sum, .count)");
    };
    ensure!(
        &*totals.sum == "sum" && &*totals.count == "count",
        "partial measures must use totals(.sum, .count) in that order"
    );
    let target = group_by.columns();
    for (i, col) in target.iter().enumerate() {
        ensure!(
            !matches!(&*col.field, "sum" | "count"),
            "partial .{} is a measure, use positional keys for this grouping",
            col.field
        );
        ensure!(
            key_position(&col.field, target.len()).is_none_or(|p| p == i),
            "group by every partial key in order, use positional keys if original names conflict"
        );
    }
    for field in receiver.filters.required_fields() {
        let kind = match field.name.as_str() {
            "sum" | "count" => Some(Kind::Int),
            name => group_by.kind(name),
        };
        ensure!(
            kind == Some(field.kind),
            "unknown or mistyped partial column .{}",
            field.name
        );
    }
    Ok((receiver, target))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: Value,
    count: NonZeroU32,
    sum: Value,
}

#[derive(Deserialize)]
struct Saved {
    rows: u32,
    matched: u32,
    groups: usize,
    input_bytes: u64,
    top: Vec<Named<Entry>>,
    #[serde(flatten)]
    rule: Map<String, Value>,
}

// The store supplies the original summary, never a host's re-encoded top
// list. Check the invariant part once and compare it across all segments.
fn check_rule(rule: &Map<String, Value>, receiver: &Columns, keys: &[Selected]) -> Result<()> {
    for k in rule.keys() {
        ensure!(
            matches!(
                k.as_str(),
                "group_by"
                    | "value"
                    | "indicator"
                    | "rank_by"
                    | "limit"
                    | "output_integers"
                    | "input_counted"
                    | "input_integers"
                    | "require_unique"
                    | "inventory_sha256"
                    | "require_selection"
                    | "require_rows"
                    | "require_ranges"
                    | "require_sum"
                    | "require_groups"
                    | "group_keys_sha256"
                    | "equals"
                    | "equals_int"
                    | "above"
                    | "at_least"
                    | "compare_int"
            ),
            "unsupported partial field {k}"
        );
    }
    let field = |k: &str| {
        rule.get(k)
            .with_context(|| format!("missing partial field {k}"))
    };
    ensure!(
        field("limit")? == "all" && field("output_integers")? == "quote_wide",
        "partial producer needs all and quote_wide"
    );
    let rank = GroupOrder::deserialize(field("rank_by")?)?;
    rank.check_single("expected a single partial ranking")?;
    let share = rule.contains_key("indicator");
    ensure!(
        rule.get("value")
            .and_then(Value::as_str)
            .is_some_and(identifier)
            != share,
        "partial producer needs one value column or indicator"
    );
    if share {
        receiver.check_partial_share(None)?;
    }
    let source = reference::decode_columns(field("group_by")?)?;
    check_keys(&source, keys)
}

// Only the endpoints of the independently approved field may vary.
// Remove them before comparing every other component of the rules.
fn take_interval(rule: &mut Map<String, Value>, field: &str) -> Result<(i64, i64)> {
    let range = rule
        .get_mut("require_ranges")
        .and_then(Value::as_array_mut)
        .and_then(|ranges| {
            ranges
                .iter_mut()
                .find(|r| r["field"] == field && r["complete"] == true)
        })
        .context("coverage requires a complete interval on the approved field")?;
    let lo = WideField("min").deserialize(range["min"].take())?;
    let hi = WideField("max").deserialize(range["max"].take())?;
    Ok((lo, hi))
}

impl Saved {
    // Exactly the same field order and counted trailer as partialInput for
    // one segment. A single reusable buffer holds at most one segment.
    fn write_rows(&self, keys: &[Selected], out: &mut Vec<u8>) -> Result<()> {
        ensure!(
            self.groups == self.top.len()
                && self.groups <= GROUP_LIMIT
                && self.matched <= self.rows
                && self.rows <= MAX_ROWS
                && (u64::from(self.rows)..=stream::MAX_INPUT).contains(&self.input_bytes),
            "invalid partial report counts"
        );
        if let Some(bounds) = self.rule.get("require_groups") {
            Named::<IntegerBounds>::deserialize(bounds)?
                .0
                .check_groups(self.groups)?;
        }
        let filtered = ["above", "at_least", "equals", "equals_int", "compare_int"]
            .iter()
            .any(|k| self.rule.contains_key(*k));
        ensure!(
            filtered || self.matched == self.rows,
            "missing partial row filters"
        );
        let share = self.rule.contains_key("indicator");
        let mut count = 0u64;
        let mut seen = HashSet::with_capacity(self.groups);
        for Named(item) in &self.top {
            ensure!(seen.insert(&item.key), "duplicate partial key");
            count += u64::from(item.count.get());
            if share {
                ensure!(
                    item.sum
                        .as_u64()
                        .is_some_and(|s| s <= u64::from(item.count.get())),
                    "invalid partial indicator count"
                );
            }
            let values = if keys.len() == 1 {
                std::slice::from_ref(&item.key)
            } else {
                item.key
                    .as_array()
                    .context("expected a composite partial key")?
                    .as_slice()
            };
            ensure!(values.len() == keys.len(), "wrong partial key width");
            let mut writer = serde_json::Serializer::new(&mut *out);
            let mut row = writer.serialize_map(Some(keys.len() + 2))?;
            for (key, value) in keys.iter().zip(values) {
                row.serialize_entry(&key.field, value)?;
            }
            row.serialize_entry("sum", &item.sum)?;
            row.serialize_entry("count", &item.count)?;
            row.end()?;
            out.push(b'\n');
        }
        ensure!(
            count == u64::from(self.matched),
            "partial counts disagree with matched rows"
        );
        if let Some(expected) = self.rule.get("group_keys_sha256") {
            // The receiver may use positional aliases. Recheck the inventory
            // with the producer's field names before forwarding any rows.
            let source = reference::decode_columns(
                self.rule
                    .get("group_by")
                    .context("missing partial group_by")?,
            )?;
            let encoded = seen
                .into_iter()
                .map(|key| stream::reference_key(key, &source))
                .collect::<Result<Vec<_>>>()?;
            stream::check_group_keys(
                &GroupColumns::indexed(source),
                encoded.iter().map(String::as_str),
                expected
                    .as_str()
                    .context("invalid partial group keys SHA-256")?,
            )?;
        }
        writeln!(out, "[\"rows\",{}]", self.groups)?;
        Ok(())
    }
}

struct Approved<'a> {
    list: &'a PartialList,
    keys: &'a [Selected],
    receiver: &'a Columns,
    load: &'a mut dyn FnMut(&ExpectedRequest) -> Result<String>,
}

impl Source for Approved<'_> {
    fn approved_partials(&self) -> bool {
        true
    }

    fn each(&mut self, scan: &mut dyn FnMut(&mut dyn Read) -> Result<()>) -> Result<()> {
        let Aggregate::Group {
            measures: Measures::Totals { totals, .. },
            ..
        } = &self.receiver.aggregate
        else {
            unreachable!("checked partial receiver");
        };
        let mut rule = totals.producer.as_deref().map(std::borrow::Cow::Borrowed);
        let mut approved_interval = None;
        if let (Some(expected), Some(bounds)) = (&mut rule, &self.list.coverage) {
            approved_interval = Some(take_interval(expected.to_mut(), &bounds.field)?);
        }
        let mut rows = Vec::new();
        let mut intervals = Vec::new();
        for receipt in &self.list.partials {
            let mut consume = || -> Result<()> {
                let raw = (self.load)(receipt)?;
                let raw = raw.strip_suffix('\n').unwrap_or(&raw);
                ensure!(raw.len() <= MAX_SUMMARY, "partial summary over 8 KiB");
                let Named(mut report) = serde_json::from_str::<Named<Saved>>(raw)?;
                if let Some(bounds) = &self.list.coverage {
                    let (lo, hi) = take_interval(&mut report.rule, &bounds.field)?;
                    ensure!(
                        lo <= hi && lo.abs_diff(hi).checked_add(1) == Some(u64::from(report.rows)),
                        "partial interval does not cover its source rows"
                    );
                    intervals.push((lo, hi));
                }
                if let Some(expected) = &rule {
                    if **expected != report.rule {
                        let key = expected
                            .keys()
                            .chain(report.rule.keys())
                            .find(|k| expected.get(*k) != report.rule.get(*k))
                            .context("partial rule mismatch")?;
                        if totals.producer.is_some() {
                            bail!("partial report differs from the checked producer at {key}");
                        }
                        bail!("partial reports use different rules at {key}");
                    }
                } else {
                    check_rule(&report.rule, self.receiver, self.keys)?;
                }
                rows.clear();
                report.write_rows(self.keys, &mut rows)?;
                rule.get_or_insert(std::borrow::Cow::Owned(report.rule));
                scan(&mut rows.as_slice())
            };
            consume().with_context(|| format!("partial job {}", receipt.id))?;
        }
        if let Some(bounds) = &self.list.coverage {
            if let Some(range) = approved_interval {
                ensure!(range == (bounds.first, bounds.last) || intervals.contains(&range),
                    "checked producer interval must cover the approved range or one of its segments");
            }
            intervals.sort_unstable();
            let mut next = i128::from(bounds.first);
            for (lo, hi) in intervals {
                ensure!(
                    next == i128::from(lo) && hi <= bounds.last,
                    "gap, overlap or unexpected interval in partial coverage"
                );
                next = i128::from(hi) + 1;
            }
            ensure!(
                next == i128::from(bounds.last) + 1,
                "missing end of partial coverage"
            );
        }
        Ok(())
    }
}

pub fn scan_partials(
    list: &PartialList,
    plan: &Plan,
    integers: JsonIntegers,
    load: &mut dyn FnMut(&ExpectedRequest) -> Result<String>,
) -> Result<(String, bool)> {
    let (receiver, keys) = consumer(plan)?;
    let mut source = Approved {
        list,
        keys,
        receiver,
        load,
    };
    let (summary, outcome) = stream::summarize(&mut source, plan, integers)?;
    Ok((summary, outcome.waiting))
}
