//! Ordered inputs supplied by the host. Inline inputs produce independent
//! reports. PartList files and PartialList receipts produce one joint result.
use crate::integers::WideField;
use crate::{plan, stream, ExpectedRequest, InputPart, InputSha256, JsonIntegers, MAX_PARTS};
use anyhow::{ensure, Context, Result};
use serde::de::DeserializeSeed;
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use std::{
    collections::{hash_map::Entry, HashMap, HashSet},
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::Path,
};

// Omission opts out. An explicit null or malformed digest is an error.
pub fn expected_digest<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<InputSha256>, D::Error> {
    String::deserialize(de)?
        .parse()
        .map(Some)
        .map_err(serde::de::Error::custom)
}

// Preserve the supplied JSONL as text. A host can wrap the original bytes
// without ever decoding a wide integer as a floating-point number.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InlineInput {
    pub(crate) id: String,
    jsonl: String,
    #[serde(default, deserialize_with = "expected_digest")]
    pub(crate) input_sha256: Option<InputSha256>,
}

impl InlineInput {
    pub(crate) fn checked_bytes(&self) -> Result<&[u8]> {
        let raw = self.jsonl.as_bytes();
        if let Some(digest) = &self.input_sha256 {
            digest.check(&InputSha256::of(raw))?;
        }
        Ok(raw)
    }
}

pub fn run_inputs(
    input: impl Read,
    local: &plan::Local,
    integers: JsonIntegers,
    expected: Option<&InputSha256>,
) -> Result<Vec<u8>> {
    let plan::Local::Report(report) = local else {
        anyhow::bail!("--inputs needs a synchronous report");
    };
    ensure!(!report.wait, "--inputs cannot wait for a reply");
    let bytes = inline_bytes(input, expected)?;
    let inputs: Vec<plan::Named<InlineInput>> =
        serde_json::from_slice(&bytes).context("expected an array of {id,jsonl,input_sha256?}")?;
    ensure!(
        (1..=MAX_PARTS).contains(&inputs.len()),
        "expected 1..{MAX_PARTS} inputs"
    );
    let mut ids = HashSet::new();
    for plan::Named(item) in &inputs {
        ensure!(
            stream::valid_id(&item.id) && ids.insert(&item.id),
            "invalid or duplicate input id"
        );
        item.checked_bytes()
            .with_context(|| format!("input {}", item.id))?;
    }
    // The key covers the entire raw input, including whitespace, final
    // count and line endings. Each distinct input owns one encoded report.
    let mut summaries = HashMap::new();
    for plan::Named(item) in &inputs {
        if let Entry::Vacant(slot) = summaries.entry(item.jsonl.as_str()) {
            let (summary, _) = stream::read_counted(&mut item.jsonl.as_bytes(), report, integers)
                .with_context(|| format!("input {}", item.id))?;
            slot.insert(RawValue::from_string(summary)?);
        }
    }
    #[derive(Serialize)]
    struct Item<'a> {
        id: &'a str,
        summary: &'a RawValue,
    }
    #[derive(Serialize)]
    struct Output<'a> {
        input_scans: usize,
        items: Vec<Item<'a>>,
    }
    let items = inputs
        .iter()
        .map(|plan::Named(s)| Item {
            id: &s.id,
            summary: &summaries[s.jsonl.as_str()],
        })
        .collect();
    let mut output = serde_json::to_vec(&Output {
        input_scans: summaries.len(),
        items,
    })?;
    output.push(b'\n');
    Ok(output)
}

// The CLI verifies the fixed pin at compile time. Embedded callers can only
// reach this path through a Program that retained its own digest.
pub fn run_inputs_with_receipt(
    input: impl Read,
    local: &plan::Local,
    integers: JsonIntegers,
    expected: &InputSha256,
    verified_program: &str,
) -> Result<Vec<u8>> {
    let output = run_inputs(input, local, integers, Some(expected))?;
    crate::scripts::batch_receipt(output, expected, Some(verified_program))
}

pub(crate) const INLINE_LIMIT: u64 = 256 * 1024;

pub(crate) fn inline_bytes(input: impl Read, expected: Option<&InputSha256>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(INLINE_LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= INLINE_LIMIT,
        "inline inputs over 256 KiB"
    );
    if let Some(digest) = expected {
        digest.check(&InputSha256::of(&bytes))?;
    }
    Ok(bytes)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Part {
    input: String,
    #[serde(
        default,
        deserialize_with = "expected_digest",
        skip_serializing_if = "Option::is_none"
    )]
    input_sha256: Option<InputSha256>,
}

/// An immutable ordered list of JSONL files. A digest recorded by the
/// approving host detects missing, reordered or substituted entries.
#[derive(Debug)]
pub struct PartList(Vec<Part>);

/// Ordered approvals for complete reports from one trusted store.
/// The host must check that their source observations are disjoint.
#[derive(Debug, Serialize)]
pub struct PartialList {
    pub(crate) partials: Vec<ExpectedRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) coverage: Option<Coverage>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Coverage {
    pub field: String,
    #[serde(serialize_with = "endpoint")]
    pub first: i64,
    #[serde(serialize_with = "endpoint")]
    pub last: i64,
}

fn endpoint<S: serde::Serializer>(n: &i64, out: S) -> Result<S::Ok, S::Error> {
    if JsonIntegers::QuoteWide.quote(n.unsigned_abs()) {
        out.collect_str(n)
    } else {
        out.serialize_i64(*n)
    }
}

fn coverage<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(de).map(Some)
}

impl PartialList {
    /// Original approvals in the order bound by the merged request.
    pub fn receipts(&self) -> &[ExpectedRequest] {
        &self.partials
    }

    /// Use the original producer requests returned by `check --pin`.
    pub fn new(partials: Vec<ExpectedRequest>) -> Result<Self> {
        ensure!(
            (1..=MAX_PARTS).contains(&partials.len()),
            "expected 1..{MAX_PARTS} partial reports"
        );
        let mut ids = HashSet::with_capacity(partials.len());
        for item in &partials {
            ensure!(
                stream::valid_id(&item.id) && ids.insert(&item.id),
                "invalid or duplicate partial job id"
            );
            ExpectedRequest::check_request(&item.id, &item.request)?;
        }
        Ok(Self {
            partials,
            coverage: None,
        })
    }

    /// Require the completed source intervals to cover first..=last
    /// exactly once, including observations removed by the row filters.
    pub fn with_coverage(mut self, field: &str, first: i64, last: i64) -> Result<Self> {
        ensure!(
            self.coverage.is_none() && plan::identifier(field),
            "expected one coverage field"
        );
        let n = self.partials.len() as u64;
        ensure!(
            first <= last && (n - 1..n * u64::from(plan::MAX_ROWS)).contains(&first.abs_diff(last)),
            "invalid or unreachable partial coverage interval"
        );
        self.coverage = Some(Coverage {
            field: field.to_owned(),
            first,
            last,
        });
        Ok(self)
    }

    /// Read `{"partials":[{"id":"...","request":"..."}, ...]}`.
    /// Reject positional arrays and repeated fields as well as unknown ones.
    pub fn from_json(text: &str, expected: Option<&InputSha256>) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct List<'a> {
            #[serde(borrow)]
            partials: Vec<&'a RawValue>,
            #[serde(default, borrow, deserialize_with = "coverage")]
            coverage: Option<&'a RawValue>,
        }
        ensure!(
            text.len() <= 256 * 1024 && text.trim_start().starts_with('{'),
            "expected a partial report list object"
        );
        let list: List = serde_json::from_str(text)?;
        ensure!(
            list.partials.iter().all(|v| v.get().starts_with('{')),
            "expected partial request objects"
        );
        let mut approved = Self::new(
            list.partials
                .iter()
                .map(|v| serde_json::from_str(v.get()))
                .collect::<serde_json::Result<_>>()?,
        )?;
        if let Some(c) = list.coverage {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Interval {
                field: String,
                first: Value,
                last: Value,
            }
            ensure!(c.get().starts_with('{'), "expected coverage object");
            let bounds: Interval = serde_json::from_str(c.get())?;
            approved = approved.with_coverage(
                &bounds.field,
                WideField("first").deserialize(bounds.first)?,
                WideField("last").deserialize(bounds.last)?,
            )?;
        }
        if let Some(hash) = expected {
            hash.check(&approved.sha256()?)?;
        }
        Ok(approved)
    }

    /// Hash compact JSON, in approval order with id before request.
    pub fn sha256(&self) -> Result<InputSha256> {
        InputSha256::of_json(self)
    }

    // Like a file list, expose only the names. The digest binds every
    // request. A valid input filename cannot begin with a brace.
    #[doc(hidden)]
    pub fn identity(&self) -> Result<(String, InputSha256)> {
        let ids: Vec<_> = self.partials.iter().map(|p| &p.id).collect();
        let mut names = serde_json::json!({"partials":ids});
        if let Some(bounds) = &self.coverage {
            names["coverage"] = serde_json::to_value(bounds)?;
        }
        Ok((names.to_string(), self.sha256()?))
    }
}

impl PartList {
    /// Parse an array of file names and optional input_sha256 fields.
    /// A whole-list approval requires all file digests. Verify the list
    /// before opening files, then check each reader during execution.
    pub fn from_json(text: &str, expected: Option<&InputSha256>) -> Result<Self> {
        ensure!(text.len() <= 256 * 1024, "size limit exceeded");
        // Deserialize directly into Part so duplicate input/digest fields
        // cannot silently replace an earlier approval in a manifest.
        let items = serde_json::from_str::<Vec<&RawValue>>(text)?;
        ensure!(
            items.iter().all(|v| v.get().starts_with('{')),
            "expected input part objects"
        );
        let parts = items
            .into_iter()
            .map(|item| serde_json::from_str(item.get()))
            .collect::<serde_json::Result<Vec<Part>>>()?;
        Self::new(parts, expected)
    }

    #[doc(hidden)]
    pub fn from_value(value: &Value, expected: Option<&InputSha256>) -> Result<Self> {
        let list = value
            .as_array()
            .context("expected an array of input parts")?;
        ensure!(
            list.iter().all(Value::is_object),
            "expected input part objects"
        );
        Self::new(Vec::<Part>::deserialize(value)?, expected)
    }

    fn new(parts: Vec<Part>, expected: Option<&InputSha256>) -> Result<Self> {
        ensure!(
            (1..=MAX_PARTS).contains(&parts.len()),
            "expected 1..{MAX_PARTS} inputs"
        );
        let mut names = HashSet::new();
        for p in &parts {
            stream::validate_name(&p.input)?;
            ensure!(names.insert(&p.input), "duplicate input part");
        }
        let list = Self(parts);
        if let Some(expected) = expected {
            ensure!(list.sha256()? == *expected, "input list SHA-256 mismatch");
        }
        Ok(list)
    }

    /// Hash compact JSON in file order with input first, then input_sha256
    /// in lowercase hexadecimal. Record this on the trusted source list.
    pub fn sha256(&self) -> Result<InputSha256> {
        self.require_digests()?;
        InputSha256::of_json(&self.0)
    }

    fn require_digests(&self) -> Result<()> {
        for (i, part) in self.0.iter().enumerate() {
            ensure!(
                part.input_sha256.is_some(),
                "input part {}: input_sha256 is required for a whole-list digest",
                i + 1
            );
        }
        Ok(())
    }

    pub(crate) fn note_sources(&self, seen: &mut HashSet<(String, String)>) -> Result<()> {
        for part in &self.0 {
            let digest = part
                .input_sha256
                .as_ref()
                .context("missing source digest")?;
            note_file(&part.input, digest.as_str(), seen)?;
        }
        Ok(())
    }

    pub(crate) fn identity(&self) -> Result<(String, InputSha256)> {
        self.require_digests()?;
        let input = serde_json::to_string(&self.0)?;
        let digest = InputSha256::of(input.as_bytes());
        Ok((input, digest))
    }

    pub(crate) fn readers<'a, R: Read + 'a>(
        &'a self,
        mut open: impl FnMut(&str) -> Result<R> + 'a,
    ) -> impl Iterator<Item = Result<InputPart<R>>> + 'a {
        self.0.iter().map(move |p| {
            Ok(InputPart {
                reader: open(&p.input)?,
                expected: p.input_sha256.clone(),
            })
        })
    }

    fn files<'a>(&'a self, home: &'a Path) -> impl Iterator<Item = Result<InputPart<File>>> + 'a {
        let mut files = HashSet::new();
        self.readers(move |name| {
            let reader = stream::open_input(home, name)?;
            // Different spellings can resolve to one file on a case-insensitive volume.
            let meta = reader.metadata()?;
            ensure!(
                files.insert((meta.dev(), meta.ino())),
                "duplicate input file"
            );
            Ok(reader)
        })
    }
}

// The CLI resolves names only under the operator's approved home.
pub fn run(
    list: &PartList,
    home: &Path,
    local: &plan::Local,
    integers: JsonIntegers,
) -> Result<Vec<u8>> {
    stream::run_parts(list.files(home), local, integers)
}

pub fn scan(
    mut list: PartList,
    home: &Path,
    plan: &plan::Plan,
) -> Result<(String, stream::Evidence)> {
    let (summary, waiting, digests) = stream::scan_parts(list.files(home), plan)?;
    ensure!(digests.len() == list.0.len(), "incomplete input");
    // Bind identity to the ordered names and observed byte digests.
    // Supplying an approval on replay does not change the request.
    for (part, digest) in list.0.iter_mut().zip(digests) {
        part.input_sha256 = Some(digest);
    }
    let (input, input_digest) = list.identity()?;
    Ok((
        input,
        stream::Evidence {
            summary,
            waiting,
            input_digest,
        },
    ))
}

// Compare each file of a completed job, including members of a part
// list. Different names can still cover overlapping observations.
pub(crate) fn note_file(
    input: &str,
    digest: &str,
    seen: &mut HashSet<(String, String)>,
) -> Result<()> {
    stream::validate_name(input)?;
    ensure!(
        seen.insert((input.to_owned(), digest.to_owned())),
        "same input file and digest in multiple partial reports"
    );
    Ok(())
}

pub fn note_sources(input: &str, digest: &str, seen: &mut HashSet<(String, String)>) -> Result<()> {
    if input.starts_with('[') {
        PartList(serde_json::from_str(input)?).note_sources(seen)
    } else {
        note_file(input, digest, seen)
    }
}

// As with a single file, the public job contains the input names. Keep the
// observed digests private and leave room for a full report on a pending page.
pub fn saved_input(input: &str) -> Result<Value> {
    if input.starts_with('{') {
        return Ok(serde_json::from_str(input)?);
    }
    if !input.starts_with('[') {
        return Ok(Value::String(input.to_owned()));
    }
    let mut parts: Vec<Part> = serde_json::from_str(input)?;
    for p in &mut parts {
        p.input_sha256 = None;
    }
    Ok(serde_json::to_value(parts)?)
}
