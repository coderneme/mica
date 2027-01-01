//! Synchronous, in-process execution on caller-supplied JSONL.
//!
//! Programs are immutable. Every call owns its scanner, budgets and output.
//! Hosts supply finite input and limit concurrent calls. No CLI home or job store.

mod input;
mod integers;
mod parts;
mod plan;
mod request;
mod scripts;
mod stream;

use anyhow::{ensure, Result};
use std::{collections::BTreeMap, io::Read};

pub use input::{InputPart, InputSha256, MAX_PARTS};
pub use integers::JsonIntegers;
pub use parts::{PartList, PartialList};
pub use plan::{
    ChangeKeys, ColumnOp, ColumnTest, Condition, CountIf, FieldError, GroupBound, GroupField,
    GroupLimit, GroupOrder, GroupReference, GroupThreshold, GroupUpperBound, InputBound,
    InputRange, IntegerBounds, Kind as FieldType, MeanBound, PriorValue, ReferenceBound, ReplyMode,
    RequiredSelection, RowRequirement, Selected as SelectionField, SortField, TopRange,
};
pub use request::{ExpectedRequest, ReportTemplate, RequestPlan};
pub use scripts::{check_scripts, run_scripts, run_scripts_with_receipt, verify_batch_receipt};

// The binary is a separate crate. Keep its low-level bridge out of the embedding API.
#[doc(hidden)]
pub mod cli {
    pub use crate::request::validate_ttl;

    pub fn check_matched(
        template: &crate::Template,
        fields: &[(&str, &str)],
    ) -> anyhow::Result<()> {
        template.0.check_matched(fields)
    }

    pub use crate::scripts::{session, Ranking, SessionOptions};
    pub mod parts {
        pub use crate::parts::{
            expected_digest, note_sources, run, run_inputs, run_inputs_with_receipt, saved_input,
            scan,
        };
    }
    pub mod plan {
        pub use crate::plan::{
            arguments, arguments_with_reports, check, checked_arguments, compile, compile_local,
            ordered_plan, prepare, prepare_after, prepare_from_partials,
            prepare_preserving_matches, scan_partials, trusted_arguments, Arguments, Local, Plan,
            Prepared, DEFAULT, LIMIT,
        };
    }
    pub mod stream {
        pub use crate::stream::{
            open_input, read_counted, run_local, scan, valid_id, Evidence, MAX_INPUT,
        };
    }
}

/// A compiled, local script. Reuse it with independent inputs.
pub struct Program {
    local: plan::Local,
    // A host preference covered by a program digest must survive execution.
    // Keep it separate from the script's declaration in the plan and report.
    pin: Option<(JsonIntegers, Box<str>)>,
}

/// A checked local script with named parameters. Bind a complete set
/// of values for each rule. The template retains no caller-supplied values.
pub struct Template(plan::Prepared);

impl Template {
    /// Parse a reusable script without reading input.
    #[inline]
    pub fn compile(source: &str) -> Result<Self> {
        Self::local(plan::Prepared::parse(source, None)?)
    }

    /// Check input selectors once, before binding any values.
    pub fn compile_for(source: &str, lookup: impl Fn(&str) -> Option<FieldType>) -> Result<Self> {
        Self::local(plan::Prepared::parse(source, Some(&lookup))?)
    }

    /// Check this template against the columns emitted by a preceding selection.
    /// Use the same output mode when running the producer.
    pub fn compile_after(source: &str, producer: &Program, output: JsonIntegers) -> Result<Self> {
        Self::local(producer.prepare_after(source, output, false)?)
    }

    /// Like [Program::compile_from_partials], rechecking share bounds on each binding.
    pub fn compile_from_partials(source: &str, producer: &Program) -> Result<Self> {
        Self::local(plan::prepare_from_partials(source, &producer.local)?)
    }

    /// Like [Self::compile_after], but also require the producer to keep every
    /// possible match and required row for this consumer. Each [Self::bind]
    /// checks the actual values against the same bound producer.
    pub fn compile_preserving_matches(
        source: &str,
        producer: &Program,
        output: JsonIntegers,
    ) -> Result<Self> {
        Self::local(producer.prepare_after(source, output, true)?)
    }

    #[inline]
    fn local(prepared: plan::Prepared) -> Result<Self> {
        ensure!(!prepared.waits(), "use submit for scripts with await");
        Ok(Self(prepared))
    }

    /// Bind `name=value` pairs as data. With `name@sha256=value`, supply
    /// the 64 hexadecimal digits of the independently approved value's
    /// [InputSha256]. A rejected binding leaves earlier programs and
    /// the template unchanged.
    pub fn bind(&self, values: &[&str]) -> Result<Program> {
        Program::local(self.0.bind(&plan::arguments(values)?)?)
    }

    /// Resolve `name@report=ID:REQUEST` only for report parameters. The
    /// host checks both IDs and successful completion without an external
    /// reply, then returns the exact summary JSON (without a CLI newline).
    /// Each reference parameter is loaded once per binding, never per row.
    pub fn bind_with_reports(
        &self,
        values: &[&str],
        load: impl Fn(&ExpectedRequest) -> Result<String>,
    ) -> Result<Program> {
        Program::local(self.0.bind(&plan::arguments_with_reports(values, &load)?)?)
    }

    /// Check a proposal against an independently supplied template and values.
    /// In `approved_values`, `name@digest=HEX` checks the same named inline
    /// value against the host's SHA-256 before binding it in the trusted plan.
    /// Saved reports must have the same parameter names and receipts before
    /// the loader is called. Each such pair reads one summary for this check.
    /// Only the returned binding is approved. Check each new binding again.
    pub fn bind_checked_with_reports(
        &self,
        values: &[&str],
        approved: &Self,
        approved_values: &[&str],
        load: impl Fn(&ExpectedRequest) -> Result<String>,
    ) -> Result<Program> {
        let (candidate, _) = self
            .0
            .bind_checked(values, &approved.0, approved_values, &load)?;
        Program::local(candidate)
    }
}

/// Counts from the complete report, before any ranking cutoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportCounts {
    /// Rows matched before any minimum on group totals.
    pub matched: u64,
    /// Groups that passed the minimum, including any outside the returned list.
    /// For changes, counts only nonzero deltas. Read the full report for
    /// changes in the pooled mean or in membership alone.
    pub groups: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MatchConditions<'a> {
    /// How integer columns must be encoded before comparison.
    pub input_integers: JsonIntegers,
    /// Each input must end with a separate `["rows", n]` record.
    pub input_counted: bool,
    /// Digest of the original selected rows, checked in declared column order.
    pub require_selection: Option<&'a RequiredSelection>,
    /// The identity checked across all input rows, before filters. Empty disables it.
    pub require_unique: BTreeMap<&'a str, FieldType>,
    /// Optional digest of the sorted, typed identities before filtering.
    pub inventory_sha256: Option<&'a InputSha256>,
    /// Each requirement must hold on at least one complete row before filtering.
    pub require_rows: &'a [RowRequirement],
    /// Every row must satisfy these inclusive bounds, even if filtered out.
    pub require_ranges: &'a [InputRange],
    /// Exact signed integers stay separate from text even when quoted in JSON.
    pub equals_int: BTreeMap<&'a str, i64>,
    pub equals: BTreeMap<&'a str, &'a str>,
    pub at_least: BTreeMap<&'a str, i64>,
    /// Strict lower bounds on raw integers, before grouping.
    pub above: BTreeMap<&'a str, i64>,
    /// Row filters only. An indicator or count_if is part of the metric.
    pub compare_int: &'a [ColumnTest],
}

impl<'a> MatchConditions<'a> {
    fn from_filters(filters: &'a plan::Predicates) -> Self {
        Self {
            input_integers: filters.input_integers,
            input_counted: filters.input_counted,
            require_selection: filters.required_selection(),
            inventory_sha256: filters.inventory_sha256(),
            require_rows: filters.required_rows(),
            require_ranges: filters.required_ranges(),
            compare_int: &filters.row.compare_int,
            above: filters
                .row
                .above
                .iter()
                .map(|c| (c.field.as_str(), c.value))
                .collect(),
            require_unique: filters
                .identity()
                .iter()
                .map(|col| (col.field.as_ref(), col.kind))
                .collect(),
            equals_int: filters
                .row
                .equals_int
                .iter()
                .map(|c| (c.field.as_str(), c.value))
                .collect(),
            equals: filters
                .row
                .equals
                .iter()
                .map(|c| (c.field.as_str(), c.value.as_str()))
                .collect(),
            at_least: filters
                .row
                .at_least
                .iter()
                .map(|c| (c.field.as_str(), c.value))
                .collect(),
        }
    }
}

/// The upstream row conditions and the exact columns exposed, in output order.
#[derive(Debug, PartialEq, Eq)]
pub struct SelectionSpec<'a> {
    pub conditions: MatchConditions<'a>,
    /// Format declared by the selection. See [Program::output_integers] for delivery.
    pub output_integers: JsonIntegers,
    pub fields: Vec<(&'a str, FieldType)>,
    /// Append one final row count, including when no rows match.
    pub output_counted: bool,
}

/// The measures kept for each group and the field used to rank them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric<'a> {
    Count,
    Sum(&'a str),
    /// Largest signed observation in each matching group.
    Max {
        value: &'a str,
        min_peak: Option<GroupBound<i64>>,
        max_peak: Option<GroupUpperBound<i64>>,
    },
    CountAndSum {
        value: &'a str,
        /// One ranking, a tie-break order, or independent count and sum rankings.
        rank_by: GroupOrder,
        /// Only restricts the count. All matching rows contribute to the sum.
        count_if: Option<&'a CountIf>,
        min_count: Option<GroupBound<i64>>,
        min_sum: Option<GroupBound<i64>>,
        /// Lower bound on the exact mean of all matching rows.
        min_mean: Option<GroupBound<MeanBound>>,
    },
    /// All matching rows contribute to the count. The sum counts just the
    /// hits and the mean is the exact share of hits among those rows.
    Indicator {
        indicator: &'a CountIf,
        rank_by: GroupOrder,
        min_count: Option<GroupBound<i64>>,
        min_sum: Option<GroupBound<i64>>,
        min_mean: Option<GroupBound<MeanBound>>,
    },
    /// Combine sums and observation counts from disjoint, complete summaries.
    /// The host checks the source and the scope of both measures.
    Totals {
        sum: &'a str,
        count: &'a str,
        rank_by: GroupOrder,
        min_count: Option<GroupBound<i64>>,
        min_sum: Option<GroupBound<i64>>,
        min_mean: Option<GroupBound<MeanBound>>,
    },
}

/// A JSONL report's row conditions, grouping, measure, bounds and limit.
#[derive(Debug, PartialEq, Eq)]
pub struct ReportSpec<'a> {
    pub conditions: MatchConditions<'a>,
    /// Format declared by the report. See [Program::output_integers] for delivery.
    pub output_integers: JsonIntegers,
    /// Group columns in the same order as components in the delivered key.
    pub group_by: Vec<&'a str>,
    /// The type of each key component, independent of its JSON encoding.
    pub group_types: Vec<FieldType>,
    pub metric: Metric<'a>,
    /// Check each final sum before group filters and ranking.
    pub require_sum: Option<IntegerBounds>,
    /// Qualifying keys after group filters, before tie handling and truncation.
    pub require_groups: Option<IntegerBounds>,
    /// Expected inventory of distinct qualifying keys before the cutoff.
    pub group_keys_sha256: Option<&'a InputSha256>,
    /// Optional inventories for the two directions of a changes ranking.
    pub change_keys_sha256: Option<&'a ChangeKeys>,
    /// Ranges checked on the delivered list after ties and deduplication.
    pub require_top: &'a [TopRange],
    /// If nonempty, each checked identity must occur once per period in the same group.
    pub require_pairs: BTreeMap<&'a str, FieldType>,
    /// Pair all rows of the two periods before applying the other row filters.
    pub pair_before_filter: bool,
    /// Columns, prior rows or complete reports supplying one reference per measure.
    pub per_group: &'a [GroupThreshold],
    /// Minimum count for the same key in the single comparison population.
    pub min_prior_count: Option<GroupBound<i64>>,
    /// An optional lower bound on the exact proportional increase.
    pub min_growth_rate: Option<GroupBound<MeanBound>>,
    /// Increase in the ranked measure's own units, before applying the limit.
    pub min_excess: Option<GroupBound<MeanBound>>,
    /// Minimum remaining amount below a per-group upper bound.
    pub min_headroom: Option<GroupBound<MeanBound>>,
    /// Fraction of all current counts before group filtering or ranking.
    pub min_count_share: Option<GroupBound<MeanBound>>,
    /// Fraction of the current sum across all groups before group filtering.
    pub min_sum_share: Option<GroupBound<MeanBound>>,
    /// Upper share limits use the same totals over all current groups.
    pub max_count_share: Option<GroupUpperBound<MeanBound>>,
    pub max_sum_share: Option<GroupUpperBound<MeanBound>>,
    /// Lower bound for count or sum alone. Peak and joint bounds are in [Metric].
    pub min_total: Option<GroupBound<i64>>,
    /// Upper bounds filter completed groups before the ranking cutoff.
    pub max_count: Option<GroupUpperBound<i64>>,
    pub max_sum: Option<GroupUpperBound<i64>>,
    pub max_mean: Option<GroupUpperBound<MeanBound>>,
    /// Applies to each ranking. WithTies can return more than K entries.
    /// RejectSplitTies returns [SplitTie] if the cutoff would split a tie.
    /// [GroupOrder::Merged] checks a separate cap on the distinct keys.
    pub limit: GroupLimit,
}

/// The approved limit would split equal scores. No result is delivered.
/// For separate rankings, primary identifies the first affected list.
/// For changes, by_excess identifies increases and by_headroom decreases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitTie {
    pub limit: usize,
    pub primary: GroupField,
    pub secondary: Option<GroupField>,
    /// The tied score is the primary measure minus its per-group bound.
    pub by_excess: bool,
    /// The tied score is the per-group upper bound minus the primary measure.
    pub by_headroom: bool,
    /// The tied score is the increase divided by the positive reference.
    pub by_growth_rate: bool,
}

impl std::fmt::Display for SplitTie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "reject_split_ties({}): limit splits a tie on ",
            self.limit,
        )?;
        if self.by_excess {
            return write!(f, "excess({})", self.primary.name());
        }
        if self.by_headroom {
            return write!(f, "headroom({})", self.primary.name());
        }
        if self.by_growth_rate {
            return write!(f, "growth_rate({})", self.primary.name());
        }
        f.write_str(self.primary.name())?;
        if let Some(secondary) = self.secondary {
            write!(f, " and {}", secondary.name())?;
        }
        Ok(())
    }
}

impl std::error::Error for SplitTie {}

/// The two finished rankings together need more distinct groups than
/// the host approved. No partial list is returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergedLimitExceeded {
    pub max_groups: usize,
    pub selected: usize,
}

impl std::fmt::Display for MergedLimitExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "merged({}): {} distinct groups exceed the shared limit",
            self.max_groups, self.selected
        )
    }
}

impl std::error::Error for MergedLimitExceeded {}

impl Program {
    /// Check the script once. Waiting for a reply requires a stored job.
    pub fn compile(source: &str) -> Result<Self> {
        Self::local(plan::compile_local(source)?)
    }

    /// Bind a local program and obtain the same program_sha256 as `mica check --pin`.
    /// Inspect the returned program before approving a handoff. The digest covers
    /// the effective output format. [Self::run] and counts keep that format.
    /// An explicit request for a different effective format fails before reading.
    /// Within one host, retain the inspected program directly instead.
    pub fn compile_with_digest(
        source: &str,
        values: &[&str],
        output: JsonIntegers,
    ) -> Result<(Self, String)> {
        let args = plan::arguments(values)?;
        let program = Self::local(plan::prepare(source, None)?.finish(&args)?)?;
        let digest = program.local.program_sha256(source, &args, output)?;
        Ok((program.pin_output(output, &digest), digest))
    }

    /// Compile a JSONL script against known field names and types before opening input.
    /// The lookup receives bare names, can be called repeatedly and is never retained.
    /// Return None for an unknown name. A mismatch is a [FieldError].
    /// Input validation still runs on every row. The host must check the decision.
    pub fn compile_for(source: &str, lookup: impl Fn(&str) -> Option<FieldType>) -> Result<Self> {
        Self::local(plan::parse(source, Some(&lookup))?)
    }

    /// Check the final count convention, types and integer encoding expected by this consumer.
    /// Inspect the producer's [Self::selection_spec] separately for filters and extra columns.
    pub fn compile_after(source: &str, producer: &Program, output: JsonIntegers) -> Result<Self> {
        Self::local(
            producer
                .prepare_after(source, output, false)?
                .finish(&plan::Arguments::new())?,
        )
    }

    /// Check a totals consumer against a complete, synchronous group report.
    /// Use [Self::run_partials] with trusted complete summaries, or forward
    /// counted quote_wide JSONL with the original grouping fields or positional
    /// keys (key for a single field, key1, key2, ... for a tuple), sum and count.
    /// The host checks the producer, unit, coverage and disjoint inputs.
    pub fn compile_from_partials(source: &str, producer: &Program) -> Result<Self> {
        Self::local(
            plan::prepare_from_partials(source, &producer.local)?.finish(&plan::Arguments::new())?,
        )
    }

    /// A comparison using the original group names and metric needs
    /// [Self::run_partials]. Forwarded JSONL cannot prove that provenance.
    pub fn requires_partial_receipts(&self) -> bool {
        matches!(&self.local, plan::Local::Report(plan) if plan.needs_partial_receipts())
    }

    /// Check the handoff as in [Self::compile_after] and reject upstream
    /// filters that can drop matching or required rows, or hide duplicates
    /// or out-of-range values from a downstream check.
    /// Assumes valid rows and an unchanged transfer. The caller still approves
    /// both scripts and handles a selection returning no rows.
    pub fn compile_preserving_matches(
        source: &str,
        producer: &Program,
        output: JsonIntegers,
    ) -> Result<Self> {
        Self::local(
            producer
                .prepare_after(source, output, true)?
                .finish(&plan::Arguments::new())?,
        )
    }

    fn local(local: plan::Local) -> Result<Self> {
        if let plan::Local::Report(report) = &local {
            ensure!(!report.wait, "use submit for scripts with await");
        }
        Ok(Self { local, pin: None })
    }

    fn pin_output(mut self, output: JsonIntegers, digest: &str) -> Self {
        self.pin = Some((self.local.output_integers(output), digest.into()));
        self
    }

    fn pinned_output(&self) -> Option<JsonIntegers> {
        self.pin.as_ref().map(|(output, _)| *output)
    }

    fn checked_output(&self, requested: JsonIntegers) -> Result<JsonIntegers> {
        let actual = self.local.output_integers(requested);
        if let Some(pinned) = self.pinned_output() {
            ensure!(
                actual == pinned,
                "integer format differs from the pinned program, use {pinned:?}"
            );
        }
        Ok(actual)
    }

    fn prepare_after(
        &self,
        source: &str,
        output: JsonIntegers,
        preserve: bool,
    ) -> Result<plan::Prepared> {
        let output = self.checked_output(output)?;
        plan::prepare_handoff(source, &self.local, output, preserve)
    }

    /// Inspect the input convention before a JSONL report or selection. CI has a fixed schema.
    pub fn input_integers(&self) -> Option<JsonIntegers> {
        self.local.input_filters().map(|f| f.input_integers)
    }

    /// A pinned program returns its fixed format for any preference. Otherwise
    /// combine the script declaration with the requested format. Check this
    /// result against the receiving host's requirements before approval.
    pub fn output_integers(&self, requested: JsonIntegers) -> JsonIntegers {
        self.pinned_output()
            .unwrap_or_else(|| self.local.output_integers(requested))
    }

    /// Test the same conditions as [Self::require_same_plan] without building
    /// a diagnostic. Use this when trying several independently approved plans
    /// or when the host supplies its own repair hints. This does not compare
    /// source digests or verify the input.
    #[inline]
    #[must_use]
    pub fn same_plan(&self, approved: &Self) -> bool {
        self.local == approved.local && self.pinned_output() == approved.pinned_output()
    }

    /// Require the same bound plan and output pin as a trusted program.
    /// This compares the compiled operations, including their checks and
    /// integer conventions. It ignores source spelling and parameter names.
    /// Approve the reference independently. Check input identity separately.
    pub fn require_same_plan(&self, approved: &Self) -> Result<()> {
        self.local.require_same_plan(&approved.local)?;
        ensure!(
            self.pinned_output() == approved.pinned_output(),
            "plan differs from approved script at pinned integer format"
        );
        Ok(())
    }

    /// Inspect a projection before letting it send any rows to another program.
    pub fn selection_spec(&self) -> Option<SelectionSpec<'_>> {
        let plan::Local::Rows(rows) = &self.local else {
            return None;
        };
        Some(SelectionSpec {
            conditions: MatchConditions::from_filters(&rows.filters),
            output_integers: rows.output_integers,
            output_counted: rows.output_counted,
            fields: rows
                .select
                .iter()
                .map(|c| (c.field.as_ref(), c.kind))
                .collect(),
        })
    }

    // A host checking only the matching rows needs no key or type vectors.
    fn report_conditions(&self) -> Option<(&plan::Columns, GroupLimit, MatchConditions<'_>)> {
        let plan::Local::Report(report) = &self.local else {
            return None;
        };
        let plan::Query::Records(columns) = &report.query else {
            return None;
        };
        let mut conditions = MatchConditions::from_filters(&columns.filters);
        if let Some((name, key)) = columns.named_key() {
            conditions.equals.insert(name, key);
        }
        Some((columns, report.limit, conditions))
    }

    /// Check which rows contribute to `matched`. For decisions based on `top`, use [Self::report_spec].
    pub fn match_conditions(&self) -> Option<MatchConditions<'_>> {
        self.report_conditions()
            .map(|(_, _, conditions)| conditions)
    }

    /// Inspect a JSONL report before reading input. Selections and CI scripts return `None`.
    /// A named key contributes an equality condition and has a limit of one.
    pub fn report_spec(&self) -> Option<ReportSpec<'_>> {
        let (columns, limit, conditions) = self.report_conditions()?;
        let (group_by, value) = columns.aggregate.fields();
        let group_by = group_by.columns();
        Some(ReportSpec {
            conditions,
            output_integers: self.local.output_integers(JsonIntegers::Numbers),
            group_by: group_by.iter().map(|c| c.field.as_ref()).collect(),
            group_types: group_by.iter().map(|c| c.kind).collect(),
            require_pairs: columns
                .filters
                .pair_identity()
                .iter()
                .map(|col| (col.field.as_ref(), col.kind))
                .collect(),
            pair_before_filter: columns.filters.pair_before_filter(),
            metric: match &columns.aggregate {
                plan::Aggregate::Group {
                    measures,
                    min_count,
                    min_sum,
                    min_mean,
                    ..
                } => match measures {
                    plan::Measures::Column {
                        value,
                        rank_by,
                        count_if,
                    } => Metric::CountAndSum {
                        value,
                        rank_by: *rank_by,
                        count_if: count_if.as_deref(),
                        min_count: *min_count,
                        min_sum: *min_sum,
                        min_mean: *min_mean,
                    },
                    plan::Measures::Indicator { indicator, rank_by } => Metric::Indicator {
                        indicator,
                        rank_by: *rank_by,
                        min_count: *min_count,
                        min_sum: *min_sum,
                        min_mean: *min_mean,
                    },
                    plan::Measures::Totals { totals, rank_by } => Metric::Totals {
                        sum: &totals.sum,
                        count: &totals.count,
                        rank_by: *rank_by,
                        min_count: *min_count,
                        min_sum: *min_sum,
                        min_mean: *min_mean,
                    },
                },
                plan::Aggregate::Max {
                    value, min_peak, ..
                } => Metric::Max {
                    value,
                    min_peak: *min_peak,
                    max_peak: columns.bounds().max_peak,
                },
                _ => value.map_or(Metric::Count, Metric::Sum),
            },
            min_total: columns.aggregate.single_filter().and_then(|f| f.min_total),
            require_sum: columns.require_sum.as_deref().copied(),
            require_groups: columns.bounds().require_groups,
            group_keys_sha256: columns.bounds().group_keys_sha256.as_ref(),
            change_keys_sha256: columns.bounds().change_keys_sha256.as_deref(),
            require_top: &columns.bounds().require_top,
            per_group: &columns.per_group,
            min_prior_count: columns.bounds().min_prior_count,
            min_growth_rate: columns.bounds().min_growth_rate,
            min_excess: columns.bounds().min_excess,
            min_headroom: columns.bounds().min_headroom,
            min_count_share: columns.bounds().min_count_share,
            min_sum_share: columns.bounds().min_sum_share,
            max_count_share: columns.bounds().max_count_share,
            max_sum_share: columns.bounds().max_sum_share,
            max_count: columns.bounds().max_count,
            max_sum: columns.bounds().max_sum,
            max_mean: columns.bounds().max_mean,
            limit,
        })
    }

    /// Return both report counts from one scan. A report can match rows yet
    /// have no qualifying groups after an adjustment to a running total.
    /// All rows, all sums and the encoded report must still pass validation.
    /// This measures the encoded bytes without keeping an output buffer.
    /// Row selections have no report. Use `run` for `jsonl.select`.
    pub fn counts(&self, mut input: impl Read) -> Result<ReportCounts> {
        let plan::Local::Report(report) = &self.local else {
            anyhow::bail!("counts need a report. Use run for jsonl.select");
        };
        stream::counts(
            &mut input,
            report,
            self.output_integers(JsonIntegers::Numbers),
        )
    }

    /// Return counts only if the complete input matches the approved bytes.
    pub fn counts_verified(
        &self,
        mut input: impl Read,
        expected: &InputSha256,
    ) -> Result<ReportCounts> {
        input::verified(&mut input, expected, |reader| self.counts(reader))
    }

    /// Compute global counts after grouping all parts together.
    pub fn counts_parts<R: Read>(
        &self,
        parts: impl IntoIterator<Item = InputPart<R>>,
    ) -> Result<ReportCounts> {
        self.count_readers(parts.into_iter().map(Ok))
    }

    /// Read every file in a parsed list before returning global counts.
    pub fn counts_part_list<R: Read>(
        &self,
        list: &PartList,
        open: impl FnMut(&str) -> Result<R>,
    ) -> Result<ReportCounts> {
        self.count_readers(list.readers(open))
    }

    fn count_readers<R: Read>(
        &self,
        inputs: impl Iterator<Item = Result<InputPart<R>>>,
    ) -> Result<ReportCounts> {
        let plan::Local::Report(report) = &self.local else {
            anyhow::bail!("counts need a report. Use run_parts for jsonl.select");
        };
        let mut source = input::Parts {
            inputs,
            receipts: None,
        };
        stream::counts(
            &mut source,
            report,
            self.output_integers(JsonIntegers::Numbers),
        )
    }

    /// Return the native `matched` count before group filtering and ranking.
    /// Use [Self::counts] when the decision depends on qualifying groups.
    pub fn matched(&self, input: impl Read) -> Result<u64> {
        self.counts(input).map(|counts| counts.matched)
    }

    /// Return the same bytes as a successful `mica run` on stdin.
    /// A rejected input yields an error without returning a partial result.
    pub fn run(&self, mut input: impl Read) -> Result<Vec<u8>> {
        stream::run_local(
            &mut input,
            &self.local,
            self.output_integers(JsonIntegers::Numbers),
            None,
        )
    }

    /// Request an integer encoding, including for selected rows. A script
    /// requiring quoted wide integers keeps that format on every call.
    /// On a pinned program the effective encoding must match the digest.
    pub fn run_with_integers(
        &self,
        mut input: impl Read,
        integers: JsonIntegers,
    ) -> Result<Vec<u8>> {
        stream::run_local(
            &mut input,
            &self.local,
            self.checked_output(integers)?,
            None,
        )
    }

    /// Require the exact approved bytes on this call. A mismatch releases
    /// neither selected rows nor a report. The program remains reusable.
    pub fn run_verified(
        &self,
        mut input: impl Read,
        expected: &InputSha256,
        integers: JsonIntegers,
    ) -> Result<Vec<u8>> {
        stream::run_local(
            &mut input,
            &self.local,
            self.checked_output(integers)?,
            Some(expected),
        )
    }

    /// Run one report independently over a JSON array of 1..=100
    /// `{id,jsonl,input_sha256?}` entries (256 KiB total). Each `jsonl` is a
    /// string containing one complete input. An optional outer digest checks
    /// the exact array bytes. No result is returned if any input fails.
    pub fn run_inputs(
        &self,
        input: impl Read,
        expected: Option<&InputSha256>,
        integers: JsonIntegers,
    ) -> Result<Vec<u8>> {
        parts::run_inputs(input, &self.local, self.checked_output(integers)?, expected)
    }

    /// Verify the approved array and return one receipt for all results.
    /// Use a program from [Self::compile_with_digest] or [ReportTemplate::bind].
    /// The pinned integer format applies. Keep both digests independently
    /// to check the reply with [verify_batch_receipt].
    pub fn run_inputs_with_receipt(
        &self,
        input: impl Read,
        expected: &InputSha256,
    ) -> Result<Vec<u8>> {
        let Some((output, digest)) = &self.pin else {
            anyhow::bail!("batch receipt needs a pinned program");
        };
        parts::run_inputs_with_receipt(input, &self.local, *output, expected, digest)
    }

    /// Read 1..=MAX_PARTS independent JSONL sources in order, with a single
    /// budget and one set of groups. Each part ends at its own EOF. A bad
    /// row or digest in any part prevents delivery of the whole result.
    pub fn run_parts<R: Read>(
        &self,
        parts: impl IntoIterator<Item = InputPart<R>>,
        integers: JsonIntegers,
    ) -> Result<Vec<u8>> {
        let integers = self.checked_output(integers)?;
        stream::run_parts(parts.into_iter().map(Ok), &self.local, integers)
    }

    /// Open each entry of the same immutable list in order. The host
    /// chooses how to resolve each name. No reader outlives its part.
    pub fn run_part_list<R: Read>(
        &self,
        list: &PartList,
        open: impl FnMut(&str) -> Result<R>,
        integers: JsonIntegers,
    ) -> Result<Vec<u8>> {
        let integers = self.checked_output(integers)?;
        stream::run_parts(list.readers(open), &self.local, integers)
    }

    /// Combine trusted complete reports without loading their input files.
    /// For each receipt the host must verify the job ID, request ID and
    /// successful synchronous completion, then return its original summary
    /// JSON. Use disjoint inputs from the same approved producer.
    /// [Program::compile_from_partials] also checks each saved rule against
    /// that bound producer, including jobs with no matching rows.
    pub fn run_partials(
        &self,
        list: &PartialList,
        mut load: impl FnMut(&ExpectedRequest) -> Result<String>,
        integers: JsonIntegers,
    ) -> Result<Vec<u8>> {
        let integers = self.checked_output(integers)?;
        let plan::Local::Report(plan) = &self.local else {
            anyhow::bail!("expected a partial report consumer");
        };
        let (summary, _) = plan::scan_partials(list, plan, integers, &mut load)?;
        let mut output = summary.into_bytes();
        output.push(b'\n');
        Ok(output)
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
