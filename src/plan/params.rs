//! A parameter is a typed value in an already parsed operation. Its contents
//! never enter the source parser, even for a string containing Mica syntax.
use super::*;
use crate::{ExpectedRequest, InputSha256};
use std::{borrow::Cow, cell::OnceCell, collections::BTreeMap, rc::Rc};

type Loader<'a> = &'a dyn Fn(&ExpectedRequest) -> Result<String>;

struct Saved<'a> {
    receipt: ExpectedRequest,
    load: Loader<'a>,
    // Only the two bindings in one guarded check can share a snapshot.
    shared: Option<Rc<OnceCell<String>>>,
}

impl std::fmt::Debug for Saved<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.receipt.fmt(f)
    }
}

// Inline values keep their identity with or without a byte check. For
// a saved reference, the plan also records the receipt and summary digest.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Argument<'a> {
    text: &'a str,
    #[serde(skip)]
    verified: Option<InputSha256>,
    #[serde(skip)]
    saved: Option<Box<Saved<'a>>>,
}

// Inline bytes already passed any requested digest check. For saved
// arguments equal receipt text alone is insufficient: only paired loads
// sharing the same snapshot in this check have the same meaning.
impl PartialEq for Argument<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && match (&self.saved, &other.saved) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    std::ptr::eq(self, other)
                        || a.shared
                            .as_ref()
                            .zip(b.shared.as_ref())
                            .is_some_and(|(x, y)| Rc::ptr_eq(x, y))
                }
                _ => false,
            }
    }
}

impl Argument<'_> {
    fn verify(&mut self, name: &str, expected: &str) -> Result<()> {
        ensure!(
            expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected 64 hexadecimal digits for argument ${name} SHA-256"
        );
        let digest = self
            .verified
            .get_or_insert_with(|| InputSha256::of(self.text.as_bytes()));
        ensure!(
            expected.eq_ignore_ascii_case(digest.as_str()),
            "argument ${name} SHA-256 mismatch"
        );
        Ok(())
    }

    pub(crate) fn text(&self) -> &str {
        self.text
    }

    pub(crate) fn receipt(&self) -> Option<&ExpectedRequest> {
        self.saved.as_ref().map(|s| &s.receipt)
    }

    // Only the report slot may call this, after the script has type-checked.
    // Inline reports still borrow their original bytes without a copy.
    pub(super) fn report(&self) -> Result<Cow<'_, str>> {
        let Some(saved) = &self.saved else {
            return Ok(Cow::Borrowed(self.text));
        };
        if let Some(raw) = saved.shared.as_ref().and_then(|slot| slot.get()) {
            return Ok(Cow::Borrowed(raw));
        }
        let raw = (saved.load)(&saved.receipt)?;
        ensure!(raw.len() <= MAX_SUMMARY, "saved reference exceeds 8 KiB");
        if let Some(slot) = &saved.shared {
            return Ok(Cow::Borrowed(slot.get_or_init(|| raw)));
        }
        Ok(Cow::Owned(raw))
    }

    pub(super) fn sha256(&self, raw: &str) -> InputSha256 {
        self.verified
            .clone()
            .unwrap_or_else(|| InputSha256::of(raw.as_bytes()))
    }
}

pub type Arguments<'a> = BTreeMap<&'a str, Argument<'a>>;

pub fn arguments(values: &[impl AsRef<str>]) -> Result<Arguments<'_>> {
    parse_arguments(values, None, None)
}

// Array checks and upstream stages never resolve saved jobs.
pub fn trusted_arguments<'a>(
    values: &'a [impl AsRef<str>],
    candidate: &mut Arguments<'a>,
) -> Result<Arguments<'a>> {
    parse_arguments(values, None, Some(candidate))
}

pub fn arguments_with_reports<'a>(
    values: &'a [impl AsRef<str>],
    load: Loader<'a>,
) -> Result<Arguments<'a>> {
    parse_arguments(values, Some(load), None)
}

// A saved report's parameter name is visible in the delivered plan. Require
// both sides to name the same receipts before allowing either binding to
// consult the store. Both lists must pass their own argument checks.
pub fn checked_arguments<'a, S: AsRef<str>>(
    values: &'a [S],
    approved: Option<&'a [S]>,
    load: Loader<'a>,
) -> Result<(Arguments<'a>, Arguments<'a>)> {
    let mut candidate = arguments_with_reports(values, load)?;
    let Some(approved) = approved else {
        return Ok((candidate, Arguments::new()));
    };
    let mut trusted = parse_arguments(approved, Some(load), Some(&mut candidate))
        .context("invalid same_plan arguments")?;
    let mismatch = "plan differs from approved script at saved report receipt";
    let mut expected = trusted
        .iter_mut()
        .filter_map(|(k, a)| Some((k, a.saved.as_mut()?)));
    for (name, arg) in &mut candidate {
        let Some(saved) = &mut arg.saved else {
            continue;
        };
        let (key, other) = expected.next().context(mismatch)?;
        ensure!(name == key && saved.receipt == other.receipt, mismatch);
        let slot = Rc::new(OnceCell::new());
        saved.shared = Some(Rc::clone(&slot));
        other.shared = Some(slot);
    }
    ensure!(expected.next().is_none(), mismatch);
    Ok((candidate, trusted))
}

fn parse_arguments<'a>(
    values: &'a [impl AsRef<str>],
    load: Option<Loader<'a>>,
    candidate: Option<&mut Arguments<'a>>,
) -> Result<Arguments<'a>> {
    // Borrow both CLI strings and MCP string slices without copying values.
    parse_pairs(&mut values.iter().map(AsRef::as_ref), load, candidate)
}

fn parse_pairs<'a>(
    pairs: &mut dyn Iterator<Item = &'a str>,
    load: Option<Loader<'a>>,
    mut candidate: Option<&mut Arguments<'a>>,
) -> Result<Arguments<'a>> {
    let mut args = BTreeMap::new();
    let mut bytes = 0;
    let mut bound_bytes = 0;
    for pair in pairs {
        bytes += pair.len();
        ensure!(bytes <= LIMIT, "arguments exceed {LIMIT} bytes");
        let (key, text) = pair.split_once('=').context("expected name=value")?;
        let (name, expected) = key
            .split_once('@')
            .map_or((key, None), |(n, d)| (n, Some(d)));
        ensure!(identifier(name), "invalid argument name");
        let mut arg = Argument {
            text,
            verified: None,
            saved: None,
        };
        match expected {
            Some("report") => {
                let (id, request) = text
                    .split_once(':')
                    .context("expected NAME@report=ID:REQUEST")?;
                let receipt = ExpectedRequest::checked(id, request)?;
                arg.saved = Some(Box::new(Saved {
                    receipt,
                    load: load.context("saved reference needs a report loader")?,
                    shared: None,
                }));
            }
            Some("digest") => {
                // Borrow the proposed bytes only after the host's independent
                // check. A digest of a receipt string cannot approve a job.
                let provided = candidate
                    .as_deref_mut()
                    .context("@digest is only for trusted same_plan arguments")?
                    .get_mut(name)
                    .filter(|v| v.saved.is_none())
                    .with_context(|| format!("@digest needs inline argument ${name}"))?;
                provided.verify(name, text)?;
                arg.text = provided.text;
                arg.verified = provided.verified.clone();
            }
            Some(hash) => arg.verify(name, hash)?,
            None => {}
        }
        // Keep both the wire and the resolved name=value list within budget.
        bound_bytes += name.len() + 1 + arg.text.len();
        ensure!(bound_bytes <= LIMIT, "bound arguments exceed {LIMIT} bytes");
        ensure!(
            args.insert(name, arg).is_none(),
            "duplicate argument ${name}"
        );
    }
    Ok(args)
}

// An annotation constrains the slot, never the supplied data.
pub(super) fn parameter(raw: &str) -> Option<(&str, Option<&str>)> {
    let name = raw.strip_prefix('$')?;
    Some(match name.split_once(':') {
        Some((name, kind)) => (name.trim_end(), Some(kind.trim())),
        None => (name, None),
    })
}

pub(super) enum Slot {
    Row(Comparison, String),
    Digest(DigestTarget),
    Key,
    Total { field: GroupField, strict: bool },
    Maximum(GroupField),
    Numerator(BoundTarget),
    Denominator(BoundTarget),
    GroupDenominator(usize),
    // Some(measure) additionally requires the same source and row filters.
    GroupReport(Option<GroupField>),
    Prior(usize, Kind),
    PriorCount(bool),
    GroupTest(Kind),
    Required(usize, Comparison, String),
    RangeMin(RangeTarget),
    RangeMax(RangeTarget),
    Limit,
    MergedLimit,
    Milliseconds,
}

// Only scalar parameters can occupy a row field's value position.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgumentType {
    Scalar(Kind),
    Report,
}

impl ArgumentType {
    fn name(self) -> &'static str {
        match self {
            Self::Scalar(Kind::Text) => "text",
            Self::Scalar(Kind::Int) => "int",
            Self::Report => "report",
        }
    }
}

impl Slot {
    fn kind(&self) -> ArgumentType {
        ArgumentType::Scalar(match self {
            Self::Key | Self::Digest(_) => Kind::Text,
            Self::GroupReport(_) => return ArgumentType::Report,
            Self::Row(op, _) | Self::Required(_, op, _) => op.kind(),
            Self::GroupTest(kind) | Self::Prior(_, kind) => *kind,
            _ => Kind::Int,
        })
    }
}

struct Use {
    slot: Slot,
    line: usize,
    position: usize,
}

#[derive(Default)]
pub(super) struct Parameters {
    uses: BTreeMap<String, Vec<Use>>,
    // Every digest is exactly 64 unescaped ASCII bytes, even the
    // placeholder. Any other use may change the report size.
    variable_criteria: bool,
    pub(super) rank_at: Option<(usize, usize)>,
    pub(super) selected_at: Option<usize>,
    pub(super) prior_count_at: Option<(usize, usize)>,
    // Only a checked handoff with variable conditions needs this guard.
    upstream: Option<Box<(RowFilter, Vec<InputRange>)>>,
    // Present only when parsing a consumer against a bound producer.
    pub(super) partial_share: Option<bool>,
}

impl Parameters {
    // Only the grammar's value operands call this method. Stand-ins let us
    // check the rest of the pipeline. No unbound Local leaves Prepared.
    pub(super) fn operand<'a>(
        &mut self,
        raw: &'a str,
        line: usize,
        position: usize,
        slot: impl FnOnce() -> Slot,
    ) -> Result<&'a str> {
        let Some((name, annotation)) = parameter(raw) else {
            return Ok(raw);
        };
        self.register(
            raw,
            name,
            annotation,
            Use {
                slot: slot(),
                line,
                position,
            },
        )
    }

    // Share the checks and registration across operand types. Literal
    // operands never construct a slot or copy a field name.
    fn register<'a>(
        &mut self,
        raw: &'a str,
        name: &str,
        annotation: Option<&str>,
        site: Use,
    ) -> Result<&'a str> {
        let Use { line, position, .. } = site;
        ensure!(
            identifier(name),
            "line {line}, argument {position}: invalid parameter"
        );
        let kind = site.slot.kind();
        if let Some(annotated) = annotation {
            let expected = kind.name();
            ensure!(
                annotated == expected,
                "line {line}, argument {position}: expected ${name}: {expected}"
            );
        }
        let uses = self.uses.entry(name.to_owned()).or_default();
        if let Some(first) = uses.first().filter(|u| u.slot.kind() != kind) {
            let conflict = if [first.slot.kind(), kind].contains(&ArgumentType::Report) {
                "a report and a scalar"
            } else {
                "text and integer"
            };
            bail!("line {line}, argument {position}: ${name} cannot be both {conflict}");
        }
        self.variable_criteria |= !matches!(site.slot, Slot::Digest(_));
        uses.push(site);
        Ok(match kind {
            ArgumentType::Scalar(Kind::Text) => r#""_""#,
            ArgumentType::Scalar(Kind::Int) => "1",
            ArgumentType::Report => &raw[..name.len() + 1],
        })
    }

    pub(super) fn dynamic_key(&self, group: &str) -> bool {
        self.uses.values().flatten().any(|u| match &u.slot {
            Slot::Key => true,
            Slot::Row(Comparison::Equals, field) => field == group,
            _ => false,
        })
    }

    pub(super) fn dynamic_test(&self, name: &str, measure: GroupField) -> bool {
        self.uses.values().flatten().any(|u| match &u.slot {
            Slot::GroupTest(_) => true,
            Slot::Total { field, .. } => *field == measure,
            Slot::Numerator(BoundTarget::Mean | BoundTarget::ListMeanMin(_)) => {
                measure == GroupField::Mean
            }
            Slot::Row(_, field) => field == name,
            _ => false,
        })
    }

    pub(super) fn dynamic_upper(&self, field: GroupField) -> bool {
        self.uses
            .values()
            .flatten()
            .any(|u| matches!(u.slot, Slot::Maximum(f) if field == f))
    }

    pub(super) fn dynamic_minimum(&self, field: GroupField) -> bool {
        self.uses
            .values()
            .flatten()
            .any(|u| matches!(u.slot, Slot::Total {field:f,..} if field == f))
    }

    pub(super) fn dynamic_bound(&self, target: BoundTarget) -> bool {
        self.uses
            .values()
            .flatten()
            .any(|u| matches!(u.slot, Slot::Numerator(t) | Slot::Denominator(t) if t == target))
    }

    pub(super) fn dynamic_rows(&self) -> bool {
        self.uses.values().flatten().any(|site| {
            matches!(
                site.slot,
                Slot::Key
                    | Slot::Row(..)
                    | Slot::Prior(..)
                    | Slot::Required(..)
                    | Slot::RangeMin(RangeTarget::Input(_))
                    | Slot::RangeMax(RangeTarget::Input(_))
            )
        })
    }

    fn needs_binding(&self, args: &Arguments<'_>) -> bool {
        !self.uses.is_empty() || !args.is_empty()
    }

    fn apply(&self, local: &mut Local, args: &Arguments<'_>) -> Result<()> {
        if self.needs_binding(args) {
            self.bind_arguments(local, args)?;
        }
        Ok(())
    }

    fn bind_arguments(&self, local: &mut Local, args: &Arguments<'_>) -> Result<()> {
        for (name, uses) in &self.uses {
            let Some(value) = args.get(name.as_str()) else {
                let first = &uses[0];
                bail!(
                    "line {}, argument {}: missing argument ${name}",
                    first.line,
                    first.position
                );
            };
            ensure!(
                value.saved.is_none() || matches!(uses[0].slot, Slot::GroupReport(_)),
                "line {}, argument {}: ${name}@report needs a report parameter",
                uses[0].line,
                uses[0].position
            );
            for site in uses {
                site.set(local, value.text)
                    .with_context(|| format!("invalid value for ${name}"))?;
            }
        }
        for name in args.keys() {
            ensure!(self.uses.contains_key(*name), "unused argument ${name}");
        }
        if let Some(filters) = local.input_filters() {
            for range in filters.required_ranges() {
                range
                    .bounds
                    .constants()
                    .validate(format_args!(".{}", range.field), range.complete)?;
            }
        }
        local.check_pairs(self, None)?;
        if let Local::Report(Plan {
            query: Query::Records(cols),
            output_integers,
            limit,
            ..
        }) = local
        {
            if let Some(bounds) = &cols.require_sum {
                bounds.validate(".sum", false)?;
            }
            if let Some(bounds) = cols.bounds().require_groups {
                bounds.validate(".groups", false)?;
                cols.check_group_limits(bounds)?;
            }
            for (scope, ranges) in [
                (ListScope::Top, &cols.bounds().require_top),
                (ListScope::Selected, &cols.bounds().require_selected),
            ] {
                for (at, range) in ranges.iter().enumerate() {
                    range.validate(ListIndex { scope, at }, None)?;
                }
                TopRange::check_count(scope, ranges)?;
            }
            cols.check_partial_count()?;
            if let Some(group) = cols.conflicting_key() {
                bail!("conflicting values for .{group} after binding");
            }
            cols.check_measures(None)?;
            if cols.bounds().has_shares() {
                cols.check_share_bounds(None)?;
            }
            // All endpoints are now bound, regardless of argument order.
            if !cols.filters.required_ranges().is_empty() {
                if !cols.filters.pair_identity().is_empty() {
                    cols.check_pair_identity()?;
                }
                if cols.aggregate.partial_count().is_none() {
                    if let Some(min) = cols.aggregate.minimum_count() {
                        cols.check_repetition(".count", min, cols.aggregate.count_if())?;
                    }
                }
                if let Aggregate::Group {
                    measures: Measures::Indicator { indicator, .. },
                    min_sum: Some(min),
                    ..
                } = &cols.aggregate
                {
                    cols.check_repetition("indicator .sum", *min, Some(indicator))?;
                }
            }
            cols.check_score_bounds(None)?;
            if !cols.per_group.is_empty() {
                cols.check_prior()?;
                cols.check_sample_sizes(None)?;
                for (name, uses) in &self.uses {
                    if matches!(uses[0].slot, Slot::GroupReport(_)) {
                        let same_metric = |field| {
                            uses.iter().any(|site| match site.slot {
                                Slot::GroupReport(checked) => checked == Some(field),
                                _ => false,
                            })
                        };
                        cols.bind_group_report(name, &args[name.as_str()], same_metric)?;
                        // Keep the reference's integer contract through delivery,
                        // including the keys and bounds in a saved report.
                        *output_integers = JsonIntegers::QuoteWide;
                    }
                }
            }
            if self.partial_share == Some(true) {
                cols.check_partial_share(None)?;
            }
            // Each use of a parameter appears in the summary, including
            // repeated text and JSON escaping. Reject impossible reports
            // before opening input. The complete report is checked again.
            if self.variable_criteria {
                cols.check_criteria(*output_integers, *limit)?;
            }
        }
        if let Some(upstream) = &self.upstream {
            local.check_matches(&upstream.0, &upstream.1)?;
        }
        Ok(())
    }
}

impl Use {
    fn set_bound<T: From<i64>>(&self, bounds: &mut IntegerBounds<T>, value: &str) -> Result<()> {
        if matches!(self.slot, Slot::RangeMin(_)) {
            bounds.min = lower_bound(value, self.line, self.position)?.into();
        } else {
            bounds.max = upper_bound(value, self.line, self.position)?.into();
        }
        Ok(())
    }

    fn set(&self, local: &mut Local, value: &str) -> Result<()> {
        fn replace<T>(fields: &mut [Condition<T>], name: &str, value: T) -> Result<()> {
            let i = fields
                .binary_search_by(|c| c.field.as_str().cmp(name))
                .ok()
                .context("parameter has no matching filter")?;
            fields[i].value = value;
            Ok(())
        }
        let (n, pos) = (self.line, self.position);
        let text = || {
            ensure!(
                value.len() <= TEXT_LIMIT,
                "line {n}, argument {pos}: text exceeds {TEXT_LIMIT} bytes"
            );
            Ok::<_, anyhow::Error>(value.to_owned())
        };
        let filters = match local {
            Local::Rows(rows) => &mut rows.filters,
            Local::Report(plan) => match (&self.slot, &mut plan.query) {
                (Slot::Limit, _) => {
                    // Binding a number must preserve the policy the host checked.
                    let (GroupLimit::Top(k)
                    | GroupLimit::WithTies(k)
                    | GroupLimit::RejectSplitTies(k)) = &mut plan.limit
                    else {
                        bail!("a complete ranking has no numeric limit")
                    };
                    *k = top_k(value, n, pos)?;
                    return Ok(());
                }
                (Slot::Milliseconds, Query::Ci(ci)) => {
                    ci.filter.min_duration_ms = Some(milliseconds(value, n)?);
                    return Ok(());
                }
                (Slot::MergedLimit, Query::Records(cols)) => {
                    let Aggregate::Group {
                        measures:
                            Measures::Column { rank_by, .. }
                            | Measures::Indicator { rank_by, .. }
                            | Measures::Totals { rank_by, .. },
                        ..
                    } = &mut cols.aggregate
                    else {
                        bail!("parameter has no matching group ranking")
                    };
                    let GroupOrder::Merged { max_groups } = rank_by else {
                        bail!("parameter has no matching merged limit")
                    };
                    *max_groups = merged_limit(value, n, pos)?;
                    return Ok(());
                }
                (Slot::Total { field, strict }, Query::Records(cols)) => {
                    return cols.set_minimum(*field, *strict, value, n, pos, None)
                }
                (Slot::Maximum(field), Query::Records(cols)) => {
                    let upper = cols
                        .comparison
                        .as_mut()
                        .and_then(|b| b.integer_maximum(*field).as_mut())
                        .context("parameter has no matching upper bound")?;
                    *upper.value_mut() = upper_bound(value, n, pos)?;
                    return Ok(());
                }
                (Slot::PriorCount(strict), Query::Records(cols)) => {
                    return cols.set_prior_count(*strict, value, n, pos)
                }
                // Bind after all scalar parameters, including measure tests.
                (Slot::GroupReport(_), Query::Records(_)) => return Ok(()),
                (Slot::Prior(index, _), Query::Records(cols)) => {
                    match cols.per_group[*index]
                        .prior
                        .as_deref_mut()
                        .context("missing same_metric equality")?
                    {
                        PriorValue::Int(prior) => *prior = exact_integer(value, n, pos)?,
                        PriorValue::Text(prior) => *prior = text()?,
                    }
                    return Ok(());
                }
                (Slot::GroupDenominator(index), Query::Records(cols)) => {
                    let Some(InputBound::Integer(denominator)) =
                        &mut cols.per_group[*index].denominator
                    else {
                        bail!("parameter has no matching per_group denominator");
                    };
                    *denominator = i64::from(MeanBound::denominator(value, n, pos)?.get());
                    return Ok(());
                }
                (Slot::Numerator(target) | Slot::Denominator(target), Query::Records(cols)) => {
                    let bound = match target {
                        BoundTarget::Mean => match &mut cols.aggregate {
                            Aggregate::Group { min_mean, .. } => min_mean.as_mut(),
                            _ => None,
                        }
                        .map(GroupBound::value_mut),
                        BoundTarget::MaxMean => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.max_mean.as_mut())
                            .map(GroupUpperBound::value_mut),
                        BoundTarget::Excess => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.min_excess.as_mut())
                            .map(GroupBound::value_mut),
                        BoundTarget::Headroom => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.min_headroom.as_mut())
                            .map(GroupBound::value_mut),
                        BoundTarget::GrowthRate => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.min_growth_rate.as_mut())
                            .map(GroupBound::value_mut),
                        BoundTarget::CountShare => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.min_count_share.as_mut())
                            .map(GroupBound::value_mut),
                        BoundTarget::SumShare => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.min_sum_share.as_mut())
                            .map(GroupBound::value_mut),
                        BoundTarget::MaxCountShare => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.max_count_share.as_mut())
                            .map(GroupUpperBound::value_mut),
                        BoundTarget::MaxSumShare => cols
                            .comparison
                            .as_mut()
                            .and_then(|b| b.max_sum_share.as_mut())
                            .map(GroupUpperBound::value_mut),
                        BoundTarget::ListShareMin(i)
                        | BoundTarget::ListShareMax(i)
                        | BoundTarget::ListMeanMin(i)
                        | BoundTarget::ListMeanMax(i) => {
                            let Some(
                                TopRange::SumShare(b) | TopRange::CountShare(b) | TopRange::Mean(b),
                            ) = cols.comparison.as_mut().and_then(|b| i.get_mut(b))
                            else {
                                bail!("parameter has no matching list bound");
                            };
                            Some(
                                if matches!(
                                    target,
                                    BoundTarget::ListShareMin(_) | BoundTarget::ListMeanMin(_)
                                ) {
                                    &mut b.min
                                } else {
                                    &mut b.max
                                },
                            )
                        }
                    }
                    .context("parameter has no matching group bound")?;
                    match (&self.slot, bound) {
                        (
                            Slot::Numerator(_),
                            MeanBound::Integer(numerator) | MeanBound::Ratio { numerator, .. },
                        ) => *numerator = target.numerator(value, n, pos)?,
                        (Slot::Denominator(_), MeanBound::Ratio { denominator, .. }) => {
                            *denominator = MeanBound::denominator(value, n, pos)?;
                        }
                        _ => bail!("parameter does not match the group bound"),
                    }
                    return Ok(());
                }
                (
                    Slot::RangeMin(RangeTarget::List(i)) | Slot::RangeMax(RangeTarget::List(i)),
                    Query::Records(cols),
                ) => {
                    let Some(TopRange::Sum(b) | TopRange::Count(b)) =
                        cols.comparison.as_mut().and_then(|b| i.get_mut(b))
                    else {
                        bail!("parameter has no matching list range");
                    };
                    return self.set_bound(b, value);
                }
                (
                    Slot::RangeMin(RangeTarget::Groups) | Slot::RangeMax(RangeTarget::Groups),
                    Query::Records(cols),
                ) => {
                    let bounds = cols
                        .comparison
                        .as_mut()
                        .and_then(|c| c.require_groups.as_mut())
                        .context("parameter has no matching group count range")?;
                    return self.set_bound(bounds, value);
                }
                (
                    Slot::RangeMin(RangeTarget::Sum) | Slot::RangeMax(RangeTarget::Sum),
                    Query::Records(cols),
                ) => {
                    let bounds = cols
                        .require_sum
                        .as_deref_mut()
                        .context("parameter has no matching sum range")?;
                    return self.set_bound(bounds, value);
                }
                (Slot::GroupTest(_), Query::Records(cols)) => {
                    let Aggregate::Group {
                        measures:
                            Measures::Column {
                                count_if: Some(test),
                                ..
                            }
                            | Measures::Indicator {
                                indicator: test, ..
                            },
                        ..
                    } = &mut cols.aggregate
                    else {
                        bail!("parameter has no matching group condition")
                    };
                    match test.as_mut() {
                        CountIf::AtLeast(c) => c.value = lower_bound(value, n, pos)?,
                        CountIf::Above(c) => c.value = lower_bound(value, n, pos)?,
                        CountIf::EqualsInt(c) => c.value = exact_integer(value, n, pos)?,
                        CountIf::Equals(c) => c.value = text()?,
                        CountIf::CompareInt(_) => bail!("column comparisons cannot be rebound"),
                    }
                    return Ok(());
                }
                (Slot::Digest(target @ DigestTarget::GroupKeys(scope)), Query::Records(cols)) => {
                    let pin = cols
                        .comparison
                        .as_mut()
                        .and_then(|c| scope.slot(c).as_mut())
                        .context("parameter has no matching group keys requirement")?;
                    *pin = target.parse(value, n, pos)?;
                    return Ok(());
                }
                (Slot::Key, Query::Records(cols)) => {
                    ensure!(
                        valid_key(value),
                        "line {n}, argument {pos}: invalid group name"
                    );
                    cols.aggregate.set_key(value.into());
                    return Ok(());
                }
                (_, Query::Records(cols)) => &mut cols.filters,
                _ => bail!("parameter does not match CI operation"),
            },
        };
        let (row, op, name) = match &self.slot {
            Slot::Digest(target) => {
                let required = filters
                    .required
                    .as_mut()
                    .context("parameter has no matching input requirement")?;
                let pin = match target {
                    DigestTarget::Selection => {
                        &mut required
                            .require_selection
                            .as_mut()
                            .context("parameter has no matching selection")?
                            .sha256
                    }
                    DigestTarget::Inventory => required
                        .inventory_sha256
                        .as_mut()
                        .context("parameter has no matching inventory")?,
                    DigestTarget::GroupKeys(_) => bail!("group keys require a report"),
                };
                *pin = target.parse(value, n, pos)?;
                return Ok(());
            }
            Slot::RangeMin(RangeTarget::Input(i)) | Slot::RangeMax(RangeTarget::Input(i)) => {
                let range = filters
                    .required
                    .as_mut()
                    .and_then(|r| r.require_ranges.get_mut(*i))
                    .context("parameter has no matching range")?;
                return self.set_bound(&mut range.bounds, value);
            }
            Slot::Required(index, op, name) => {
                let row = filters
                    .required
                    .as_mut()
                    .and_then(|r| r.require_rows.get_mut(*index))
                    .context("parameter has no matching row requirement")?;
                (row, op, name)
            }
            Slot::Row(op, name) => (filters.row.edit(), op, name),
            _ => bail!("parameter does not match row filter"),
        };
        match op {
            Comparison::Equals => replace(&mut row.equals, name, text()?)?,
            Comparison::EqualsInt => {
                replace(&mut row.equals_int, name, exact_integer(value, n, pos)?)?
            }
            Comparison::AtLeast => replace(&mut row.at_least, name, lower_bound(value, n, pos)?)?,
            Comparison::Above => {
                let bound = lower_bound(value, n, pos)?;
                ensure!(
                    bound != i64::MAX,
                    "line {n}, argument {pos}: .{name} cannot exceed the signed 64-bit maximum"
                );
                replace(&mut row.above, name, bound)?;
            }
        }
        Ok(())
    }
}

pub struct Prepared {
    pub(super) local: Local,
    pub(super) params: Parameters,
}

// CLI arrays and sessions are synchronous. Share only the unbound plan.
pub(crate) struct SharedTemplate {
    local: Rc<Local>,
    params: Parameters,
}

impl SharedTemplate {
    pub(crate) fn bind(&self, args: &Arguments<'_>) -> Result<Rc<Local>> {
        if !self.params.needs_binding(args) {
            return Ok(Rc::clone(&self.local));
        }
        let mut local = self.local.as_ref().clone();
        self.params.bind_arguments(&mut local, args)?;
        Ok(Rc::new(local))
    }
}

impl Prepared {
    pub(crate) fn shared(self) -> SharedTemplate {
        SharedTemplate {
            local: Rc::new(self.local),
            params: self.params,
        }
    }

    pub(crate) fn parse(source: &str, lookup: Lookup<'_>) -> Result<Self> {
        Self::parse_with_partials(source, lookup, None)
    }

    pub(super) fn parse_with_partials(
        source: &str,
        lookup: Lookup<'_>,
        partial_share: Option<bool>,
    ) -> Result<Self> {
        let mut params = Parameters {
            partial_share,
            ..Parameters::default()
        };
        let mut local = super::pipeline(source, lookup, &mut params)?;
        local.check_pairs(&params, Some(source))?;
        if let Local::Report(Plan {
            query: Query::Records(cols),
            output_integers,
            limit,
            ..
        }) = &mut local
        {
            if let Some(line) = params.selected_at.take() {
                ensure!(
                    cols.reply == ReplyMode::BoundedPositions,
                    "line {line}: selected requires await llm.analyze with the literal \"positions\""
                );
            }
            if let Some((line, position)) = params.rank_at.take() {
                cols.resolve_rank(line, position)?;
            }
            let ascending = matches!(&cols.aggregate, Aggregate::Group { measures, .. }
                if matches!(measures.rank_by(), GroupOrder::Asc(_) | GroupOrder::Directed(_)));
            if ascending
                || cols.reply != ReplyMode::Text
                || cols.rank_source.is_some()
                // Top ranges already require wide output. Selected ranges require
                // a positions reply, checked above. Only group shares remain.
                || cols.comparison.as_deref().is_some_and(|b| {
                    b.has_group_shares()
                        || b.has_maxima()
                        || b.require_groups.is_some()
                        || b.group_keys_sha256.is_some()
                        || !b.require_top.is_empty()
                })
                || cols.per_group.iter().any(|rule| rule.bound.is_upper())
            {
                *output_integers = JsonIntegers::QuoteWide;
            }
            if let Some((line, position)) = params.prior_count_at.take() {
                cols.check_prior_source()
                    .with_context(|| format!("line {line}, argument {position}: .prior_count"))?;
            }
            cols.check_pair_identity()?;
            cols.check_score_bounds(Some(&params))?;
            if let Some((name, _)) = cols.prior() {
                if !params.uses.values().flatten().any(|site| {
                    matches!(
                        site.slot,
                        Slot::PriorCount(_)
                            | Slot::Prior(..)
                            | Slot::Maximum(GroupField::Count)
                            | Slot::Row(..)
                            | Slot::GroupTest(_)
                            | Slot::Total {
                                field: GroupField::Count,
                                ..
                            }
                    )
                }) {
                    cols.check_sample_sizes(Some(&params))?;
                }
                let dynamic = params.uses.values().flatten().any(|site| match &site.slot {
                    Slot::Prior(..) => true,
                    Slot::Row(_, field) => field == name,
                    _ => false,
                });
                if !dynamic {
                    cols.check_prior()?;
                }
                *output_integers = JsonIntegers::QuoteWide;
            }
            // A literal or digest-only template already has its final
            // encoded size. Binding still verifies every supplied digest.
            if !params.variable_criteria {
                cols.check_criteria(*output_integers, *limit)?;
            }
        }
        Ok(Self { local, params })
    }

    pub(super) fn preserving_matches(mut self, upstream: &Predicates) -> Result<Self> {
        if upstream.row.unrestricted() {
            return Ok(self);
        }
        self.local.check_identity(upstream.identity())?;
        // Placeholders are not evidence. Defer only when a binding can
        // change the rows required by the consumer.
        if self.params.dynamic_rows() {
            self.params.upstream = Some(Box::new((
                upstream.row.clone(),
                upstream.required_ranges().to_vec(),
            )));
        } else {
            self.local
                .check_matches(&upstream.row, upstream.required_ranges())?;
        }
        Ok(self)
    }

    pub(crate) fn waits(&self) -> bool {
        matches!(&self.local, Local::Report(plan) if plan.wait)
    }

    // A literal matched() call must accept exactly the application's scalar fields.
    // Check the real operand sites without binding dummy values or reading rows.
    pub(crate) fn check_matched(&self, fields: &[(&str, &str)]) -> Result<()> {
        ensure!(self.is_report(), "matched needs a report, not jsonl.select");
        for (name, uses) in &self.params.uses {
            let first = &uses[0];
            let expected = first.slot.kind();
            let at = || format!("line {}, argument {}", first.line, first.position);
            ensure!(
                expected != ArgumentType::Report,
                "{}: matched cannot bind report ${name}",
                at()
            );
            let Some((_, actual)) = fields.iter().find(|(field, _)| *field == name) else {
                bail!("{}: missing argument ${name}", at());
            };
            ensure!(
                *actual == expected.name(),
                "{}: ${name} expects {}, found {actual}",
                at(),
                expected.name()
            );
        }
        for &(name, _) in fields {
            ensure!(
                self.params.uses.contains_key(name),
                "unused argument ${name}"
            );
        }
        Ok(())
    }

    pub(crate) fn is_report(&self) -> bool {
        matches!(self.local, Local::Report(_))
    }

    pub(super) fn input_filters(&self) -> Option<&Predicates> {
        self.local.input_filters()
    }

    pub fn bind(&self, args: &Arguments<'_>) -> Result<Local> {
        let mut local = self.local.clone();
        self.params.apply(&mut local, args)?;
        Ok(local)
    }

    // Keep the candidate's original arguments alongside the checked plan.
    // A host issuing a pin or request IDs must not have to bind a second time.
    pub(crate) fn bind_checked<'a>(
        &self,
        values: &'a [&str],
        approved: &Self,
        approved_values: &'a [&str],
        load: Loader<'a>,
    ) -> Result<(Local, Arguments<'a>)> {
        let (args, trusted) = checked_arguments(values, Some(approved_values), load)?;
        let candidate = self.bind(&args)?;
        if !std::ptr::eq(self, approved) || args != trusted {
            candidate.require_same_plan(&approved.bind(&trusted)?)?;
        }
        Ok((candidate, args))
    }

    pub fn finish(mut self, args: &Arguments<'_>) -> Result<Local> {
        self.params.apply(&mut self.local, args)?;
        Ok(self.local)
    }
}
