//! Compute the same request ID before submission and after a scan. The
//! request binds an input and a job. The program digest covers the typed
//! plan and output mode separately. Only an explicit saved reference
//! invokes the host's report loader. No input files are opened here.
use crate::{
    parts, plan, stream, FieldType, InputSha256, IntegerBounds, JsonIntegers, MeanBound, PartList,
    PartialList, Program, ReplyMode, Template, TopRange,
};
use anyhow::{ensure, Context, Result};
use serde::{de::DeserializeSeed, Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

/// Host-side request identity for one checked, bound report. Can include
/// an `await`. Holds the source and arguments, never the input rows.
#[derive(PartialEq, Eq)]
pub struct RequestPlan {
    bytes: Vec<u8>,
    inputs: Inputs,
    reply: Option<ReplyMode>,
    selected: Box<[TopRange]>,
}

#[derive(PartialEq, Eq)]
enum Inputs {
    Files,
    FilesOrReceipts,
    Receipts,
}

/// Reuse a synchronous report for handoffs with different arguments. Only
/// hosts that need request IDs have to keep the original source available.
/// For a stored job with `await`, use [RequestPlan::compile_with_digest].
pub struct ReportTemplate<'a> {
    source: &'a str,
    prepared: plan::Prepared,
}

impl<'a> ReportTemplate<'a> {
    /// Prepare a report without reading input or retaining any bindings.
    pub fn compile(source: &'a str) -> Result<Self> {
        Self::new(source, Template::compile(source)?)
    }

    /// Check fields once. The lookup is not retained.
    pub fn compile_for(
        source: &'a str,
        lookup: impl Fn(&str) -> Option<FieldType>,
    ) -> Result<Self> {
        Self::new(source, Template::compile_for(source, lookup)?)
    }

    /// Verify the producer's output schema once. Check bound share
    /// thresholds and report arguments on each call to [Self::bind].
    /// See [Program::requires_partial_receipts] before choosing an input.
    pub fn compile_from_partials(source: &'a str, producer: &Program) -> Result<Self> {
        Self::new(source, Template::compile_from_partials(source, producer)?)
    }

    fn new(source: &'a str, template: Template) -> Result<Self> {
        let Template(prepared) = template;
        ensure!(prepared.is_report(), "request IDs require a report");
        Ok(Self { source, prepared })
    }

    /// Return the program to inspect, request plan and program_sha256 for
    /// exactly one binding. Accepts the same checked arguments as [Template::bind].
    /// [Program::run] keeps the pinned output mode.
    pub fn bind(
        &self,
        values: &[&str],
        output: JsonIntegers,
    ) -> Result<(Program, RequestPlan, String)> {
        self.bind_args(plan::arguments(values)?, output)
    }

    /// As in [Template::bind_with_reports]. No callback or source report
    /// bytes are kept after binding. Inspect the checked reference IDs and
    /// digest in [Program::report_spec] before using the program.
    pub fn bind_with_reports(
        &self,
        values: &[&str],
        output: JsonIntegers,
        load: impl Fn(&ExpectedRequest) -> Result<String>,
    ) -> Result<(Program, RequestPlan, String)> {
        self.bind_args(plan::arguments_with_reports(values, &load)?, output)
    }

    /// Check independently bound reports as in [Template::bind_checked_with_reports].
    /// Trusted `name@digest=HEX` arguments approve the exact bytes of same-name
    /// inline values. The host supplies the digest separately from the proposal.
    /// For a trusted source, pass the same template twice and supply the
    /// approved values independently. A mismatch returns no handoff.
    /// The pinned program, request plan and digest all describe the checked
    /// candidate. Each matching saved parameter uses a single snapshot.
    /// The host still approves the output format and input identity separately.
    pub fn bind_checked_with_reports(
        &self,
        values: &[&str],
        approved: &Self,
        approved_values: &[&str],
        output: JsonIntegers,
        load: impl Fn(&ExpectedRequest) -> Result<String>,
    ) -> Result<(Program, RequestPlan, String)> {
        let (local, args) =
            self.prepared
                .bind_checked(values, &approved.prepared, approved_values, &load)?;
        self.describe(local, &args, output)
    }

    fn bind_args(
        &self,
        args: plan::Arguments<'_>,
        output: JsonIntegers,
    ) -> Result<(Program, RequestPlan, String)> {
        self.describe(self.prepared.bind(&args)?, &args, output)
    }

    fn describe(
        &self,
        local: plan::Local,
        args: &plan::Arguments<'_>,
        output: JsonIntegers,
    ) -> Result<(Program, RequestPlan, String)> {
        let (requests, digest) = RequestPlan::describe(self.source, args, &local, output)?;
        Ok((
            Program::local(local)?.pin_output(output, &digest),
            requests,
            digest,
        ))
    }
}

/// Compare both fields with a receipt before acting on that job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExpectedRequest {
    pub id: String,
    pub request: String,
}

fn reviewed_mean_bound(value: &Value) -> Result<MeanBound> {
    if let Some(ratio) = value.as_object() {
        ensure!(
            ratio.len() == 2,
            "expected a mean numerator and denominator"
        );
        Ok(MeanBound::Ratio {
            numerator: crate::integers::WideField("numerator").deserialize(&value["numerator"])?,
            denominator: std::num::NonZeroU32::deserialize(&value["denominator"])?,
        })
    } else {
        Ok(MeanBound::Integer(
            crate::integers::WideField("mean").deserialize(value)?,
        ))
    }
}

fn position_list(summary: &Value) -> Result<&[Value]> {
    let bounded = summary["reply"] == "bounded_positions";
    ensure!(
        (bounded || summary["reply"] == "positions") && summary["output_integers"] == "quote_wide",
        "expected a positions report with quote_wide"
    );
    ensure!(
        bounded == summary.get("require_selected").is_some()
            && (bounded || summary.get("selected_limits").is_none()),
        "expected the original selected ranges and limits"
    );
    summary["top"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= plan::GROUP_LIMIT)
        .map(Vec::as_slice)
        .context("positions need one nonempty top list")
}

// Decode only bounded one-based positions. They index the exact array
// covered by the review, not the pre-limit group count or a rank field.
fn checked_positions(summary: &Value, answer: &str) -> Result<Vec<u16>> {
    let top = position_list(summary)?;
    ensure!(answer.len() <= 4096, "answer exceeds 4096 bytes");
    let positions: Vec<u16> =
        serde_json::from_str(answer).context("expected a JSON array of one-based positions")?;
    let mut previous = 0;
    for &position in &positions {
        ensure!(
            position > previous && usize::from(position) <= top.len(),
            "positions must be strictly increasing within 1..{}",
            top.len()
        );
        previous = position;
    }
    if summary["reply"] == "bounded_positions" {
        let limits = summary
            .get("selected_limits")
            .unwrap_or(&summary["require_selected"])
            .as_object()
            .filter(|m| !m.is_empty())
            .context("missing selected limits")?;
        // Read each needed measure once even if all three are checked.
        let mean = limits.contains_key("mean");
        ensure!(
            limits.get("mean") == summary["require_selected"].get("mean"),
            "expected the original selected mean range"
        );
        let need_sum = mean || limits.contains_key("sum");
        let need_count = mean || limits.contains_key("count");
        let mut sum = 0_i128;
        let mut count = 0_i64;
        for &position in &positions {
            let item = &top[usize::from(position) - 1];
            if need_sum {
                sum += i128::from(crate::integers::WideField("sum").deserialize(&item["sum"])?);
            }
            if need_count {
                let n = u32::deserialize(&item["count"])?;
                ensure!(!mean || n > 0, "selected(.mean) needs positive counts");
                count += i64::from(n);
            }
        }
        for (field, bounds) in limits {
            let total = match field.as_str() {
                "sum" => sum,
                "count" => i128::from(count),
                "mean" => {
                    ensure!(count > 0, "selected(.mean) needs a nonempty selection");
                    let range = IntegerBounds {
                        min: reviewed_mean_bound(&bounds["min"])?,
                        max: reviewed_mean_bound(&bounds["max"])?,
                    };
                    ensure!(
                        range.contains_mean(sum, count),
                        "jsonl.require_range: selected(.mean) outside required range"
                    );
                    continue;
                }
                _ => anyhow::bail!("unknown selected measure"),
            };
            let integer = |value: &Value| {
                crate::integers::WideField(field)
                    .deserialize(value)
                    .map(i128::from)
            };
            let (min, max) = (integer(&bounds["min"])?, integer(&bounds["max"])?);
            ensure!(
                (min..=max).contains(&total),
                "jsonl.require_range: selected(.{field}) outside required range {min}..{max}"
            );
        }
    }
    Ok(positions)
}

impl ExpectedRequest {
    fn check_waiting(&self, job: &Value) -> Result<()> {
        ensure!(
            job["id"] == self.id
                && job["request"] == self.request
                && job["state"] == "waiting"
                && job["answer"].is_null(),
            "expected the approved waiting job"
        );
        Ok(())
    }

    fn review_list(&self, job: &Value, answer: &str) -> Result<(String, Vec<u16>)> {
        let expires = match job.get("expires_at_ms").context("missing job deadline")? {
            Value::Null => None,
            value => Some(value.as_i64().context("invalid job deadline")?),
        };
        let (digest, positions) = self.review(
            Some((job["input"].clone(), expires)),
            job["summary"].clone(),
            answer,
        )?;
        Ok((digest, positions.context("expected a positions report")?))
    }

    /// Turn a set of named grouping keys into the exact `(answer, review_sha256)`
    /// for `resolve`. Each object must have exactly the delivered grouping
    /// fields, with text or signed integer values (including wide integers).
    /// Keys must be distinct and present in this waiting job's list. The
    /// answer follows list order regardless of the order of the supplied keys.
    pub fn review_by_keys(&self, waiting: &Value, keys: &[Value]) -> Result<(String, String)> {
        self.check_waiting(waiting)?;
        let summary = &waiting["summary"];
        let top = position_list(summary)?;
        ensure!(keys.len() <= top.len(), "more keys than delivered entries");
        let columns = plan::review_columns(summary)?;
        let mut index = HashMap::with_capacity(top.len());
        for (i, item) in top.iter().enumerate() {
            let key = stream::reference_key(&item["key"], &columns)?;
            ensure!(
                index.insert(key, i + 1).is_none(),
                "duplicate delivered key"
            );
        }
        let mut positions = Vec::with_capacity(keys.len());
        for (i, selection) in keys.iter().enumerate() {
            let key = stream::named_key(selection, &columns)
                .with_context(|| format!("invalid selected key {}", i + 1))?;
            positions.push(
                index
                    .remove(&key)
                    .with_context(|| format!("selected key {} missing or repeated", i + 1))?,
            );
        }
        positions.sort_unstable();
        let answer = serde_json::to_string(&positions)?;
        let (digest, _) = self.review_list(waiting, &answer)?;
        Ok((answer, digest))
    }

    /// Recover the chosen items from the completed job returned by `show`.
    /// Pass the original `job:` digest sent to `resolve`. Recheck the whole
    /// list before using any positions, even if the receipt still matches.
    /// The returned items retain key components and quoted wide integers.
    pub fn selected_items<'a>(
        &self,
        job: &'a Value,
        review_sha256: &str,
    ) -> Result<Vec<&'a Value>> {
        ensure!(
            job["id"] == self.id && job["request"] == self.request && job["state"] == "done",
            "expected the approved completed job"
        );
        let answer = job["answer"]
            .as_str()
            .context("job has no positions reply")?;
        self.reviewed_items(job, answer, review_sha256)
    }

    /// Use the waiting job you kept at review time instead of fetching it again.
    /// Supply the exact answer and `job:` digest sent to `resolve`, independently
    /// of the receipt returned with `confirm_review`. The receipt must come
    /// from the intended runtime. A replay confirms the same choice and
    /// does not authorize a second external action.
    pub fn confirmed_items<'a>(
        &self,
        waiting: &'a Value,
        answer: &str,
        review_sha256: &str,
        receipt: &Value,
    ) -> Result<Vec<&'a Value>> {
        self.check_waiting(waiting)?;
        ensure!(
            receipt["id"] == self.id
                && receipt["state"] == "done"
                && receipt["committed"].is_boolean()
                && receipt["review_sha256"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(review_sha256)),
            "expected a matching review confirmation"
        );
        self.reviewed_items(waiting, answer, review_sha256)
    }

    fn reviewed_items<'a>(
        &self,
        job: &'a Value,
        answer: &str,
        review_sha256: &str,
    ) -> Result<Vec<&'a Value>> {
        let (digest, positions) = self.review_list(job, answer)?;
        ensure!(
            review_sha256.eq_ignore_ascii_case(&digest),
            "review SHA-256 mismatch"
        );
        let top = &job["summary"]["top"];
        Ok(positions
            .into_iter()
            .map(|i| &top[usize::from(i) - 1])
            .collect())
    }

    /// Bind a reply to the exact summary used for the decision. Pass the
    /// digest with `resolve --review-sha256`, including on retries. The
    /// host still decides whether the answer is appropriate.
    ///
    /// Hash compact UTF-8 JSON `[id,request,summary,answer]`. Sort object
    /// members recursively, keep array order and quote wide integers.
    /// The host must preserve the original integers before this call.
    pub fn review_sha256(&self, summary: Value, answer: &str) -> Result<String> {
        Ok(self.review(None, summary, answer)?.0)
    }

    /// Bind the reply to the source and deadline seen by the reviewer too.
    /// Use the public `input` and `expires_at_ms` from the same waiting job
    /// as `summary`. Preserve file order. A job without a deadline uses None.
    ///
    /// Returns `job:` followed by the digest of
    /// `[id,request,input,expires_at_ms,summary,answer]` using the same
    /// encoding as [Self::review_sha256]. Send the entire value on retries.
    pub fn review_job_sha256(
        &self,
        input: Value,
        expires_at_ms: Option<i64>,
        summary: Value,
        answer: &str,
    ) -> Result<String> {
        Ok(self
            .review(Some((input, expires_at_ms)), summary, answer)?
            .0)
    }

    fn review(
        &self,
        source: Option<(Value, Option<i64>)>,
        mut summary: Value,
        answer: &str,
    ) -> Result<(String, Option<Vec<u16>>)> {
        ensure!(stream::valid_id(&self.id), "invalid review job id");
        Self::check_request(&self.id, &self.request)?;
        ensure!(summary.is_object(), "expected the reviewed summary object");
        let positions = if summary.get("reply").is_some() {
            ensure!(
                source.is_some(),
                "positions require a job: review with the original input and deadline"
            );
            Some(checked_positions(&summary, answer)?)
        } else {
            None
        };
        // Also work when the embedding application enables preserve_order.
        summary.sort_all_objects();
        let mut hash = Sha256::new();
        let mut json = serde_json::Serializer::with_formatter(&mut hash, JsonIntegers::QuoteWide);
        let prefix = if let Some((mut input, expires)) = source {
            ensure!(
                input.is_string() || input.is_array() || input.is_object(),
                "expected the reviewed job input"
            );
            input.sort_all_objects();
            (&self.id, &self.request, input, expires, summary, answer).serialize(&mut json)?;
            "job:"
        } else {
            (&self.id, &self.request, summary, answer).serialize(&mut json)?;
            ""
        };
        Ok((format!("{prefix}{:x}", hash.finalize()), positions))
    }

    pub(crate) fn check_request(id: &str, request: &str) -> Result<()> {
        ensure!(
            request.len() == 64
                && request
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "expected a lowercase request ID for {id}"
        );
        Ok(())
    }

    pub(crate) fn checked(id: &str, request: &str) -> Result<Self> {
        ensure!(stream::valid_id(id), "invalid reference job id");
        Self::check_request(id, request)?;
        Ok(Self {
            id: id.into(),
            request: request.into(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlannedJob<'a> {
    id: String,
    #[serde(borrow)]
    input: &'a RawValue,
    #[serde(default, deserialize_with = "parts::expected_digest")]
    input_sha256: Option<InputSha256>,
    #[serde(default, deserialize_with = "deadline")]
    ttl_seconds: Option<u64>,
}

// Omission means no deadline. A supplied null must not remove one.
fn deadline<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(de).map(Some)
}

#[doc(hidden)]
pub fn validate_ttl(ttl: Option<u64>) -> Result<()> {
    if let Some(t) = ttl {
        ensure!((1..=604800).contains(&t), "ttl_seconds must be 1..604800");
    }
    Ok(())
}

impl RequestPlan {
    /// The result type of `await`, or None for a synchronous report.
    pub fn reply_mode(&self) -> Option<ReplyMode> {
        self.reply
    }

    /// Bounds on the reviewer's chosen entries, before the scan resolves
    /// shares against the totals across all matching groups.
    pub fn selected_ranges(&self) -> &[TopRange] {
        &self.selected
    }

    /// Bind a report and return its program digest, as in `check --pin`.
    /// Compare the digest with the one approved by the host.
    pub fn compile_with_digest(
        source: &str,
        values: &[&str],
        output: JsonIntegers,
    ) -> Result<(Self, String)> {
        let args = plan::arguments(values)?;
        let local = plan::prepare(source, None)?.finish(&args)?;
        Self::describe(source, &args, &local, output)
    }

    /// Predict requests for a checked partial consumer, including one
    /// that waits. Inspect and approve the bound producer separately.
    pub fn compile_from_partials(
        source: &str,
        producer: &Program,
        values: &[&str],
        output: JsonIntegers,
    ) -> Result<(Self, String)> {
        let args = plan::arguments(values)?;
        let local = plan::prepare_from_partials(source, &producer.local)?.finish(&args)?;
        Self::describe(source, &args, &local, output)
    }

    /// Check a consumer with saved references, including one that waits.
    /// Pass the producer for a paired partial check, or None for raw input.
    /// The loader has the same contract as [Template::bind_with_reports].
    pub fn compile_with_reports(
        source: &str,
        producer: Option<&Program>,
        values: &[&str],
        output: JsonIntegers,
        load: impl Fn(&ExpectedRequest) -> Result<String>,
    ) -> Result<(Self, String)> {
        let prepared = match producer {
            None => plan::prepare(source, None)?,
            Some(p) => plan::prepare_from_partials(source, &p.local)?,
        };
        let args = plan::arguments_with_reports(values, &load)?;
        let local = prepared.finish(&args)?;
        Self::describe(source, &args, &local, output)
    }

    fn describe(
        source: &str,
        args: &plan::Arguments<'_>,
        local: &plan::Local,
        output: JsonIntegers,
    ) -> Result<(Self, String)> {
        let plan::Local::Report(report) = local else {
            anyhow::bail!("request IDs require a report");
        };
        Ok((
            Self::for_report_binding(source, args, report),
            local.program_sha256(source, args, output)?,
        ))
    }

    #[doc(hidden)]
    pub fn from_binding(source: &str, args: &plan::Arguments<'_>) -> Self {
        fn field(out: &mut Vec<u8>, text: &str) {
            out.extend_from_slice(&(text.len() as u64).to_be_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        let mut bytes = Vec::with_capacity(8 + source.len());
        field(&mut bytes, source);
        if !args.is_empty() {
            bytes.extend_from_slice(b"args-v1");
            bytes.extend_from_slice(&(args.len() as u64).to_be_bytes());
            for (name, value) in args {
                if value.receipt().is_some() {
                    field(&mut bytes, &format!("{name}@report"));
                } else {
                    field(&mut bytes, name);
                }
                field(&mut bytes, value.text());
            }
        }
        Self {
            bytes,
            inputs: Inputs::Files,
            reply: None,
            selected: Box::default(),
        }
    }

    #[doc(hidden)]
    pub fn for_report_binding(
        source: &str,
        args: &plan::Arguments<'_>,
        report: &plan::Plan,
    ) -> Self {
        let mut result = Self::from_binding(source, args);
        result.reply = report.wait.then_some(match &report.query {
            plan::Query::Records(columns) => columns.reply,
            plan::Query::Ci(_) => ReplyMode::Text,
        });
        // A stored reference binds the approved receipt above and the exact
        // summary actually used. Keep the original encoding for inline args.
        if let plan::Query::Records(cols) = &report.query {
            result.selected = cols.bounds().require_selected.as_slice().into();
            for rule in &cols.per_group {
                if let Some(reference) = rule.reference.as_ref().filter(|r| r.receipt.is_some()) {
                    result.bytes.extend_from_slice(b"report-v1");
                    result
                        .bytes
                        .extend_from_slice(reference.sha256.as_str().as_bytes());
                }
            }
        }
        if report.needs_partial_receipts() {
            result.inputs = Inputs::Receipts;
        } else if plan::accepts_partials(report) {
            result.inputs = Inputs::FilesOrReceipts;
        }
        result
    }

    // Preserve every byte of the original request format, including the
    // canonical list of names and digests for a multi-file report.
    #[doc(hidden)]
    pub fn observed(
        &self,
        id: &str,
        input: &str,
        digest: &InputSha256,
        ttl: Option<u64>,
    ) -> String {
        let mut h = Sha256::new();
        for s in ["mica/v1", id, input, digest.as_str()] {
            h.update((s.len() as u64).to_be_bytes());
            h.update(s.as_bytes());
        }
        h.update(&self.bytes);
        if let Some(t) = ttl {
            h.update(b"ttl-v1");
            h.update(t.to_be_bytes());
        }
        format!("{:x}", h.finalize())
    }

    /// Expected request for an independently approved file and reply timeout.
    pub fn for_input(
        &self,
        id: &str,
        input: &str,
        digest: &InputSha256,
        ttl: Option<u64>,
    ) -> Result<String> {
        ensure!(
            self.inputs != Inputs::Receipts,
            "comparison requires approved partial receipts"
        );
        ensure!(stream::valid_id(id), "invalid job id");
        stream::validate_name(input)?;
        validate_ttl(ttl)?;
        Ok(self.observed(id, input, digest, ttl))
    }

    /// Every part must have an approved digest. Order and names matter.
    pub fn for_parts(&self, id: &str, list: &PartList, ttl: Option<u64>) -> Result<String> {
        ensure!(
            self.inputs != Inputs::Receipts,
            "comparison requires approved partial receipts"
        );
        ensure!(stream::valid_id(id), "invalid job id");
        validate_ttl(ttl)?;
        let (input, digest) = list.identity()?;
        Ok(self.observed(id, &input, &digest, ttl))
    }

    /// Bind the identities and order of all previously approved reports.
    pub fn for_partials(&self, id: &str, list: &PartialList, ttl: Option<u64>) -> Result<String> {
        ensure!(self.inputs != Inputs::Files, "partial receipts need a counted quote_wide consumer with totals(.sum, .count) and the original grouping fields or positional keys");
        ensure!(
            stream::valid_id(id) && !list.partials.iter().any(|p| p.id == id),
            "invalid job id or partial refers to its own job"
        );
        validate_ttl(ttl)?;
        let (input, digest) = list.identity()?;
        Ok(self.observed(id, &input, &digest, ttl))
    }

    /// Predict request IDs for 1..100 job objects in manifest order.
    /// A missing approval rejects the entire list. Does not create jobs.
    pub fn requests(&self, text: &str) -> Result<Vec<ExpectedRequest>> {
        self.predict(text, None)
    }

    /// Approve one merge from the producer's original file jobs. Use the
    /// result with the consumer's `for_partials` before any submission.
    /// A file and its digest may appear only once across the approved jobs.
    pub fn partial_list(&self, text: &str) -> Result<PartialList> {
        PartialList::new(self.predict(text, Some(HashSet::new()))?)
    }

    fn predict(
        &self,
        text: &str,
        mut sources: Option<HashSet<(String, String)>>,
    ) -> Result<Vec<ExpectedRequest>> {
        ensure!(text.len() <= 256 * 1024, "size limit exceeded");
        let items: Vec<&RawValue> = serde_json::from_str(text)?;
        ensure!(
            (1..=100).contains(&items.len()),
            "expected 1..100 request jobs"
        );
        let mut requests = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            let mut prepare = || -> Result<ExpectedRequest> {
                ensure!(item.get().starts_with('{'), "expected a job object");
                let job: PlannedJob = serde_json::from_str(item.get())?;
                let request = if job.input.get().starts_with('[') {
                    let list = PartList::from_json(job.input.get(), job.input_sha256.as_ref())?;
                    if let Some(seen) = &mut sources {
                        list.note_sources(seen)?;
                    }
                    self.for_parts(&job.id, &list, job.ttl_seconds)?
                } else if job.input.get().starts_with('{') {
                    ensure!(
                        sources.is_none(),
                        "partial producers require original file inputs"
                    );
                    let list = PartialList::from_json(job.input.get(), job.input_sha256.as_ref())?;
                    self.for_partials(&job.id, &list, job.ttl_seconds)?
                } else {
                    let stream::Text(input) = serde_json::from_str(job.input.get())?;
                    let digest = job
                        .input_sha256
                        .context("input_sha256 required for request")?;
                    if let Some(seen) = &mut sources {
                        parts::note_file(&input, digest.as_str(), seen)?;
                    }
                    self.for_input(&job.id, &input, &digest, job.ttl_seconds)?
                };
                Ok(ExpectedRequest {
                    id: job.id,
                    request,
                })
            };
            requests.push(prepare().with_context(|| format!("request job {}", i + 1))?);
        }
        let mut ids = HashSet::with_capacity(requests.len());
        ensure!(
            requests.iter().all(|item| ids.insert(&item.id)),
            "duplicate job id in requests"
        );
        Ok(requests)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn positions_bind_the_delivered_list() -> Result<()> {
        let ticket = ExpectedRequest::checked("review", &"a".repeat(64))?;
        let summary = json!({
            "reply":"positions", "output_integers":"quote_wide", "groups":10,
            "top":[{"key":["a,b","c"]},{"key":["a","b,c"]},{"key":["9007199254740993","c"]}]
        });
        let input = json!(["one.jsonl", "two.jsonl"]);
        let review = |answer: &str| {
            ticket.review_job_sha256(input.clone(), Some(600), summary.clone(), answer)
        };
        for answer in [
            "1", "[0]", "[1,1]", "[2,1]", "[4]", "[1.0]", r#"["1"]"#, "[true]", "[65537]", "null",
        ] {
            assert!(review(answer).is_err(), "{answer}");
        }
        assert!(review(&format!("[]{}", " ".repeat(4095))).is_err());
        assert!(ticket.review_sha256(summary.clone(), "[1,3]").is_err());
        let digest = review("[1,3]")?;
        let job = json!({
            "id":ticket.id, "request":ticket.request, "input":input, "expires_at_ms":600,
            "state":"done", "summary":summary, "answer":"[1,3]"
        });
        let chosen = ticket.selected_items(&job, &digest)?;
        assert_eq!(chosen, [&summary["top"][0], &summary["top"][2]]);
        for (field, value) in [
            ("id", json!("other")),
            ("state", json!("waiting")),
            ("answer", json!("[1]")),
            ("input", json!(["two.jsonl", "one.jsonl"])),
            ("expires_at_ms", Value::Null),
        ] {
            let mut changed = job.clone();
            changed[field] = value;
            assert!(ticket.selected_items(&changed, &digest).is_err());
        }
        let mut changed = job.clone();
        changed["summary"]["top"].as_array_mut().unwrap().swap(0, 1);
        assert!(ticket.selected_items(&changed, &digest).is_err());
        let mut none = job;
        none["answer"] = json!("[]");
        assert!(ticket.selected_items(&none, &review("[]")?)?.is_empty());
        none["summary"]["top"] = json!([]);
        assert!(ticket.selected_items(&none, &review("[]")?).is_err());
        Ok(())
    }

    #[test]
    fn review_keys_use_names_and_exact_types() -> Result<()> {
        let t = ExpectedRequest::checked("review", &"a".repeat(64))?;
        let src = r#"jsonl.group_by([.name,.account:int],.units,merged(3),2)
jsonl.require_range(selected(.sum),1,40)
await llm.analyze("positions")"#;
        let report = plan::prepare(src, None)?
            .bind(&plan::Arguments::new())?
            .into_report()?;
        let mut rows = br#"{"name":"9007199254740992","account":9007199254740993,"units":30}
{"name":"9007199254740992","account":9007199254740992,"units":20}
{"name":"a,b","account":-9223372036854775808,"units":5}
{"name":"a,b","account":-9223372036854775808,"units":0}"#
            .as_slice();
        let (text, _) = stream::read_counted(&mut rows, &report, JsonIntegers::Numbers)?;
        let summary: Value = serde_json::from_str(&text)?;
        let waiting = json!({"id":t.id,"request":t.request,"state":"waiting","input":"usage.jsonl",
                             "expires_at_ms":null,"summary":summary});
        let a = json!({"account":9007199254740993_i64,"name":"9007199254740992"});
        let b = json!({"account":9007199254740992_i64,"name":"9007199254740992"});
        let c = json!({"name":"a,b","account":i64::MIN});
        let check = |keys: &[Value]| t.review_by_keys(&waiting, keys);
        // A key that appears in both rankings still maps to one position.
        let (answer, digest) = check(&[a.clone(), c.clone()])?;
        assert_eq!(answer, "[1,3]");
        assert_eq!(
            digest,
            t.review_job_sha256(waiting["input"].clone(), None, summary, &answer)?
        );
        assert_eq!(check(&[c, a.clone()])?, (answer, digest));
        assert_eq!(check(std::slice::from_ref(&b))?.0, "[2]");
        assert!(check(&[a.clone(), b.clone()])
            .unwrap_err()
            .to_string()
            .contains("selected(.sum)"));
        assert!(check(&[a.clone(), a]).is_err());
        assert!(check(&[]).is_err());
        for bad in [
            json!({"account":"9007199254740993","name":"9007199254740992"}),
            json!({"account":9007199254740992_f64,"name":"9007199254740992"}),
            json!({"account":i64::MIN,"name":true}),
            json!({"account":i64::MIN,"name":"a,b","extra":0}),
            json!({"account":i64::MIN,"alias":"a,b"}),
            json!({"account":i64::MIN}),
            json!({"account":i64::MAX,"name":"a,b"}),
            json!(["a,b", i64::MIN]),
        ] {
            assert!(check(&[bad]).is_err());
        }
        Ok(())
    }

    #[test]
    fn review_keys_reject_ambiguous_lists() -> Result<()> {
        let t = ExpectedRequest::checked("review", &"b".repeat(64))?;
        let mut job = json!({"id":t.id,"request":t.request,"state":"waiting","input":"work.jsonl",
            "expires_at_ms":1000,"summary":{"reply":"positions","output_integers":"quote_wide",
            "count_by":["team","tool"],"top":[{"key":["a,b","c"]},{"key":["a","b,c"]}]}});
        let keys = [json!({"tool":"b,c","team":"a"})];
        assert_eq!(t.review_by_keys(&job, &keys)?.0, "[2]");
        assert_eq!(t.review_by_keys(&job, &[])?.0, "[]");
        let check = |mut changed: Value, field: &str, value: Value| {
            changed["summary"][field] = value;
            assert!(t.review_by_keys(&changed, &[]).is_err(), "{field}");
        };
        for layout in [
            json!(["team"]),
            json!(["tool", "tool"]),
            json!([]),
            json!([{"field":"team","kind":"int"},"tool"]),
            json!({"field":"team","kind":"text"}),
        ] {
            check(job.clone(), "count_by", layout);
        }
        check(job.clone(), "reply", json!("text"));
        check(job.clone(), "sum_by", json!("team"));
        check(job.clone(), "max_by", json!("team"));
        let mut peaks = job.clone();
        peaks["summary"].as_object_mut().unwrap().remove("count_by");
        peaks["summary"]["max_by"] = json!(["team", "tool"]);
        assert_eq!(t.review_by_keys(&peaks, &keys)?.0, "[2]");
        check(
            job.clone(),
            "top",
            json!([{"key":["a","b,c"]},{"key":["a","b,c"]}]),
        );
        check(job.clone(), "top", json!([{"key":"a,b,c"}]));
        job["summary"]["count_by"] = json!({"field":"id","kind":"int"});
        job["summary"]["top"] = json!([{"key":"9223372036854775807"},{"key":0}]);
        assert_eq!(t.review_by_keys(&job, &[json!({"id":i64::MAX})])?.0, "[1]");
        for v in [
            json!(i64::MAX),
            json!("1"),
            json!("+9223372036854775807"),
            json!(false),
        ] {
            check(job.clone(), "top", json!([{"key":v}]));
        }
        job["summary"]["count_by"] = json!("name");
        job["summary"]["top"] = json!([{"key":"9007199254740992"}]);
        let text = [json!({"name":"9007199254740992"})];
        assert_eq!(t.review_by_keys(&job, &text)?.0, "[1]");
        assert!(t
            .review_by_keys(&job, &[json!({"name":9007199254740992_i64})])
            .is_err());
        job["state"] = json!("done");
        assert!(t.review_by_keys(&job, &text).is_err());
        Ok(())
    }

    #[test]
    fn confirmation_matches_the_saved_choice() -> Result<()> {
        let ticket = ExpectedRequest::checked("review", &"e".repeat(64))?;
        let summary = json!({
            "reply":"bounded_positions","output_integers":"quote_wide",
            "require_selected":{"sum":{"min":10,"max":30}},
            "top":[{"key":"9007199254740993","sum":30},{"key":"9007199254740992","sum":20}]
        });
        let waiting = json!({
            "id":ticket.id,"request":ticket.request,"input":"usage.jsonl","state":"waiting",
            "expires_at_ms":null,"summary":summary,"answer":null
        });
        let digest = |answer: &str| {
            ticket.review_job_sha256(waiting["input"].clone(), None, summary.clone(), answer)
        };
        let first = digest("[1]")?;
        let second = digest("[2]")?;
        let receipt = json!({"id":ticket.id,"state":"done","committed":true,"review_sha256":first});
        let check = |r: &Value| ticket.confirmed_items(&waiting, "[1]", &first, r);
        let items = check(&receipt)?;
        assert!(std::ptr::eq(items[0], &waiting["summary"]["top"][0]));
        let mut replay = receipt.clone();
        replay["committed"] = json!(false);
        assert_eq!(check(&replay)?, items);
        for (field, wrong) in [
            ("id", json!("other")),
            ("state", json!("cancelled")),
            ("committed", json!(1)),
            ("review_sha256", Value::Null),
            ("review_sha256", json!(second)),
        ] {
            let mut changed = receipt.clone();
            changed[field] = wrong;
            assert!(check(&changed).is_err(), "{field}");
        }
        assert!(ticket
            .confirmed_items(&waiting, "[2]", &second, &receipt)
            .is_err());
        assert!(ticket
            .confirmed_items(&waiting, "[2]", &first, &receipt)
            .is_err());
        assert!(ticket
            .confirmed_items(&waiting, "[1,2]", &first, &receipt)
            .is_err());
        let mut changed = waiting.clone();
        changed["summary"]["top"][1]["key"] = json!("new");
        assert!(ticket
            .confirmed_items(&changed, "[1]", &first, &receipt)
            .is_err());
        Ok(())
    }

    #[test]
    fn selected_mean_survives_share_resolution() -> Result<()> {
        let source = r#"jsonl.group_by(.tool,.units,merged(3),2)
jsonl.require_range(top(.mean),ratio($n,7),ratio($n,7))
jsonl.require_range(selected(.mean),ratio($n,$d),ratio($n,$d))
jsonl.require_range(share(selected(.sum)),0,ratio($n,19))
jsonl.require_range(selected(.count),0,$cap)
await llm.analyze("positions")"#;
        let prepared = plan::prepare(source, None)?;
        let scan = |values: &[&str]| -> Result<Value> {
            let plan = prepared.bind(&plan::arguments(values)?)?.into_report()?;
            let mut bytes = &include_bytes!("../examples/usage.jsonl")[..];
            let (text, _) = stream::read_counted(&mut bytes, &plan, JsonIntegers::Numbers)?;
            Ok(serde_json::from_str(&text)?)
        };
        let args = ["n=17", "d=4", "cap=7"];
        let (binding, pin) =
            RequestPlan::compile_with_digest(source, &args, JsonIntegers::Numbers)?;
        assert!(matches!(
            binding.selected_ranges(),
            [TopRange::Mean(_), TopRange::SumShare(_), TopRange::Count(_)]
        ));
        let summary = scan(&args)?;
        let limits = &summary["selected_limits"];
        assert_eq!(limits["mean"], summary["require_selected"]["mean"]);
        assert_eq!(limits["sum"], json!({"min":0,"max":17}));
        // Neither build (8/3) nor lint (9/1) qualifies on its own.
        // Together they meet both endpoints exactly.
        for bad in ["[]", "[1]", "[3]", "[2,3]", "[1,2,3]"] {
            assert!(checked_positions(&summary, bad).is_err(), "{bad}");
        }
        let ticket = ExpectedRequest::checked("mixed", &"a".repeat(64))?;
        let digest =
            ticket.review_job_sha256(json!("usage.jsonl"), None, summary.clone(), "[1,3]")?;
        let mut job = json!({"id":ticket.id,"request":ticket.request,"input":"usage.jsonl",
            "expires_at_ms":null,"state":"done","summary":summary,"answer":"[1,3]"});
        let chosen = ticket.selected_items(&job, &digest)?;
        assert_eq!(chosen[0]["key"], "build");
        assert_eq!(chosen[1]["key"], "lint");
        job["summary"]["selected_limits"]
            .as_object_mut()
            .unwrap()
            .remove("mean");
        assert!(checked_positions(&job["summary"], "[1,3]").is_err());
        let next = ["n=17", "d=7", "cap=7"];
        assert_ne!(
            pin,
            RequestPlan::compile_with_digest(source, &next, JsonIntegers::Numbers)?.1
        );
        checked_positions(&scan(&next)?, "[1,2,3]")?;
        assert!(scan(&["n=17", "d=1", "cap=7"])
            .unwrap_err()
            .to_string()
            .contains("available range"));
        assert!(scan(&["n=17", "d=4", "cap=0"]).is_err());
        Ok(())
    }

    #[test]
    fn selected_mean_checks_wide_signed_operands() -> Result<()> {
        for n in [i64::MIN, i64::MAX] {
            let src=format!("jsonl.group_by(.k,.v,.count,all)\njsonl.require_range(selected(.mean),{n},ratio({n},1))\nawait llm.analyze(\"positions\")");
            let rows = format!("{{\"k\":\"a\",\"v\":{n}}}\n{{\"k\":\"b\",\"v\":{n}}}");
            let (text, _) = stream::read_counted(
                &mut rows.as_bytes(),
                &plan::compile(&src)?,
                JsonIntegers::Numbers,
            )?;
            let mut summary: Value = serde_json::from_str(&text)?;
            assert_eq!(summary["require_selected"]["mean"]["min"], n.to_string());
            assert_eq!(checked_positions(&summary, "[1,2]")?, [1, 2]);
            summary["require_selected"]["mean"]["max"]["denominator"] = json!(0);
            assert!(checked_positions(&summary, "[1]").is_err());
        }
        Ok(())
    }

    #[test]
    fn selected_ranges_follow_approved_bindings() -> Result<()> {
        let source = r#"jsonl.group_by(.tool,.units,merged(3),2)
jsonl.require_range(top(.count),$all,7)
jsonl.require_range(selected(.sum),0,$cap)
jsonl.require_range(share(top(.count)),ratio($all,8),1)
jsonl.require_range(share(selected(.sum)),ratio($lo,19),1)
jsonl.require_range(selected(.count),$floor,6)
jsonl.require_range(share(selected(.count)),ratio(1,$d),ratio(1,2))
await llm.analyze("positions")"#;
        let args = ["all=7", "cap=18", "lo=17", "floor=3", "d=2"];
        let (binding, pin) =
            RequestPlan::compile_with_digest(source, &args, JsonIntegers::Numbers)?;
        assert_eq!(binding.reply_mode(), Some(ReplyMode::BoundedPositions));
        assert!(matches!(
            binding.selected_ranges(),
            [
                TopRange::Sum(crate::IntegerBounds { min: 0, max: 18 }),
                TopRange::SumShare(_),
                TopRange::Count(crate::IntegerBounds { min: 3, max: 6 }),
                TopRange::CountShare(_)
            ]
        ));
        let prepared = plan::prepare(source, None)?;
        let scan = |values: &[&str]| -> Result<Value> {
            let report = prepared.bind(&plan::arguments(values)?)?.into_report()?;
            let mut bytes = &include_bytes!("../examples/usage.jsonl")[..];
            let (text, _) = stream::read_counted(&mut bytes, &report, JsonIntegers::Numbers)?;
            Ok(serde_json::from_str(&text)?)
        };
        let summary = scan(&args)?;
        assert_eq!(summary["top_count"], 7);
        assert_eq!(summary["total_count"], 8);
        assert_eq!(summary["total_sum"], 19);
        assert_eq!(
            summary["selected_limits"],
            json!({"count":{"min":4,"max":4},"sum":{"min":17,"max":18}})
        );
        let ticket = ExpectedRequest::checked("one", &"a".repeat(64))?;
        let review = |answer: &str| {
            ticket.review_job_sha256(json!("usage.jsonl"), None, summary.clone(), answer)
        };
        for bad in ["[]", "[1]", "[2,3]", "[1,2,3]"] {
            assert!(review(bad).is_err(), "{bad}");
        }
        let digest = review("[1,3]")?;
        let job = json!({"id":ticket.id, "request":ticket.request, "state":"done","answer":"[1,3]",
            "input":"usage.jsonl","expires_at_ms":null, "summary":summary});
        let items = ticket.selected_items(&job, &digest)?;
        assert_eq!(items[0]["key"], "build");
        assert_eq!(items[1]["key"], "lint");
        let next = ["all=7", "cap=17", "lo=0", "floor=4", "d=4"];
        assert_ne!(
            pin,
            RequestPlan::compile_with_digest(source, &next, JsonIntegers::Numbers)?.1
        );
        assert_eq!(
            scan(&next)?["selected_limits"],
            json!({"count":{"min":4,"max":4},"sum":{"min":0,"max":17}})
        );
        assert!(scan(&["all=7", "cap=16", "lo=17", "floor=3", "d=2"])
            .unwrap_err()
            .to_string()
            .contains("no integer"));
        assert!(scan(&["all=7", "cap=18", "lo=17", "floor=3", "d=1"]).is_err());
        assert_eq!(summary, scan(&args)?);
        Ok(())
    }

    #[test]
    fn selected_totals_use_signed_wide_intermediates() -> Result<()> {
        let source = r#"jsonl.sum_by(.k,.n,all)
jsonl.require_range(selected(.sum),-9223372036854775808,9223372036854775807)
await llm.analyze("positions")"#;
        let rows = b"{\"k\":\"a\",\"n\":9223372036854775807}\n{\"k\":\"b\",\"n\":1}\n{\"k\":\"c\",\"n\":-9223372036854775808}\n";
        let scan = |s: &str| -> Result<Value> {
            let (text, _) =
                stream::read_counted(&mut &rows[..], &plan::compile(s)?, JsonIntegers::Numbers)?;
            Ok(serde_json::from_str(&text)?)
        };
        let summary = scan(source)?;
        assert!(summary.get("selected_limits").is_none());
        assert_eq!(
            summary["require_selected"]["sum"]["min"],
            i64::MIN.to_string()
        );
        assert!(checked_positions(&summary, "[1,2]").is_err());
        for answer in ["[1,2,3]", "[1]", "[3]", "[]"] {
            checked_positions(&summary, answer)?;
        }
        let negative = scan(&source.replace(",9223372036854775807)", ",-1)"))?;
        assert!(checked_positions(&negative, "[]").is_err());
        checked_positions(&negative, "[3]")?;
        let mut damaged = summary.clone();
        damaged["top"][0]["sum"] = json!(i64::MAX);
        assert!(checked_positions(&damaged, "[1]").is_err());
        damaged["reply"] = json!("positions");
        assert!(checked_positions(&damaged, "[2]").is_err());
        Ok(())
    }

    #[test]
    fn selected_requires_a_position_reply() -> Result<()> {
        let base = "jsonl.sum_by(.tool,.units,all)";
        let rule = "jsonl.require_range(selected(.sum),0,19)";
        let wait = r#"await llm.analyze("positions")"#;
        for tail in [
            "",
            "\nawait llm.analyze()",
            "\njsonl.report(\"quote_wide\")",
        ] {
            let err = plan::compile(&format!("{base}\n{rule}{tail}"))
                .unwrap_err()
                .to_string();
            assert!(err.contains("line 2: selected"), "{err}");
        }
        for invalid in [
            format!("{base}\n{rule}\n{rule}"),
            format!("{base}\n{rule}\njsonl.at_least(.sum,1)"),
            format!("{base}\njsonl.require_range(selected(.count),0,1)"),
            format!("{base}\njsonl.require_range(selected(.sum),.lo,20)"),
            format!("{base}\njsonl.require_range(selected(.sum),2,1)"),
            format!("{base}\njsonl.require_range(share(selected(.sum)),0,ratio(3,2))"),
            "jsonl.group_by(.tool,.units,separate,2)\njsonl.require_range(selected(.sum),1,5)".into(),
            "jsonl.count_by(.tool,2)\njsonl.require_range(selected(.count),-1,5)".into(),
            "jsonl.sum_value(.tool,.units,\"lint\")\njsonl.require_range(share(selected(.sum)),0,1)".into()
        ] {
            assert!(plan::compile(&format!("{invalid}\n{wait}")).is_err(),"{invalid}");
        }
        Ok(())
    }

    #[test]
    fn positions_are_a_checked_reply_mode() -> Result<()> {
        let compile = |s: &str| RequestPlan::compile_with_digest(s, &[], JsonIntegers::Numbers);
        let source = "jsonl.sum_by(.account:int,.units,2)";
        assert_eq!(compile(source)?.0.reply_mode(), None);
        let (text, plain) = compile(&format!("{source}\nawait llm.analyze()"))?;
        let wait = r#"await llm.analyze("positions")"#;
        let (positions, digest) = compile(&format!("{source}\n{wait}"))?;
        assert_eq!(text.reply_mode(), Some(ReplyMode::Text));
        assert_eq!(positions.reply_mode(), Some(ReplyMode::Positions));
        assert_ne!(plain, digest);
        let hash = InputSha256::of(b"");
        assert_ne!(
            text.for_input("test", "a.jsonl", &hash, None)?,
            positions.for_input("test", "a.jsonl", &hash, None)?
        );
        for invalid in [
            format!("jsonl.group_by(.account,.units,separate,2)\n{wait}"),
            format!("{source}\nawait llm.analyze($mode)"),
            format!("{source}\nawait llm.analyze(\"keys\")"),
            format!("{source}\n{wait}\njsonl.at_least(.sum,2)"),
            plan::DEFAULT.replace("analyze(evidence)", "analyze(evidence,\"positions\")"),
        ] {
            assert!(compile(&invalid).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn review_covers_the_report_and_reply() -> Result<()> {
        let ticket = ExpectedRequest::checked("test", &"a".repeat(64))?;
        let summary = json!({
            "top":[{"key":["k,é",9007199254740993_i64],"sum":-9007199254740995_i64,"count":2}],
            "groups":1, "equals_int":{"value":9007199254740992_i64,"field":"build"}
        });
        let answer = "复核 “中文”\n😀";
        let digest = ticket.review_sha256(summary.clone(), answer)?;
        // Independent Python encoding with sorted keys and quoted wide values.
        assert_eq!(
            digest,
            "5770a652e52ed0b4ea253459cdb4dad7da5443294b835c2d97d47e86ed5d2bd4"
        );
        let wire: Value = serde_json::from_str(&JsonIntegers::QuoteWide.encode(&summary)?)?;
        assert_eq!(digest, ticket.review_sha256(wire.clone(), answer)?);
        let parts = json!([{"input":"b.jsonl"},{"input":"a.jsonl"}]);
        let deadline = Some(1_800_000_000_123);
        let reviewed =
            ticket.review_job_sha256(parts.clone(), deadline, summary.clone(), answer)?;
        assert_eq!(
            reviewed,
            "job:6c562e0102bf5c8b6254bfde2b54abee37a8bb50652d022043573e5b82a4fea8"
        );
        assert_eq!(
            reviewed,
            ticket.review_job_sha256(parts, deadline, wire.clone(), answer)?
        );
        let sources = json!({
            "partials":["source"],
            "coverage":{"field":"seq","first":9007199254740992_i64,"last":9007199254740993_i64}
        });
        assert_eq!(
            ticket.review_job_sha256(sources, None, wire.clone(), answer)?,
            "job:321cf1934c43dfe8806bacb2f03997b672fc9c8ded0a04ef3bbcc288343e16d5"
        );
        assert!(ticket
            .review_job_sha256(Value::Null, None, wire.clone(), answer)
            .is_err());
        assert_ne!(
            digest,
            ticket.review_sha256(wire.clone(), answer.trim_end_matches('😀'))?
        );
        for other in [
            ExpectedRequest::checked("test", &"b".repeat(64))?,
            ExpectedRequest::checked("other", &"a".repeat(64))?,
        ] {
            assert_ne!(digest, other.review_sha256(wire.clone(), answer)?);
        }
        let mut changed = wire;
        changed["equals_int"]["value"] = json!("9007199254740993");
        assert_ne!(digest, ticket.review_sha256(changed, answer)?);
        assert!(ticket
            .review_sha256(summary["top"].clone(), answer)
            .is_err());
        Ok(())
    }

    #[test]
    fn request_keys_match_approved_files_and_parts() -> Result<()> {
        let source = include_str!("../examples/repeat-review.mica");
        let data = include_bytes!("../examples/usage.jsonl");
        let args = ["floor=8", "records=2"];
        let (binding, digest) =
            RequestPlan::compile_with_digest(source, &args, JsonIntegers::Numbers)?;
        let hash = InputSha256::of(data);
        let key = binding.for_input("cost", "usage.jsonl", &hash, Some(600))?;
        // Independent encoding of the original mica/v1 request fields.
        assert_eq!(
            key,
            "06b253f49c94389cf228e504cfe8612e3403effa4cc497d5ef6b526c263de6a9"
        );
        let (other, quoted) = RequestPlan::compile_with_digest(
            source,
            &["records=2", "floor=8"],
            JsonIntegers::QuoteWide,
        )?;
        assert_ne!(quoted, digest);
        assert_eq!(
            other.for_input("cost", "usage.jsonl", &hash, Some(600))?,
            key
        );
        for changed in [
            binding.for_input("other", "usage.jsonl", &hash, Some(600))?,
            binding.for_input("cost", "copy.jsonl", &hash, Some(600))?,
            binding.for_input("cost", "usage.jsonl", &hash, None)?,
            binding.for_input("cost", "usage.jsonl", &hash, Some(601))?,
        ] {
            assert_ne!(changed, key);
        }
        let split = data.iter().position(|b| *b == b'\n').unwrap();
        let parts = json!([
            {"input":"begin.jsonl","input_sha256":InputSha256::of(&data[..split])},
            {"input":"rest.jsonl","input_sha256":InputSha256::of(&data[split+1..])}
        ]);
        let list = PartList::from_json(&parts.to_string(), None)?;
        let combined = binding.for_parts("cost", &list, Some(600))?;
        assert_eq!(
            combined,
            "3a7ca47e8d9262835e5286310b663e99fcc8a1b4daee75ce7f4c093fb28c9b86"
        );
        let manifest = json!([
            {"input":"usage.jsonl","id":"cost","ttl_seconds":600,"input_sha256":hash.as_str().to_uppercase()},
            {"id":"all","input":parts,"input_sha256":list.sha256()?}
        ]);
        let jobs = manifest.to_string();
        let predicted = binding.requests(&jobs)?;
        // Escapes in the file name and uppercase digest must decode to
        // the same approved bytes as their unescaped counterparts.
        let escaped = jobs
            .replace("usage.jsonl", r"usage\u002ejsonl")
            .replace('F', r"\u0046");
        assert_eq!(binding.requests(&escaped)?, predicted);
        assert_eq!(
            predicted,
            [
                ExpectedRequest {
                    id: "cost".to_owned(),
                    request: key
                },
                ExpectedRequest {
                    id: "all".to_owned(),
                    request: binding.for_parts("all", &list, None)?
                },
            ]
        );
        assert!(binding
            .for_input("cost", "usage.jsonl", &hash, Some(0))
            .is_err());
        assert!(binding
            .for_input("-id", "usage.jsonl", &hash, None)
            .is_err());
        assert!(binding.for_input("cost", "usage.txt", &hash, None).is_err());
        assert!(RequestPlan::compile_with_digest(
            "jsonl.select(.id: int)",
            &[],
            JsonIntegers::Numbers
        )
        .is_err());
        for invalid in [
            r#"[]"#,
            r#"[{"id":"cost","input":"a.jsonl"}]"#,
            r#"[{"id":"cost","input":[{"input":"a.jsonl"}]}]"#,
            r#"[{"id":"cost","input":"a.jsonl","input_sha256":null}]"#,
            r#"[{"id":"cost","input":"a.jsonl","input":"b.jsonl"}]"#,
            r#"[["cost","a.jsonl"]]"#,
        ] {
            assert!(binding.requests(invalid).is_err(), "{invalid}");
        }
        Ok(())
    }
}
