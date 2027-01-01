//! A small single-use pipeline. Each instruction consumes the preceding
//! register. No raw row, file or cursor can be used after the effect.
use crate::JsonIntegers;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, num::NonZeroU32, sync::Arc};
mod coverage;
mod pairs;
mod params;
mod partials;
mod reference;
mod syntax;
mod thresholds;
pub(super) use pairs::{ColumnCheck, Purpose};
pub use pairs::{ColumnOp, ColumnTest};
pub(crate) use params::SharedTemplate;
pub use params::{
    arguments, arguments_with_reports, checked_arguments, trusted_arguments, Arguments, Prepared,
};
use params::{Parameters, Slot};
pub(crate) use partials::accepts_partials;
pub use partials::{prepare_from_partials, scan_partials};
pub use reference::GroupReference;
pub(crate) use reference::{review_columns, Named};
use syntax::{Arg, Call, Calls};
pub(crate) use thresholds::RankSource;
pub use thresholds::{GroupThreshold, PriorValue, ReferenceBound, TopRange};

pub const DEFAULT: &str = include_str!("../examples/triage.mica");
pub const LIMIT: usize = 4096;
pub(super) const MAX_SUMMARY: usize = 8192;
const TEXT_LIMIT: usize = 128;
const MAX_TOP_K: usize = 20;
pub(super) const GROUP_LIMIT: usize = 2048;
pub(super) const MAX_ROWS: u32 = 500_000;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Count,
    CountAndDuration,
    Duration,
    MaxDuration,
    FailureRate,
    FailureStreak,
}

impl Order {
    pub fn needs_all_attempts(self) -> bool {
        matches!(self, Self::FailureRate | Self::FailureStreak)
    }
}

// A stream's filters travel with its summary, including after a restart.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Filter {
    pub failed_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_duration_ms: Option<NonZeroU32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Condition<T> {
    pub field: String,
    pub value: T,
}

/// A row comparison scoped to one measure, never a filter on the row itself.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CountIf {
    AtLeast(Condition<i64>),
    Above(Condition<i64>),
    Equals(Condition<String>),
    EqualsInt(Condition<i64>),
    CompareInt(ColumnTest),
}

impl CountIf {
    fn field(&self) -> &str {
        match self {
            Self::AtLeast(c) | Self::Above(c) | Self::EqualsInt(c) => &c.field,
            Self::Equals(c) => &c.field,
            Self::CompareInt(c) => &c.field,
        }
    }

    // Inclusive bounds for one positive hit. A strict comparison
    // above i64::MAX is handled explicitly before asking for an interval.
    fn hit_bounds(&self) -> Option<IntegerBounds> {
        let (min, max) = match self {
            Self::AtLeast(c) => (c.value, i64::MAX),
            Self::Above(c) => (c.value.checked_add(1)?, i64::MAX),
            Self::EqualsInt(c) => (c.value, c.value),
            Self::Equals(_) | Self::CompareInt(_) => return None,
        };
        Some(IntegerBounds { min, max })
    }
}

// Never infer equality from a host schema or the spelling of an argument's
// bound value. A digit string may be a name. Fix the test in the template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    AtLeast,
    Above,
    Equals,
    EqualsInt,
}

impl Comparison {
    fn equality(raw: &str) -> Self {
        if matches!(
            raw.as_bytes().first(),
            Some(b'0'..=b'9' | b'-' | b'+' | b'.')
        ) || matches!(params::parameter(raw), Some((_, Some("int"))))
        {
            Self::EqualsInt
        } else {
            Self::Equals
        }
    }

    fn kind(self) -> Kind {
        match self {
            Self::AtLeast | Self::Above | Self::EqualsInt => Kind::Int,
            Self::Equals => Kind::Text,
        }
    }

    fn parse(self, field: String, value: &str, line: usize, position: usize) -> Result<CountIf> {
        Ok(match self {
            Self::AtLeast => CountIf::AtLeast(Condition {
                field,
                value: lower_bound(value, line, position)?,
            }),
            Self::Above => CountIf::Above(Condition {
                field,
                value: lower_bound(value, line, position)?,
            }),
            Self::Equals => CountIf::Equals(Condition {
                field,
                value: text_literal(value, line)?,
            }),
            Self::EqualsInt => CountIf::EqualsInt(Condition {
                field,
                value: exact_integer(value, line, position)?,
            }),
        })
    }
}

// One condition or group column keeps its original JSON representation.
fn one_or_many<T: Serialize, S: serde::Serializer>(
    items: &[T],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match items {
        [one] => one.serialize(serializer),
        many => many.serialize(serializer),
    }
}

/// All conditions in one requirement must hold on the same input row.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct RowRequirement {
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "one_or_many")]
    pub at_least: Vec<Condition<i64>>,
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "one_or_many")]
    pub equals: Vec<Condition<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "one_or_many")]
    pub equals_int: Vec<Condition<i64>>,
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "one_or_many")]
    pub above: Vec<Condition<i64>>,
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "one_or_many")]
    pub compare_int: Vec<ColumnTest>,
}

impl RowRequirement {
    fn is_empty(&self) -> bool {
        self.at_least.is_empty()
            && self.equals.is_empty()
            && self.equals_int.is_empty()
            && self.above.is_empty()
            && self.compare_int.is_empty()
    }

    // A condition on .a can use .b on the right without consuming
    // .b as a target. Both uses still constrain its type.
    fn targets(&self, name: &str) -> bool {
        self.target_kind(name).is_some()
    }

    fn target_kind(&self, name: &str) -> Option<Kind> {
        use coverage::value;
        if value(&self.at_least, name).is_some()
            || value(&self.above, name).is_some()
            || value(&self.equals_int, name).is_some()
            || self
                .compare_int
                .binary_search_by(|c| c.field.as_str().cmp(name))
                .is_ok()
        {
            Some(Kind::Int)
        } else {
            value(&self.equals, name).map(|_| Kind::Text)
        }
    }

    fn kind(&self, name: &str) -> Option<Kind> {
        self.target_kind(name).or_else(|| {
            self.compare_int
                .iter()
                .any(|c| c.other == name)
                .then_some(Kind::Int)
        })
    }

    fn add(&mut self, test: CountIf, op: &str, line: usize) -> Result<()> {
        let field = test.field();
        let kind = if matches!(test, CountIf::Equals(_)) {
            Kind::Text
        } else {
            Kind::Int
        };
        ensure!(
            self.kind(field).is_none_or(|k| k == kind),
            "line {line}: .{field} cannot be both text and integer"
        );
        match test {
            CountIf::AtLeast(c) => add(&mut self.at_least, c, op, line),
            CountIf::Above(c) => {
                ensure!(
                    c.value != i64::MAX,
                    "line {line}: .{} cannot exceed the signed 64-bit maximum",
                    c.field
                );
                add(&mut self.above, c, op, line)
            }
            CountIf::Equals(c) => add(&mut self.equals, c, op, line),
            CountIf::EqualsInt(c) => add(&mut self.equals_int, c, op, line),
            CountIf::CompareInt(c) => {
                ensure!(
                    self.kind(&c.other) != Some(Kind::Text),
                    "line {line}: .{} cannot be both text and integer",
                    c.other
                );
                let index = self.compare_int.partition_point(|p| p.field < c.field);
                self.compare_int.insert(index, c);
                Ok(())
            }
        }
    }
}

/// Inclusive bounds. Finished sums use two integers. An input may also
/// use the exact value of another column from the same record.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntegerBounds<T = i64> {
    pub min: T,
    pub max: T,
}

#[derive(Clone, Copy)]
enum RangeTarget {
    Input(usize),
    Sum,
    Groups,
    List(ListIndex),
}

// Both lists use the same measure types, but their parameters must bind
// independently, including when the two sets of checks are interleaved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListScope {
    Top,
    Selected,
}

impl ListScope {
    fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Selected => "selected",
        }
    }

    fn ranges_mut(self, bounds: &mut ComparisonBounds) -> &mut Vec<TopRange> {
        match self {
            Self::Top => &mut bounds.require_top,
            Self::Selected => &mut bounds.require_selected,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ListIndex {
    scope: ListScope,
    at: usize,
}

impl ListIndex {
    fn get_mut(self, bounds: &mut ComparisonBounds) -> Option<&mut TopRange> {
        self.scope.ranges_mut(bounds).get_mut(self.at)
    }
}

/// A field is a selector fixed at compilation. Parameters bind only integers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum InputBound {
    Integer(i64),
    Field { field: Box<str> },
}

impl From<i64> for InputBound {
    fn from(n: i64) -> Self {
        Self::Integer(n)
    }
}

impl IntegerBounds {
    fn validate(self, field: impl std::fmt::Display, complete: bool) -> Result<()> {
        ensure!(
            self.min <= self.max,
            "jsonl.require_range on {field}: minimum exceeds maximum"
        );
        ensure!(
            !complete || self.min.abs_diff(self.max) < u64::from(MAX_ROWS),
            "jsonl.require_range on {field}: a complete interval cannot exceed {MAX_ROWS} rows"
        );
        Ok(())
    }

    pub fn contains(self, value: i64) -> bool {
        (self.min..=self.max).contains(&value)
    }

    pub(crate) fn check_groups(self, groups: usize) -> Result<()> {
        ensure!(
            self.min >= 0 && self.max <= GROUP_LIMIT as i64 && self.contains(groups as i64),
            "jsonl.require_range: {groups} qualifying groups before the cutoff, expected {}..{}",
            self.min,
            self.max
        );
        Ok(())
    }
}

/// Applies to every input row before filtering.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InputRange {
    pub field: String,
    #[serde(flatten)]
    pub bounds: IntegerBounds<InputBound>,
    /// Every integer in the interval must occur exactly once across all parts.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
}

impl IntegerBounds<InputBound> {
    /// The part independent of other columns. Column comparisons are
    /// separate checks, never serialized as artificial integer limits.
    pub(super) fn constants(&self) -> IntegerBounds {
        IntegerBounds {
            min: match self.min {
                InputBound::Integer(n) => n,
                _ => i64::MIN,
            },
            max: match self.max {
                InputBound::Integer(n) => n,
                _ => i64::MAX,
            },
        }
    }
}

impl RangeTarget {
    #[inline(always)]
    fn parse(
        self,
        field: &str,
        [min, max]: [Arg<'_>; 2],
        pos: usize,
        fields: Option<&Fields<'_>>,
        complete: bool,
        params: &mut Parameters,
    ) -> Result<IntegerBounds<InputBound>> {
        let mut bound = |arg: Arg<'_>, position, slot| {
            let lower = matches!(slot, Slot::RangeMin(_));
            if arg.text.starts_with('.') {
                ensure!(
                    !complete,
                    "line {}, argument {position}: a complete interval needs integer bounds fixed for the whole input", arg.line
                );
                let Some(fields) = fields else {
                    if let Self::Groups = self {
                        bail!("line {}, argument {position}: .groups needs an integer bound or parameter", arg.line);
                    }
                    if let Self::List(index) = self {
                        bail!("line {}, argument {position}: {}(.{field}) needs an integer bound or parameter", arg.line, index.scope.name());
                    }
                    bail!("line {}, argument {position}: a group sum needs an integer bound, input columns are only available before grouping", arg.line);
                };
                let role = if lower { "lower bound" } else { "upper bound" };
                let name = fields.get(arg, position, role, Kind::Int)?;
                ensure!(
                    name != field,
                    "line {}, argument {position}: .{field} cannot bound itself",
                    arg.line
                );
                return Ok(InputBound::Field { field: name.into() });
            }
            let raw = params.operand(arg.text, arg.line, position, || slot)?;
            // An unbound input endpoint cannot rule out a hit. Leave
            // just that side open until binding rechecks the measures.
            if params::parameter(arg.text).is_some() {
                match self {
                    Self::Input(_) => {
                        return Ok(InputBound::Integer(if lower { i64::MIN } else { i64::MAX }))
                    }
                    // An unbound list minimum does not require a hit yet.
                    Self::List(_) if lower => return Ok(InputBound::Integer(0)),
                    _ => (),
                }
            }
            Ok(InputBound::Integer(if lower {
                lower_bound(raw, arg.line, position)?
            } else {
                upper_bound(raw, arg.line, position)?
            }))
        };
        let bounds = IntegerBounds {
            min: bound(min, pos, Slot::RangeMin(self))?,
            max: bound(max, pos + 1, Slot::RangeMax(self))?,
        };
        // Placeholders have no ordering. Compare the real values after binding.
        if params::parameter(min.text).is_none() && params::parameter(max.text).is_none() {
            let values = bounds.constants();
            let result = match self {
                Self::List(index) => {
                    values.validate(format_args!("{}(.{field})", index.scope.name()), false)
                }
                _ => values.validate(format_args!(".{field}"), complete),
            };
            if let Err(error) = result {
                bail!("line {}: {error}", max.line);
            }
        }
        Ok(bounds)
    }
}

// One entry per input column, shared by the template and all bindings.
// A use selects its requirement and the operand within its typed list.
// Store indices only so that a binding cannot retain another binding's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RequiredField {
    pub name: String,
    pub kind: Kind,
    // Positions in the canonical identities, independent of JSON member order.
    pub unique: Option<usize>,
    pub pair: Option<usize>,
    pub selection: Option<usize>,
    pub range: Option<usize>,
    pub uses: Vec<(usize, Comparison, usize)>,
}

/// Verify every row against an independently approved Mica selection.
/// Field order, integer encoding and the optional count match the sender.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RequiredSelection {
    pub sha256: crate::InputSha256,
    pub fields: Vec<Selected>,
}

#[derive(Clone, Copy)]
enum DigestTarget {
    Selection,
    Inventory,
    GroupKeys(KeyScope),
}

#[derive(Clone, Copy)]
enum KeyScope {
    All,
    Increases,
    Decreases,
}

/// Independently approved sets of changed keys, before either cutoff.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ChangeKeys {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub increases: Option<crate::InputSha256>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decreases: Option<crate::InputSha256>,
}

impl KeyScope {
    fn slot(self, bounds: &mut ComparisonBounds) -> &mut Option<crate::InputSha256> {
        match self {
            Self::All => &mut bounds.group_keys_sha256,
            Self::Increases => &mut bounds.change_keys_sha256.get_or_insert_default().increases,
            Self::Decreases => &mut bounds.change_keys_sha256.get_or_insert_default().decreases,
        }
    }
}

impl DigestTarget {
    fn parse(self, value: &str, line: usize, position: usize) -> Result<crate::InputSha256> {
        let name = match self {
            Self::Selection => "selection",
            Self::Inventory => "inventory",
            Self::GroupKeys(KeyScope::All) => "qualifying group keys",
            Self::GroupKeys(KeyScope::Increases) => "increases",
            Self::GroupKeys(KeyScope::Decreases) => "decreases",
        };
        value.parse().map_err(|error: &str| {
            anyhow::anyhow!("line {line}, argument {position}: {name} SHA-256: {error}")
        })
    }

    fn operand(
        self,
        digest: Arg<'_>,
        position: usize,
        params: &mut Parameters,
    ) -> Result<crate::InputSha256> {
        let raw = params.operand(digest.text, digest.line, position, || Slot::Digest(self))?;
        if digest.text.starts_with('$') {
            // Replaced at binding, before the plan can be run or inspected.
            Ok(crate::InputSha256::of(&[]))
        } else {
            self.parse(&text_literal(raw, digest.line)?, digest.line, position)
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct InputRequirements {
    #[serde(skip_serializing_if = "Option::is_none")]
    require_selection: Option<Box<RequiredSelection>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    require_unique: Vec<Selected>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inventory_sha256: Option<crate::InputSha256>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    require_pairs: Vec<Selected>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pair_before_filter: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    require_rows: Vec<RowRequirement>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    require_ranges: Vec<InputRange>,
    #[serde(skip)]
    layout: Arc<RequiredLayout>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RequiredLayout {
    fields: Vec<RequiredField>,
    comparisons: Vec<ColumnCheck>,
}

impl Default for InputRequirements {
    fn default() -> Self {
        Self::new(RequiredLayout::default(), Vec::new())
    }
}

impl RequiredLayout {
    fn field(&mut self, name: &str, kind: Kind) -> &mut RequiredField {
        let fields = &mut self.fields;
        let i = match fields.binary_search_by(|f| f.name.as_str().cmp(name)) {
            Ok(i) => i,
            Err(i) => {
                fields.insert(
                    i,
                    RequiredField {
                        name: name.to_owned(),
                        kind,
                        unique: None,
                        pair: None,
                        selection: None,
                        range: None,
                        uses: Vec::new(),
                    },
                );
                i
            }
        };
        debug_assert_eq!(fields[i].kind, kind);
        &mut fields[i]
    }

    fn register_range(&mut self, range: &InputRange, index: usize, line: usize) -> Result<()> {
        let slot = self.field(&range.field, Kind::Int);
        ensure!(
            slot.range.is_none(),
            "line {line}: duplicate jsonl.require_range on .{}",
            range.field
        );
        slot.range = Some(index);
        for bound in [&range.bounds.min, &range.bounds.max] {
            if let InputBound::Field { field } = bound {
                self.field(field, Kind::Int);
            }
        }
        Ok(())
    }
}

impl InputRequirements {
    fn field(&mut self, name: &str, kind: Kind) -> &mut RequiredField {
        Arc::make_mut(&mut self.layout).field(name, kind)
    }

    // A leading range can finish registration before either structure is shared.
    fn new(layout: RequiredLayout, require_ranges: Vec<InputRange>) -> Self {
        Self {
            require_selection: None,
            require_unique: Vec::new(),
            inventory_sha256: None,
            require_pairs: Vec::new(),
            pair_before_filter: false,
            require_rows: Vec::new(),
            require_ranges,
            layout: Arc::new(layout),
        }
    }

    fn push(&mut self, row: RowRequirement) {
        let index = self.require_rows.len();
        let mut record = |name: &str, op: Comparison, position| {
            self.field(name, op.kind()).uses.push((index, op, position));
        };
        for (i, c) in row.equals.iter().enumerate() {
            record(&c.field, Comparison::Equals, i);
        }
        for (i, c) in row.at_least.iter().enumerate() {
            record(&c.field, Comparison::AtLeast, i);
        }
        for (i, c) in row.above.iter().enumerate() {
            record(&c.field, Comparison::Above, i);
        }
        for (i, c) in row.equals_int.iter().enumerate() {
            record(&c.field, Comparison::EqualsInt, i);
        }
        for pair in &row.compare_int {
            self.register_pair(pair);
        }
        self.require_rows.push(row);
    }
}

// Most plans have no row filter or reuse the same one on every binding.
// Keep empty filters allocation-free and copy shared values only on rebind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RowFilter(Option<Arc<RowRequirement>>);

impl std::ops::Deref for RowFilter {
    type Target = RowRequirement;
    fn deref(&self) -> &Self::Target {
        static EMPTY: std::sync::LazyLock<RowRequirement> =
            std::sync::LazyLock::new(RowRequirement::default);
        self.0.as_deref().unwrap_or_else(|| &EMPTY)
    }
}

impl RowFilter {
    fn is_empty(&self) -> bool {
        self.0.as_deref().is_none_or(RowRequirement::is_empty)
    }

    fn kind(&self, name: &str) -> Option<Kind> {
        self.0.as_deref()?.kind(name)
    }

    fn targets(&self, name: &str) -> bool {
        self.0.as_ref().is_some_and(|row| row.targets(name))
    }

    fn edit(&mut self) -> &mut RowRequirement {
        Arc::make_mut(self.0.get_or_insert_default())
    }
}

impl Serialize for RowFilter {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RowRequirement::serialize(self, serializer)
    }
}

// Most bindings change only the query. Share its input contract until
// a bound range, required row, inventory or selection actually changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Requirements(Arc<InputRequirements>);

impl Default for Requirements {
    fn default() -> Self {
        Self(Arc::new(InputRequirements::default()))
    }
}

impl std::ops::Deref for Requirements {
    type Target = InputRequirements;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Requirements {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

impl Serialize for Requirements {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        InputRequirements::serialize(self, serializer)
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Predicates {
    #[serde(skip_serializing_if = "JsonIntegers::is_numbers")]
    pub input_integers: JsonIntegers,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub input_counted: bool,
    #[serde(flatten)]
    required: Option<Requirements>,
    #[serde(flatten)]
    pub(crate) row: RowFilter,
}

fn add<T>(items: &mut Vec<Condition<T>>, test: Condition<T>, op: &str, n: usize) -> Result<()> {
    match items.binary_search_by(|c| c.field.cmp(&test.field)) {
        Ok(_) => bail!("line {n}: duplicate {op} on .{}", test.field),
        Err(index) => items.insert(index, test),
    }
    Ok(())
}

/// A computed group field, independent of the input column names.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GroupField {
    Count,
    Sum,
    /// Largest observed value. Not a rank field of a count-and-sum report.
    Max,
    /// Sum divided by the number of matching rows, compared exactly.
    Mean,
}

impl GroupField {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Count => ".count",
            Self::Sum => ".sum",
            Self::Max => ".max",
            Self::Mean => ".mean",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            ".count" => Some(Self::Count),
            ".sum" => Some(Self::Sum),
            ".mean" => Some(Self::Mean),
            _ => None,
        }
    }
}

const MEAN_WITH_COUNT_IF: &str = ".mean needs all matching rows, remove count_if for a column mean or use indicator(condition) as the value for a share";

/// A lower bound on a computed measure. Preserve the original operand in
/// both forms. Existing inclusive plans serialize as the operand alone.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GroupBound<T> {
    /// `jsonl.above` requires a strictly greater result.
    Above(T),
    /// `jsonl.at_least` includes equality.
    #[serde(untagged)]
    AtLeast(T),
}

impl<T> GroupBound<T> {
    fn new(strict: bool, value: T) -> Self {
        if strict {
            Self::Above(value)
        } else {
            Self::AtLeast(value)
        }
    }

    fn value_mut(&mut self) -> &mut T {
        match self {
            Self::Above(value) | Self::AtLeast(value) => value,
        }
    }

    /// The original bound, without rounding or incrementing it.
    pub fn value(self) -> T {
        match self {
            Self::Above(value) | Self::AtLeast(value) => value,
        }
    }

    // Both integral and rational measures compare once, before ranking.
    pub(crate) fn accepts(&self, comparison: Ordering) -> bool {
        comparison.is_gt() || (comparison.is_eq() && matches!(self, Self::AtLeast(_)))
    }
}

impl GroupBound<i64> {
    pub(crate) fn matches(self, actual: i64) -> bool {
        self.accepts(actual.cmp(&self.value()))
    }
}

// Observation counts and the denominators in bound ratios fit in u32.
pub(crate) fn compare_ratios((a, n): (i64, u32), (b, m): (i64, u32)) -> Ordering {
    debug_assert!(n > 0 && m > 0);
    if n == m {
        a.cmp(&b)
    } else {
        (i128::from(a) * i128::from(m)).cmp(&(i128::from(b) * i128::from(n)))
    }
}

impl GroupBound<MeanBound> {
    pub(crate) fn matches_mean(self, sum: i64, count: u32) -> bool {
        self.accepts(compare_ratios((sum, count), self.value().parts()))
    }
}

/// An inclusive or strict upper bound on a finished group measure.
/// Keep the original value even when it is the least signed integer.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GroupUpperBound<T> {
    Below(T),
    #[serde(untagged)]
    AtMost(T),
}

impl<T> GroupUpperBound<T> {
    fn new(strict: bool, value: T) -> Self {
        if strict {
            Self::Below(value)
        } else {
            Self::AtMost(value)
        }
    }

    fn value_mut(&mut self) -> &mut T {
        match self {
            Self::Below(value) | Self::AtMost(value) => value,
        }
    }

    pub fn value(self) -> T {
        match self {
            Self::Below(value) | Self::AtMost(value) => value,
        }
    }

    fn accepts(&self, comparison: Ordering) -> bool {
        comparison.is_lt() || (comparison.is_eq() && matches!(self, Self::AtMost(_)))
    }
}

impl GroupUpperBound<i64> {
    pub(crate) fn matches(self, actual: i64) -> bool {
        self.accepts(actual.cmp(&self.value()))
    }
}

impl GroupUpperBound<MeanBound> {
    pub(crate) fn matches_mean(self, sum: i64, count: u32) -> bool {
        self.accepts(compare_ratios((sum, count), self.value().parts()))
    }
}

/// A bound on an exact mean, share, excess or growth rate. Preserve both operands from
/// the approved reference report, even when they have a common factor.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum MeanBound {
    Integer(i64),
    Ratio {
        numerator: i64,
        denominator: NonZeroU32,
    },
}

// A parameter always binds to the same operand of the same checked bound.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundTarget {
    Mean,
    MaxMean,
    Excess,
    Headroom,
    GrowthRate,
    CountShare,
    SumShare,
    MaxCountShare,
    MaxSumShare,
    ListMeanMin(ListIndex),
    ListMeanMax(ListIndex),
    ListShareMin(ListIndex),
    ListShareMax(ListIndex),
}

impl BoundTarget {
    fn name(self) -> &'static str {
        match self {
            Self::Mean | Self::MaxMean => ".mean",
            Self::Excess => ".excess",
            Self::Headroom => ".headroom",
            Self::GrowthRate => ".growth_rate",
            Self::CountShare | Self::MaxCountShare => "share(.count)",
            Self::SumShare | Self::MaxSumShare => "share(.sum)",
            Self::ListMeanMin(index) | Self::ListMeanMax(index) => match index.scope {
                ListScope::Top => "top(.mean)",
                ListScope::Selected => "selected(.mean)",
            },
            Self::ListShareMin(index) | Self::ListShareMax(index) => match index.scope {
                ListScope::Top => "share of the final ranking",
                ListScope::Selected => "share of the selected entries",
            },
        }
    }

    fn numerator(self, raw: &str, line: usize, position: usize) -> Result<i64> {
        if matches!(self, Self::MaxMean | Self::ListMeanMax(_)) {
            return upper_bound(raw, line, position);
        }
        let n = if matches!(
            self,
            Self::MaxCountShare | Self::MaxSumShare | Self::ListShareMax(_)
        ) {
            upper_bound(raw, line, position)?
        } else {
            lower_bound(raw, line, position)?
        };
        if n < 0 && !matches!(self, Self::Mean | Self::ListMeanMin(_)) {
            bail!(
                "line {line}, argument {position}: {} requires a nonnegative numerator",
                self.name()
            );
        }
        Ok(n)
    }
}

impl MeanBound {
    fn operands(ratio: Arg<'_>, position: usize) -> Result<(Arg<'_>, Arg<'_>)> {
        ratio
            .split(",")
            .filter(|(_, b)| !b.text.contains(','))
            .with_context(|| {
                format!(
                    "line {}, argument {position}: expected ratio(numerator, denominator)",
                    ratio.line
                )
            })
    }

    fn parse(
        value: Arg<'_>,
        position: usize,
        target: BoundTarget,
        params: &mut Parameters,
    ) -> Result<Self> {
        let n = value.line;
        let Some(ratio) = value.inside("ratio(", ')') else {
            ensure!(
                matches!(target, BoundTarget::Mean | BoundTarget::MaxMean | BoundTarget::Excess | BoundTarget::Headroom | BoundTarget::ListMeanMin(_) | BoundTarget::ListMeanMax(_) | BoundTarget::ListShareMin(_) | BoundTarget::ListShareMax(_)),
                "line {n}, argument {position}: {} needs ratio(numerator, denominator), use ratio(1, 2) for 50%", target.name()
            );
            let raw = params.operand(value.text, n, position, || Slot::Numerator(target))?;
            if !matches!(target, BoundTarget::Mean | BoundTarget::MaxMean) {
                return target.numerator(raw, n, position).map(Self::Integer);
            }
            return raw.parse::<i64>().map(Self::Integer).ok().with_context(|| {
                format!("line {n}, argument {position}: .mean needs a signed 64-bit integer or ratio(numerator, denominator)")
            });
        };
        let (a, b) = Self::operands(ratio, position)?;
        ensure!(
            target != BoundTarget::Mean || !a.text.starts_with('.'),
            "line {}, argument {position}: for a reference from the same group use per_group(ratio(.old_sum, .old_count))",
            a.line
        );
        let num = params.operand(a.text, a.line, position, || Slot::Numerator(target))?;
        let den = params.operand(b.text, b.line, position, || Slot::Denominator(target))?;
        Ok(Self::Ratio {
            numerator: target.numerator(num, a.line, position)?,
            denominator: Self::denominator(den, b.line, position)?,
        })
    }

    fn denominator(raw: &str, line: usize, position: usize) -> Result<NonZeroU32> {
        raw.parse().ok().with_context(|| format!(
            "line {line}, argument {position}: ratio denominator must be an integer from 1 to {}", u32::MAX
        ))
    }

    /// Return the numerator and positive denominator without rounding.
    pub fn parts(self) -> (i64, u32) {
        match self {
            Self::Integer(n) => (n, 1),
            Self::Ratio {
                numerator,
                denominator,
            } => (numerator, denominator.get()),
        }
    }
}

/// Direction of one computed measure. Bare fields retain descending order.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    Asc(GroupField),
    #[serde(untagged)]
    Desc(GroupField),
}

impl SortField {
    pub fn field(self) -> GroupField {
        match self {
            Self::Asc(f) | Self::Desc(f) => f,
        }
    }

    fn parse(arg: Arg<'_>, position: usize) -> Result<Option<Self>> {
        if let Some(inner) = arg.inside("asc(", ')') {
            let field = GroupField::parse(inner.text).with_context(|| {
                format!(
                    "line {}, argument {position}: asc needs .count, .sum or .mean",
                    inner.line
                )
            })?;
            Ok(Some(Self::Asc(field)))
        } else {
            Ok(GroupField::parse(arg.text).map(Self::Desc))
        }
    }
}

/// The shape and ordering of a group report, fixed before reading any rows.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GroupOrder {
    /// Two independent lists, each breaking ties by key.
    Separate,
    /// Largest increases and decreases against one checked reference.
    Changes(GroupField),
    /// The same lists plus both populations over every eligible key.
    /// A change in the pooled mean can require review with both lists empty.
    ChangesWithOverall(GroupField),
    /// Additive changes over all matching keys from either period.
    /// The report distinguishes an absent group from an observed zero.
    ChangesOverUnion(GroupField),
    /// Count and sum rankings, once per selected key. Reject the entire
    /// report if those keys exceed the approved shared capacity.
    Merged { max_groups: u16 },
    /// Descending difference above the same measure's per-group minimum.
    Excess(GroupField),
    /// Descending amount left below the same measure's per-group upper bound.
    Headroom(GroupField),
    /// Descending proportional increase from a positive per-group bound.
    GrowthRate(GroupField),
    /// One ascending measure, then key.
    Asc(GroupField),
    /// One descending measure, then key.
    #[serde(untagged)]
    One(GroupField),
    /// One list by two descending measures in priority order, then key.
    #[serde(untagged)]
    Pair([GroupField; 2]),
    /// A pair with at least one ascending measure. Keep Pair for two
    /// descending measures so existing plans and host comparisons agree.
    #[serde(untagged)]
    Directed([SortField; 2]),
}

impl GroupOrder {
    fn parse<'a>(
        raw: Arg<'a>,
        position: usize,
        params: &mut Parameters,
        changes: &mut Option<(GroupField, Arg<'a>)>,
    ) -> Result<Self> {
        if raw.text == "separate" {
            return Ok(Self::Separate);
        }
        if raw.text.starts_with("changes(") {
            let call = raw.call()?;
            let [measure, reference, options @ ..] = call.args.as_slice() else {
                bail!("line {}, argument {position}: changes needs a measure and same_metric(...) or per_group(...)", raw.line)
            };
            let field = GroupField::parse(measure.text).with_context(|| {
                format!(
                    "line {}, argument {position}: changes needs .count, .sum or .mean",
                    measure.line
                )
            })?;
            let order = match options {
                [] => Self::Changes(field),
                [flag] if flag.text == r#""overall""# => Self::ChangesWithOverall(field),
                [flag] if flag.text == r#""union""# => {
                    ensure!(field != GroupField::Mean,
                        "line {}, argument {position}: union needs .count or .sum, an absent group has no mean", measure.line);
                    Self::ChangesOverUnion(field)
                }
                [flag, ..] => bail!("line {}, argument {position}: expected one \"overall\" or \"union\" option after the changes reference",flag.line),
            };
            *changes = Some((field, *reference));
            return Ok(order);
        }
        for (name, prefix, make) in [
            ("excess", "excess(", Self::Excess as fn(GroupField) -> Self),
            ("headroom", "headroom(", Self::Headroom),
            ("growth_rate", "growth_rate(", Self::GrowthRate),
        ] {
            let Some(arg) = raw.inside(prefix, ')') else {
                continue;
            };
            let field = GroupField::parse(arg.text).with_context(|| {
                format!(
                    "line {}, argument {position}: {name} needs .count, .sum or .mean",
                    arg.line
                )
            })?;
            // Resolve the reference and its direction after the group filters.
            params.rank_at = Some((raw.line, position));
            return Ok(make(field));
        }
        if let Some(cap) = raw.inside("merged(", ')') {
            let value = params.operand(cap.text, cap.line, position, || Slot::MergedLimit)?;
            return Ok(Self::Merged {
                max_groups: merged_limit(value, cap.line, position)?,
            });
        }
        let Some(list) = raw.inside("[", ']') else {
            return SortField::parse(raw, position)?.map(|f| match f {
                SortField::Desc(field) => Self::One(field),
                SortField::Asc(field) => Self::Asc(field),
            }).with_context(|| {
                format!("line {}, argument {position}: expected .count, .sum, .mean, asc(measure), excess(measure), headroom(measure), growth_rate(measure), changes(measure, reference), an ordered pair, separate or merged(max_groups) for ranking", raw.line)
            });
        };
        let bad = |line| {
            format!("line {line}, argument {position}: expected two distinct fields from .count, .sum and .mean for ranking, optionally wrapped in asc")
        };
        let (first, second) = list.split(",").with_context(|| bad(raw.line))?;
        let a = SortField::parse(first, position)?.with_context(|| bad(first.line))?;
        let b = SortField::parse(second, position)?.with_context(|| bad(second.line))?;
        ensure!(a.field() != b.field(), bad(second.line));
        Ok(match (a, b) {
            (SortField::Desc(x), SortField::Desc(y)) => Self::Pair([x, y]),
            _ => Self::Directed([a, b]),
        })
    }

    /// Get the priority and direction of a single ranking of raw measures.
    /// Change scores and joint reports have their own ordering.
    pub fn sort_fields(self) -> Option<(SortField, Option<SortField>)> {
        use SortField::{Asc, Desc};
        match self {
            Self::One(a) => Some((Desc(a), None)),
            Self::Asc(a) => Some((Asc(a), None)),
            Self::Pair([a, b]) => Some((Desc(a), Some(Desc(b)))),
            Self::Directed([a, b]) => Some((a, Some(b))),
            Self::Separate
            | Self::Changes(_)
            | Self::ChangesWithOverall(_)
            | Self::ChangesOverUnion(_)
            | Self::Merged { .. }
            | Self::Excess(_)
            | Self::Headroom(_)
            | Self::GrowthRate(_) => None,
        }
    }

    pub(crate) fn change_field(self) -> Option<GroupField> {
        match self {
            Self::Changes(field)
            | Self::ChangesWithOverall(field)
            | Self::ChangesOverUnion(field) => Some(field),
            _ => None,
        }
    }

    // Recheck both positions when reading an externally supplied full report.
    fn check_single(self, message: &'static str) -> Result<()> {
        let (a, b) = self.sort_fields().context(message)?;
        ensure!(
            a.field() != GroupField::Max && b.is_none_or(|f| f.field() != GroupField::Max),
            "group_by does not supply .max"
        );
        ensure!(
            b.is_none_or(|f| f.field() != a.field()),
            "duplicate reference ranking field"
        );
        Ok(())
    }

    fn uses_mean(self) -> bool {
        match self {
            Self::Excess(field)
            | Self::Headroom(field)
            | Self::GrowthRate(field)
            | Self::Changes(field)
            | Self::ChangesWithOverall(field) => field == GroupField::Mean,
            _ => self.sort_fields().is_some_and(|(a, b)| {
                a.field() == GroupField::Mean || b.is_some_and(|f| f.field() == GroupField::Mean)
            }),
        }
    }
}

// Keep the original, single-column fast path. A template and all its
// bindings share the mapping from JSON field names to tuple positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupColumns {
    Single(Selected),
    Many(Arc<GroupIndex>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct GroupIndex {
    columns: Vec<Selected>,
    by_name: Vec<usize>,
}

impl GroupColumns {
    // Short keys fit in the reader's local slots. For them a direct
    // comparison in declaration order avoids an indirect sorted lookup.
    pub(crate) const INLINE: usize = 4;

    // Reuse one field order for parsing rows and writing named inventories.
    // Source declarations and decoded partial layouts validate duplicates.
    fn indexed(mut columns: Vec<Selected>) -> Self {
        if columns.len() == 1 {
            return Self::Single(columns.pop().unwrap());
        }
        let mut by_name = (0..columns.len()).collect::<Vec<_>>();
        by_name.sort_unstable_by(|&a, &b| columns[a].field.cmp(&columns[b].field));
        Self::Many(Arc::new(GroupIndex { columns, by_name }))
    }

    pub(crate) fn by_name(&self) -> &[usize] {
        match self {
            Self::Single(_) => &[0],
            Self::Many(index) => &index.by_name,
        }
    }

    pub fn columns(&self) -> &[Selected] {
        match self {
            Self::Single(column) => std::slice::from_ref(column),
            Self::Many(index) => &index.columns,
        }
    }

    #[inline]
    pub fn position(&self, name: &str) -> Option<usize> {
        Self::lookup(self.columns(), self.by_name(), name)
    }

    #[inline]
    pub(crate) fn lookup(columns: &[Selected], by_name: &[usize], name: &str) -> Option<usize> {
        match columns {
            [col] => (col.field.as_ref() == name).then_some(0),
            _ if columns.len() <= Self::INLINE => {
                columns.iter().position(|c| c.field.as_ref() == name)
            }
            _ => by_name
                .binary_search_by(|&i| columns[i].field.as_ref().cmp(name))
                .ok()
                .map(|i| by_name[i]),
        }
    }

    fn kind(&self, field: &str) -> Option<Kind> {
        self.position(field).map(|i| self.columns()[i].kind)
    }

    // Reports declare all component types if any position is numeric.
    // The same rule applies when binding the result as a reference.
    fn needs_key_types(&self) -> bool {
        self.columns().iter().any(|c| c.kind == Kind::Int)
    }
}

impl Serialize for GroupColumns {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Text-only reports and approved plans retain their original bytes.
        // If any component is numeric, describe every position explicitly:
        // a quoted wide integer and a text key can otherwise look identical.
        let columns = self.columns();
        if self.needs_key_types() {
            one_or_many(columns, serializer)
        } else if let [col] = columns {
            serializer.serialize_str(&col.field)
        } else {
            serializer.collect_seq(columns.iter().map(|c| &c.field))
        }
    }
}

// Single-measure reports can select a named key and have one minimum.
// A joint report uses its own bounds in the same space.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct SingleFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    only_key: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_total: Option<GroupBound<i64>>,
}

/// Each input row supplies both statistics over the same observations.
/// The names are fixed before any values are bound or records are read.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TotalColumns {
    pub sum: Box<str>,
    pub count: Box<str>,
    // A report argument can refer to the original keys and measure only
    // when every contributing summary is verified against this producer.
    #[serde(skip_serializing_if = "Option::is_none")]
    from_partials: Option<Box<partials::OriginalMetric>>,
    // Only applies to stored reports. The host still approves the two
    // programs separately, and existing JSONL consumers keep their identity.
    #[serde(skip)]
    producer: Option<Arc<serde_json::Map<String, serde_json::Value>>>,
}

// Only one measure can depend on a test. A conditional count keeps the
// original sum, while an indicator keeps the full count as its denominator.
// Preserve the field order of previously approved column reports.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Measures {
    Column {
        value: Box<str>,
        rank_by: GroupOrder,
        #[serde(skip_serializing_if = "Option::is_none")]
        count_if: Option<Box<CountIf>>,
    },
    Indicator {
        indicator: Box<CountIf>,
        rank_by: GroupOrder,
    },
    Totals {
        totals: Box<TotalColumns>,
        rank_by: GroupOrder,
    },
}

impl Measures {
    pub fn rank_by(&self) -> GroupOrder {
        match self {
            Self::Column { rank_by, .. }
            | Self::Indicator { rank_by, .. }
            | Self::Totals { rank_by, .. } => *rank_by,
        }
    }

    pub fn test(&self) -> Option<&CountIf> {
        match self {
            Self::Column { count_if, .. } => count_if.as_deref(),
            Self::Indicator { indicator, .. } => Some(indicator),
            Self::Totals { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Aggregate {
    Count {
        count_by: GroupColumns,
        #[serde(flatten)]
        filter: SingleFilter,
    },
    Sum {
        sum_by: GroupColumns,
        value: Box<str>,
        #[serde(flatten)]
        filter: SingleFilter,
    },
    Max {
        max_by: GroupColumns,
        value: Box<str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        min_peak: Option<GroupBound<i64>>,
    },
    Group {
        group_by: GroupColumns,
        #[serde(flatten)]
        measures: Measures,
        #[serde(skip_serializing_if = "Option::is_none")]
        min_count: Option<GroupBound<i64>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        min_sum: Option<GroupBound<i64>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        min_mean: Option<GroupBound<MeanBound>>,
    },
}

impl Aggregate {
    // An indicator needs a comparison, not a raw integer addend.
    pub fn fields(&self) -> (&GroupColumns, Option<&str>) {
        match self {
            Self::Count { count_by, .. } => (count_by, None),
            Self::Sum { sum_by, value, .. } => (sum_by, Some(value)),
            Self::Max { max_by, value, .. } => (max_by, Some(value)),
            Self::Group {
                group_by, measures, ..
            } => (
                group_by,
                match measures {
                    Measures::Column { value, .. } => Some(value),
                    Measures::Indicator { .. } => None,
                    Measures::Totals { totals, .. } => Some(&totals.sum),
                },
            ),
        }
    }

    pub fn partial_count(&self) -> Option<&str> {
        match self {
            Self::Group {
                measures: Measures::Totals { totals, .. },
                ..
            } => Some(&totals.count),
            _ => None,
        }
    }

    fn minimum_count(&self) -> Option<GroupBound<i64>> {
        match self {
            Self::Count { filter, .. } => filter.min_total,
            Self::Group { min_count, .. } => *min_count,
            _ => None,
        }
    }

    // An indicator affects the sum, never the observation count.
    fn count_if(&self) -> Option<&CountIf> {
        match self {
            Self::Group {
                measures: Measures::Column { count_if, .. },
                ..
            } => count_if.as_deref(),
            _ => None,
        }
    }

    pub fn single_filter(&self) -> Option<&SingleFilter> {
        match self {
            Self::Count { filter, .. } | Self::Sum { filter, .. } => Some(filter),
            Self::Group { .. } | Self::Max { .. } => None,
        }
    }

    fn set_key(&mut self, key: Box<str>) {
        match self {
            Self::Count { filter, .. } | Self::Sum { filter, .. } => filter.only_key = Some(key),
            Self::Group { .. } | Self::Max { .. } => {
                unreachable!("only count_value and sum_value select a key")
            }
        }
    }
}

// Ordinary reports need none of these. All comparison filters together
// take one optional allocation and keep the existing wire field order.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct ComparisonBounds {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_prior_count: Option<GroupBound<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_growth_rate: Option<GroupBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_excess: Option<GroupBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_headroom: Option<GroupBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_count_share: Option<GroupBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_sum_share: Option<GroupBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_count_share: Option<GroupUpperBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_sum_share: Option<GroupUpperBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_count: Option<GroupUpperBound<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_sum: Option<GroupUpperBound<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_peak: Option<GroupUpperBound<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_mean: Option<GroupUpperBound<MeanBound>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_groups: Option<IntegerBounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_keys_sha256: Option<crate::InputSha256>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_keys_sha256: Option<Box<ChangeKeys>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub require_top: Vec<TopRange>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "thresholds::selected_ranges"
    )]
    pub require_selected: Vec<TopRange>,
}

impl ComparisonBounds {
    // A positive combined count or sum needs at least one contributing
    // hit, even when no individual group has a minimum.
    fn needs_hits(&self, field: GroupField) -> bool {
        self.require_top
            .iter()
            .chain(&self.require_selected)
            .any(|range| match (field, range) {
                (GroupField::Count, TopRange::Count(b)) | (GroupField::Sum, TopRange::Sum(b)) => {
                    b.min > 0
                }
                _ => false,
            })
    }

    pub(crate) fn has_count_share(&self) -> bool {
        self.min_count_share.is_some()
            || self.max_count_share.is_some()
            || self
                .require_top
                .iter()
                .chain(&self.require_selected)
                .any(|v| matches!(v, TopRange::CountShare(_)))
    }

    pub(crate) fn has_sum_share(&self) -> bool {
        self.min_sum_share.is_some()
            || self.max_sum_share.is_some()
            || self
                .require_top
                .iter()
                .chain(&self.require_selected)
                .any(|v| matches!(v, TopRange::SumShare(_)))
    }

    pub(crate) fn has_shares(&self) -> bool {
        self.has_count_share() || self.has_sum_share()
    }

    pub(crate) fn has_group_shares(&self) -> bool {
        self.min_count_share.is_some()
            || self.max_count_share.is_some()
            || self.min_sum_share.is_some()
            || self.max_sum_share.is_some()
    }

    pub(crate) fn has_maxima(&self) -> bool {
        self.max_count.is_some()
            || self.max_sum.is_some()
            || self.max_peak.is_some()
            || self.max_mean.is_some()
    }
}

/// Type of the host's reply after a report has been parked.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReplyMode {
    Text,
    /// A JSON array of one-based positions in the delivered top list.
    Positions,
    /// Positions whose combined measures must fit the approved ranges.
    BoundedPositions,
}

impl ReplyMode {
    fn is_text(&self) -> bool {
        *self == Self::Text
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Columns {
    #[serde(flatten)]
    pub aggregate: Aggregate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_sum: Option<Box<IntegerBounds>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub per_group: Vec<GroupThreshold>,
    #[serde(flatten)]
    comparison: Option<Box<ComparisonBounds>>,
    // Resolved after all filters. Only the public rank and bounds are serialized.
    #[serde(skip)]
    pub(crate) rank_source: Option<RankSource>,
    #[serde(skip_serializing_if = "ReplyMode::is_text")]
    pub reply: ReplyMode,
    #[serde(flatten)]
    pub filters: Predicates,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ranking {
    pub order: Order,
    #[serde(flatten)]
    pub filter: Filter,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Query {
    Ci(Ranking),
    Records(Columns),
}

/// How to truncate each ranking after filtering groups. Every result must
/// still fit the summary budget. CI rankings always use a fixed prefix.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GroupLimit {
    /// Every qualifying group.
    All,
    /// Include all groups matching the Kth group's ranking measures.
    /// The key decides their display order only.
    WithTies(usize),
    /// At most K groups. Reject a tie that straddles the cutoff.
    RejectSplitTies(usize),
    /// At most K groups, breaking remaining ties by key.
    #[serde(untagged)]
    Top(usize),
}

impl GroupLimit {
    fn parse(arg: Arg<'_>, position: usize, params: &mut Parameters) -> Result<Self> {
        if arg.text == "all" {
            return Ok(Self::All);
        }
        let mut number = |arg: Arg<'_>| {
            let value = params.operand(arg.text, arg.line, position, || Slot::Limit)?;
            top_k(value, arg.line, position)
        };
        if let Some(k) = arg.inside("with_ties(", ')') {
            return number(k).map(Self::WithTies);
        }
        if let Some(k) = arg.inside("reject_split_ties(", ')') {
            return number(k).map(Self::RejectSplitTies);
        }
        let value = params.operand(arg.text, arg.line, position, || Slot::Limit)?;
        top_k(value, arg.line, position)
            .map(Self::Top)
            .map_err(|err| anyhow::anyhow!("{err}, with_ties(k), reject_split_ties(k) or all"))
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Plan {
    #[serde(flatten)]
    pub query: Query,
    pub limit: GroupLimit,
    pub wait: bool,
    #[serde(skip_serializing_if = "JsonIntegers::is_numbers")]
    pub output_integers: JsonIntegers,
}

// Only reports can enter storage or wait for a reply.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Local {
    Report(Plan),
    Rows(Selection),
}

// Plans use i64 and u64. Keep both exact for comparisons, without
// applying the caller's choice of display format.
pub fn ordered_plan(value: &impl Serialize) -> Result<serde_json::Value> {
    display_plan(value, JsonIntegers::Numbers)
}

// Sort object keys after encoding. A wide integer that needs quotes is
// already a string when serde_json constructs the display tree.
pub(crate) fn display_plan(
    value: &impl Serialize,
    mode: JsonIntegers,
) -> Result<serde_json::Value> {
    Ok(serde_json::from_str(&mode.encode(value)?)?)
}

// Keep concrete encoders in the engine so the CLI and MCP can share the
// plan serializers already used for program digests.
impl Plan {
    pub fn json(&self, format: JsonIntegers) -> Result<String> {
        format.encode(self)
    }
}

impl Local {
    pub fn json(&self, format: JsonIntegers) -> Result<String> {
        format.encode(self)
    }

    // Compare typed, bound plans before any JSON number formatting. The
    // serialized fields are for diagnostics only, never for acceptance.
    pub fn require_same_plan(&self, approved: &Self) -> Result<()> {
        if self == approved {
            return Ok(());
        }
        let actual = ordered_plan(self)?;
        let expected = ordered_plan(approved)?;
        if let (Some(a), Some(b)) = (actual.as_object(), expected.as_object()) {
            // Prefer the differing operation over its implicit integer format.
            for field in a.keys().chain(b.keys()) {
                if field != "output_integers" && a.get(field) != b.get(field) {
                    bail!("plan differs from approved script at {field}");
                }
            }
            if a.get("output_integers") != b.get("output_integers") {
                bail!("plan differs from approved script at output_integers");
            }
        }
        bail!("plan differs from approved script")
    }

    pub fn output_integers(&self, requested: JsonIntegers) -> JsonIntegers {
        let required = match self {
            Self::Rows(rows) => rows.output_integers,
            Self::Report(plan) => plan.output_integers,
        };
        required.with_request(requested)
    }

    // Bind both the original request identity and the typed result of compilation.
    // Arguments are in name order. Hash exact integers before transport formatting.
    pub fn program_sha256(
        &self,
        source: &str,
        args: &Arguments<'_>,
        output: JsonIntegers,
    ) -> Result<String> {
        use sha2::{Digest, Sha256};
        let output = self.output_integers(output);
        let mut hash = Sha256::new();
        {
            use std::io::{BufWriter, Write};
            // Combine short JSON writes without materializing the whole program.
            let mut out = BufWriter::with_capacity(512, &mut hash);
            JsonIntegers::Numbers
                .write(&mut out, &("mica/program/v1", source, args, self, output))?;
            out.flush()?;
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    pub fn validate_program_id(digest: &str) -> Result<()> {
        ensure!(
            digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()),
            "expected 64 hexadecimal digits for program SHA-256"
        );
        Ok(())
    }

    pub fn verify_program(
        &self,
        source: &str,
        args: &Arguments<'_>,
        output: JsonIntegers,
        expected: &str,
    ) -> Result<()> {
        Self::validate_program_id(expected)?;
        ensure!(
            expected.eq_ignore_ascii_case(&self.program_sha256(source, args, output)?),
            "program SHA-256 mismatch"
        );
        Ok(())
    }

    pub(crate) fn input_filters(&self) -> Option<&Predicates> {
        match self {
            Self::Rows(rows) => Some(&rows.filters),
            Self::Report(plan) => match &plan.query {
                Query::Records(cols) => Some(&cols.filters),
                Query::Ci(_) => None,
            },
        }
    }

    pub fn into_report(self) -> Result<Plan> {
        match self {
            Self::Report(plan) => Ok(plan),
            Self::Rows(_) => bail!("jsonl.select needs run with stdin or --parts"),
        }
    }
}

/// The two kinds of top-level JSONL fields a script can use.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Int,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selected {
    // Field names never grow after parsing. Keep single-column plans inline.
    pub field: Box<str>,
    pub kind: Kind,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Selection {
    pub select: Vec<Selected>,
    #[serde(skip_serializing_if = "JsonIntegers::is_numbers")]
    pub output_integers: JsonIntegers,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub output_counted: bool,
    #[serde(flatten)]
    pub filters: Predicates,
}

impl Selection {
    fn kind(&self, name: &str) -> Option<Kind> {
        self.select
            .iter()
            .find(|item| item.field.as_ref() == name)
            .map(|item| item.kind)
    }

    fn parse(
        args: &[Arg<'_>],
        filters: Predicates,
        lookup: Lookup<'_>,
        output_integers: JsonIntegers,
        output_counted: bool,
    ) -> Result<Self> {
        ensure!(
            filters.pair_identity().is_empty(),
            "jsonl.require_pairs needs a report with same_metric(.field == value)"
        );
        let fields = Fields {
            filters: &filters,
            lookup,
        };
        let select = fields.typed(args, 1, "selected field")?;
        Ok(Self {
            select,
            output_integers,
            output_counted,
            filters: filters.indexed(None),
        })
    }
}

impl Fields<'_> {
    fn typed_column(&self, arg: Arg<'_>, position: usize, role: &str) -> Result<Selected> {
        let bad = |n| format!("line {n}, argument {position}: expected .name: text or .name: int");
        let (name, kind) = arg.split(":").with_context(|| bad(arg.line))?;
        let kind = match kind.text {
            "text" => Kind::Text,
            "int" => Kind::Int,
            _ => bail!(bad(kind.line)),
        };
        let field = self.get(name, position, role, kind)?;
        Ok(Selected {
            field: field.into_boxed_str(),
            kind,
        })
    }

    // Reuse the duplicate check to put identity fields in canonical order.
    fn identity(&self, args: &[Arg<'_>], first: usize) -> Result<Vec<Selected>> {
        let mut columns: Vec<Selected> = Vec::with_capacity(args.len());
        for (i, arg) in args.iter().enumerate() {
            let col = self.typed_column(*arg, first + i, "identity field")?;
            let Err(at) = columns.binary_search_by(|item| item.field.cmp(&col.field)) else {
                bail!("line {}: duplicate identity field .{}", arg.line, col.field);
            };
            columns.insert(at, col);
        }
        Ok(columns)
    }

    fn typed(&self, args: &[Arg<'_>], first: usize, role: &str) -> Result<Vec<Selected>> {
        let mut columns: Vec<Selected> = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let col = self.typed_column(*arg, first + i, role)?;
            ensure!(
                !columns.iter().any(|item| item.field == col.field),
                "line {}: duplicate {role} .{}",
                arg.line,
                col.field
            );
            columns.push(col);
        }
        Ok(columns)
    }
}

pub(crate) fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && matches!(name.as_bytes()[0], b'a'..=b'z' | b'A'..=b'Z' | b'_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn valid_name(name: &str) -> bool {
    identifier(name) && !matches!(name, "await" | "return" | "run" | "ci" | "llm" | "report")
}

#[cold]
fn valid_unicode_key(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control)
}

#[inline]
pub fn valid_key(name: &str) -> bool {
    if name.len() > TEXT_LIMIT {
        return false;
    }
    // After excluding control bytes the only ASCII whitespace left is
    // space. A non-ASCII byte needs the Unicode rules for the whole key.
    let mut nonblank = false;
    for b in name.bytes() {
        if !(b' '..=b'~').contains(&b) {
            return !b.is_ascii() && valid_unicode_key(name);
        }
        nonblank |= b != b' ';
    }
    nonblank
}

fn key_literal(literal: &str, line: usize) -> Result<Box<str>> {
    // Check ordinary quoted names before allocating the owned key.
    if let Some(name) = literal.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut nonblank = false;
        if name.len() <= TEXT_LIMIT
            && name.bytes().all(|b| {
                nonblank |= b != b' ';
                (b' '..=b'~').contains(&b) && !matches!(b, b'"' | b'\\')
            })
            && nonblank
        {
            return Ok(name.into());
        }
    }
    let name = text_literal(literal, line)?;
    ensure!(valid_key(&name), "line {line}: invalid group name");
    Ok(name.into_boxed_str())
}

fn text_literal(literal: &str, line: usize) -> Result<String> {
    let plain = literal.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
    let value = match plain {
        Some(s) if s.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\') => s.to_owned(),
        _ => serde_json::from_str(literal)
            .with_context(|| format!("line {line}: expected a JSON string"))?,
    };
    ensure!(
        value.len() <= TEXT_LIMIT,
        "line {line}: text exceeds {TEXT_LIMIT} bytes"
    );
    Ok(value)
}

/// A script selector that disagrees with the host's declared fields.
/// Positions start at one. The name excludes the leading dot.
#[derive(Debug, PartialEq, Eq)]
pub struct FieldError {
    pub line: usize,
    pub argument: usize,
    pub name: String,
    pub requested: Kind,
    pub declared: Option<Kind>,
}

impl std::fmt::Display for FieldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = |k| match k {
            Kind::Int => "int",
            Kind::Text => "text",
        };
        write!(f, "line {}, argument {}: ", self.line, self.argument)?;
        match self.declared {
            None => write!(f, "unknown field .{}", self.name),
            Some(actual) => write!(
                f,
                ".{} is {}, used as {}",
                self.name,
                kind(actual),
                kind(self.requested)
            ),
        }
    }
}

impl std::error::Error for FieldError {}

// A host lookup is used only while parsing. It never becomes part of a plan.
pub(super) type Lookup<'a> = Option<&'a dyn Fn(&str) -> Option<Kind>>;

struct Fields<'a> {
    filters: &'a Predicates,
    lookup: Lookup<'a>,
}

impl Fields<'_> {
    fn get(&self, arg: Arg<'_>, position: usize, role: &str, kind: Kind) -> Result<String> {
        let Arg { text, line } = arg;
        if let Some(name) = text.strip_prefix('.').filter(|s| identifier(s)) {
            if let Some(lookup) = self.lookup {
                let declared = lookup(name);
                if declared != Some(kind) {
                    return Err(FieldError {
                        line,
                        argument: position,
                        name: name.to_owned(),
                        requested: kind,
                        declared,
                    }
                    .into());
                }
            }
            let fields = self.filters.required_fields();
            let required = fields
                .binary_search_by(|c| c.name.as_str().cmp(name))
                .ok()
                .map(|i| &fields[i]);
            ensure!(
                self.filters.required_selection().is_none() || required.is_some(),
                "line {line}, argument {position}: .{name} is outside jsonl.require_selection"
            );
            let conflict = self.filters.row.kind(name).is_some_and(|k| k != kind)
                || required.is_some_and(|c| c.kind != kind);
            ensure!(
                !conflict,
                "line {line}, argument {position}: .{name} cannot be both text and integer"
            );
            return Ok(name.to_owned());
        }
        // Only suggest inserting a dot if that single edit makes a valid selector.
        if identifier(text) {
            bail!("line {line}, argument {position} ({role}) needs a leading dot");
        }
        bail!(
            "line {line}, argument {position} ({role}) must be .name (1-40 ASCII letters, digits or underscores, no leading digit)"
        )
    }

    fn totals(&self, args: Arg<'_>, position: usize, group: &GroupColumns) -> Result<TotalColumns> {
        let (sum, count) = args
            .split(",")
            .filter(|(_, b)| !b.text.contains(','))
            .with_context(|| {
                format!(
                    "line {}, argument {position}: expected totals(.sum, .count)",
                    args.line
                )
            })?;
        let column = |arg: Arg<'_>, role| -> Result<Box<str>> {
            let name = self.get(arg, position, role, Kind::Int)?;
            ensure!(
                group.kind(&name) != Some(Kind::Text),
                "line {}, argument {position}: .{name} cannot be both text and integer",
                arg.line
            );
            Ok(name.into_boxed_str())
        };
        let fields = TotalColumns {
            sum: column(sum, "partial sum")?,
            count: column(count, "partial count")?,
            from_partials: None,
            producer: None,
        };
        ensure!(
            fields.sum != fields.count,
            "line {}, argument {position}: totals needs distinct sum and count fields",
            count.line
        );
        Ok(fields)
    }

    fn group_columns(&self, raw: Arg<'_>, position: usize) -> Result<GroupColumns> {
        let column = |s: Arg<'_>| {
            if s.text.contains(':') {
                return self.typed_column(s, position, "group key");
            }
            let field = self.get(s, position, "group key", Kind::Text)?;
            Ok(Selected {
                field: field.into_boxed_str(),
                kind: Kind::Text,
            })
        };
        let Some(list) = raw.inside("[", ']') else {
            return Ok(GroupColumns::Single(column(raw)?));
        };
        let n = raw.line;
        let columns = list.fields().map(column).collect::<Result<Vec<_>>>()?;
        ensure!(
            columns.len() > 1,
            "line {n}, argument {position}: use .name for a single grouping field"
        );
        let group = GroupColumns::indexed(columns);
        for pair in group.by_name().windows(2) {
            let name = &group.columns()[pair[0]].field;
            if name == &group.columns()[pair[1]].field {
                let later = pair[0].max(pair[1]);
                let n = list.fields().nth(later).map_or(n, |arg| arg.line);
                bail!("line {n}, argument {position}: duplicate grouping field .{name}");
            }
        }
        Ok(group)
    }

    // A selector is fixed at compile time. Parameter contents are always
    // data, even if a bound string looks like a field or an operator.
    fn group_test(
        &self,
        raw: Arg<'_>,
        position: usize,
        group: &GroupColumns,
        sum: Option<&str>,
        params: &mut Parameters,
    ) -> Result<Box<CountIf>> {
        let (prefix, role, expected) = if sum.is_some() {
            (
                "count_if(",
                "count condition",
                "count_if(.field > .limit), >= or == with integers, or == with text",
            )
        } else {
            (
                "indicator(",
                "indicator condition",
                "indicator(.field > .limit), >= or == with integers, or == with text",
            )
        };
        let expr = raw.inside(prefix, ')').with_context(|| {
            format!(
                "line {}, argument {position}: expected {expected}",
                raw.line
            )
        })?;
        let test = self.comparison(expr, position, role, expected, params, |op, _| {
            Slot::GroupTest(op.kind())
        })?;
        let conflict = match &test {
            CountIf::CompareInt(c) => [&c.field, &c.other]
                .into_iter()
                .find(|name| group.kind(name) == Some(Kind::Text)),
            CountIf::AtLeast(c) | CountIf::Above(c) | CountIf::EqualsInt(c)
                if group.kind(&c.field) == Some(Kind::Text) =>
            {
                Some(&c.field)
            }
            CountIf::Equals(c)
                if Some(c.field.as_str()) == sum || group.kind(&c.field) == Some(Kind::Int) =>
            {
                Some(&c.field)
            }
            _ => None,
        };
        if let Some(field) = conflict {
            bail!(
                "line {}, argument {position}: .{field} cannot be both text and integer",
                expr.line
            );
        }
        Ok(Box::new(test))
    }

    fn comparison(
        &self,
        expr: Arg<'_>,
        position: usize,
        role: &str,
        expected: &str,
        params: &mut Parameters,
        slot: impl FnOnce(Comparison, &str) -> Slot,
    ) -> Result<CountIf> {
        let invalid = || {
            format!(
                "line {}, argument {position}: expected {expected}",
                expr.line
            )
        };
        let op = match expr.text.find(['>', '=']).map(|i| &expr.text[i..]) {
            Some(rhs) if rhs.starts_with(">=") => ">=",
            Some(rhs) if rhs.starts_with('>') => ">",
            Some(rhs) if rhs.starts_with("==") => "==",
            _ => bail!(invalid()),
        };
        let (name, value) = expr.split(op).with_context(invalid)?;
        let test = match op {
            ">=" => Comparison::AtLeast,
            ">" => Comparison::Above,
            _ => Comparison::equality(value.text),
        };
        let field = self.get(name, position, role, test.kind())?;
        self.test_value(test, field, value, position, params, slot)
    }

    fn test_value(
        &self,
        test: Comparison,
        field: String,
        value: Arg<'_>,
        position: usize,
        params: &mut Parameters,
        slot: impl FnOnce(Comparison, &str) -> Slot,
    ) -> Result<CountIf> {
        let n = value.line;
        if value.text.starts_with('.') {
            let other = self.get(value, position, "right operand", Kind::Int)?;
            ensure!(
                other != field,
                "line {n}, argument {position}: cannot compare .{field} with itself"
            );
            let op = match test {
                Comparison::AtLeast => ColumnOp::AtLeast,
                Comparison::Above => ColumnOp::Above,
                Comparison::EqualsInt => ColumnOp::Equals,
                Comparison::Equals => unreachable!("column comparisons require integers"),
            };
            return Ok(CountIf::CompareInt(ColumnTest { field, op, other }));
        }
        let raw = params.operand(value.text, n, position, || slot(test, &field))?;
        test.parse(field, raw, n, position)
    }
}

fn merged_limit(value: &str, n: usize, position: usize) -> Result<u16> {
    value.parse::<u16>().ok().filter(|m| usize::from(*m) <= GROUP_LIMIT).with_context(|| {
        format!("line {n}, argument {position}: merged(max_groups) needs a total limit from 0 to {GROUP_LIMIT}")
    })
}

fn top_k(k: &str, n: usize, position: usize) -> Result<usize> {
    k.parse::<usize>()
        .ok()
        .filter(|k| (1..=MAX_TOP_K).contains(k))
        .with_context(|| {
            format!(
                "line {n}, argument {position} (limit) must be an integer from 1 to {MAX_TOP_K}"
            )
        })
}

fn exact_integer(value: &str, n: usize, position: usize) -> Result<i64> {
    value.parse().ok().with_context(|| {
        format!("line {n}, argument {position} (integer equality) must be a signed 64-bit integer")
    })
}

fn lower_bound(value: &str, n: usize, position: usize) -> Result<i64> {
    value.parse().ok().with_context(|| {
        format!("line {n}, argument {position} (lower bound) must be a signed 64-bit integer")
    })
}

fn upper_bound(value: &str, n: usize, position: usize) -> Result<i64> {
    value.parse().ok().with_context(|| {
        format!("line {n}, argument {position} (upper bound) must be a signed 64-bit integer")
    })
}

fn milliseconds(value: &str, line: usize) -> Result<NonZeroU32> {
    value.parse().with_context(|| {
        format!(
            "line {line}: ci.at_least_ms needs an integer from 1 to {}",
            u32::MAX
        )
    })
}

impl RowRequirement {
    fn excludes(&self, field: &str, wanted: &str) -> bool {
        self.equals
            .iter()
            .any(|c| c.field == field && c.value != wanted)
    }
}

impl Columns {
    fn compares_union(&self) -> bool {
        matches!(&self.aggregate, Aggregate::Group { measures, .. }
            if matches!(measures.rank_by(), GroupOrder::ChangesOverUnion(_)))
    }

    // A position refers to a single delivered array, including all cutoff
    // peers. The host selects entries, never reconstructed grouping keys.
    fn review(&mut self, args: &[Arg<'_>], line: usize) -> Result<()> {
        if args.is_empty() {
            return Ok(());
        }
        ensure!(
            matches!(args, [mode] if mode.text == r#""positions""#),
            "line {line}: use await llm.analyze() on the current summary or specify \"positions\""
        );
        if let Aggregate::Group { measures, .. } = &self.aggregate {
            ensure!(
                measures.rank_by().change_field().is_none(),
                "line {line}: positions need one top list, changes returns increases and decreases"
            );
            ensure!(
                measures.rank_by() != GroupOrder::Separate,
                "line {line}: positions need one top list, use merged(max_groups) for two rankings"
            );
        }
        self.reply = if self.bounds().require_selected.is_empty() {
            ReplyMode::Positions
        } else {
            // Readers that know only positions must not skip the new checks.
            ReplyMode::BoundedPositions
        };
        Ok(())
    }

    // For a single count or sum with at most four conditions, only
    // those values and an optional named key can contain arbitrary text.
    // Allow worst-case JSON escapes and another 2 KiB for at most ten
    // 40-byte identifiers, numeric bounds, field names and punctuation.
    fn check_criteria(&self, integers: JsonIntegers, limit: GroupLimit) -> Result<()> {
        const { assert!(5 * TEXT_LIMIT * 6 + 2048 <= MAX_SUMMARY) }
        if self.filters.required.is_none()
            && self.comparison.is_none()
            && self.per_group.is_empty()
            && matches!(
                self.aggregate,
                Aggregate::Count {
                    count_by: GroupColumns::Single(_),
                    ..
                } | Aggregate::Sum {
                    sum_by: GroupColumns::Single(_),
                    ..
                }
            )
            && self.filters.row.0.as_ref().is_none_or(|row| {
                row.equals.len()
                    + row.at_least.len()
                    + row.above.len()
                    + row.equals_int.len()
                    + row.compare_int.len()
                    <= 4
            })
        {
            return Ok(());
        }
        crate::stream::check_bound_criteria(self, integers, limit)
    }

    pub(super) fn named_key(&self) -> Option<(&str, &str)> {
        let wanted = self.aggregate.single_filter()?.only_key.as_deref()?;
        let GroupColumns::Single(column) = self.aggregate.fields().0 else {
            unreachable!("only count_value and sum_value set only_key")
        };
        Some((&column.field, wanted))
    }

    fn conflicting_key(&self) -> Option<&str> {
        let (name, wanted) = self.named_key()?;
        self.filters.row.excludes(name, wanted).then_some(name)
    }

    // Zero counted rows can still have a nonzero sum. A share of counts,
    // however, always needs at least one counted row across the input.
    fn conflicting_count(&self, params: Option<&Parameters>) -> Option<(&str, &'static str)> {
        let Aggregate::Group {
            measures:
                Measures::Column {
                    count_if: Some(test),
                    ..
                },
            min_count,
            ..
        } = &self.aggregate
        else {
            return None;
        };
        if min_count.is_none_or(|min| min.matches(0))
            && !self.bounds().has_count_share()
            && !self.bounds().needs_hits(GroupField::Count)
        {
            return None;
        }
        self.excluded_on(&self.filters.row, test, params)
    }

    fn excluded_on<'a>(
        &self,
        row: &RowRequirement,
        test: &'a CountIf,
        params: Option<&Parameters>,
    ) -> Option<(&'a str, &'static str)> {
        let name = test.field();
        let known = || !params.is_some_and(Parameters::dynamic_rows);
        let reason = match test {
            CountIf::Equals(c) => row.excludes(name, &c.value).then_some("jsonl.equals"),
            CountIf::Above(c) if c.value == i64::MAX => Some("signed 64-bit maximum"),
            CountIf::CompareInt(_) => self.filters.excluded_measure(known().then_some(row), None),
            _ => {
                let hit = test.hit_bounds()?;
                if let Some(op) = row.excludes_hit(name, hit) {
                    return Some((name, op));
                }
                if let Some(range) = self
                    .filters
                    .required_ranges()
                    .iter()
                    .find(|r| r.field == name)
                {
                    let bounds = range.bounds.constants();
                    if hit.min > bounds.max || hit.max < bounds.min {
                        return Some((name, "jsonl.require_range"));
                    }
                }
                // A bound on another column can make the test impossible.
                // Do not use scalar placeholders as proof.
                if !known() {
                    return None;
                }
                self.filters.excluded_measure(Some(row), Some((name, hit)))
            }
        }?;
        Some((name, reason))
    }

    fn validate_share(bound: GroupBound<MeanBound>, field: Option<&str>) -> Result<()> {
        let (hits, rows) = bound.value().parts();
        if !(0..=i64::from(rows)).contains(&hits) {
            const RANGE: &str = "indicator .mean must be between 0 and 1";
            if matches!(bound.value(), MeanBound::Integer(2..=100)) {
                if let Some(name) = field {
                    bail!("{RANGE}. For a percentage use per_group(ratio(.{name}, 100))");
                }
                bail!("{RANGE}. For {hits}%, write ratio({hits}, 100) in the script");
            }
            bail!("{RANGE}. In ratio(hits, total), require 0 <= hits <= total");
        }
        ensure!(bound.matches_mean(1, 1), "indicator .mean cannot exceed 1");
        Ok(())
    }

    // The same bounds apply before and after combining indicator reports.
    fn check_share(&self, params: Option<&Parameters>) -> Result<()> {
        let Aggregate::Group { min_mean, .. } = &self.aggregate else {
            return Ok(());
        };
        let fixed = |target| !params.is_some_and(|p| p.dynamic_bound(target));
        if let Some(bound) = min_mean.filter(|_| fixed(BoundTarget::Mean)) {
            Self::validate_share(bound, None)?;
        }
        for (scope, ranges) in [
            (ListScope::Top, &self.bounds().require_top),
            (ListScope::Selected, &self.bounds().require_selected),
        ] {
            for (at, range) in ranges.iter().enumerate() {
                if let TopRange::Mean(b) = range {
                    let index = ListIndex { scope, at };
                    if fixed(BoundTarget::ListMeanMin(index)) {
                        Self::validate_share(GroupBound::AtLeast(b.min), None)?;
                    }
                    if fixed(BoundTarget::ListMeanMax(index)) {
                        Self::validate_share(GroupBound::AtLeast(b.max), None)?;
                    }
                }
            }
        }
        if let Some(max) = self
            .bounds()
            .max_mean
            .filter(|_| fixed(BoundTarget::MaxMean))
        {
            Self::validate_share(GroupBound::AtLeast(max.value()), None)?;
            ensure!(max.matches_mean(0, 1), "indicator .mean cannot be below 0");
        }
        if let Some(max) = self.bounds().max_sum {
            ensure!(
                params.is_some_and(|p| p.dynamic_upper(GroupField::Sum)) || max.matches(0),
                "indicator .sum cannot be below 0"
            );
        }
        Ok(())
    }

    // A ratio of hits to matched rows is in [0, 1]. A regular mean cannot
    // exceed i64::MAX. Recheck after binding both operands of the ratio.
    fn check_measures(&self, params: Option<&Parameters>) -> Result<()> {
        if self.bounds().has_maxima() {
            self.check_maxima(params)?;
        }
        if let Some((name, op)) = self.conflicting_count(params) {
            ensure!(
                params.is_some_and(|p| p.dynamic_test(name, GroupField::Count)),
                ".count cannot be positive: {op} and count_if disagree on .{name}"
            );
        }
        let Aggregate::Group {
            measures,
            min_mean,
            min_sum,
            ..
        } = &self.aggregate
        else {
            return Ok(());
        };
        let dynamic = params.is_some_and(|p| p.dynamic_bound(BoundTarget::Mean));
        let Measures::Indicator { indicator, .. } = measures else {
            ensure!(
                dynamic || min_mean.is_none_or(|bound| bound.matches_mean(i64::MAX, 1)),
                ".mean cannot exceed the signed 64-bit maximum"
            );
            return Ok(());
        };
        self.check_share(params)?;
        let positive_sum = min_sum.is_some_and(|s| !s.matches(0))
            || self.bounds().has_sum_share()
            || self.bounds().needs_hits(GroupField::Sum);
        let positive_mean = min_mean.is_some_and(|m| !m.matches_mean(0, 1))
            || self
                .bounds()
                .require_top
                .iter()
                .chain(&self.bounds().require_selected)
                .any(|range| matches!(range, TopRange::Mean(b) if b.min.parts().0 > 0));
        if positive_sum || positive_mean {
            if let Some((name, op)) = self.excluded_on(&self.filters.row, indicator, params) {
                for (field, required) in [
                    (GroupField::Sum, positive_sum),
                    (GroupField::Mean, positive_mean),
                ] {
                    ensure!(
                        !required || params.is_some_and(|p| p.dynamic_test(name, field)),
                        "indicator cannot be positive: {op} and indicator disagree on .{name}"
                    );
                }
            }
        }
        Ok(())
    }

    fn integer_minimum(&mut self, field: GroupField) -> &mut Option<GroupBound<i64>> {
        match &mut self.aggregate {
            Aggregate::Group {
                min_count, min_sum, ..
            } => match field {
                GroupField::Count => min_count,
                GroupField::Sum => min_sum,
                GroupField::Mean | GroupField::Max => unreachable!("not a count or sum"),
            },
            Aggregate::Max { min_peak, .. } => min_peak,
            Aggregate::Count { filter, .. } | Aggregate::Sum { filter, .. } => {
                &mut filter.min_total
            }
        }
    }

    // The left operand is a computed measure. A prior in this input
    // reuses an exact row filter, with a different value.
    fn filter_groups(
        &mut self,
        op: &str,
        args: &[Arg<'_>],
        n: usize,
        first: usize,
        lookup: Lookup<'_>,
        params: &mut Parameters,
    ) -> Result<()> {
        // These checks cannot filter out a departing key, even for a union.
        if op == "jsonl.require_group_keys" {
            let (scope, digest, position) = match args {
                [digest] => (KeyScope::All, *digest, first),
                [side, digest] => {
                    let scope = match side.text {
                        ".increases" => KeyScope::Increases,
                        ".decreases" => KeyScope::Decreases,
                        _ => bail!("line {}, argument {first}: expected .increases or .decreases", side.line),
                    };
                    ensure!(
                        matches!(self.rank_source, Some(RankSource::Changes)),
                        "line {}, argument {first}: {} requires changes(...)",
                        side.line, side.text
                    );
                    (scope, *digest, first + 1)
                }
                _ => bail!("line {n}: jsonl.require_group_keys needs one SHA-256, optionally preceded by .increases or .decreases"),
            };
            let pin = scope.slot(self.comparison.get_or_insert_default());
            ensure!(
                pin.is_none(),
                "line {n}: duplicate jsonl.require_group_keys for the same list"
            );
            *pin = Some(DigestTarget::GroupKeys(scope).operand(digest, position, params)?);
            return Ok(());
        }
        if let ("jsonl.require_range", [col, min, max]) = (op, args) {
            if col.text == ".groups" {
                ensure!(
                    self.bounds().require_groups.is_none(),
                    "line {n}: duplicate jsonl.require_range on .groups"
                );
                let bounds = RangeTarget::Groups
                    .parse("groups", [*min, *max], first + 1, None, false, params)?
                    .constants();
                self.check_group_limits(bounds)
                    .with_context(|| format!("line {n}"))?;
                self.comparison.get_or_insert_default().require_groups = Some(bounds);
                return Ok(());
            }
        }
        // A current-only predicate could silently drop all departing groups.
        // Union totals account for every key after the shared row filters.
        ensure!(
            !self.compares_union(),
            "line {n}: union includes all matching groups, filter rows before jsonl.group_by"
        );
        // A range over the delivered list applies after all group filters
        // and tie decisions. Do not silently move a later filter before it.
        if let ("jsonl.require_range", [col, min, max]) = (op, args) {
            let share = col.inside("share(", ')');
            let list = share.unwrap_or(*col);
            for (prefix, scope) in [("top(", ListScope::Top), ("selected(", ListScope::Selected)] {
                if let Some(field) = list.inside(prefix, ')') {
                    return self.require_list_range(
                        scope,
                        field,
                        share.is_some(),
                        [*min, *max],
                        first,
                        params,
                    );
                }
            }
        }
        ensure!(
            self.bounds().require_groups.is_none()
                && self.bounds().group_keys_sha256.is_none()
                && self.bounds().change_keys_sha256.is_none()
                && self.bounds().require_top.is_empty()
                && self.bounds().require_selected.is_empty(),
            "line {n}: group filters must precede jsonl.require_range or jsonl.require_group_keys on the final ranking"
        );
        if op == "jsonl.require_range" {
            let [col, min, max] = args else {
                bail!(
                    "line {n}: expected .groups, a group sum or list measure and two bounds after grouping"
                );
            };
            ensure!(
                col.text == ".sum" && matches!(self.aggregate, Aggregate::Sum { .. } | Aggregate::Group { .. }),
                "line {}, argument {first}: check .groups before the cutoff, .sum on every group, or use top(...) or selected(...) for a count, sum, share or combined mean", col.line
            );
            ensure!(
                self.require_sum.is_none(),
                "line {n}: duplicate jsonl.require_range on group sums"
            );
            let filtered = match &self.aggregate {
                Aggregate::Group {
                    min_count,
                    min_sum,
                    min_mean,
                    ..
                } => min_count.is_some() || min_sum.is_some() || min_mean.is_some(),
                Aggregate::Sum { filter, .. } => filter.min_total.is_some(),
                Aggregate::Count { .. } | Aggregate::Max { .. } => unreachable!(),
            };
            ensure!(
                !filtered && self.per_group.is_empty() && self.comparison.is_none(),
                "line {n}: jsonl.require_range must precede group filters"
            );
            let bounds =
                RangeTarget::Sum.parse("sum", [*min, *max], first + 1, None, false, params)?;
            self.require_sum = Some(Box::new(bounds.constants()));
            return Ok(());
        }
        let order = match &self.aggregate {
            Aggregate::Group { measures, .. } => Some(measures.rank_by()),
            _ => None,
        };
        let expected = match self.aggregate {
            Aggregate::Count { .. } => ".count",
            Aggregate::Sum { .. } => ".sum",
            Aggregate::Max { .. } => ".max",
            Aggregate::Group { .. } if matches!(order, Some(GroupOrder::GrowthRate(_))) => {
                ".count, .sum, .mean, .excess or .growth_rate"
            }
            Aggregate::Group { .. } if matches!(order, Some(GroupOrder::Excess(_))) => {
                ".count, .sum, .mean or .excess"
            }
            Aggregate::Group { .. } if matches!(order, Some(GroupOrder::Headroom(_))) => {
                ".count, .sum, .mean or .headroom"
            }
            Aggregate::Group { .. } => ".count, .sum or .mean",
        };
        let upper = matches!(op, "jsonl.at_most" | "jsonl.below");
        let [col, value] = args else {
            if upper {
                bail!("line {n}: {op} needs a computed measure and an upper bound");
            }
            bail!("line {n}: expected {expected} and a lower bound after grouping");
        };
        let n = col.line;
        if let Some(arg) = col.inside("share(", ')') {
            ensure!(
                self.named_key().is_none(),
                "line {n}: share needs all matching keys, use count_by or sum_by"
            );
            let bounds = self.comparison.get_or_insert_default();
            let (low, high, min, max) = match (arg.text, &self.aggregate) {
                (".count", Aggregate::Count { .. } | Aggregate::Group { .. }) => (
                    BoundTarget::CountShare,
                    BoundTarget::MaxCountShare,
                    &mut bounds.min_count_share,
                    &mut bounds.max_count_share,
                ),
                (".sum", Aggregate::Sum { .. } | Aggregate::Group { .. }) => (
                    BoundTarget::SumShare,
                    BoundTarget::MaxSumShare,
                    &mut bounds.min_sum_share,
                    &mut bounds.max_sum_share,
                ),
                _ => bail!("line {n}, argument {first}: share needs a computed .count or .sum"),
            };
            if upper {
                ensure!(
                    max.is_none(),
                    "line {n}: duplicate group upper bound for {}",
                    high.name()
                );
                let bound = MeanBound::parse(*value, first + 1, high, params)?;
                *max = Some(GroupUpperBound::new(op == "jsonl.below", bound));
            } else {
                ensure!(
                    min.is_none(),
                    "line {n}: duplicate group lower bound for {}",
                    low.name()
                );
                let bound = MeanBound::parse(*value, first + 1, low, params)?;
                *min = Some(GroupBound::new(op == "jsonl.above", bound));
            }
            self.check_share_bounds(Some(params))
                .map_err(|e| anyhow::anyhow!("line {}, argument {}: {e}", value.line, first + 1))?;
            return self
                .check_measures(Some(params))
                .map_err(|e| anyhow::anyhow!("line {n}: {e}"));
        }
        let computed = if col.text == ".max" && matches!(self.aggregate, Aggregate::Max { .. }) {
            Some(GroupField::Max)
        } else {
            GroupField::parse(col.text)
        };
        ensure!(
            !upper || computed.is_some(),
            "line {n}, argument {first}: {op} needs a computed .count, .sum, .mean, .max or share"
        );
        if col.text == ".prior_count" {
            ensure!(
                self.bounds().min_prior_count.is_none(),
                "line {n}: duplicate group lower bound for .prior_count"
            );
            let strict = op == "jsonl.above";
            let raw = params.operand(value.text, value.line, first + 1, || {
                Slot::PriorCount(strict)
            })?;
            self.set_prior_count(strict, raw, value.line, first + 1)?;
            params.prior_count_at = Some((n, first));
            return Ok(());
        }
        if matches!(col.text, ".excess" | ".headroom" | ".growth_rate") {
            let bounds = self.comparison.get_or_insert_default();
            let (target, slot, units) = match (col.text, order) {
                (".growth_rate", Some(GroupOrder::GrowthRate(_))) => (BoundTarget::GrowthRate, &mut bounds.min_growth_rate, None),
                (".growth_rate", _) => bail!("line {n}, argument {first}: .growth_rate needs growth_rate(.count), growth_rate(.sum) or growth_rate(.mean) ranking"),
                (".headroom", Some(GroupOrder::Headroom(field))) => (BoundTarget::Headroom, &mut bounds.min_headroom, Some(field)),
                (".headroom", _) => bail!("line {n}, argument {first}: .headroom needs headroom(measure) ranking"),
                (".excess", Some(GroupOrder::Excess(field) | GroupOrder::GrowthRate(field))) => (BoundTarget::Excess, &mut bounds.min_excess, Some(field)),
                _ => bail!("line {n}, argument {first}: .excess needs excess(measure) or growth_rate(measure) ranking"),
            };
            if let Some(field) = units {
                ensure!(
                    field == GroupField::Mean || !value.text.starts_with("ratio("),
                    "line {}, argument {}: {} for {} needs an integer in the original units",
                    value.line,
                    first + 1,
                    col.text,
                    field.name()
                );
            }
            ensure!(
                slot.is_none(),
                "line {n}: duplicate group lower bound for {}",
                col.text
            );
            let minimum = MeanBound::parse(*value, first + 1, target, params)?;
            *slot = Some(GroupBound::new(op == "jsonl.above", minimum));
            return Ok(());
        }
        let field = match (&self.aggregate, computed) {
            (Aggregate::Count { .. }, Some(GroupField::Count)) => GroupField::Count,
            (Aggregate::Sum { .. }, Some(GroupField::Sum)) => GroupField::Sum,
            (Aggregate::Max { .. }, Some(GroupField::Max)) => GroupField::Max,
            (_, Some(GroupField::Mean)) if self.aggregate.count_if().is_some() => {
                bail!("line {n}, argument {first}: {MEAN_WITH_COUNT_IF}")
            }
            (Aggregate::Group { .. }, Some(field)) => field,
            _ => bail!("line {n}, argument {first}: expected {expected} after grouping"),
        };
        let position = first + 1;
        // A single reference per measure keeps the meaning of thresholds
        // unambiguous, independent of any common floor or ceiling.
        if let Some(threshold) =
            self.group_threshold(field, op, *value, position, lookup, params)?
        {
            ensure!(
                !self.per_group.iter().any(|t| t.measure == field),
                "line {n}: duplicate group reference for {}: use only one per_group or same_metric comparison",
                col.text
            );
            self.per_group.push(threshold);
            return Ok(());
        }
        if upper {
            self.set_maximum(field, op == "jsonl.below", *value, position, params)?;
            return self
                .check_measures(Some(params))
                .map_err(|e| anyhow::anyhow!("line {}, argument {position}: {e}", value.line));
        }
        let strict = op == "jsonl.above";
        let fixed = match (field, &self.aggregate) {
            (GroupField::Mean, Aggregate::Group { min_mean, .. }) => min_mean.is_some(),
            _ => self.integer_minimum(field).is_some(),
        };
        ensure!(
            !fixed,
            "line {n}: duplicate group lower bound for {}: use only one fixed minimum",
            col.text
        );
        if value.text.strip_prefix('.').is_some_and(identifier) {
            bail!("line {}, argument {position}: a group threshold needs a fixed value or per_group({}) for one value per group", value.line, value.text);
        }
        if let (GroupField::Mean, Aggregate::Group { min_mean, .. }) = (field, &mut self.aggregate)
        {
            *min_mean = Some(GroupBound::new(
                strict,
                MeanBound::parse(*value, position, BoundTarget::Mean, params)?,
            ));
        } else {
            let n = value.line;
            let raw = params.operand(value.text, n, position, || Slot::Total { field, strict })?;
            self.set_minimum(field, strict, raw, n, position, Some(params))?;
        }
        self.check_measures(Some(params))
            .map_err(|e| anyhow::anyhow!("line {}, argument {position}: {e}", value.line))
    }

    fn validate_integer_minimum(&self, field: GroupField, minimum: GroupBound<i64>) -> Result<()> {
        if field == GroupField::Count && self.aggregate.partial_count().is_some() {
            ensure!(
                minimum.matches(i64::from(u32::MAX)),
                "combined .count cannot exceed {}",
                u32::MAX
            );
        } else if field == GroupField::Count {
            ensure!(
                minimum.matches(i64::from(MAX_ROWS)),
                ".count cannot exceed {MAX_ROWS} input rows"
            );
        } else if matches!(
            self.aggregate,
            Aggregate::Group {
                measures: Measures::Indicator { .. },
                ..
            }
        ) {
            ensure!(
                minimum.matches(i64::from(MAX_ROWS)),
                "indicator .sum cannot exceed {MAX_ROWS} input rows"
            );
        } else {
            ensure!(
                minimum.matches(i64::MAX),
                "{} cannot exceed the signed 64-bit maximum",
                field.name()
            );
        }
        Ok(())
    }

    fn set_minimum(
        &mut self,
        field: GroupField,
        strict: bool,
        value: &str,
        n: usize,
        position: usize,
        params: Option<&Parameters>,
    ) -> Result<()> {
        let minimum = GroupBound::new(strict, lower_bound(value, n, position)?);
        let at = |e| anyhow::anyhow!("line {n}, argument {position}: {e}");
        self.validate_integer_minimum(field, minimum).map_err(at)?;
        // Only a common minimum has to be reachable for some group. A
        // per-group threshold can intentionally exclude a particular key.
        if !minimum.matches(1) && !params.is_some_and(|p| p.dynamic_minimum(field)) {
            match (field, &self.aggregate) {
                (GroupField::Count, a) if a.partial_count().is_none() => {
                    self.check_repetition(".count", minimum, a.count_if())
                }
                (
                    GroupField::Sum,
                    Aggregate::Group {
                        measures: Measures::Indicator { indicator, .. },
                        ..
                    },
                ) => self.check_repetition("indicator .sum", minimum, Some(indicator)),
                _ => Ok(()),
            }
            .map_err(at)?;
        }
        *self.integer_minimum(field) = Some(minimum);
        Ok(())
    }
}

impl Predicates {
    pub fn identity(&self) -> &[Selected] {
        self.required.as_ref().map_or(&[], |r| &r.require_unique)
    }

    pub(crate) fn inventory_sha256(&self) -> Option<&crate::InputSha256> {
        self.required.as_ref()?.inventory_sha256.as_ref()
    }

    pub(crate) fn pair_identity(&self) -> &[Selected] {
        self.required.as_ref().map_or(&[], |r| &r.require_pairs)
    }

    pub(crate) fn has_requirements(&self) -> bool {
        self.required.is_some()
    }

    pub(crate) fn pair_before_filter(&self) -> bool {
        self.required.as_ref().is_some_and(|r| r.pair_before_filter)
    }

    pub(super) fn required_fields(&self) -> &[RequiredField] {
        self.required.as_ref().map_or(&[], |r| &r.layout.fields)
    }

    pub fn required_selection(&self) -> Option<&RequiredSelection> {
        self.required.as_ref()?.require_selection.as_deref()
    }

    pub fn required_rows(&self) -> &[RowRequirement] {
        self.required.as_ref().map_or(&[], |r| &r.require_rows)
    }

    pub fn required_ranges(&self) -> &[InputRange] {
        self.required.as_ref().map_or(&[], |r| &r.require_ranges)
    }

    fn read(args: &[Arg<'_>], n: usize, position: usize) -> Result<Self> {
        let (input_integers, input_counted) = row_format(args, n, position)?;
        Ok(Self {
            input_integers,
            input_counted,
            ..Self::default()
        })
    }

    // Both forms supply just the operands after the stream. Count positions in the source.
    fn step(
        &mut self,
        op: &str,
        args: &[Arg<'_>],
        n: usize,
        first: usize,
        lookup: Lookup<'_>,
        params: &mut Parameters,
    ) -> Result<Option<(Columns, GroupLimit)>> {
        ensure!(
            !matches!(
                op,
                "jsonl.at_most" | "jsonl.below" | "jsonl.require_group_keys"
            ),
            "line {n}: {op} needs a completed group, apply it after aggregation"
        );
        let fields = Fields {
            filters: self,
            lookup,
        };
        let second = first + 1;
        let key = |col: &Arg<'_>| -> Result<GroupColumns> {
            let key = fields.group_columns(*col, first)?;
            if matches!(op, "jsonl.count_value" | "jsonl.sum_value") {
                ensure!(
                    matches!(&key, GroupColumns::Single(c) if c.kind == Kind::Text),
                    "line {}, argument {first}: {op} needs one text key, use jsonl.equals before grouping for an integer or composite key", col.line
                );
            }
            Ok(key)
        };
        let mut changes = None;
        let (mut aggregate, last, position) = match (op, args) {
            ("jsonl.require_selection", [digest, columns @ ..]) if !columns.is_empty() => {
                ensure!(
                    self.required.is_none() && self.row.is_empty(),
                    "line {n}: jsonl.require_selection must come first after any jsonl.read"
                );
                let layout = fields.typed(columns, second, "selection field")?;
                let sha256 = DigestTarget::Selection.operand(*digest, first, params)?;
                let required: &mut InputRequirements = self.required.get_or_insert_default();
                for (i, col) in layout.iter().enumerate() {
                    required.field(&col.field, col.kind).selection = Some(i);
                }
                required.require_selection = Some(Box::new(RequiredSelection {
                    sha256,
                    fields: layout,
                }));
                return Ok(None);
            }
            ("jsonl.require_selection", _) => bail!("line {n}: jsonl.require_selection needs a SHA-256 and the selected fields in order"),
            ("jsonl.require_range", [col, min, max, mode @ ..]) if mode.len() <= 1 => {
                ensure!(
                    self.row.is_empty(),
                    "line {n}: jsonl.require_range must precede row filters"
                );
                let complete = !mode.is_empty();
                if let [arg] = mode {
                    ensure!(
                        arg.text == r#""complete""#,
                        "line {}, argument {}: expected \"complete\"",
                        arg.line,
                        first + 3
                    );
                }
                let field = fields.get(*col, first, "range field", Kind::Int)?;
                let index = self.required_ranges().len();
                let bounds = RangeTarget::Input(index).parse(
                    &field,
                    [*min, *max],
                    second,
                    Some(&fields),
                    complete,
                    params,
                )?;
                let range = InputRange {
                    field,
                    bounds,
                    complete,
                };
                if let Some(required) = &mut self.required {
                    let required: &mut InputRequirements = required;
                    Arc::make_mut(&mut required.layout).register_range(&range, index, n)?;
                    required.require_ranges.push(range);
                } else {
                    let mut layout = RequiredLayout::default();
                    layout.register_range(&range, index, n)?;
                    let input = InputRequirements::new(layout, vec![range]);
                    self.required = Some(Requirements(Arc::new(input)));
                }
                return Ok(None);
            }
            ("jsonl.require_range", _) => {
                bail!("line {n}: expected a field and two integer bounds")
            }
            ("jsonl.require_row", [_, ..]) => {
                ensure!(
                    self.row.is_empty(),
                    "line {n}: jsonl.require_row must precede row filters"
                );
                let mut row = RowRequirement::default();
                let index = self.required_rows().len();
                for (i, &arg) in args.iter().enumerate() {
                    let test = fields.comparison(
                        arg,
                        first + i,
                        "required field",
                        ".field > .limit, >= or == with integers, or == with text",
                        params,
                        |op, field| Slot::Required(index, op, field.to_owned()),
                    )?;
                    let name = test.field();
                    ensure!(
                        !row.targets(name),
                        "line {}, argument {}: duplicate required field .{name}",
                        arg.line,
                        first + i
                    );
                    row.add(test, op, arg.line)?;
                }
                self.required.get_or_insert_default().push(row);
                return Ok(None);
            }
            ("jsonl.require_unique" | "jsonl.require_pairs", [_, ..]) => {
                let pairs = op == "jsonl.require_pairs";
                let previous = if pairs {
                    self.pair_identity()
                } else {
                    self.identity()
                };
                ensure!(previous.is_empty(), "line {n}: duplicate {op}");
                ensure!(
                    self.row.is_empty(),
                    "line {n}: {op} must precede row filters"
                );
                let (columns, before_filter, inventory) = match args {
                    [cols @ .., mode] if pairs && mode.text == r#""before_filter""# => {
                        ensure!(
                            !cols.is_empty(),
                            "line {n}: jsonl.require_pairs needs at least one identity field"
                        );
                        (cols, true, None)
                    }
                    [cols @ .., last] if !pairs && last.text.starts_with("inventory(") => {
                        ensure!(!cols.is_empty(), "line {n}: jsonl.require_unique needs at least one identity field");
                        let call = last.call()?;
                        let [digest] = call.args.as_slice() else {
                            bail!("line {n}: inventory needs one SHA-256")
                        };
                        let pin = DigestTarget::Inventory.operand(*digest, first + cols.len(), params)?;
                        (cols, false, Some(pin))
                    }
                    _ => (args, false, None),
                };
                let identity = fields.identity(columns, first)?;
                let requirements: &mut InputRequirements = self.required.get_or_insert_default();
                for (i, col) in identity.iter().enumerate() {
                    let field = requirements.field(&col.field, col.kind);
                    if pairs {
                        field.pair = Some(i);
                    } else {
                        field.unique = Some(i);
                    }
                }
                if pairs {
                    requirements.require_pairs = identity;
                    requirements.pair_before_filter = before_filter;
                } else {
                    requirements.require_unique = identity;
                    requirements.inventory_sha256 = inventory;
                }
                return Ok(None);
            }
            ("jsonl.at_least" | "jsonl.above" | "jsonl.equals", [col, value]) => {
                let comparison = match op {
                    "jsonl.at_least" => Comparison::AtLeast,
                    "jsonl.above" => Comparison::Above,
                    _ => Comparison::equality(value.text),
                };
                let field = fields.get(*col, first, "filter field", comparison.kind())?;
                // Each row field has at most one filter. A separate count_if
                // can still compare the same decoded integer independently.
                ensure!(
                    !self.row.targets(&field),
                    "line {}: duplicate {op} on .{field}",
                    col.line
                );
                let test = fields.test_value(
                    comparison,
                    field,
                    *value,
                    second,
                    params,
                    |comparison, name| Slot::Row(comparison, name.to_owned()),
                )?;
                self.row.edit().add(test, op, col.line)?;
                return Ok(None);
            }
            ("jsonl.count_by" | "jsonl.count_value", [col, last]) => (
                Aggregate::Count {
                    count_by: key(col)?,
                    filter: SingleFilter::default(),
                },
                *last,
                second,
            ),
            ("jsonl.sum_by" | "jsonl.sum_value", [col, value, last]) => (
                Aggregate::Sum {
                    sum_by: key(col)?,
                    filter: SingleFilter::default(),
                    value: fields
                        .get(*value, second, "value to sum", Kind::Int)?
                        .into_boxed_str(),
                },
                *last,
                second + 1,
            ),
            ("jsonl.max_by", [col, value, last]) => (
                Aggregate::Max {
                    max_by: key(col)?,
                    value: fields.get(*value, second, "value to maximize", Kind::Int)?.into_boxed_str(),
                    min_peak: None,
                },
                *last,
                second + 1,
            ),
            ("jsonl.group_by", [col, value, rank, last, tail @ ..]) => {
                if let [_, extra, ..] = tail {
                    bail!(
                        "line {}, argument {}: jsonl.group_by accepts only one count_if",
                        extra.line,
                        first + 5
                    );
                }
                let group_by = key(col)?;
                if value.text.starts_with("count_if(")
                    || (value.text.starts_with('.')
                        && (value.text.contains('>') || value.text.contains("==")))
                {
                    bail!("line {}, argument {second}: use indicator(condition) as the value for a share, or put count_if after the limit to restrict .count", value.line);
                }
                let measures = if let Some(columns) = value.inside("totals(", ')') {
                    let totals = fields.totals(columns, second, &group_by)?;
                    if let Some(condition) = tail.first() {
                        bail!(
                            "line {}, argument {}: totals already supplies .count, remove count_if",
                            condition.line,
                            second + 3
                        );
                    }
                    Measures::Totals {
                        totals: Box::new(totals),
                        rank_by: GroupOrder::parse(*rank, second + 1, params, &mut changes)?,
                    }
                } else if value.text.starts_with("indicator(") {
                    let indicator = fields.group_test(*value, second, &group_by, None, params)?;
                    if let Some(condition) = tail.first() {
                        bail!("line {}, argument {}: indicator needs all matching rows in .count, remove count_if", condition.line, second + 3);
                    }
                    Measures::Indicator {
                        indicator,
                        rank_by: GroupOrder::parse(*rank, second + 1, params, &mut changes)?,
                    }
                } else {
                    let value = fields.get(*value, second, "value to sum", Kind::Int)?;
                    let rank_by = GroupOrder::parse(*rank, second + 1, params, &mut changes)?;
                    let count_if = if let Some(condition) = tail.first() {
                        let test = fields.group_test(
                            *condition,
                            second + 3,
                            &group_by,
                            Some(&value),
                            params,
                        )?;
                        ensure!(
                            !rank_by.uses_mean(),
                            "line {}, argument {}: {MEAN_WITH_COUNT_IF}",
                            condition.line,
                            second + 3
                        );
                        Some(test)
                    } else {
                        None
                    };
                    Measures::Column {
                        value: value.into_boxed_str(),
                        rank_by,
                        count_if,
                    }
                };
                (
                    Aggregate::Group {
                        group_by,
                        measures,
                        min_count: None,
                        min_sum: None,
                        min_mean: None,
                    },
                    *last,
                    second + 2,
                )
            }
            _ => bail!("line {n}: unknown aggregation or wrong argument count"),
        };
        let limit = match op {
            "jsonl.count_value" | "jsonl.sum_value" => {
                let n = last.line;
                let last = params.operand(last.text, n, position, || Slot::Key)?;
                aggregate.set_key(key_literal(last, n)?);
                GroupLimit::Top(1)
            }
            _ => GroupLimit::parse(last, position, params)?,
        };
        let (group, value) = aggregate.fields();
        if let Some(value) = value {
            ensure!(
                group.kind(value) != Some(Kind::Text),
                "line {}, argument {second}: .{value} cannot be both text and integer",
                args[1].line
            );
        }
        let test = match &aggregate {
            Aggregate::Group { measures, .. } => measures.test(),
            _ => None,
        };
        let filters = std::mem::take(self).indexed(test);
        let mut columns = Columns {
            aggregate,
            require_sum: None,
            per_group: Vec::new(),
            comparison: None,
            rank_source: None,
            reply: ReplyMode::Text,
            filters,
        };
        columns
            .check_partial_count()
            .map_err(|e| anyhow::anyhow!("line {n}, argument {second}: {e}"))?;
        if let Some((field, reference)) = changes {
            // The grouping fields and row filters are now known. Bind the
            // reference once, before any later independent group bounds.
            let at = second + 1;
            let threshold = columns
                .group_threshold(field, "changes", reference, at, lookup, params)?
                .with_context(|| {
                    format!(
                        "line {}, argument {at}: changes needs same_metric(...) or per_group(...)",
                        reference.line
                    )
                })?;
            if columns.compares_union() {
                ensure!(threshold.prior.is_some(),
                    "line {}, argument {at}: union needs both periods in the input with same_metric(.field == value)", reference.line);
            }
            columns.per_group.push(threshold);
            columns.rank_source = Some(RankSource::Changes);
        }
        if let Some(group) = columns.conflicting_key() {
            ensure!(
                params.dynamic_key(group),
                "line {}, argument {first}: conflicting values for .{group} in jsonl.equals and {op}", args[0].line
            );
        }
        Ok(Some((columns, limit)))
    }
}

// The only live value is the previous binding. Each transition consumes it.
// A summary can cross one wait. A stream cannot.
enum Stage<'a> {
    Start,
    Ci(&'a str, Filter),
    Records(&'a str, Predicates),
    Summary(&'a str, Query, GroupLimit, Option<&'a str>),
}

pub fn compile(source: &str) -> Result<Plan> {
    compile_local(source)?.into_report()
}

pub fn compile_local(source: &str) -> Result<Local> {
    parse(source, None)
}

pub fn check(source: &str, declarations: Option<&str>) -> Result<Local> {
    prepare(source, declarations)?.finish(&Arguments::new())
}

pub fn prepare(source: &str, declarations: Option<&str>) -> Result<Prepared> {
    let Some(list) = declarations else {
        return Prepared::parse(source, None);
    };
    ensure!(list.len() <= LIMIT, "fields exceed {LIMIT} bytes");
    let args: Vec<_> = Arg::new(list, 1).fields().collect();
    let fields = Selection::parse(
        &args,
        Predicates::default(),
        None,
        JsonIntegers::Numbers,
        false,
    )
    .context("invalid fields")?;
    Prepared::parse(source, Some(&|name| fields.kind(name)))
}

// Only fields actually emitted by select are available. Its private filter
// columns are never part of the next script's input schema.
pub fn prepare_after(source: &str, producer: &Local, output: JsonIntegers) -> Result<Prepared> {
    prepare_handoff(source, producer, output, false)
}

pub fn prepare_preserving_matches(
    source: &str,
    producer: &Local,
    output: JsonIntegers,
) -> Result<Prepared> {
    prepare_handoff(source, producer, output, true)
}

pub(crate) fn prepare_handoff(
    source: &str,
    producer: &Local,
    output: JsonIntegers,
    preserve_matches: bool,
) -> Result<Prepared> {
    let Local::Rows(rows) = producer else {
        bail!("upstream script must end in jsonl.select");
    };
    let output = rows.output_integers.with_request(output);
    let uses_int = std::cell::Cell::new(false);
    let lookup = |name: &str| {
        let kind = rows.kind(name)?;
        if kind == Kind::Int {
            uses_int.set(true);
        }
        Some(kind)
    };
    let next = Prepared::parse(source, Some(&lookup))?;
    let input = next.input_filters().context("expected a JSONL consumer")?;
    if let Some(required) = input.required_selection() {
        ensure!(
            required.fields == rows.select,
            "jsonl.require_selection must match all upstream selected fields in order"
        );
    }
    if rows.output_counted != input.input_counted {
        if rows.output_counted {
            bail!(
                "row count mismatch: upstream emits a final count, add \"counted\" to jsonl.read"
            );
        }
        bail!(
            "row count mismatch: downstream expects a final count, add \"counted\" to jsonl.select"
        );
    }
    if uses_int.get() && input.input_integers != output {
        match output {
            JsonIntegers::Numbers => bail!("integer format mismatch: upstream emits JSON numbers, downstream expects quote_wide"),
            JsonIntegers::QuoteWide => bail!("integer format mismatch: upstream emits quote_wide, downstream expects JSON numbers"),
        }
    }
    if preserve_matches {
        next.preserving_matches(&rows.filters)
    } else {
        Ok(next)
    }
}

pub(super) fn parse(source: &str, lookup: Lookup<'_>) -> Result<Local> {
    Prepared::parse(source, lookup)?.finish(&Arguments::new())
}

// The same literals describe a selection and its downstream reader.
// They are part of the type and cannot be supplied by a parameter.
fn row_format(args: &[Arg<'_>], n: usize, position: usize) -> Result<(JsonIntegers, bool)> {
    let n = args.first().map_or(n, |a| a.line);
    match args {
        [one] if one.text == r#""quote_wide""# => Ok((JsonIntegers::QuoteWide, false)),
        [one] if one.text == r#""counted""# => Ok((JsonIntegers::Numbers, true)),
        [a, b] if a.text == r#""quote_wide""# && b.text == r#""counted""# =>
            Ok((JsonIntegers::QuoteWide, true)),
        _ => bail!("line {n}, argument {position}: expected \"quote_wide\" or \"counted\", or both in that order"),
    }
}

fn report_format(args: &[Arg<'_>], n: usize, position: usize) -> Result<JsonIntegers> {
    let n = args.first().map_or(n, |a| a.line);
    match args {
        [one] if one.text == r#""quote_wide""# => Ok(JsonIntegers::QuoteWide),
        _ => bail!("line {n}, argument {position}: expected \"quote_wide\" as the report format"),
    }
}

fn pipeline(source: &str, lookup: Lookup<'_>, params: &mut Parameters) -> Result<Local> {
    const REVIEW: &str = "await llm.analyze";
    ensure!(source.len() <= LIMIT, "script exceeds 4096 bytes");
    let source = syntax::without_comments(source);
    let mut lines = Calls::new(&source, 1);
    // No valid binding starts with "jsonl.". A bare query consumes the input
    // directly and ends at a single aggregation or projection.
    if lines.starts_with("jsonl.") {
        let first = 1;
        let mut filters = Predicates::default();
        let mut at_start = true;
        while let Some(Call {
            line: n,
            head: op,
            args,
        }) = lines.next()?
        {
            let is_first = std::mem::take(&mut at_start);
            ensure!(
                op != REVIEW,
                "line {n}: group rows before awaiting a review"
            );
            if op == "jsonl.read" {
                ensure!(is_first, "line {n}: jsonl.read must come first");
                filters = Predicates::read(&args, n, first)?;
                continue;
            }
            if op == "jsonl.select" {
                let split = args
                    .iter()
                    .position(|a| a.text.starts_with(['"', '$']))
                    .unwrap_or(args.len());
                let (columns, format) = args.split_at(split);
                let (output, counted) = if format.is_empty() {
                    (JsonIntegers::Numbers, false)
                } else {
                    row_format(format, n, split + 1)?
                };
                ensure!(
                    !columns.is_empty(),
                    "line {n}: jsonl.select needs at least one field"
                );
                let rows = Selection::parse(columns, filters, lookup, output, counted)?;
                if let Some(Call { line: next, .. }) = lines.next()? {
                    bail!("line {next}: statement after jsonl.select");
                }
                return Ok(Local::Rows(rows));
            }
            if let Some((mut columns, limit)) = filters.step(op, &args, n, first, lookup, params)? {
                let mut output_integers = JsonIntegers::Numbers;
                let mut wait = false;
                while let Some(Call {
                    line: next,
                    head: op,
                    args,
                }) = lines.next()?
                {
                    if matches!(op, "jsonl.report" | REVIEW) {
                        if op == REVIEW {
                            columns.review(&args, next)?;
                            // A later reader can have different CLI defaults.
                            // Keep the format with the report across the wait.
                            output_integers = JsonIntegers::QuoteWide;
                            wait = true;
                        } else {
                            output_integers = report_format(&args, next, first)?;
                        }
                        if let Some(Call { line, .. }) = lines.next()? {
                            bail!("line {line}: statement after {op}");
                        }
                        break;
                    }
                    ensure!(
                        matches!(
                            op,
                            "jsonl.at_least"
                                | "jsonl.above"
                                | "jsonl.at_most"
                                | "jsonl.below"
                                | "jsonl.require_range"
                                | "jsonl.require_group_keys"
                        ),
                        "line {next}: statement after aggregation"
                    );
                    columns.filter_groups(op, &args, next, first, lookup, params)?;
                }
                return Ok(Local::Report(Plan {
                    query: Query::Records(columns),
                    limit,
                    wait,
                    output_integers,
                }));
            }
        }
        bail!("missing jsonl.count_by, jsonl.count_value, jsonl.sum_by, jsonl.sum_value, jsonl.max_by, jsonl.group_by or jsonl.select");
    }
    let first = 2; // Argument 1 is the named stream.
    let mut names = Vec::new();
    let mut stage = Stage::Start;
    while let Some(Call {
        line: n,
        head: line,
        args,
    }) = lines.next()?
    {
        if let Some(op) = line.strip_prefix("return ") {
            let Stage::Summary(summary, query, limit, answer) = stage else {
                bail!("line {n}: cannot return a live stream, group rows first");
            };
            let names = ["run", summary, answer.unwrap_or_default()];
            let want = &names[..if answer.is_some() { 3 } else { 2 }];
            ensure!(
                op.trim() == "report"
                    && args
                        .iter()
                        .take(want.len())
                        .map(|a| a.text)
                        .eq(want.iter().copied()),
                "line {n}: expected report({})",
                want.join(", ")
            );
            let output_integers = if args.len() == want.len() {
                JsonIntegers::Numbers
            } else {
                report_format(&args[want.len()..], n, want.len() + 1)?
            };
            if let Some(Call { line: next, .. }) = lines.next()? {
                bail!("line {next}: statement after return");
            }
            return Ok(Local::Report(Plan {
                query,
                limit,
                wait: answer.is_some(),
                output_integers,
            }));
        }
        let (dst, rhs) = line
            .split_once('=')
            .with_context(|| format!("line {n}: expected name = call(...)"))?;
        let dst = dst.trim();
        ensure!(
            valid_name(dst) && !names.contains(&dst),
            "line {n}: invalid or reused variable"
        );
        let op = rhs.trim();
        stage = match (stage, op, args.as_slice()) {
            (Stage::Start, "jsonl.read", [arg]) if arg.text == "run" => {
                Stage::Records(dst, Predicates::default())
            }
            (Stage::Start, "jsonl.read", [arg, format @ ..]) if arg.text == "run" => {
                Stage::Records(dst, Predicates::read(format, n, first)?)
            }
            (Stage::Records(src, mut filters), op, [input, operands @ ..])
                if src == input.text && !operands.is_empty() =>
            {
                match filters.step(op, operands, n, first, lookup, params)? {
                    None => Stage::Records(dst, filters),
                    Some((columns, limit)) => {
                        Stage::Summary(dst, Query::Records(columns), limit, None)
                    }
                }
            }
            (Stage::Start, "ci.read", [arg]) if arg.text == "run" => {
                ensure!(lookup.is_none(), "declared fields require jsonl input");
                Stage::Ci(dst, Filter::default())
            }
            (Stage::Ci(src, mut filter), "ci.failed", [input])
                if src == input.text && !filter.failed_only =>
            {
                filter.failed_only = true;
                Stage::Ci(dst, filter)
            }
            (Stage::Ci(src, mut filter), "ci.at_least_ms", [input, ms]) if src == input.text => {
                ensure!(
                    filter.min_duration_ms.is_none(),
                    "line {n}: duplicate ci.at_least_ms"
                );
                let n = ms.line;
                let ms = params.operand(ms.text, n, 2, || Slot::Milliseconds)?;
                filter.min_duration_ms = Some(milliseconds(ms, n)?);
                Stage::Ci(dst, filter)
            }
            (Stage::Ci(src, filter), op, [input, rest @ ..])
                if src == input.text && op.starts_with("ci.") =>
            {
                let mut top_k = |k: &Arg<'_>| {
                    let n = k.line;
                    let k = params.operand(k.text, n, args.len(), || Slot::Limit)?;
                    top_k(k, n, args.len())
                };
                let (order, limit) = match (op, rest) {
                    ("ci.leaders", []) => (Order::CountAndDuration, 2),
                    ("ci.leaders", _) => bail!("line {n}: expected ci.leaders(stream)"),
                    ("ci.top", [k]) => (Order::Count, top_k(k)?),
                    ("ci.by_time", [k]) => (Order::Duration, top_k(k)?),
                    ("ci.by_max_time", [k]) => (Order::MaxDuration, top_k(k)?),
                    ("ci.by_failure_rate", [k]) => (Order::FailureRate, top_k(k)?),
                    ("ci.failure_streaks", [k]) => (Order::FailureStreak, top_k(k)?),
                    _ => bail!("line {n}: unknown aggregation or wrong argument count"),
                };
                ensure!(
                    !order.needs_all_attempts() || filter == Filter::default(),
                    "line {n}: {op} needs all attempts, use the stream from ci.read"
                );
                Stage::Summary(
                    dst,
                    Query::Ci(Ranking { filter, order }),
                    GroupLimit::Top(limit),
                    None,
                )
            }
            (
                Stage::Summary(src, Query::Records(mut cols), limit, None),
                "jsonl.at_least"
                | "jsonl.above"
                | "jsonl.at_most"
                | "jsonl.below"
                | "jsonl.require_group_keys"
                | "jsonl.require_range",
                [input, rest @ ..],
            ) if src == input.text => {
                cols.filter_groups(op, rest, n, first, lookup, params)?;
                Stage::Summary(dst, Query::Records(cols), limit, None)
            }
            (Stage::Summary(src, mut query, limit, None), REVIEW, [input, mode @ ..])
                if src == input.text =>
            {
                match &mut query {
                    Query::Records(columns) => columns.review(mode, n)?,
                    Query::Ci(_) => ensure!(
                        mode.is_empty(),
                        "line {n}: positions require a JSONL group report"
                    ),
                }
                Stage::Summary(src, query, limit, Some(dst))
            }
            _ => bail!("line {n}: unregistered operation, wrong type or consumed input"),
        };
        names.push(dst);
    }
    bail!("missing return report(...)")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_requirements_share_columns_across_bindings() -> Result<()> {
        let template = Prepared::parse(
            r#"jsonl.require_unique(.z:int,.stage:text)
jsonl.require_row(.z >= $end, .tool == $name, .a >= $start, .stage == "check")
jsonl.require_pairs(.z:int,.a:int)
jsonl.require_row(.z >= $start)
jsonl.equals(.stage,"check")
jsonl.sum_by(.tool,.bytes,1)
jsonl.above(.sum,same_metric(.stage == "before"))"#,
            None,
        )?;
        let bind = |values: [&str; 3]| -> Result<Predicates> {
            let plan = template.bind(&arguments(&values)?)?.into_report()?;
            let Query::Records(cols) = plan.query else {
                unreachable!()
            };
            Ok(cols.filters)
        };
        let first = bind(["start=1", "end=4", "name=test"])?;
        let second = bind(["start=5", "end=8", "name=build"])?;
        let fields = first.required_fields();
        assert_eq!(fields.len(), 4);
        assert!(std::ptr::eq(fields, second.required_fields()));
        assert_eq!(fields[3].name, "z");
        assert_eq!((fields[3].unique, fields[3].pair), (Some(1), Some(1)));
        assert_eq!((fields[0].unique, fields[0].pair), (None, Some(0)));
        assert_eq!((fields[1].unique, fields[1].pair), (Some(0), None));
        assert_eq!(
            fields[3].uses,
            [(0, Comparison::AtLeast, 1), (1, Comparison::AtLeast, 0)]
        );
        for (filters, name, a, z) in [(first, "test", 1, 4), (second, "build", 5, 8)] {
            let rows = filters.required_rows();
            assert_eq!(rows[0].equals[1].value, name);
            assert_eq!(rows[0].at_least[0].value, a);
            assert_eq!(rows[0].at_least[1].value, z);
            assert_eq!(rows[1].at_least[0].value, a);
        }
        Ok(())
    }

    #[test]
    fn share_comparisons_across_bindings() -> Result<()> {
        let empty = Predicates::default();
        assert!(empty.row.0.is_none());
        assert_eq!(
            std::mem::size_of::<RowFilter>(),
            std::mem::size_of::<usize>()
        );
        let first = prepare("jsonl.above(.used,.cap)\njsonl.count_by(.team,$k)", None)?;
        let a = first.bind(&arguments(&["k=2"])?)?;
        let b = first.bind(&arguments(&["k=1"])?)?;
        let (a, b) = (a.input_filters().unwrap(), b.input_filters().unwrap());
        assert!(std::ptr::eq(&*a.row, &*b.row));
        assert_eq!(a.comparisons().len(), 1);
        assert!(std::ptr::eq(a.comparisons(), b.comparisons()));
        let changed = prepare(
            "jsonl.above(.used,.cap)\njsonl.above(.cap,$floor)\njsonl.count_by(.team,1)",
            None,
        )?;
        let a = changed.bind(&arguments(&["floor=0"])?)?;
        let b = changed.bind(&arguments(&["floor=1"])?)?;
        let (a, b) = (a.input_filters().unwrap(), b.input_filters().unwrap());
        assert!(std::ptr::eq(a.comparisons(), b.comparisons()));
        assert_eq!(a.row.above[0].value, 0);
        assert_eq!(b.row.above[0].value, 1);
        Ok(())
    }

    #[test]
    fn local_selection() {
        let script = include_str!("../examples/paths.mica");
        assert!(matches!(compile_local(script), Ok(Local::Rows(_))));
        assert!(compile(script).unwrap_err().to_string().contains("stdin"));
        for src in [
            "jsonl.select(\"counted\")",
            "jsonl.select(.n: int, \"counted\", \"counted\")",
            "jsonl.select(\"counted\", .n: int)",
            "jsonl.read(\"counted\", \"counted\")\njsonl.select(.n: int)",
            "jsonl.read(\"counted\", \"quote_wide\")\njsonl.select(.n: int)",
            "jsonl.select()",
            "jsonl.select(.path)",
            "jsonl.select(.bytes: number)",
            "jsonl.select(.x: int, .x: text)",
            "jsonl.select(.x: text, .x: text)",
            "jsonl.equals(.path, \"x\")\njsonl.select(.path: int)",
            "jsonl.at_least(.bytes, 1)\njsonl.select(.bytes: text)",
            "jsonl.select(.x: int)\njsonl.count_by(.path, 2)",
            "rows = jsonl.read(run)\nout = jsonl.select(rows, .x: int)\nreturn report(run, out)",
        ] {
            assert!(compile_local(src).is_err(), "{src}");
        }
        let err = compile_local("jsonl.select(.path: text, bytes: int)").unwrap_err();
        assert!(err
            .to_string()
            .contains("argument 2 (selected field) needs a leading dot"));
    }

    #[test]
    fn explicit_integer_input_is_part_of_the_plan() -> Result<()> {
        let short = "# forwarded\njsonl.read(\"quote_wide\")\njsonl.sum_by(.tool, .units, 2)";
        let full = r#"r = jsonl.read(run, "quote_wide")
t = jsonl.sum_by(r, .tool, .units, 2)
return report(run, t)"#;
        let fields = Some(".tool: text, .units: int");
        let plan = check(short, fields)?.into_report()?;
        assert_eq!(plan, check(full, fields)?.into_report()?);
        assert_eq!(
            serde_json::to_value(&plan)?,
            serde_json::json!({
                "input_integers":"quote_wide", "sum_by":"tool", "value":"units", "limit":2,"wait":false
            })
        );
        for bad in [
            short.replace("\"quote_wide\"", "run"),
            short.replace("\"quote_wide\"", "$format"),
            short.replace("\"quote_wide\"", "\"wide\""),
            format!("jsonl.at_least(.units, 0)\n{short}"),
            format!("jsonl.read(\"quote_wide\")\n{short}"),
            full.replace("run, ", ""),
            full.replace("\"quote_wide\"", "\"quote_wide\", 2"),
            full.replace("jsonl.read", "ci.read"),
        ] {
            assert!(compile(&bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn multiline_calls_keep_physical_locations() -> Result<()> {
        let fields = Some(".tool: text, .stage: text, .units: int");
        let bare = "\u{2003}\r\n\t# cost\r\n\u{3000}jsonl.sum_by(\r\n .tool,\n\t\n \u{a0}.units,\r\n 1\r\n)\n \t";
        assert_eq!(
            check(bare, fields)?.into_report()?,
            compile("jsonl.sum_by(.tool,.units,1)")?
        );
        let err = check(&bare.replace(".units", ".cost"), fields).unwrap_err();
        let field = err.downcast_ref::<FieldError>().unwrap();
        assert_eq!(
            (field.line, field.argument, field.name.as_str()),
            (6, 2, "cost")
        );
        let src = r#"# choose the next group
rows = jsonl.read(run)
g = jsonl.group_by(
    rows,
    [.stage,
     .tool],
    .units,
    [.sum,
     .count],
    1,
    count_if(
        .tool ==
        # unmatched delimiters inside a comment ",([]
        "计算, ) \" # ] \\"
    )
)
return report(
    run, g
)"#
        .replace('\n', "\r\n");
        let short = r#"jsonl.group_by([.stage,.tool],.units,[.sum,.count],1,count_if(.tool=="计算, ) \" # ] \\"))"#;
        assert_eq!(check(&src, fields)?.into_report()?, compile(short)?);
        let err = check(&src.replace(".tool]", ".toool]"), fields).unwrap_err();
        let detail = err.downcast_ref::<FieldError>().unwrap();
        assert_eq!(
            (detail.line, detail.argument, detail.name.as_str()),
            (6, 2, "toool")
        );
        for (from, to, message) in [
            (
                ".tool]",
                ".stage]",
                "line 6, argument 2: duplicate grouping field",
            ),
            (".units,", ".stage,", "line 7, argument 3: .stage is text"),
            (".count]", ".sum]", "line 9, argument 4: expected"),
            ("1,", "0,", "line 10, argument 5 (limit)"),
            (
                ".tool ==",
                ".tool =>",
                "line 12, argument 6: expected count_if",
            ),
            (
                ".tool ==",
                ".other ==",
                "line 12, argument 6: unknown field",
            ),
            (
                r#""计算, ) \" # ] \\""#,
                "$name",
                "line 14, argument 6: missing argument $name",
            ),
        ] {
            let err = check(&src.replace(from, to), fields).unwrap_err();
            assert!(err.to_string().starts_with(message), "{err}");
        }
        Ok(())
    }

    #[test]
    fn multiline_calls_preserve_statement_boundaries() -> Result<()> {
        let ci = DEFAULT
            .replace("ci.top(failed, 5)", "ci.top(\n failed,\n 5\n)")
            .replace("analyze(evidence)", "analyze(\n evidence\n)");
        assert_eq!(compile(&ci)?, compile(DEFAULT)?);
        for bad in [
            ci.replace("\n evidence\n", "\n rows\n"),
            ci.replace("\n 5\n", "\n 5, 1\n"),
            format!("{ci}\nnext = ci.read(run)"),
        ] {
            assert!(compile(&bad).is_err(), "{bad}");
        }
        for (src, message) in [
            (
                "jsonl.count_by(.x,\n 1) jsonl.read(run)",
                "line 2: unexpected text",
            ),
            (
                "jsonl.count_by(.x,\n 1,\n)",
                "line 3, argument 3: empty argument",
            ),
            ("jsonl.sum_by(\n [.x,\n .y)", "line 3: expected ]"),
            ("jsonl.sum_by(\n [.x, .y", "line 2: missing ]"),
            ("jsonl.count_by(\n .x, 1", "line 1: missing )"),
            ("jsonl.count_value(.x,\n \"a\nb\")", "line 2: a JSON string"),
            (
                "jsonl.select(\n .x:\n bool)",
                "line 3, argument 1: expected",
            ),
            (
                "jsonl.select(\n .x: text)\n# note\njsonl.read(run)",
                "line 4: statement after",
            ),
            (
                " \t\n \r\njsonl.select(.x: text)\r\n \t\n \u{3000}# note\r\n   jsonl.read(run)",
                "line 6: statement after",
            ),
            (
                "jsonl.group_by(.x,.n,.sum,1,\n count_if(.n >= 1),\n count_if(.n >= 10))",
                "line 3, argument 6: jsonl.group_by accepts only one count_if",
            ),
        ] {
            let err = compile_local(src).unwrap_err();
            assert!(err.to_string().starts_with(message), "{err}");
        }
        let base = "jsonl.count_by(\n#\n.x, 1)";
        let full = base.replace('#', &"#".repeat(LIMIT - base.len() + 1));
        assert_eq!(compile(&full)?, compile(base)?);
        let err = compile(&(full + "\n")).unwrap_err();
        assert_eq!(err.to_string(), "script exceeds 4096 bytes");
        Ok(())
    }

    #[test]
    fn ranking_lists_have_two_distinct_measures() -> Result<()> {
        let fields = Some(".tool: text, .stage: text, .units: int");
        let short = r#"jsonl.group_by([.stage, .tool], .units, [.sum, .count], 1, count_if(.tool == "fmt, [lint]"))"#;
        let named = r#"rows = jsonl.read(run)
g = jsonl.group_by(rows, [.stage,.tool], .units,[ .sum,.count ],1,count_if(.tool=="fmt, [lint]"))
return report(run, g)"#;
        let plan = check(named, fields)?.into_report()?;
        assert_eq!(compile(short)?, plan);
        assert_eq!(
            serde_json::to_value(&plan)?,
            serde_json::json!({
                "group_by":["stage","tool"], "value":"units", "rank_by":["sum","count"], "limit":1,
                "count_if":{"equals":{"field":"tool","value":"fmt, [lint]"}},"wait":false
            })
        );
        for bad in [
            "[]",
            "[.sum]",
            "[.sum,.sum]",
            "[asc(.sum),.sum]",
            "[.count,asc(.count)]",
            "asc(.units)",
            "asc($field)",
            "asc(excess(.sum))",
            "asc([.count,.sum])",
            "[asc(.count),asc(asc(.sum))]",
            "[.sum,.units]",
            "[.sum,.count,.sum]",
            "[.count,$next]",
        ] {
            let err = check(&named.replace("[ .sum,.count ]", bad), fields).unwrap_err();
            assert!(err.to_string().contains("line 2, argument 4"), "{err}");
        }
        for bad in [".count, .sum", "[.count,.sum", "[.count,.sum]x"] {
            assert!(
                compile(&short.replace("[.sum, .count]", bad)).is_err(),
                "{bad}"
            );
        }
        let late = short.replace(".tool == ", ".other == ");
        let err = check(&late, fields).unwrap_err();
        assert_eq!(err.to_string(), "line 1, argument 5: unknown field .other");
        let wrong = named.replace("[ .sum,.count ]", "[.sum,\nasc(\n.units)]");
        assert_eq!(
            check(&wrong, fields).unwrap_err().to_string(),
            "line 4, argument 4: asc needs .count, .sum or .mean"
        );
        for expr in ["asc(.mean)", "[.sum,asc(.mean)]", "[asc(.count),.mean]"] {
            let script = short.replace("[.sum, .count]", expr);
            assert!(check(&script, fields)
                .unwrap_err()
                .to_string()
                .contains("remove count_if"));
        }
        Ok(())
    }

    #[test]
    fn count_if_checks_the_input_field() -> Result<()> {
        let short =
            r#"jsonl.group_by(.stage, .units, .count, 3, count_if(.tool == "format, lint"))"#;
        let named = r#"rows = jsonl.read(run)
g = jsonl.group_by(rows, .stage, .units, .count, 3, count_if(.tool=="format, lint"))
return report(run, g)"#;
        let fields = Some(".stage: text, .units: int, .tool: text");
        let plan = check(named, fields)?.into_report()?;
        assert_eq!(plan, compile(short)?);
        assert_eq!(
            serde_json::to_value(&plan)?,
            serde_json::json!({
                "group_by":"stage", "value":"units", "rank_by":"count", "limit":3, "wait":false,
                "count_if":{"equals":{"field":"tool","value":"format, lint"}}
            })
        );
        let err = check(named, Some(".stage: text, .units: int, .tool: int")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 2, argument 6: .tool is int, used as text"
        );
        let err = check(short, Some(".stage: text, .units: int")).unwrap_err();
        assert_eq!(err.to_string(), "line 1, argument 5: unknown field .tool");
        let part = r#"count_if(.tool == "format, lint")"#;
        for invalid in [
            "count_if(.stage >= 1)",
            r#"count_if(.units == "1")"#,
            "count_if(.units >> 0)",
            "count_if(.units == 2.5)",
            "count_if(.units >= 1.5)",
            "count_if(.units >= 9223372036854775808)",
            "count_if(.units >= 1, .units >= 2)",
            "count_if(.units >= 1), count_if(.units >= 2)",
            "count_if(.units >= 1",
            "count_if(.units >= 1) + 1",
            "count_if()",
            ".units >= 1",
            "$expr",
        ] {
            assert!(compile(&short.replace(part, invalid)).is_err(), "{invalid}");
        }
        assert!(compile(&format!("jsonl.at_least(.tool, 1)\n{short}")).is_err());
        assert!(compile("jsonl.sum_by(.stage, .units, 3, count_if(.units >= 1))").is_err());
        Ok(())
    }

    #[test]
    fn mean_needs_the_same_rows_for_both_measures() -> Result<()> {
        for rank in [".mean", "[.sum,.mean]", "[.mean,.count]"] {
            let src = format!("jsonl.group_by(.t, .u, {rank}, 1,\n count_if(.u >= 1))");
            let err = compile(&src).unwrap_err().to_string();
            assert!(
                err.contains("line 2, argument 5: .mean")
                    && err.contains("count_if")
                    && err.contains("indicator(condition)"),
                "{err}"
            );
        }
        for src in [
            "jsonl.group_by(.t,.u,separate,1,count_if(.u >= 1))\njsonl.at_least(.mean,0)",
            "jsonl.count_by(.t,1)\njsonl.at_least(.mean,0)",
            "jsonl.sum_by(.t,.u,1)\njsonl.at_least(.mean,0)",
            "jsonl.group_by(.t,.u,[.mean,.mean],1)",
            "jsonl.group_by(.t,.u,.sum,1)\njsonl.at_least(.mean,0)\njsonl.at_least(.mean,1)",
        ] {
            assert!(compile(src).is_err(), "{src}");
        }
        let src =
            "jsonl.at_least(.mean,1)\njsonl.group_by(.t,.u,separate,1)\njsonl.at_least(.mean,2)";
        let plan = serde_json::to_value(compile(src)?)?;
        assert_eq!(plan["at_least"]["field"], "mean");
        assert_eq!(plan["at_least"]["value"], 1);
        assert_eq!(plan["min_mean"], 2);
        Ok(())
    }

    #[test]
    fn group_fields_have_distinct_minima() -> Result<()> {
        let short = "jsonl.group_by(.tool, .units, .count, 3)\njsonl.at_least(.sum, -2)\njsonl.at_least(.count, 2)";
        let full = r#"r = jsonl.read(run)
t = jsonl.group_by(r, .tool, .units, .count, 3)
a = jsonl.at_least(t, .count, 2)
b = jsonl.at_least(a, .sum, -2)
return report(run, b)"#;
        let plan = compile(short)?;
        assert_eq!(plan, compile(full)?);
        let fields = Some(".tool: text, .units: int, .count: text, .sum: text");
        assert_eq!(plan, check(full, fields)?.into_report()?);
        assert_eq!(
            serde_json::to_value(&plan)?,
            serde_json::json!({
                "group_by":"tool","value":"units","rank_by":"count","limit":3,"wait":false,
                "min_count":2,"min_sum":-2
            })
        );
        let error = compile(&full.replace(".count, 3", ".units, 3")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "line 2, argument 4: expected .count, .sum, .mean, asc(measure), excess(measure), headroom(measure), growth_rate(measure), changes(measure, reference), an ordered pair, separate or merged(max_groups) for ranking"
        );
        for invalid in [
            short.replace(".count, 3", "$rank, 3"),
            short.replace(".count, 3", "3"),
            short.replace(".units", ".tool"),
            full.replace(".count, 3", ".count, 3, 1"),
            full.replace(".sum, -2", ".units, -2"),
            format!("{short}\njsonl.at_least(.count, 3)"),
            format!("{short}\njsonl.at_least(.sum, 4)"),
        ] {
            assert!(compile(&invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn group_filters_follow_the_computed_type() -> Result<()> {
        let short =
            "jsonl.at_least(.units, -2)\njsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, 8)";
        let full = r#"rows = jsonl.read(run)
used = jsonl.at_least(rows, .units, -2)
totals = jsonl.sum_by(used, .tool, .units, 1)
review = jsonl.at_least(totals, .sum, 8)
return report(run, review)"#;
        let plan = compile(short)?;
        assert_eq!(plan, compile(full)?);
        let fields = Some(".tool: text, .units: int, .sum: text");
        assert_eq!(plan, check(short, fields)?.into_report()?);
        assert_eq!(
            serde_json::to_value(&plan)?,
            serde_json::json!({
                "at_least":{"field":"units","value":-2}, "sum_by":"tool","value":"units",
                "min_total":8,"limit":1,"wait":false
            })
        );
        let err = compile(&full.replace(".sum, 8", ".units, 8")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 4, argument 2: expected .sum after grouping"
        );
        let count = |n| format!("jsonl.count_by(.tool, 1)\njsonl.at_least(.count, {n})");
        assert!(compile(&count(MAX_ROWS)).is_ok());
        let err = compile(&count(MAX_ROWS + 1)).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("line 2, argument 2: .count cannot exceed {MAX_ROWS} input rows")
        );
        for invalid in [
            short.replace(".sum, 8", ".count, 8"),
            short.replace(".sum, 8", ".sum, 9223372036854775808"),
            short.replace(".sum, 8", ".sum, 1.1"),
            short.replace(".sum, 8", ".sum"),
            short.replace("sum_by(.tool, .units", "count_by(.tool"),
            format!("{short}\njsonl.at_least(.sum, 9)"),
            full.replace("report(run, review)", "report(run, totals)"),
            full.replace("at_least(totals", "at_least(used"),
            full.replace("review =", "a = await llm.analyze(totals)\nreview ="),
            "r = ci.read(run)\nt = ci.top(r, 1)\nx = jsonl.at_least(t, .count, 2)\nreturn report(run, x)".into(),
        ] {
            assert!(compile(&invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn short_queries() {
        let named = include_str!("../examples/slow-checks.mica");
        let short = r#"# one stream
jsonl.at_least(.duration_ms, 50)

jsonl.equals(.stage, "check")
jsonl.count_by(.tool, 5)
# end"#;
        assert_eq!(compile(short).unwrap(), compile(named).unwrap());
        let label = r#""a, \"(b)\" | c = #""#;
        let code = format!("jsonl.equals(.stage, {label})\njsonl.count_value(.tool, {label})");
        let full = format!("jsonl = jsonl.read(run)\ns = jsonl.equals(jsonl, .stage, {label})\nt = jsonl.count_value(s, .tool, {label})\nreturn report(run, t)");
        assert_eq!(compile(&code).unwrap(), compile(&full).unwrap());

        for (code, expected) in [
            (
                "jsonl.count_by(tool, 3)",
                "line 1, argument 1 (group key) needs a leading dot",
            ),
            (
                "jsonl.at_least(.ms, 1.5)",
                "line 1, argument 2 (lower bound) must be a signed 64-bit integer",
            ),
            (
                "# size\n\njsonl.sum_by(.ext, bytes, 3)",
                "line 3, argument 2 (value to sum) needs a leading dot",
            ),
            (
                "jsonl.equals(.stage, \"check\")\njsonl.at_least(.stage, 1)",
                "line 2, argument 1: .stage cannot be both text and integer",
            ),
            (
                "jsonl.sum_by(.tool, .tool, 3)",
                "line 1, argument 2: .tool cannot be both text and integer",
            ),
            (
                "jsonl.sum_by(.ext, .bytes, 0)",
                "line 1, argument 3 (limit) must be an integer from 1 to 20, with_ties(k), reject_split_ties(k) or all",
            ),
            (
                "jsonl.count_by(.tool, 21)",
                "line 1, argument 2 (limit) must be an integer from 1 to 20, with_ties(k), reject_split_ties(k) or all",
            ),
            (
                "jsonl.count_by(.tool, 1)\n# done\njsonl.count_by(.tool, 1)",
                "line 3: statement after aggregation",
            ),
        ] {
            assert_eq!(compile(code).unwrap_err().to_string(), expected);
        }
        for bad in [
            "jsonl.read(run)\njsonl.count_by(.tool, 1)",
            "jsonl.at_least(.n, 1)",
            "jsonl.at_least(.n, 1)\njsonl.at_least(.n, 2)\njsonl.count_by(.tool, 1)",
            "jsonl.at_least(.n, 1)\njsonl.count_by(.n, 2)",
            "jsonl.equals(.n, \"a\")\njsonl.sum_by(.tool, .n, 1)",
            "jsonl.count_value(.name, \"x\", \"y\")",
            "jsonl.count_by(rows, .tool, 1)",
            "jsonl.at_least(.n, 1)\nout = jsonl.count_by(.tool, 1)",
            "r = jsonl.read(run)\njsonl.count_by(.tool, 2)",
            "jsonl.count_by(.tool, 2)\nreturn report(run, out)",
            "jsonl.count_by(.tool, 2)\nx = await llm.analyze(out)",
            "ci.top(2)",
        ] {
            assert!(compile(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn text_literals() {
        let script = include_str!("../examples/skipped.mica");
        let literal = |s: &str| script.replace(r#""skipped""#, s);
        let src = literal(r#""\u8df3\u8fc7, \"(a)\" = #""#);
        let p = compile(&src).unwrap();
        assert_eq!(
            serde_json::to_value(p).unwrap(),
            serde_json::json!({
                "equals":{"field":"status","value":"跳过, \"(a)\" = #"},
                "count_by":"signature","limit":5,"wait":false
            })
        );
        let text = |s: &str| literal(&serde_json::to_string(s).unwrap());
        assert!(compile(&text("")).is_ok());
        assert!(compile(&text(&"文".repeat(42))).is_ok());
        assert!(compile(&text(&"文".repeat(43))).is_err());
        assert!(compile(&text(&"x".repeat(TEXT_LIMIT))).is_ok());
        // A bare zero is integer equality. The host can still require a
        // text status, including a literal "0", before opening any rows.
        let numeric = literal("0");
        let strings = Some(".status: text, .signature: text");
        let codes = Some(".status: int, .signature: text");
        assert!(check(&numeric, strings).is_err());
        assert!(check(&text("0"), strings).is_ok());
        assert!(check(&text("0"), codes).is_err());
        let plan = check(&numeric, codes).unwrap();
        assert_eq!(
            serde_json::to_value(plan).unwrap()["equals_int"],
            serde_json::json!({"field":"status","value":0})
        );
        for bad in [
            "0.5",
            "null",
            "skipped",
            r#""a", "b""#,
            r#""unterminated"#,
            r#""\q""#,
        ] {
            assert!(compile(&literal(bad)).is_err(), "{bad}");
        }
        for bad in [
            script.replace(".status", ".test.status"),
            script.replace(
                "tests = jsonl.count_by(skipped",
                "r = jsonl.at_least(skipped, .status, 1)\ntests = jsonl.count_by(r",
            ),
            script.replace(
                "tests = jsonl.count_by(skipped",
                "r = jsonl.equals(skipped, .status, \"a\")\ntests = jsonl.count_by(r",
            ),
            script.replace("5)", "5, 1)"),
            script.replace("report(run, tests)", "report(run, tests, tests, tests)"),
        ] {
            assert!(compile(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn conditions_belong_to_fields() -> Result<()> {
        let rules = [
            r#"jsonl.equals(.tool, "test")"#,
            "jsonl.at_least(.units, 1)",
            r#"jsonl.equals(.stage, "check")"#,
            "jsonl.at_least(.duration_ms, 50)",
        ];
        let src = rules.join("\n");
        let reverse = rules.into_iter().rev().collect::<Vec<_>>().join("\n");
        let end = "jsonl.sum_by(.tool, .units, 1)";
        let a = compile(&format!("{src}\n{end}"))?;
        assert_eq!(a, compile(&format!("{reverse}\n{end}"))?);
        let full = r#"rows = jsonl.read(run)
tests = jsonl.equals(rows, .tool, "test")
paid = jsonl.at_least(tests, .units, 1)
checks = jsonl.equals(paid, .stage, "check")
slow = jsonl.at_least(checks, .duration_ms, 50)
cost = jsonl.sum_by(slow, .tool, .units, 1)
return report(run, cost)"#;
        assert_eq!(a, compile(full)?);
        let wire = serde_json::to_value(&a)?;
        assert_eq!(
            wire["at_least"],
            serde_json::json!([
                {"field":"duration_ms","value":50},{"field":"units","value":1}
            ])
        );
        assert_eq!(
            wire["equals"],
            serde_json::json!([
                {"field":"stage","value":"check"},{"field":"tool","value":"test"}
            ])
        );
        for conflict in [
            r#"jsonl.equals(.units, "one")"#,
            "jsonl.at_least(.stage, 1)",
            "jsonl.sum_by(.duration_ms, .units, 1)",
            "jsonl.sum_by(.stage, .tool, 1)",
            "jsonl.select(.tool: int)",
            "jsonl.select(.units: text)",
        ] {
            let err = compile_local(&format!("{src}\n{conflict}")).unwrap_err();
            assert!(err.to_string().contains("both text and integer"), "{err}");
        }
        Ok(())
    }

    #[test]
    fn combined_filters() {
        let src = include_str!("../examples/slow-checks.mica");
        let reverse = src.replace(
            "checks = jsonl.equals(rows, .stage, \"check\")\nslow = jsonl.at_least(checks, .duration_ms, 50)",
            "long = jsonl.at_least(rows, .duration_ms, 50)\nslow = jsonl.equals(long, .stage, \"check\")",
        );
        let plan = compile(src).unwrap();
        assert_ne!(src, reverse);
        assert_eq!(compile(&reverse).unwrap(), plan);
        assert_eq!(
            serde_json::to_value(&plan).unwrap(),
            serde_json::json!({
                "count_by":"tool","limit":5,"wait":false,
                "at_least":{"field":"duration_ms","value":50},
                "equals":{"field":"stage","value":"check"}
            })
        );

        for conflict in [
            src.replace(".stage", ".duration_ms"),
            reverse.replace(".duration_ms", ".stage"),
            src.replace(".tool", ".duration_ms"),
            src.replace("count_by(slow, .tool", "sum_by(slow, .tool, .stage"),
        ] {
            let err = compile(&conflict).unwrap_err();
            assert!(err.to_string().contains("both text and integer"), "{err}");
        }
        for (op, field, value) in [
            ("equals", "stage", "\"test\""),
            ("at_least", "duration_ms", "1"),
        ] {
            let third = src.replace(
                "tools = jsonl.count_by(slow",
                &format!("more = jsonl.{op}(slow, .{field}, {value})\ntools = jsonl.count_by(more"),
            );
            assert_eq!(
                compile(&third).unwrap_err().to_string(),
                format!("line 4: duplicate jsonl.{op} on .{field}")
            );
        }
        assert!(compile(&src.replace("count_by(slow", "count_by(checks")).is_err());
    }

    #[test]
    fn sum_value_is_one_group() {
        let full = include_str!("../examples/test-units.mica");
        let short = "jsonl.equals(.stage, \"check\")\njsonl.sum_value(.tool, .units, \"test\")";
        let plan = compile(short).unwrap();
        assert_eq!(plan, compile(full).unwrap());
        assert_eq!(
            serde_json::to_value(plan).unwrap(),
            serde_json::json!({
                "sum_by":"tool","value":"units","only_key":"test",
                "equals":{"field":"stage","value":"check"},"limit":1,"wait":false
            })
        );
        let quoted = r#""a, \"b\"""#;
        let replace = |src: &str| compile(&src.replace(r#""test""#, quoted)).unwrap();
        assert_eq!(replace(short), replace(full));
        for literal in ["42", "null", "test", r#"" ""#, r#""a\nb""#, r#""a","b""#] {
            assert!(
                compile(&short.replace(r#""test""#, literal)).is_err(),
                "{literal}"
            );
        }
        for bad in [
            short.replace(".units", ".stage"),
            short.replace(".units", ".tool"),
            short.replace(".units, ", ""),
            format!("jsonl.at_least(.tool, 0)\n{short}"),
            full.replace("sum_value(checks", "sum_value(rows"),
        ] {
            assert!(compile(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn count_value_is_one_group() {
        let src = include_str!("../examples/publish.mica");
        let plan = compile(src).unwrap();
        assert_eq!(
            serde_json::to_value(plan).unwrap(),
            serde_json::json!({
                "count_by":"signature","equals":{"field":"status","value":"skipped"},
                "only_key":"publish","limit":1,"wait":false
            })
        );
        let literal = |s: &str| src.replace(r#""publish""#, s);
        assert!(compile(&literal(r#""a, \"b\"""#)).is_ok());
        for bad in [
            "7",
            "null",
            "publish",
            r#""""#,
            r#"" ""#,
            r#""a\nb""#,
            r#""a", "b""#,
        ] {
            assert!(compile(&literal(bad)).is_err(), "{bad}");
        }
        assert!(compile(&literal(&format!("\"{}\"", "x".repeat(TEXT_LIMIT + 1)))).is_err());
        assert!(compile(&src.replace("count_value(skipped", "count_value(rows")).is_err());
        let mixed = src.replace(
            r#"jsonl.equals(rows, .status, "skipped")"#,
            "jsonl.at_least(rows, .signature, 1)",
        );
        assert!(compile(&mixed).is_err());
    }

    #[test]
    fn field_locations() {
        let script = include_str!("../examples/size.mica");
        let original = compile(script).unwrap();
        for (args, slot) in [
            ("extension, .bytes", "argument 2 (group key)"),
            (".extension, bytes", "argument 3 (value to sum)"),
            ("extension, bytes", "argument 2 (group key)"),
        ] {
            let typo = script.replace(".extension, .bytes", args);
            assert_eq!(
                compile(&typo).unwrap_err().to_string(),
                format!("line 3, {slot} needs a leading dot")
            );
            let repaired = typo.replace(args, ".extension, .bytes");
            assert_eq!(compile(&repaired).unwrap(), original);
        }

        // Count physical lines, including comments and blanks.
        let pipeline = |op| format!("# report\r\n\r\nr = jsonl.read(run)\r\n  x = jsonl.{op}");
        for (op, role) in [
            ("at_least(r, units, 1)", "filter field"),
            (r#"equals(r, tool, "format, lint")"#, "filter field"),
            ("count_by(r, tool, 3)", "group key"),
            (r#"count_value(r, tool, "format, lint")"#, "group key"),
        ] {
            assert_eq!(
                compile(&pipeline(op)).unwrap_err().to_string(),
                format!("line 4, argument 2 ({role}) needs a leading dot")
            );
        }
        for op in [
            "total_by(r, category, 1)",
            "sum_by(r, category, .units)",
            "sum_by(r, category, .units, 2, 3)",
        ] {
            assert_eq!(
                compile(&pipeline(op)).unwrap_err().to_string(),
                "line 4: unknown aggregation or wrong argument count"
            );
        }
    }

    #[test]
    fn numeric_arguments() {
        for (script, original, line, arg) in [
            (DEFAULT, ", 5)", 4, 2),
            (include_str!("../examples/files.mica"), ", 3)", 3, 3),
            (include_str!("../examples/size.mica"), ", 3)", 3, 4),
        ] {
            let limit = |value: &str| compile(&script.replace(original, &format!(", {value})")));
            assert_eq!(limit("1").unwrap().limit, GroupLimit::Top(1));
            assert_eq!(limit("20").unwrap().limit, GroupLimit::Top(20));
            let extra = if script == DEFAULT {
                assert!(limit("all").is_err());
                ""
            } else {
                assert_eq!(limit("all").unwrap().limit, GroupLimit::All);
                ", with_ties(k), reject_split_ties(k) or all"
            };
            for bad in ["-2", "0", "21", "1.5"] {
                assert_eq!(
                    limit(bad).unwrap_err().to_string(),
                    format!("line {line}, argument {arg} (limit) must be an integer from 1 to 20{extra}")
                );
            }
        }

        let script = include_str!("../examples/size.mica");
        let bound = |value: &str| compile(&script.replace("1024", value));
        for valid in ["-2", &i64::MIN.to_string(), &i64::MAX.to_string()] {
            assert!(bound(valid).is_ok());
        }
        for bad in ["1.5", "9223372036854775808"] {
            assert_eq!(
                bound(bad).unwrap_err().to_string(),
                "line 2, argument 3 (lower bound) must be a signed 64-bit integer"
            );
        }
    }

    #[test]
    fn field_spelling() {
        let shape = |name: &str| {
            format!(
                "r = jsonl.read(run)\ns = jsonl.sum_by(r, .kind, {name}, 1)\nreturn report(run, s)"
            )
        };
        let max = "_".repeat(40);
        assert!(compile(&shape(&format!(".{max}"))).is_ok());
        for bad in [
            ".",
            ".1st",
            ".data.units",
            "data.units",
            ".用量",
            &format!(".{max}x"),
        ] {
            assert_eq!(
                compile(&shape(bad)).unwrap_err().to_string(),
                "line 2, argument 3 (value to sum) must be .name (1-40 ASCII letters, digits or underscores, no leading digit)"
            );
        }
    }

    #[test]
    fn sum_columns_have_types() {
        let script = include_str!("../examples/size.mica");
        let plan = compile(script).unwrap();
        assert_eq!(
            serde_json::to_value(plan).unwrap(),
            serde_json::json!({
                "sum_by":"extension", "value":"bytes", "at_least":{"field":"bytes","value":1024},
                "limit":3, "wait":false
            })
        );
        let change = |args: &str| script.replace(".extension, .bytes, 3", args);
        for bad in [
            change(".extension, .extension, 3"),
            change(".bytes, .other, 3"),
            change(".extension, .bytes"),
            change(".extension, .bytes, 1, 2"),
            change(".extension, bytes, 1"),
            script.replace(
                "at_least(rows, .bytes, 1024)",
                r#"equals(rows, .bytes, "a")"#,
            ),
        ] {
            assert!(compile(&bad).is_err(), "{bad}");
        }
        assert!(compile(&script.replace(
            "at_least(rows, .bytes, 1024)",
            r#"equals(rows, .extension, "js")"#
        ))
        .is_ok());
    }

    #[test]
    fn columns_have_types() {
        let src = include_str!("../examples/files.mica");
        let plan = compile(src).unwrap();
        assert_eq!(
            serde_json::to_value(plan).unwrap(),
            serde_json::json!({
                "count_by":"extension","at_least":{"field":"bytes","value":1024},
                "limit":3,"wait":false
            })
        );
        for bad in [
            src.replace(".bytes", ".extension"),
            src.replace(".bytes", ".info.bytes"),
            src.replace(".bytes", "bytes"),
            src.replace("large, .extension", "rows, .extension"),
            src.replace("jsonl.read", "ci.read"),
            src.replace("jsonl.count_by(large, .extension, 3)", "ci.top(large, 3)"),
            src.replace(
                "counts =",
                "more = jsonl.at_least(large, .bytes, 1)\ncounts =",
            ),
            src.replace(
                "return report",
                "answer = await llm.analyze(large)\nreturn report",
            ),
        ] {
            assert!(compile(&bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn pipelines() {
        assert!(compile(DEFAULT).unwrap().wait);
        let p = compile(include_str!("../examples/summary.mica")).unwrap();
        assert!(
            !p.wait
                && matches!(p.query, Query::Ci(Ranking{filter,order:Order::Duration}) if filter.failed_only)
        );
        let rates = include_str!("../examples/rate.mica");
        let p = compile(rates).unwrap();
        assert!(!p.wait);
        assert_eq!(
            p.query,
            Query::Ci(Ranking {
                filter: Filter::default(),
                order: Order::FailureRate
            })
        );
        assert!(compile(&rates.replace("rows, 2", "rows, 21")).is_err());
        let err = compile(&DEFAULT.replace("ci.top", "ci.by_failure_rate")).unwrap_err();
        assert!(err.to_string().contains("ci.read"));
    }
    #[test]
    fn leaders_consume_one_stream() {
        let src = include_str!("../examples/leaders.mica");
        let plan = compile(src).unwrap();
        assert!(
            matches!(plan.query, Query::Ci(Ranking{filter,order:Order::CountAndDuration}) if filter.failed_only)
        );
        assert_eq!(plan.limit, GroupLimit::Top(2));
        assert!(plan.wait);
        for expr in ["ci.leaders(rows)", "ci.leaders(failed, 2)", "ci.leaders()"] {
            assert!(compile(&src.replace("ci.leaders(failed)", expr)).is_err());
        }
        let repeated = src.replace("decision =", "other = ci.leaders(failed)\ndecision =");
        assert!(compile(&repeated).is_err());
        assert!(compile(&src.replace("analyze(evidence)", "analyze(failed)")).is_err());
    }

    #[test]
    fn streaks_need_all_attempts() {
        let src = include_str!("../examples/streaks.mica");
        let plan = compile(src).unwrap();
        assert_eq!(
            plan.query,
            Query::Ci(Ranking {
                filter: Filter::default(),
                order: Order::FailureStreak
            })
        );
        assert_eq!((plan.limit, plan.wait), (GroupLimit::Top(5), true));
        for filter in ["ci.failed(rows)", "ci.at_least_ms(rows, 1)"] {
            let filtered = src.replace(
                "open_failures = ci.failure_streaks(rows, 5)",
                &format!("subset = {filter}\nopen_failures = ci.failure_streaks(subset, 5)"),
            );
            assert!(compile(&filtered)
                .unwrap_err()
                .to_string()
                .contains("ci.read"));
        }
        for args in ["rows", "rows, 0", "rows, 21"] {
            assert!(compile(&src.replace("rows, 5", args)).is_err());
        }
    }

    #[test]
    fn duration_filter() {
        let script = include_str!("../examples/latency.mica");
        let expected = compile(script).unwrap();
        let mut baseline = serde_json::to_value(compile(DEFAULT).unwrap()).unwrap();
        assert!(baseline.get("min_duration_ms").is_none());
        baseline["min_duration_ms"] = 80.into();
        assert_eq!(serde_json::to_value(&expected).unwrap(), baseline);
        let reversed = script.replace(
            "failed = ci.failed(rows)\nslow = ci.at_least_ms(failed, 80)",
            "long = ci.at_least_ms(rows, 80)\nslow = ci.failed(long)",
        );
        assert_eq!(compile(&reversed).unwrap(), expected);
        for value in ["0", "-1", "1.5", "4294967296", "rows"] {
            assert!(compile(&script.replace("80", value)).is_err());
        }
        let twice = script.replace("ci.failed(rows)", "ci.at_least_ms(rows, 50)");
        assert!(compile(&twice).is_err());
        let rates = script
            .replace("failed = ci.failed(rows)\n", "")
            .replace("(failed, 80)", "(rows, 80)")
            .replace("ci.top", "ci.by_failure_rate");
        assert!(compile(&rates).unwrap_err().to_string().contains("ci.read"));
    }
    #[test]
    fn rejects_unsafe_or_malformed_plans() {
        for src in [
            DEFAULT.replace("analyze(evidence)", "analyze(rows)"),
            DEFAULT.replace("ci.read", "os.system"),
            DEFAULT.replace("5)", "99)"),
            DEFAULT.replace("top(failed", "top(rows"),
            DEFAULT.replace("ci.top(failed, 5)", "ci.by_max_time(failed, 0)"),
            DEFAULT.replace("ci.top(failed, 5)", "ci.by_max_time(rows, 5)"),
            DEFAULT.replace("ci.top(failed, 5)", "ci.unknown(failed, 5)"),
            DEFAULT.replace("decision =", "rows ="),
            DEFAULT.replace("decision)", "rows)"),
            format!("{DEFAULT}extra = ci.read(run)"),
            "x".repeat(LIMIT + 1),
        ] {
            assert!(compile(&src).is_err(), "{src}");
        }
    }
}
