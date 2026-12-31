//! Independent reports in an array or a short stdio session. Only an
//! explicit session option lets a selection return rows to the host.
use crate::{input::Inline, parts, plan, stream, InputSha256, JsonIntegers, MAX_PARTS};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    collections::{hash_map::Entry, HashMap, HashSet},
    io::{BufRead, Read, Write},
    ops::Range,
    rc::Rc,
};

// Only omission opts out. An explicit null must not silently remove a check.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    de: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(de).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    id: String,
    script: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    fields: Option<String>,
    #[serde(default, deserialize_with = "present")]
    same_plan: Option<String>,
    #[serde(default, deserialize_with = "present")]
    same_args: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    jsonl: Option<String>,
    #[serde(default, deserialize_with = "parts::expected_digest")]
    input_sha256: Option<InputSha256>,
    #[serde(default, deserialize_with = "present")]
    program_sha256: Option<String>,
}

fn read(input: impl Read, expected: Option<&InputSha256>) -> Result<Vec<plan::Named<Script>>> {
    let bytes = parts::inline_bytes(input, expected)?;
    let jobs: Vec<plan::Named<Script>> =
        serde_json::from_slice(&bytes).context("expected an array of named scripts")?;
    drop(bytes);
    ensure!(
        (1..=MAX_PARTS).contains(&jobs.len()),
        "expected 1..{MAX_PARTS} scripts"
    );
    let mut ids = HashSet::with_capacity(jobs.len());
    for plan::Named(job) in &jobs {
        ensure!(stream::valid_id(&job.id), "invalid script id");
        ensure!(ids.insert(&job.id), "duplicate script id {}", job.id);
    }
    Ok(jobs)
}

// A declaration is part of the input contract even when it has no effect on
// the serialized plan. Never reuse an untyped check for a typed submission.
type Templates<'a> = HashMap<(&'a str, Option<&'a str>), Compiled>;

// An array or session keys each entry by the exact source and field
// declaration. A literal script has just one binding. Remember a verified
// program ID for that binding only, never an input or a result.
struct Compiled {
    template: plan::SharedTemplate,
    verified: Option<(JsonIntegers, Box<str>)>,
}

impl Compiled {
    fn new(script: &str, fields: Option<&str>) -> Result<Self> {
        Ok(Self {
            template: plan::prepare(script, fields)?.shared(),
            verified: None,
        })
    }
}

impl Script {
    fn template<'a, 'c>(
        &'a self,
        script: &'a str,
        cache: &'c mut Templates<'a>,
    ) -> Result<&'c mut Compiled> {
        let key = (script, self.fields.as_deref());
        Ok(match cache.entry(key) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(Compiled::new(key.0, key.1)?),
        })
    }

    fn checked(
        &self,
        compiled: &mut Compiled,
        integers: JsonIntegers,
        allow_select: bool,
    ) -> Result<(&[u8], Rc<plan::Local>)> {
        ensure!(self.same_plan.is_none(), "same_plan is for check only");
        ensure!(self.same_args.is_none(), "same_args is for check only");
        let args = plan::arguments(&self.args)?;
        let local = compiled.template.bind(&args)?;
        if let Some(hash) = &self.program_sha256 {
            let same = args.is_empty()
                && compiled
                    .verified
                    .as_ref()
                    .is_some_and(|(mode, id)| *mode == integers && id.eq_ignore_ascii_case(hash));
            if !same {
                local.verify_program(&self.script, &args, integers, hash)?;
                if args.is_empty() {
                    compiled.verified = Some((integers, hash.as_str().into()));
                }
            }
        }
        match &*local {
            plan::Local::Report(plan) => ensure!(!plan.wait, "--scripts cannot wait for a reply"),
            plan::Local::Rows(_) => ensure!(allow_select, "--scripts needs a synchronous report"),
        }
        self.with_input(local)
    }

    fn with_input(&self, local: Rc<plan::Local>) -> Result<(&[u8], Rc<plan::Local>)> {
        let raw = self
            .jsonl
            .as_deref()
            .context("missing jsonl input")?
            .as_bytes();
        if let Some(hash) = &self.input_sha256 {
            hash.check(&InputSha256::of(raw))?;
        }
        Ok((raw, local))
    }
}

/// Check 1..=100 independent `{id,script,args?,fields?,same_plan?,same_args?}` entries from a JSON
/// array of at most 256 KiB. With `pin` each plan also carries its effective
/// integer encoding and program digest. No input data or saved jobs are read.
pub fn check_scripts(input: impl Read, integers: JsonIntegers, pin: bool) -> Result<Vec<u8>> {
    check_jobs(read(input, None)?, integers, pin)
}

fn check_jobs(
    jobs: Vec<plan::Named<Script>>,
    integers: JsonIntegers,
    pin: bool,
) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Checked<'a> {
        id: &'a str,
        plan: serde_json::Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_integers: Option<JsonIntegers>,
        #[serde(skip_serializing_if = "Option::is_none")]
        program_sha256: Option<String>,
    }

    // Count both sides before binding. Cache only a template with a
    // later use. The current arguments and approval never enter it.
    #[derive(Default)]
    struct Uses {
        remaining: usize,
        cached: Option<Box<plan::SharedTemplate>>,
    }
    let mut templates = HashMap::<_, Uses>::with_capacity(jobs.len());
    for plan::Named(job) in &jobs {
        for source in std::iter::once(&job.script).chain(&job.same_plan) {
            let key = (source.as_str(), job.fields.as_deref());
            templates.entry(key).or_default().remaining += 1;
        }
    }
    let mut bytes = Vec::with_capacity(256);
    write!(
        bytes,
        "{{\"scripts_compiled\":{},\"items\":[",
        templates.len()
    )?;
    let mut items = Reports { bytes, first: true };
    for plan::Named(job) in &jobs {
        ensure!(
            job.jsonl.is_none() && job.input_sha256.is_none() && job.program_sha256.is_none(),
            "script {}: check accepts only id, script, args, fields, same_plan and same_args",
            job.id
        );
        ensure!(
            job.same_args.is_none() || job.same_plan.is_some(),
            "script {}: same_args requires same_plan",
            job.id
        );
        let mut args = plan::arguments(&job.args).with_context(|| format!("script {}", job.id))?;
        let trusted =
            plan::trusted_arguments(job.same_args.as_deref().unwrap_or_default(), &mut args)
                .with_context(|| format!("script {}: invalid same_plan script", job.id))?;
        // Matching arguments are independent evidence even when both
        // sides can use one binding. Account for both template uses.
        let shared = job.same_plan.as_ref() == Some(&job.script) && args == trusted;
        let mut bind = |source, args: &plan::Arguments<'_>| {
            let fields = job.fields.as_deref();
            let slot = templates
                .get_mut(&(source, fields))
                .context("missing script template")?;
            slot.remaining -= if shared { 2 } else { 1 };
            if let Some(template) = &slot.cached {
                let local = template.bind(args)?;
                if slot.remaining == 0 {
                    slot.cached = None;
                }
                return Ok(local);
            }
            let prepared = plan::prepare(source, fields)?;
            if slot.remaining == 0 {
                return Ok(Rc::new(prepared.finish(args)?));
            }
            slot.cached.insert(Box::new(prepared.shared())).bind(args)
        };
        let local =
            bind(job.script.as_str(), &args).with_context(|| format!("script {}", job.id))?;
        if let Some(source) = job.same_plan.as_ref().filter(|_| !shared) {
            let approved = bind(source.as_str(), &trusted)
                .with_context(|| format!("script {}: invalid same_plan script", job.id))?;
            local
                .require_same_plan(&approved)
                .with_context(|| format!("script {}", job.id))?;
        }
        let output = local.output_integers(integers);
        // Match the object key order of a standalone CLI check.
        let plan = plan::display_plan(&*local, output)?;
        items.separate();
        serde_json::to_writer(
            &mut items.bytes,
            &Checked {
                id: &job.id,
                plan,
                output_integers: pin.then_some(output),
                program_sha256: pin
                    .then(|| local.program_sha256(&job.script, &args, integers))
                    .transpose()?,
            },
        )?;
    }
    Ok(items.finish())
}

/// Run independent synchronous reports, one per entry in [check_scripts],
/// with each original input provided as a `jsonl` string. Optional
/// `program_sha256` and `input_sha256` check the binding and input bytes.
/// The outer digest covers the exact array bytes, including IDs and order.
/// Check every binding before scanning. Repeated entries can share a
/// read-only plan in this array. A failed entry returns no reports.
pub fn run_scripts(
    input: impl Read,
    expected: Option<&InputSha256>,
    integers: JsonIntegers,
) -> Result<Vec<u8>> {
    reports(input, expected, integers, false)
}

/// Like [run_scripts], but require a program_sha256 on every script and
/// verify the complete array. Return one receipt for the entire reply.
/// Keep the approved array digest for [verify_batch_receipt].
pub fn run_scripts_with_receipt(
    input: impl Read,
    expected: &InputSha256,
    integers: JsonIntegers,
) -> Result<Vec<u8>> {
    let output = reports(input, Some(expected), integers, true)?;
    batch_receipt(output, expected, None)
}

fn reports(
    input: impl Read,
    expected: Option<&InputSha256>,
    integers: JsonIntegers,
    require_pins: bool,
) -> Result<Vec<u8>> {
    let jobs = read(input, expected)?;
    let mut templates = Templates::new();
    let mut ready = Vec::with_capacity(jobs.len());
    let mut approved = HashMap::<&str, usize>::new();
    for plan::Named(job) in &jobs {
        ensure!(
            !require_pins || job.program_sha256.is_some(),
            "script {}: --receipts needs program_sha256",
            job.id
        );
        // A verified ID locates a possible match in this array. Also
        // require the same template and original argument strings.
        let mut bind = || {
            if let Some(pin) = job
                .program_sha256
                .as_deref()
                .filter(|_| !job.args.is_empty())
            {
                let i = *approved.entry(pin).or_insert(ready.len());
                if i < ready.len() {
                    let plan::Named(other) = &jobs[i];
                    if job.same_plan.is_none()
                        && job.same_args.is_none()
                        && job.args == other.args
                        && job.fields == other.fields
                        && job.script == other.script
                    {
                        let (_, local) = &ready[i];
                        return job.with_input(Rc::clone(local));
                    }
                }
            }
            let template = job.template(&job.script, &mut templates)?;
            job.checked(template, integers, false)
        };
        ready.push(bind().with_context(|| format!("script {}", job.id))?);
    }
    let scripts_compiled = templates.len();
    drop(templates);
    drop(approved);
    let mut items = Reports::new(Some(scripts_compiled), ready.len(), ready.len())?;
    for (plan::Named(job), (raw, local)) in jobs.iter().zip(ready) {
        let id = &job.id;
        let plan::Local::Report(plan) = &*local else {
            anyhow::bail!("--scripts needs a synchronous report");
        };
        items
            .scan(id, raw, plan, integers)
            .with_context(|| format!("script {id}"))?;
    }
    Ok(items.finish())
}

// Assemble the complete batch in private. Only the summary writer supplies
// raw JSON. IDs still go through serde and no prefix escapes on a late error.
pub(crate) struct Reports {
    bytes: Vec<u8>,
    first: bool,
}

impl Reports {
    pub(crate) fn new(compiled: Option<usize>, scans: usize, count: usize) -> Result<Self> {
        // Even inputs sharing a scan each get an entry in the reply.
        // Estimate one small report per validated ID, up to MAX_PARTS.
        let mut bytes = Vec::with_capacity(256 * count.next_power_of_two());
        bytes.push(b'{');
        if let Some(n) = compiled {
            write!(bytes, "\"scripts_compiled\":{n},")?;
        }
        write!(bytes, "\"input_scans\":{scans},\"items\":[")?;
        Ok(Self { bytes, first: true })
    }

    fn separate(&mut self) {
        if !self.first {
            self.bytes.push(b',');
        }
        self.first = false;
    }

    pub(crate) fn scan(
        &mut self,
        id: &str,
        raw: &[u8],
        plan: &plan::Plan,
        integers: JsonIntegers,
    ) -> Result<Range<usize>> {
        self.separate();
        append_report(&mut self.bytes, id, None, raw, plan, integers)
    }

    pub(crate) fn repeat(&mut self, id: &str, range: &Range<usize>) -> Result<()> {
        self.separate();
        start_report(&mut self.bytes, id, None)?;
        self.bytes.extend_from_within(range.clone());
        self.bytes.push(b'}');
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.bytes.extend_from_slice(b"]}\n");
        self.bytes
    }
}

// One receipt covers all IDs in order, the verified programs (inside the
// scripts array or separately for fixed inputs) and the original reply.
// Only ASCII digests enter the tuple. No host has to re-encode a report.
fn batch_digest(array: &InputSha256, program: Option<&str>, output: &[u8]) -> Result<InputSha256> {
    if let Some(pin) = program {
        plan::Local::validate_program_id(pin)?;
    }
    InputSha256::of_json(&(
        "mica/batch/v1",
        array,
        program.map(str::to_ascii_lowercase),
        InputSha256::of(output),
    ))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchReceipt {
    batch_sha256: String,
    batch_text: String,
}

pub(crate) fn batch_receipt(
    output: Vec<u8>,
    array: &InputSha256,
    program: Option<&str>,
) -> Result<Vec<u8>> {
    let receipt = BatchReceipt {
        batch_sha256: batch_digest(array, program, &output)?.to_string(),
        batch_text: String::from_utf8(output)?,
    };
    // The complete report is nested as text. Let serde grow the buffer
    // if escaping the report needs more than its original capacity.
    let mut bytes = Vec::with_capacity(receipt.batch_text.capacity());
    serde_json::to_writer(&mut bytes, &receipt)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Recover the exact ordinary batch output, including its newline, using
/// the independently approved array digest. Pass the fixed program's digest
/// for [crate::Program::run_inputs_with_receipt] and `None` for
/// [run_scripts_with_receipt]. This checks consistency between trusted peers.
pub fn verify_batch_receipt(
    reply: &[u8],
    array: &InputSha256,
    program: Option<&str>,
) -> Result<Vec<u8>> {
    let plan::Named(receipt): plan::Named<BatchReceipt> = serde_json::from_slice(reply)?;
    let bytes = receipt.batch_text.into_bytes();
    ensure!(
        bytes
            .strip_suffix(b"\n")
            .is_some_and(|line| !line.is_empty() && !line.contains(&b'\n')),
        "expected one complete batch"
    );
    ensure!(
        receipt.batch_sha256 == batch_digest(array, program, &bytes)?.as_str(),
        "batch receipt mismatch"
    );
    Ok(bytes)
}

// Match the session receipt's field order. Escape every string, including
// validated IDs and pins. The checked summary is already JSON.
fn start_report(bytes: &mut Vec<u8>, id: &str, pins: Option<(&str, &str)>) -> Result<()> {
    bytes.push(b'{');
    if let Some((program, input)) = pins {
        bytes.extend_from_slice(b"\"program_sha256\":");
        serde_json::to_writer(&mut *bytes, &program.to_ascii_lowercase())?;
        bytes.extend_from_slice(b",\"input_sha256\":");
        serde_json::to_writer(&mut *bytes, input)?;
        bytes.push(b',');
    }
    bytes.extend_from_slice(b"\"id\":");
    serde_json::to_writer(&mut *bytes, id)?;
    bytes.extend_from_slice(b",\"summary\":");
    Ok(())
}

// Only the summary can be reused. Its byte offsets survive buffer growth.
fn append_report(
    bytes: &mut Vec<u8>,
    id: &str,
    pins: Option<(&str, &str)>,
    raw: &[u8],
    plan: &plan::Plan,
    integers: JsonIntegers,
) -> Result<Range<usize>> {
    start_report(bytes, id, pins)?;
    let start = bytes.len();
    stream::append_summary(raw, plan, integers, bytes)?;
    let summary = start..bytes.len();
    bytes.push(b'}');
    Ok(summary)
}

// A session keeps the last compiled entry and the IDs used so far. A frame
// never supplies a default argument, input or approval to the next frame.
struct Last {
    script: String,
    fields: Option<String>,
    compiled: Compiled,
}

impl Last {
    fn bind<'a>(
        last: &mut Option<Self>,
        job: &'a Script,
        options: SessionOptions,
    ) -> Result<(&'a [u8], Rc<plan::Local>)> {
        let cached = match last {
            Some(prev) if prev.script == job.script && prev.fields == job.fields => prev,
            _ => last.insert(Self {
                compiled: Compiled::new(&job.script, job.fields.as_deref())?,
                script: job.script.clone(),
                fields: job.fields.clone(),
            }),
        };
        job.checked(&mut cached.compiled, options.integers, options.allow_select)
    }
}

enum Frame<'a> {
    Fixed(&'a plan::Local, parts::InlineInput),
    Script(Script),
}

#[derive(Clone, Copy, Default)]
pub struct SessionOptions {
    pub integers: JsonIntegers,
    pub receipts: bool,
    pub summary_text: bool,
    pub rankings: bool,
    pub allow_select: bool,
}

// Both CLI projections read the validated summary. Keep the original
// spelling of every integer, key and escape inside the ranking.
#[derive(Deserialize)]
pub struct Ranking<T> {
    pub groups: usize,
    pub top: T,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Reply<'a> {
    Ranking {
        id: &'a str,
        groups: usize,
        top: Box<RawValue>,
    },
    SummaryText {
        id: &'a str,
        summary_text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_sha256: Option<String>,
    },
    Selection {
        id: &'a str,
        jsonl: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_sha256: Option<String>,
    },
}

#[derive(Serialize)]
struct Receipt<'a> {
    program_sha256: String,
    input_sha256: &'a str,
    #[serde(flatten)]
    result: Reply<'a>,
}

impl<'a> Reply<'a> {
    // Full reports go directly into the private reply buffer. Return a
    // projection only when the host needs a different representation.
    // All three projections can scan the complete, checked frame in place.
    fn run(
        id: &'a str,
        raw: &[u8],
        local: &plan::Local,
        options: SessionOptions,
        pins: Option<(&str, &str)>,
        bytes: &mut Vec<u8>,
    ) -> Result<Option<Self>> {
        match local {
            plan::Local::Report(plan) if options.rankings => {
                let (summary, _) = stream::summarize(&mut Inline(raw), plan, options.integers)?;
                let Ranking { groups, top } = serde_json::from_str(&summary)?;
                return Ok(Some(Self::Ranking { id, groups, top }));
            }
            plan::Local::Report(plan) if !options.summary_text => {
                append_report(bytes, id, pins, raw, plan, options.integers)?;
                return Ok(None);
            }
            plan::Local::Rows(_) => {
                ensure!(options.allow_select, "--session needs a synchronous report");
            }
            plan::Local::Report(_) => (),
        }
        // Use the same writer as a standalone run. The relay only parses
        // the envelope. Even a numeric report keeps its exact integers.
        let bytes = stream::run_source(&mut Inline(raw), local, options.integers)?;
        let output_sha256 = options
            .receipts
            .then(|| InputSha256::of(&bytes).to_string());
        let text = String::from_utf8(bytes)?;
        Ok(Some(match local {
            plan::Local::Report(_) => Self::SummaryText {
                id,
                summary_text: text,
                output_sha256,
            },
            plan::Local::Rows(_) => Self::Selection {
                id,
                jsonl: text,
                output_sha256,
            },
        }))
    }

    fn finish(
        projection: Option<Self>,
        pins: Option<(&str, &str)>,
        bytes: &mut Vec<u8>,
    ) -> Result<()> {
        match (projection, pins) {
            (None, _) => (),
            (Some(result), None) => serde_json::to_writer(&mut *bytes, &result)?,
            (Some(result), Some((program, input_sha256))) => serde_json::to_writer(
                &mut *bytes,
                &Receipt {
                    program_sha256: program.to_ascii_lowercase(),
                    input_sha256,
                    result,
                },
            )?,
        }
        // Reserve the newline after escaping any text fields.
        ensure!(
            (bytes.len() as u64) < parts::INLINE_LIMIT,
            "session reply over 256 KiB"
        );
        Ok(())
    }
}

impl Frame<'_> {
    // The fixed program is verified once at startup. Script::checked and
    // checked_bytes verify the remaining pins before returning a report.
    // Require both here so a missing pin cannot produce a partial receipt.
    fn pins<'a>(&'a self, fixed_pin: Option<&'a str>) -> Result<(&'a str, &'a str)> {
        let (program, input) = match self {
            Self::Fixed(_, item) => (fixed_pin, &item.input_sha256),
            Self::Script(job) => (job.program_sha256.as_deref(), &job.input_sha256),
        };
        Ok((
            program.context("--receipts needs program_sha256")?,
            input
                .as_ref()
                .context("--receipts needs input_sha256")?
                .as_str(),
        ))
    }
}

// The CLI supplies the slot guard. Never hold one across a read, write or
// flush. Structural errors stop the session. A rejected, identified request
// has its own reply and counts towards the nonzero exit status at EOF.
pub fn session<G>(
    mut input: impl BufRead,
    mut output: impl Write,
    fixed: Option<(&plan::Local, Option<&str>)>,
    options: SessionOptions,
    mut acquire: impl FnMut() -> Result<G>,
) -> Result<usize> {
    ensure!(
        !options.rankings || !(options.allow_select || options.summary_text),
        "--rankings only accepts synchronous reports without --summary-text"
    );
    let mut ids = HashSet::new();
    let mut last = None;
    let mut errors = 0;
    let mut line = Vec::new();
    let mut reply = Vec::with_capacity(256);
    loop {
        line.clear();
        // Once a block fits, let read_until handle the next frames alone.
        // Never read past the first EOF: a terminal can wait for more input.
        const BLOCK: usize = 8 * 1024;
        if line.capacity() < BLOCK {
            let start = match input.fill_buf() {
                Ok([]) => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => other?,
            };
            if start.len() >= BLOCK && !start[..BLOCK].contains(&b'\n') {
                line.reserve(64 * 1024);
            }
        }
        let n = input
            .by_ref()
            .take(parts::INLINE_LIMIT + 1)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        ensure!(
            ids.len() < MAX_PARTS,
            "at most {MAX_PARTS} session requests"
        );
        ensure!(n as u64 <= parts::INLINE_LIMIT, "session line over 256 KiB");
        ensure!(line.ends_with(b"\n"), "incomplete session line");
        let frame = match fixed {
            Some((plan, _)) => Frame::Fixed(plan, parts::InlineInput::frame(&line)?),
            None => Frame::Script(serde_json::from_slice::<plan::Named<_>>(&line)?.0),
        };
        let id = match &frame {
            Frame::Fixed(_, item) => &item.id,
            Frame::Script(job) => &job.id,
        };
        ensure!(
            stream::valid_id(id) && ids.insert(id.clone()),
            "invalid or duplicate session id"
        );
        reply.clear();
        let result = {
            let _guard = acquire()?;
            options
                .receipts
                .then(|| frame.pins(fixed.and_then(|(_, pin)| pin)))
                .transpose()
                .and_then(|pins| {
                    let result = match &frame {
                        Frame::Fixed(local, item) => {
                            Reply::run(id, item.checked_bytes()?, local, options, pins, &mut reply)?
                        }
                        Frame::Script(job) => {
                            let (raw, local) = Last::bind(&mut last, job, options)?;
                            Reply::run(id, raw, &local, options, pins, &mut reply)?
                        }
                    };
                    Ok((result, pins))
                })
        };
        if let Err(error) =
            result.and_then(|(projection, pins)| Reply::finish(projection, pins, &mut reply))
        {
            // A failed summary may have written a prefix. Never expose it.
            errors += 1;
            reply.clear();
            serde_json::to_writer(
                &mut reply,
                &serde_json::json!({"id":id, "error":format!("{error:#}")}),
            )?;
        }
        reply.push(b'\n');
        output.write_all(&reply)?;
        output.flush()?;
    }
    ensure!(!ids.is_empty(), "empty session");
    Ok(errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::{cell::RefCell, io};

    #[test]
    fn session_releases_slots_between_replies() -> Result<()> {
        struct Replies<'a> {
            slot: &'a RefCell<usize>,
            sent: Vec<u8>,
            flushed: usize,
        }
        impl Write for Replies<'_> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                assert_eq!(*self.slot.borrow(), self.flushed + 1);
                self.sent.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.flushed += 1;
                assert_eq!(*self.slot.borrow(), self.flushed);
                assert!(self.sent.ends_with(b"\n"));
                Ok(())
            }
        }
        let script = "jsonl.require_unique(.event:int)\njsonl.sum_by(.k,.n,1)";
        let raw = r#"{"event":7,"k":"x","n":9007199254740993}"#;
        let integers = JsonIntegers::QuoteWide;
        let program = crate::Program::compile(script)?;
        let expected = program.run_with_integers(raw.as_bytes(), integers)?;
        let input = [
            json!({"id":"a","jsonl":raw}),
            json!({"id":"b","jsonl":format!("{raw}\n{raw}")}),
            json!({"id":"c","jsonl":raw}),
        ]
        .map(|v| format!("{v}\n"))
        .concat();
        let slot = RefCell::new(0);
        let mut replies = Replies {
            slot: &slot,
            sent: Vec::new(),
            flushed: 0,
        };
        let errors = session(
            input.as_bytes(),
            &mut replies,
            Some((&program.local, None)),
            SessionOptions {
                integers,
                ..Default::default()
            },
            || {
                let mut grant = slot.borrow_mut();
                *grant += 1;
                Ok(grant)
            },
        )?;
        assert_eq!((replies.flushed, errors), (3, 1));
        let lines = std::str::from_utf8(&replies.sent)?
            .lines()
            .map(serde_json::from_str)
            .collect::<serde_json::Result<Vec<Value>>>()?;
        assert_eq!(lines.len(), 3);
        for (i, id) in [(0, "a"), (2, "c")] {
            assert_eq!(lines[i]["id"], id);
            assert_eq!(
                lines[i]["summary"],
                serde_json::from_slice::<Value>(&expected)?
            );
            assert_eq!(lines[i]["summary"]["top"][0]["sum"], "9007199254740993");
        }
        assert_eq!(lines[1]["id"], "b");
        assert!(lines[1]["error"]
            .as_str()
            .unwrap()
            .contains("duplicate identity"));
        assert!(lines[1].get("summary").is_none());
        Ok(())
    }

    #[test]
    fn session_keeps_standalone_report_bytes() -> Result<()> {
        let source = "jsonl.sum_by(.tool,.units,1)";
        let raw = r#"{"tool":"编译 \"X\"","units":9007199254740991}
{"tool":"编译 \"X\"","units":2}"#;
        // Put the first multibyte key across a streaming read boundary.
        // The session sees the complete frame, including the final row
        // without a newline. Both paths must deliver the same bytes.
        let pad = r#"{"tool":"other","units":0}"#;
        let raw = format!("{pad:16383}\n{pad:16373}\n{raw}");
        assert!(!raw.is_char_boundary(32768));
        let input_sha256 = InputSha256::of(raw.as_bytes()).to_string();
        for integers in [JsonIntegers::Numbers, JsonIntegers::QuoteWide] {
            let (program, digest) = crate::Program::compile_with_digest(source, &[], integers)?;
            let bytes = program.run(raw.as_bytes())?;
            let expected = std::str::from_utf8(&bytes)?;
            assert!(expected.ends_with("}\n"));
            let frames = [
                json!({"id":"bad","jsonl":raw,"input_sha256":"0".repeat(64)}),
                json!({"id":"good","jsonl":raw,"input_sha256":input_sha256}),
            ]
            .map(|item| format!("{item}\n"))
            .concat();
            let options = SessionOptions {
                integers,
                receipts: true,
                summary_text: true,
                ..Default::default()
            };
            let mut out = Vec::new();
            let errors = session(
                frames.as_bytes(),
                &mut out,
                Some((&program.local, Some(&digest))),
                options,
                || Ok(()),
            )?;
            let replies: Vec<Value> = std::str::from_utf8(&out)?
                .lines()
                .map(serde_json::from_str)
                .collect::<serde_json::Result<_>>()?;
            assert_eq!((errors, replies.len()), (1, 2));
            assert_eq!(
                replies[0],
                json!({"id":"bad","error":"input SHA-256 mismatch"})
            );
            assert_eq!(
                replies[1],
                json!({"id":"good","program_sha256":digest,"input_sha256":input_sha256,
                "summary_text":expected,"output_sha256":InputSha256::of(&bytes).to_string()})
            );
        }

        // Compare long fixed requests with the full decoder, including
        // escapes it handles itself and errors after the large field.
        let body = "a".repeat(8192);
        let prefix = format!(r#"{{ "jsonl" : "{body}"#);
        let decode = |line: &[u8], original| {
            let input = if original {
                serde_json::from_slice::<plan::Named<parts::InlineInput>>(line).map(|v| v.0)
            } else {
                parts::InlineInput::frame(line)
            };
            input
                .map(|v| (v.id.clone(), v.checked_bytes().unwrap().to_vec()))
                .map_err(|e| e.to_string())
        };
        for (tail, valid) in [
            (r#"构建\"\\\/\t\r\n", "id":"x"}"#, true),
            (r#"\u5317\u00e9\u0000\b\f", "id":"u"}"#, true),
            (r#"\uD83D\uDE80\b\f", "id":"y"}"#, true),
            (r#"\u+123", "id":"z"}"#, false),
            (r#"\uD800", "id":"x"}"#, false),
            (r#"", "id":"x", "jso\u006el":""}"#, false),
            (r#"", "id":"x", "input_sha256":null}"#, false),
            (r#"", "id":"x"}x"#, false),
        ] {
            let line = format!("{prefix}{tail}\n");
            let expected = decode(line.as_bytes(), true);
            assert_eq!(expected.is_ok(), valid);
            assert_eq!(decode(line.as_bytes(), false), expected);
        }

        // Short frames can share a read buffer with the start of a long
        // one. A newline at the end of the first block still ends a frame.
        let program = crate::Program::compile(source)?;
        let row = r#"{"tool":"构建","units":7}"#;
        let mut data = Vec::new();
        for (id, size) in [("s", 128), ("a", 8192), ("b", 8193), ("c", 96)] {
            let start = data.len();
            serde_json::to_writer(&mut data, &json!({"id":id,"jsonl":row}))?;
            data.resize(start + size - 1, b' ');
            data.push(b'\n');
        }
        // On a terminal another read after EOF can wait for more input.
        struct Frames<'a> {
            bytes: &'a [u8],
            eof: usize,
        }
        impl io::Read for Frames<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.bytes.read(buf)?;
                self.eof += usize::from(n == 0);
                Ok(n)
            }
        }
        let full = data.len();
        for (width, length) in [(8192, 128), (1024, full), (8192, full), (full, full)] {
            let mut frames = Frames {
                bytes: &data[..length],
                eof: 0,
            };
            let input = io::BufReader::with_capacity(width, &mut frames);
            let mut out = Vec::new();
            let errors = session(
                input,
                &mut out,
                Some((&program.local, None)),
                SessionOptions::default(),
                || Ok(()),
            )?;
            let replies = std::str::from_utf8(&out)?
                .lines()
                .map(serde_json::from_str)
                .collect::<serde_json::Result<Vec<Value>>>()?;
            assert_eq!(frames.eof, 1, "extra read after EOF");
            assert_eq!(
                (errors, replies.len()),
                (0, if length == full { 4 } else { 1 })
            );
            for (reply, id) in replies.iter().zip(["s", "a", "b", "c"]) {
                assert_eq!(reply["id"], id);
                assert_eq!(reply["summary"]["top"], json!([{"key":"构建","sum":7}]));
                assert_eq!(reply["summary"]["input_bytes"], row.len());
            }
        }

        // A size error happens after part of the report has been encoded.
        // The next frame must not inherit any of its bytes or its receipt.
        let source = "jsonl.sum_by(.k,.v,all)";
        let (program, pin) =
            crate::Program::compile_with_digest(source, &[], JsonIntegers::Numbers)?;
        let over: String = (0..96)
            .map(|i| format!("{{\"k\":\"{i:02}{}\",\"v\":1}}\n", "x".repeat(80)))
            .collect();
        let good = "{\"k\":\"账\\\"\\\\\",\"v\":9007199254740993}";
        let mut frames = String::new();
        for (id, text) in [("too-big", over.as_str()), ("next", good)] {
            let frame =
                json!({"id":id,"jsonl":text,"input_sha256":InputSha256::of(text.as_bytes())});
            frames.push_str(&format!("{frame}\n"));
        }
        let mut out = Vec::new();
        let errors = session(
            frames.as_bytes(),
            &mut out,
            Some((&program.local, Some(&pin.to_ascii_uppercase()))),
            SessionOptions {
                receipts: true,
                ..Default::default()
            },
            || Ok(()),
        )?;
        assert_eq!(errors, 1);
        let lines = std::str::from_utf8(&out)?.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 2);
        let failure: Value = serde_json::from_str(lines[0])?;
        assert_eq!(failure.as_object().unwrap().len(), 2);
        assert_eq!(failure["id"], "too-big");
        assert!(failure["error"]
            .as_str()
            .unwrap()
            .contains("summary over 8 KiB"));
        let expected = String::from_utf8(program.run(good.as_bytes())?)?;
        let input = InputSha256::of(good.as_bytes());
        let summary = expected.strip_suffix('\n').unwrap();
        assert_eq!(
            lines[1],
            format!(
                r#"{{"program_sha256":"{pin}","input_sha256":"{input}","id":"next","summary":{summary}}}"#
            )
        );
        Ok(())
    }

    #[test]
    fn session_selections_are_complete_and_explicit() -> Result<()> {
        let raw = "{\"k\":\"a\",\"n\":9007199254740993,\"text\":\"账\\n单\"}\n";
        let script = "jsonl.equals(.k,$key)\njsonl.select(.text:text,.n:int,\"counted\")";
        let job = |id: &str, key: &str| json!({"id":id, "script":script, "args":[format!("key={key}")], "jsonl":raw});
        let mut invalid = job("invalid", "a");
        invalid["jsonl"] = json!(format!("{raw}{{\"k\":\"b\"}}\n"));
        let requests = [
            job("send", "a"),
            invalid,
            job("zero", "b"),
            json!({"id":"empty","script":"jsonl.equals(.k,\"b\")\njsonl.select(.n:int)", "jsonl":raw}),
            json!({"id":"report","script":"jsonl.count_by(.k,1)", "jsonl":raw}),
        ];
        let input = requests.map(|v| format!("{v}\n")).concat();
        let run = |allow_select| -> Result<(usize, Vec<Value>)> {
            let options = SessionOptions {
                allow_select,
                ..Default::default()
            };
            let mut out = Vec::new();
            let errors = session(input.as_bytes(), &mut out, None, options, || Ok(()))?;
            let replies = std::str::from_utf8(&out)?
                .lines()
                .map(serde_json::from_str)
                .collect::<serde_json::Result<_>>()?;
            Ok((errors, replies))
        };
        let (errors, denied) = run(false)?;
        assert_eq!(errors, 4);
        assert!(denied.iter().all(|r| r.get("jsonl").is_none()));
        let (errors, rows) = run(true)?;
        assert_eq!((errors, rows.len()), (1, 5));
        let expected = crate::Program::compile(script.replace("$key", "\"a\"").as_str())?
            .run(raw.as_bytes())?;
        assert_eq!(
            rows[0],
            json!({"id":"send","jsonl":std::str::from_utf8(&expected)?})
        );
        assert_eq!(
            rows[0]["jsonl"],
            "{\"text\":\"账\\n单\",\"n\":9007199254740993}\n[\"rows\",1]\n"
        );
        assert!(rows[1]["error"].as_str().unwrap().contains("row 2"));
        assert!(rows[1].get("jsonl").is_none());
        assert_eq!(rows[2], json!({"id":"zero","jsonl":"[\"rows\",0]\n"}));
        assert_eq!(rows[3], json!({"id":"empty","jsonl":""}));
        assert_eq!(rows[4], denied[4]);
        assert_eq!(rows[4]["summary"]["matched"], 1);

        let size = |n| -> Result<usize> {
            let projection = Reply::Selection {
                id: "s",
                jsonl: "a".repeat(n),
                output_sha256: None,
            };
            let mut bytes = Vec::new();
            Reply::finish(Some(projection), None, &mut bytes)?;
            Ok(bytes.len())
        };
        let space = parts::INLINE_LIMIT as usize - size(0)? - 1;
        assert_eq!(size(space)? + 1, parts::INLINE_LIMIT as usize);
        assert!(size(space + 1).is_err());
        Ok(())
    }

    #[test]
    fn session_checks_every_binding_and_frame() -> Result<()> {
        let fixed = plan::prepare("jsonl.count_by(.k,1)", None)?.shared();
        let empty = plan::Arguments::new();
        let first = fixed.bind(&empty)?;
        assert!(Rc::ptr_eq(&first, &fixed.bind(&empty)?));

        let script = "jsonl.equals(.k,$name)\njsonl.count_by(.k,1)";
        let raw = "{\"k\":\"a\"}\n{\"k\":\"b\"}";
        let job = |id: &str, name: &str| json!({"id":id, "script":script, "args":[format!("name={name}")], "jsonl":raw});
        let mut bad = job("wrong-type", "a");
        bad["fields"] = json!(".k:int");
        let mut missing = job("omitted", "a");
        missing["args"] = json!([]);
        let items = [job("one", "a"), bad, missing, job("two", "b")];
        let data = items.map(|v| format!("{v}\n")).concat();
        let run = |raw: &[u8], output: &mut Vec<u8>| {
            session(raw, output, None, SessionOptions::default(), || Ok(()))
        };
        let mut out = vec![];
        assert_eq!(run(data.as_bytes(), &mut out)?, 2);
        let rows = std::str::from_utf8(&out)?
            .lines()
            .map(serde_json::from_str)
            .collect::<serde_json::Result<Vec<Value>>>()?;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["summary"]["top"][0]["key"], "a");
        assert!(rows[1]["error"].as_str().unwrap().contains(".k is int"));
        assert!(rows[2]["error"]
            .as_str()
            .unwrap()
            .contains("missing argument $name"));
        assert_eq!(rows[3]["summary"]["top"][0]["key"], "b");

        let first = format!("{}\n", job("one", "a"));
        let mut only = vec![];
        assert_eq!(run(first.as_bytes(), &mut only)?, 0);
        assert!(run(b"", &mut vec![]).is_err());
        for invalid in [
            first.clone(),
            format!("{}", job("cut", "b")),
            "[]\n".to_owned(),
            format!("{}\n", job("!", "a")),
            first.replace("\"one\"", "\"two\",\"id\":\"three\""),
            first.replace("\"one\"", "\"two\",\"input_sha256\":null"),
            first.replace("\"one\"", "\"two\",\"input\":\"file\""),
        ] {
            let mut prefix = vec![];
            assert!(run(format!("{first}{invalid}").as_bytes(), &mut prefix).is_err());
            assert_eq!(prefix, only);
        }
        Ok(())
    }
}
