//! Only the operator supplies the data directory. Scripts get a logical run.
use crate::plan::{
    valid_key, GroupLimit, Order, Plan, Query, Ranking, GROUP_LIMIT, MAX_ROWS, MAX_SUMMARY,
};
use crate::{
    input::{self, Parts, Source},
    plan::Local,
    InputPart, InputSha256, JsonIntegers, ReportCounts,
};
mod keys;
pub(crate) use keys::{
    check_group_keys, key_inventory_matches, named_key, reference_key, ReferenceKey,
};
mod records;
mod required;
mod select;
mod unique;
use anyhow::{ensure, Context, Result};
use hashbrown::HashMap;
use select::select;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    cmp::Ordering,
    fs::{self, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};

// Resolve the operator and bound operand before reading any rows.
// A selected column and a report apply the same exact integer comparisons.
#[derive(Clone, Copy)]
enum IntTest {
    AtLeast(i64),
    Above(i64),
    Equals(i64),
}

impl IntTest {
    fn matches(self, n: i64) -> bool {
        match self {
            Self::AtLeast(min) => n >= min,
            Self::Above(min) => n > min,
            Self::Equals(value) => n == value,
        }
    }

    fn filters(row: &crate::RowRequirement) -> impl Iterator<Item = (&str, Self)> {
        row.at_least
            .iter()
            .map(|c| (c.field.as_str(), Self::AtLeast(c.value)))
            .chain(
                row.above
                    .iter()
                    .map(|c| (c.field.as_str(), Self::Above(c.value))),
            )
            .chain(
                row.equals_int
                    .iter()
                    .map(|c| (c.field.as_str(), Self::Equals(c.value))),
            )
    }
}

pub const MAX_INPUT: u64 = 32 * 1024 * 1024;
const ROW_LIMIT: usize = 16384;
const COUNT_TAG: &str = "rows";

#[derive(Deserialize)]
pub(crate) struct Text<'a>(#[serde(borrow)] pub(crate) Cow<'a, str>);

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Passed,
    Failed,
    Skipped,
}
#[derive(Deserialize)]
struct Event<'a> {
    status: Status,
    #[serde(borrow)]
    signature: Cow<'a, str>,
    duration_ms: u32,
}

// One count per input row at most. Only the sum can exceed u32.
#[derive(Default)]
struct Totals {
    count: u32,
    duration_ms: u64,
    // Only peak time and failure rate need another statistic,
    // respectively the maximum or the denominator.
    detail: u32,
}

impl Totals {
    fn record(&mut self, order: Order, status: Status, ms: u32) {
        match order {
            Order::FailureRate => {
                // Skips never enter this table. A pass affects only the denominator.
                self.detail += 1;
                if matches!(status, Status::Passed) {
                    return;
                }
            }
            Order::MaxDuration => self.detail = self.detail.max(ms),
            Order::Count | Order::CountAndDuration | Order::Duration | Order::FailureStreak => {}
        }
        self.count += 1;
        self.duration_ms += u64::from(ms);
    }

    fn compare(&self, other: &Self, order: Order) -> Ordering {
        match order {
            Order::Count | Order::CountAndDuration | Order::FailureStreak => {
                self.count.cmp(&other.count)
            }
            Order::Duration => self.duration_ms.cmp(&other.duration_ms),
            Order::MaxDuration => self.detail.cmp(&other.detail),
            Order::FailureRate => {
                // Compare exact fractions. Both factors are bounded by MAX_ROWS.
                let left = u64::from(self.count) * u64::from(other.detail);
                let right = u64::from(other.count) * u64::from(self.detail);
                left.cmp(&right)
            }
        }
    }
}

type Group = (String, Totals);

// Break ties by name even if only one of the tied groups can be kept.
fn rank_by(order: Order) -> impl Fn(&Group, &Group) -> Ordering + Copy {
    move |(name_a, a), (name_b, b)| b.compare(a, order).then_with(|| name_a.cmp(name_b))
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Bucket {
    pub signature: String,
    pub count: u32,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u32>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Summary<T = Vec<Bucket>, Q = Ranking> {
    pub rows: u64,
    pub matched: u64,
    pub groups: usize,
    pub top: T,
    #[serde(flatten)]
    criteria: Q,
    #[serde(default, skip_serializing_if = "JsonIntegers::is_numbers")]
    output_integers: JsonIntegers,
    pub input_bytes: u64,
}
// Every job sharing this scan still gets its own request key and answer.
pub struct Evidence {
    pub summary: String,
    pub input_digest: InputSha256,
    pub waiting: bool,
}

// A shift in the mix can change the pooled mean or membership with no
// individual deltas. Keep the review decision independent of the group count.
pub(crate) struct Outcome {
    counts: ReportCounts,
    pub(crate) waiting: bool,
}

struct Input {
    rows: u64,
    bytes: u64,
}

pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
pub(crate) fn validate_name(name: &str) -> Result<()> {
    ensure!(
        valid_id(name) && name.ends_with(".jsonl"),
        "only a flat .jsonl name in inputs is allowed"
    );
    Ok(())
}
pub fn open_input(home: &Path, name: &str) -> Result<fs::File> {
    validate_name(name)?;
    let dir = home.join("inputs");
    ensure!(
        fs::symlink_metadata(&dir)?.is_dir(),
        "inputs must be a real directory"
    );
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name))
        .context("cannot open input")?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1 && meta.len() <= MAX_INPUT,
        "expected a single-link regular file <= 32 MiB"
    );
    Ok(file)
}
pub fn scan(home: &Path, name: &str, plan: &Plan, integers: JsonIntegers) -> Result<Evidence> {
    let ((summary, outcome), input_digest) =
        input::hashed(&mut open_input(home, name)?, |mut reader| {
            summarize(&mut reader, plan, integers)
        })?;
    Ok(Evidence {
        summary,
        input_digest,
        waiting: outcome.waiting,
    })
}

// Both embedded and CLI executions publish only complete, checked output.
pub fn run_local(
    input: &mut dyn Read,
    local: &Local,
    integers: JsonIntegers,
    expected: Option<&InputSha256>,
) -> Result<Vec<u8>> {
    let run = |mut reader: &mut dyn Read| run_source(&mut reader, local, integers);
    match expected {
        Some(digest) => input::verified(input, digest, run),
        None => run(input),
    }
}

pub(crate) fn run_source(
    reader: &mut dyn Source,
    local: &Local,
    integers: JsonIntegers,
) -> Result<Vec<u8>> {
    match local {
        Local::Rows(rows) => select(reader, rows, integers),
        Local::Report(plan) => {
            ensure!(!plan.wait, "use submit for scripts with await");
            let mut bytes = Vec::with_capacity(128);
            write_summary(reader, plan, integers, Some(&mut bytes))?;
            bytes.push(b'\n');
            Ok(bytes)
        }
    }
}

pub fn run_parts<R: Read>(
    inputs: impl Iterator<Item = Result<InputPart<R>>>,
    local: &Local,
    integers: JsonIntegers,
) -> Result<Vec<u8>> {
    run_source(
        &mut Parts {
            inputs,
            receipts: None,
        },
        local,
        integers,
    )
}

pub fn scan_parts<R: Read>(
    inputs: impl Iterator<Item = Result<InputPart<R>>>,
    plan: &Plan,
) -> Result<(String, bool, Vec<InputSha256>)> {
    let mut receipts = Vec::new();
    let mut source = Parts {
        inputs,
        receipts: Some(&mut receipts),
    };
    let (summary, outcome) = summarize(&mut source, plan, JsonIntegers::Numbers)?;
    Ok((summary, outcome.waiting, receipts))
}

// Keep native counts alongside the encoded report until the caller chooses
// what it needs. The full validation path is identical for both consumers.
pub fn read_counted(
    mut input: &mut dyn Read,
    plan: &Plan,
    integers: JsonIntegers,
) -> Result<(String, ReportCounts)> {
    let (summary, outcome) = summarize(&mut input, plan, integers)?;
    Ok((summary, outcome.counts))
}

pub(crate) fn summarize(
    reader: &mut dyn Source,
    plan: &Plan,
    integers: JsonIntegers,
) -> Result<(String, Outcome)> {
    let mut bytes = Vec::with_capacity(128);
    let outcome = write_summary(reader, plan, integers, Some(&mut bytes))?;
    Ok((String::from_utf8(bytes)?, outcome))
}

// For native counts, run the same ranking and serializer against the same
// byte budget without allocating a JSON buffer.
pub(crate) fn counts(
    reader: &mut dyn Source,
    plan: &Plan,
    integers: JsonIntegers,
) -> Result<ReportCounts> {
    Ok(write_summary(reader, plan, integers, None)?.counts)
}

// A fresh budget applies to each summary, independent of the surrounding
// envelope. On error the caller discards the incomplete frame or batch.
pub(crate) fn append_summary(
    input: &[u8],
    plan: &Plan,
    integers: JsonIntegers,
    bytes: &mut Vec<u8>,
) -> Result<()> {
    write_summary(&mut input::Inline(input), plan, integers, Some(bytes))?;
    Ok(())
}

fn write_summary(
    reader: &mut dyn Source,
    plan: &Plan,
    integers: JsonIntegers,
    bytes: Option<&mut Vec<u8>>,
) -> Result<Outcome> {
    ensure!(
        !plan.needs_partial_receipts() || reader.approved_partials(),
        "comparison against the original producer requires approved partial receipts"
    );
    let out = SummaryBytes {
        bytes,
        integers,
        remaining: MAX_SUMMARY,
    };
    match &plan.query {
        Query::Ci(ranking) => fold_ci(reader, *ranking, plan.limit)?.encode(plan, out, false),
        Query::Records(cols) => records::summarize(reader, cols, plan, out),
    }
}

// An all-groups list can be much larger than a checkpoint. Stop writing at
// the byte budget, including escapes, criteria and quotes on wide integers.
struct SummaryBytes<'a> {
    bytes: Option<&'a mut Vec<u8>>,
    integers: JsonIntegers,
    remaining: usize,
}

impl Write for SummaryBytes<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    // Every chunk is accepted in full or rejected at the budget.
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        if buf.len() > self.remaining {
            return Err(io::Error::other("summary over 8 KiB"));
        }
        self.remaining -= buf.len();
        if let Some(bytes) = &mut self.bytes {
            bytes.extend_from_slice(buf);
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Count the bound criteria using the script's own output format.
pub(crate) fn check_bound_criteria(
    cols: &crate::plan::Columns,
    integers: JsonIntegers,
    limit: GroupLimit,
) -> Result<()> {
    let counter = SummaryBytes {
        bytes: None,
        integers,
        remaining: MAX_SUMMARY,
    };
    let mut encoder = serde_json::Serializer::with_formatter(counter, integers);
    match cols.serialize(&mut encoder) {
        // This counter's only I/O error is exhausting its byte budget.
        Err(e) if e.is_io() => anyhow::bail!("bound criteria alone exceed the 8 KiB summary limit"),
        result => result?,
    }
    // Even the two-list form with both counts, limit and encoding
    // marker needs less than 512 bytes beyond the criteria when empty.
    if encoder.into_inner().remaining < 512 {
        records::check_minimum(cols, integers, limit)?;
    }
    Ok(())
}

impl<T: Serialize, Q: Serialize> Summary<T, Q> {
    fn encode(
        mut self,
        plan: &Plan,
        out: SummaryBytes<'_>,
        overall_changed: bool,
    ) -> Result<Outcome> {
        // Persist the script's requirement even when the submitting client
        // uses numbers. A per-reader preference never changes an old job.
        self.output_integers = plan.output_integers;
        let integers = self.output_integers.with_request(out.integers);
        let mut serializer = serde_json::Serializer::with_formatter(out, integers);
        self.serialize(&mut serializer)?;
        Ok(Outcome {
            counts: ReportCounts {
                matched: self.matched,
                groups: self.groups,
            },
            waiting: plan.wait && (self.groups > 0 || overall_changed),
        })
    }
}

impl Input {
    fn finish<T, Q>(self, matched: u64, groups: usize, top: T, criteria: Q) -> Summary<T, Q> {
        Summary {
            rows: self.rows,
            matched,
            groups,
            top,
            criteria,
            output_integers: JsonIntegers::Numbers,
            input_bytes: self.bytes,
        }
    }
}

type Groups<T> = HashMap<String, T, std::hash::RandomState>;

fn entry<'a, T: Default>(groups: &'a mut Groups<T>, key: Cow<'_, str>) -> &'a mut T {
    match key {
        Cow::Borrowed(s) => groups.entry_ref(s).or_default(),
        Cow::Owned(s) => groups.entry(s).or_default(),
    }
}

fn keep_best<T>(items: &mut Vec<T>, limit: usize, cmp: impl Fn(&T, &T) -> Ordering + Copy) {
    if items.len() > limit {
        items.select_nth_unstable_by(limit, cmp);
        items.truncate(limit);
    }
    items.sort_unstable_by(cmp);
}

enum Line<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
}

// A complete input may lend an unterminated last line directly.
// A streaming reader keeps the prefix for the bounded read below.
fn lines(bytes: &[u8], last: bool, line: &mut dyn FnMut(Line<'_>) -> Result<()>) -> Result<usize> {
    // Check a whole window at once. A split code point or a bad
    // later row must not change which record fails first.
    let text = std::str::from_utf8(bytes).ok();
    let mut rest = bytes;
    let mut start = 0;
    while !rest.is_empty() {
        let end = start + rest.skip_until(b'\n')?;
        if !last && bytes[end - 1] != b'\n' {
            break;
        }
        // Newline boundaries and the end of a valid window delimit valid text.
        line(match text {
            Some(s) => Line::Text(&s[start..end]),
            None => Line::Bytes(&bytes[start..end]),
        })?;
        start = end;
    }

    Ok(start)
}

fn read_lines(
    input: input::Block<'_>,
    scratch: &mut Vec<u8>,
    line: &mut dyn FnMut(Line<'_>) -> Result<()>,
) -> Result<()> {
    let input = match input {
        input::Block::Stream(input) => input,
        input::Block::Bytes(bytes) => return lines(bytes, true, line).map(|_| ()),
    };
    let mut reader = BufReader::with_capacity(32768, input);
    loop {
        let bytes = match reader.fill_buf() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if bytes.is_empty() {
            return Ok(());
        }
        let start = lines(bytes, false, line)?;
        // Consume only the complete lines. The bounded read below must
        // still see the entire prefix of a split or unterminated line.
        let split = start != bytes.len();
        reader.consume(start);
        if split {
            scratch.clear();
            reader
                .by_ref()
                .take((ROW_LIMIT + 1) as u64)
                .read_until(b'\n', scratch)?;
            line(Line::Bytes(scratch))?;
        }
    }
}

// The final count is local to one source, independent of the
// accumulator. Decode it once at the end of each counted part.
fn check_row_count(line: &[u8], actual: u64) -> Result<()> {
    let (tag, expected): (String, u64) =
        serde_json::from_slice(line).context("invalid final row count")?;
    ensure!(tag == COUNT_TAG, "invalid final row count tag");
    ensure!(
        actual == expected,
        "row count mismatch: final count {expected}, read {actual}"
    );
    Ok(())
}

// All sources share the same input accounting. Only saved jobs and callers
// checking a particular input need to hash the original bytes.
fn visit(
    source: &mut dyn Source,
    counted: bool,
    mut row: impl FnMut(&str, u64) -> Result<()>,
) -> Result<Input> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut rows, mut bytes) = (0u64, 0u64);
    let mut scratch = Vec::new();
    source.each(&mut |input| {
        let before = rows;
        let mut ended = false;
        read_lines(input, &mut scratch, &mut |record| {
            let line = match record {
                Line::Text(text) => text.as_bytes(),
                Line::Bytes(bytes) => bytes,
            };
            let n = line.len();
            bytes += n as u64;
            ensure!(
                n <= ROW_LIMIT && bytes <= MAX_INPUT,
                "input budget exceeded on row {}",
                rows + 1
            );
            ensure!(Instant::now() < deadline, "scan deadline exceeded");
            if counted {
                ensure!(!ended, "unexpected data after final row count");
                // A data row is always an object. The final array belongs to
                // this source alone, even when groups span several files.
                if line.trim_ascii_start().starts_with(b"[") {
                    check_row_count(line, rows - before)?;
                    ended = true;
                    return Ok(());
                }
            }
            rows += 1;
            ensure!(
                rows <= u64::from(MAX_ROWS),
                "input budget exceeded on row {rows}"
            );
            // The decoder may skip unused strings. Split lines or windows
            // with invalid UTF-8 still need a complete check in row order.
            let text = match record {
                Line::Text(text) => text,
                Line::Bytes(bytes) => std::str::from_utf8(bytes)
                    .with_context(|| format!("invalid record at row {rows}"))?,
            };
            row(text, rows)
        })?;
        if counted {
            ensure!(ended, "missing final row count");
        } else {
            ensure!(rows > before, "empty input");
        }
        Ok(())
    })?;
    Ok(Input { rows, bytes })
}

fn fold_ci(reader: &mut dyn Source, ranking: Ranking, limit: GroupLimit) -> Result<Summary> {
    let GroupLimit::Top(limit) = limit else {
        anyhow::bail!("CI rankings require a numeric limit");
    };
    let Ranking { order, filter } = ranking;
    let mut counts = Groups::<Totals>::default();
    let minimum = filter.min_duration_ms.map_or(0, |ms| ms.get());
    let input = visit(reader, false, |line, rows| {
        let row: Event<'_> =
            serde_json::from_str(line).with_context(|| format!("invalid CI JSON at row {rows}"))?;
        ensure!(valid_key(&row.signature), "invalid signature on row {rows}");
        if row.duration_ms < minimum
            || (filter.failed_only && !matches!(row.status, Status::Failed))
            || (order.needs_all_attempts() && matches!(row.status, Status::Skipped))
        {
            return Ok(());
        }
        // For a streak, membership means the last executed attempt failed.
        // A pass drops both the count and the duration, even across other tests.
        if order == Order::FailureStreak && matches!(row.status, Status::Passed) {
            counts.remove(row.signature.as_ref());
            return Ok(());
        }
        entry(&mut counts, row.signature).record(order, row.status, row.duration_ms);
        ensure!(
            counts.len() <= GROUP_LIMIT,
            "too many distinct signatures (max 2048)"
        );
        Ok(())
    })?;
    // Passing attempts may precede the first failure. Keep them during
    // the scan, then omit groups with no failures from a rate report.
    let mut ranked: Vec<_> = counts.into_iter().filter(|(_, t)| t.count != 0).collect();
    let groups = ranked.len();
    let matched = ranked.iter().map(|(_, t)| u64::from(t.count)).sum();
    let rank = rank_by(order);
    if order == Order::CountAndDuration && groups > 1 {
        // Put the count winner first. Keep the best remaining group only
        // if it beats that winner on total time, including the name tie-break.
        let (_, first, rest) = ranked.select_nth_unstable_by(0, rank);
        let by_time = rank_by(Order::Duration);
        let (_, second, _) = rest.select_nth_unstable_by(0, by_time);
        let distinct = by_time(second, first).is_lt();
        ranked.truncate(1 + usize::from(distinct));
    } else {
        keep_best(&mut ranked, limit, rank);
    }
    let top = ranked
        .into_iter()
        .map(|(signature, totals)| Bucket {
            signature,
            count: totals.count,
            duration_ms: totals.duration_ms,
            max_duration_ms: (order == Order::MaxDuration).then_some(totals.detail),
            attempts: (order == Order::FailureRate).then_some(totals.detail),
        })
        .collect();
    Ok(input.finish(matched, groups, top, ranking))
}

#[cfg(test)]
struct Analysis {
    summary: Summary,
    digest: InputSha256,
}

#[cfg(test)]
fn fold(mut reader: impl BufRead, plan: &Plan) -> Result<Analysis> {
    let Query::Ci(ranking) = plan.query else {
        panic!("expected CI fixture")
    };
    let (summary, digest) = input::hashed(&mut reader, |mut input| {
        fold_ci(&mut input, ranking, plan.limit)
    })?;
    Ok(Analysis { summary, digest })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan;
    #[test]
    fn signature_storage() {
        let plain = r#"{"signature":"构建","status":"failed","duration_ms":3}"#;
        let escaped = r#"{"signature":"\u6784\u5efa","status":"failed","duration_ms":3}"#;
        let first: Event<'_> = serde_json::from_str(plain).unwrap();
        let second: Event<'_> = serde_json::from_str(escaped).unwrap();
        assert!(matches!(first.signature, Cow::Borrowed("构建")));
        assert!(matches!(second.signature, Cow::Owned(_)));
        assert_eq!(first.signature, second.signature);

        let plan = plan::compile(&plan::DEFAULT.replace("failed, 5", "failed, 2")).unwrap();
        let scan = |data: &str| fold(data.as_bytes(), &plan);
        let input = format!("{plain}\n{escaped}\n{plain}\n");
        let all_plain = scan(&format!("{plain}\n").repeat(3)).unwrap();
        // The byte digest covers the original spelling before decoding.
        assert_ne!(all_plain.digest, scan(&input).unwrap().digest);
        let mut rows = input;
        for name in ["z", "x", "a", "b"] {
            rows.push_str(&plain.replace("构建", name));
            rows.push('\n');
        }
        let s = scan(&rows).unwrap().summary;
        assert_eq!((s.groups, s.matched, s.top.len()), (5, 7, 2));
        assert_eq!(s.top[0].signature, "构建");
        assert_eq!((s.top[0].count, s.top[0].duration_ms), (3, 9));
        assert_eq!(s.top[1].signature, "a");

        // A filtered row is still validated.
        let invalid = r#"{"signature":" ","status":"passed","duration_ms":3}"#;
        assert!(matches!(scan(invalid), Err(e) if e.to_string() == "invalid signature on row 1"));
    }

    #[test]
    fn ranks_and_filters() {
        let data = include_bytes!("../examples/ci.jsonl");
        let a = fold(&data[..], &plan::compile(plan::DEFAULT).unwrap()).unwrap();
        assert_eq!(
            (a.summary.rows, a.summary.matched, a.summary.groups),
            (6, 4, 3)
        );
        assert_eq!(a.summary.top[0].duration_ms, 1560);
        let b = fold(
            &data[..],
            &plan::compile(include_str!("../examples/summary.mica")).unwrap(),
        )
        .unwrap();
        assert_eq!(b.summary.top[0].signature, "db-unavailable");
        assert_eq!(a.digest, b.digest);
    }
    #[test]
    fn leaders_match_independent_rankings() {
        let leaders = include_str!("../examples/leaders.mica");
        let rare = include_str!("../examples/rare-failure.jsonl");
        let ties = r#"{"status":"failed","signature":"z","duration_ms":4294967295}
{"status":"failed","signature":"z","duration_ms":1}
{"status":"failed","signature":"z","duration_ms":0}
{"status":"failed","signature":"a","duration_ms":2147483648}
{"status":"failed","signature":"a","duration_ms":2147483648}
{"status":"passed","signature":"a","duration_ms":4294967295}
{"status":"skipped","signature":"a","duration_ms":4294967295}
"#;
        let compare = |src: &str, input: &str| {
            let scan =
                |script: &str| fold(input.as_bytes(), &plan::compile(script).unwrap()).unwrap();
            let mut count = scan(&src.replace("ci.leaders(failed)", "ci.top(failed, 1)"));
            let time = scan(&src.replace("ci.leaders(failed)", "ci.by_time(failed, 1)"));
            let both = scan(src);
            assert_eq!(count.digest, both.digest);
            assert_eq!(time.digest, both.digest);
            if time.summary.top != count.summary.top {
                count.summary.top.extend(time.summary.top);
            }
            count.summary.criteria.order = Order::CountAndDuration;
            assert_eq!(both.summary, count.summary);
            both.summary.top
        };
        let winners = compare(leaders, ties);
        assert_eq!(winners[0].signature, "z");
        assert_eq!(winners[1].signature, "a");
        assert_eq!(winners[1].duration_ms, 1_u64 << 32);
        let reversed = ties.lines().rev().collect::<Vec<_>>().join("\n");
        assert_eq!(compare(leaders, &reversed), winners);
        assert_eq!(compare(leaders, &ties.replace("\"z\"", "\"A\"")).len(), 1);
        assert_eq!(compare(leaders, rare)[1].signature, "schema-migration");
        for (ms, length) in [(8000, 1), (8001, 0)] {
            let source = leaders.replace(
                "failed = ci.failed(rows)",
                &format!("f = ci.failed(rows)\nfailed = ci.at_least_ms(f, {ms})"),
            );
            assert_eq!(compare(&source, rare).len(), length);
        }
    }

    #[test]
    fn streaks_end_on_pass() {
        let src = include_str!("../examples/streaks.mica");
        let data = br#"{"signature":"a","status":"failed","duration_ms":10}
{"signature":"b","status":"failed","duration_ms":4294967295}
{"signature":"\u0061","status":"passed","duration_ms":0}
{"signature":"c","status":"failed","duration_ms":14}
{"signature":"b","status":"skipped","duration_ms":19}
{"signature":"b","status":"failed","duration_ms":1}
{"signature":"a","status":"failed","duration_ms":0}
{"signature":"c","status":"passed","duration_ms":0}
{"signature":"d","status":"failed","duration_ms":70}
{"signature":"a","status":"skipped","duration_ms":4}
"#;
        let scan = |script: &str| fold(&data[..], &plan::compile(script).unwrap()).unwrap();
        let full = scan(src);
        let limited = scan(&src.replace("rows, 5", "rows, 2"));
        assert_eq!(full.digest, limited.digest);
        assert_eq!(full.digest, scan(plan::DEFAULT).digest);
        let s = limited.summary;
        assert_eq!((s.rows, s.matched, s.groups), (10, 4, 3));
        assert_eq!(s.top, full.summary.top[..2]);
        assert_eq!(
            serde_json::to_value(s.top).unwrap(),
            serde_json::json!([
                {"signature":"b", "count":2, "duration_ms":4294967296_u64},
                {"signature":"a", "count":1, "duration_ms":0}
            ])
        );
    }

    #[test]
    fn longest_run_is_not_the_total() {
        let a = include_bytes!("../examples/steady.jsonl");
        let b = include_bytes!("../examples/burst.jsonl");
        for source in [plan::DEFAULT, include_str!("../examples/summary.mica")] {
            let plan = plan::compile(source).unwrap();
            let first = fold(&a[..], &plan).unwrap();
            let second = fold(&b[..], &plan).unwrap();
            assert_eq!(first.summary, second.summary);
            assert_ne!(first.digest, second.digest);
            assert_eq!(first.summary.top.len(), 2);
            assert_eq!(first.summary.top[0].signature, "compile");
        }
        let plan = plan::compile(include_str!("../examples/peak.mica")).unwrap();
        let report =
            |input: &[u8]| serde_json::to_value(fold(input, &plan).unwrap().summary).unwrap();
        assert_eq!(
            report(a)["top"],
            serde_json::json!([
                {"signature":"publish","count":1,"duration_ms":80,"max_duration_ms":80}
            ])
        );
        assert_eq!(
            report(b)["top"],
            serde_json::json!([
                {"signature":"compile","count":2,"duration_ms":120,"max_duration_ms":99}
            ])
        );
    }

    #[test]
    fn peak_ties_and_limits() {
        let plan = plan::compile(&plan::DEFAULT.replace("ci.top", "ci.by_max_time")).unwrap();
        let data = br#"{"status":"failed","signature":"z","duration_ms":4294967295}
{"status":"failed","signature":"z","duration_ms":1}
{"status":"failed","signature":"a","duration_ms":4294967295}
{"status":"failed","signature":"zero","duration_ms":0}
{"status":"passed","signature":"ignored","duration_ms":4294967295}
{"status":"skipped","signature":"ignored","duration_ms":4294967295}
"#;
        let summary = fold(&data[..], &plan).unwrap().summary;
        assert_eq!((summary.rows, summary.matched, summary.groups), (6, 4, 3));
        assert_eq!(summary.top[0].signature, "a");
        assert_eq!(summary.top[1].duration_ms, 1u64 << 32);
        assert_eq!(summary.top[1].max_duration_ms, Some(u32::MAX));
        assert_eq!(summary.top[2].max_duration_ms, Some(0));
        assert_eq!(size_of::<Totals>(), size_of::<(u64, u64)>());
    }

    #[test]
    fn duration_filter_precedes_grouping() {
        let data = br#"{"status":"failed","signature":"fast","duration_ms":79}
{"status":"passed","signature":"fast","duration_ms":200}
{"status":"skipped","signature":"skipped","duration_ms":90}
{"status":"failed","signature":"auth","duration_ms":79}
{"status":"failed","signature":"auth","duration_ms":80}
{"status":"failed","signature":"auth","duration_ms":81}
{"status":"failed","signature":"cart","duration_ms":4294967295}
"#;
        let script = include_str!("../examples/latency.mica");
        let scan = |src: &str| fold(&data[..], &plan::compile(src).unwrap()).unwrap();
        let filtered = scan(script);
        let original = scan(plan::DEFAULT);
        assert_eq!(filtered.digest, original.digest);
        assert_eq!(filtered.summary.input_bytes, data.len() as u64);
        let old = serde_json::to_value(original.summary).unwrap();
        assert!(old.get("min_duration_ms").is_none());
        let _: Summary = serde_json::from_value(old).unwrap();
        let summary = filtered.summary;
        assert_eq!((summary.rows, summary.matched, summary.groups), (7, 3, 2));
        assert_eq!(summary.top[0].signature, "auth");
        assert_eq!((summary.top[0].count, summary.top[0].duration_ms), (2, 161));
        for rank in ["ci.by_time", "ci.by_max_time"] {
            let src = script.replace("ci.top", rank).replace("slow, 5", "slow, 1");
            let s = scan(&src).summary;
            assert_eq!((s.matched, s.groups, s.top.len()), (3, 2, 1));
            assert_eq!(s.top[0].signature, "cart");
        }
        let all = script
            .replace("failed = ci.failed(rows)\n", "")
            .replace("(failed, 80)", "(rows, 80)");
        assert_eq!(scan(&all).summary.matched, 5);
        assert_eq!(scan(&script.replace("80", "4294967295")).summary.matched, 1);
    }

    #[test]
    fn failure_rates() {
        let source = include_str!("../examples/rate.mica");
        let plan = plan::compile(source).unwrap();
        let rows = br#"{"status":"passed","signature":"ok","duration_ms":3}
{"status":"skipped","signature":"skip","duration_ms":0}
{"status":"passed","signature":"z","duration_ms":500}
{"status":"failed","signature":"z","duration_ms":10}
{"status":"skipped","signature":"a","duration_ms":0}
{"status":"failed","signature":"a","duration_ms":15}
{"status":"failed","signature":"a","duration_ms":25}
{"status":"passed","signature":"a","duration_ms":501}
{"status":"passed","signature":"a","duration_ms":502}
"#;
        let report = fold(&rows[..], &plan).unwrap().summary;
        assert_eq!((report.rows, report.matched, report.groups), (9, 3, 2));
        assert_eq!(
            serde_json::to_value(report.top).unwrap(),
            serde_json::json!([
                {"signature":"a","count":2,"attempts":4,"duration_ms":40},
                {"signature":"z","count":1,"attempts":2,"duration_ms":10}
            ])
        );
        let one = plan::compile(&source.replace("rows, 2", "rows, 1")).unwrap();
        let report = fold(&rows[..], &one).unwrap().summary;
        assert_eq!((report.matched, report.groups, report.top.len()), (3, 2, 1));
        let only_skip = br#"{"status":"skipped","signature":"x","duration_ms":0}"#;
        let empty = fold(&only_skip[..], &plan).unwrap().summary;
        assert_eq!((empty.matched, empty.groups, empty.top.len()), (0, 0, 0));
    }

    #[test]
    fn close_rates() {
        // Cross products differ by one and exceed u32. No large input needed.
        let ratio = |count, attempts| Totals {
            count,
            detail: attempts,
            duration_ms: 0,
        };
        let a = ratio(100_000, 100_001);
        let b = ratio(99_999, 100_000);
        assert_eq!(a.compare(&b, Order::FailureRate), Ordering::Greater);
        assert_eq!(b.compare(&a, Order::FailureRate), Ordering::Less);
    }

    #[test]
    fn bounds() {
        let p = plan::compile(plan::DEFAULT).unwrap();
        let event = r#"{"signature":"x","status":"failed","duration_ms":1}"#;
        let exact = format!("{event:width$}\n", width = ROW_LIMIT - 1);
        assert!(fold(exact.as_bytes(), &p).is_ok());
        let too_long = format!(" {exact}");
        // Two complete rows, a third across the 32 KiB buffer boundary
        // and an unterminated final row. Count every byte exactly once.
        let prefix = format!("{exact}{event}\r\n");
        let data = format!("{prefix}{exact}{event}");
        let scan = fold(data.as_bytes(), &p).unwrap();
        assert_eq!(scan.summary.rows, 4);
        assert_eq!(scan.digest, InputSha256::of(data.as_bytes()));
        let over = format!("{prefix}{too_long}{event}");
        let err = fold(over.as_bytes(), &p).err().unwrap();
        assert_eq!(err.to_string(), "input budget exceeded on row 3");
        for split in [0, ROW_LIMIT - 1] {
            let (a, b) = too_long.as_bytes().split_at(split);
            assert!(fold(a.chain(b), &p).is_err());
        }
        for data in [
            "".to_string(),
            "x".repeat(ROW_LIMIT + 1),
            "{}".into(),
            (0..=GROUP_LIMIT)
                .map(|i| {
                    format!("{{\"signature\":\"e{i}\",\"status\":\"failed\",\"duration_ms\":1}}\n")
                })
                .collect(),
        ] {
            assert!(fold(data.as_bytes(), &p).is_err());
        }
        for name in ["/tmp/a", "..", "no/name", "é", "", "bad\n"] {
            assert!(!valid_id(name))
        }
    }
}

#[cfg(test)]
mod scan_cost;
