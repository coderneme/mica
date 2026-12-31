mod app;
mod program;
mod protocol;
mod slots;
mod storage;
mod store;
use anyhow::{ensure, Context, Result};
use clap::{Args, Parser, Subcommand};
use mica_runtime::cli::{parts, plan, stream};
use mica_runtime::{InputSha256, JsonIntegers, PartList, PartialList};
use program::{CheckOptions, Preflight, Reference, ReportProgram};
use serde_json::{json, Value};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use store::{Job, Store, Submission};

const DEFAULT_HOME: &str = ".mica";
const DEFAULT_WAIT_MS: u64 = 5000;

#[derive(Parser)]
#[cfg_attr(test, derive(Debug, PartialEq))]
#[command(
    name = "mica",
    version,
    about = "Resumable JSONL summaries for agents. No outbound network."
)]
struct Cli {
    /// Private directory for shared scan slots and stored jobs.
    #[arg(long, global = true, default_value = DEFAULT_HOME)]
    home: PathBuf,
    /// Maximum wait for a scan slot under this home (0..60000 ms).
    #[arg(long, global=true, default_value_t=DEFAULT_WAIT_MS, value_parser=clap::value_parser!(u64).range(0..=60000))]
    slot_wait_ms: u64,
    /// Emit JSON integers outside ±(2^53 - 1) as decimal strings, including MCP tool results.
    #[arg(long, global = true)]
    quote_wide_ints: bool,
    #[command(subcommand)]
    command: Command,
}
#[derive(Args, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
#[group(required = true, multiple = false)]
struct Script {
    /// Path to a Mica script.
    script: Option<PathBuf>,
    /// Pass Mica source as one argument (up to 4096 UTF-8 bytes). Arguments may be visible.
    #[arg(short = 'e', long)]
    code: Option<String>,
    /// Read 1-100 named scripts on stdin as JSON. Include a jsonl string per script for run.
    #[arg(long, conflicts_with = "pairs")]
    scripts: bool,
}

#[derive(Args, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Values {
    /// NAME=VALUE, NAME@SHA256=VALUE or NAME@report=ID:REQUEST for a stored summary.
    #[arg(long = "arg", value_name = "NAME=VALUE")]
    pairs: Vec<String>,
}

// clap can waive a required argument when another option conflicts with
// it. Require the mode by group so a conflicting mode cannot silently
// discard an approval, a handoff check or a requested output format.
#[derive(Args, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct PartialApproval {
    /// Check saved report rules against this producer before merging.
    #[arg(long, requires = "partial_input", value_name = "SCRIPT")]
    from_partials: Option<PathBuf>,
    /// Bind a producer argument just as in check --from-partials.
    #[arg(
        long = "from-arg",
        requires = "from_partials",
        value_name = "NAME=VALUE"
    )]
    from_args: Vec<String>,
    /// Require the producer program_sha256 from the paired check.
    #[arg(long, requires = "from_partials", value_name = "HEX")]
    from_program_sha256: Option<String>,
}

impl PartialApproval {
    fn compile(
        &self,
        source: &str,
        args: &plan::Arguments<'_>,
        output: JsonIntegers,
        expected: Option<&str>,
    ) -> Result<plan::Local> {
        let Some(path) = &self.from_partials else {
            return program::compile(source, args, output, expected);
        };
        let producer = program::compile(
            &file(path, plan::LIMIT)?,
            &plan::arguments(&self.from_args)?,
            JsonIntegers::Numbers,
            self.from_program_sha256.as_deref(),
        )
        .context("partial producer")?;
        program::bind(
            plan::prepare_from_partials(source, &producer)?,
            source,
            args,
            output,
            expected,
        )
    }
}

impl Script {
    fn source(self) -> Result<String> {
        match self.script {
            Some(path) => file(&path, plan::LIMIT),
            None => self.code.context("missing script"),
        }
    }
}

// A check only. Never turn a proposed pair of scripts into permission to
// read input, run a selection, or submit a report.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FromSelect {
    script: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    quote_wide_ints: bool,
    #[serde(default)]
    preserve_matches: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FromPartials {
    script: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default, deserialize_with = "request_list")]
    requests: Option<String>,
    #[serde(default, deserialize_with = "merge_target")]
    merge: Option<MergeTarget>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MergeTarget {
    id: String,
    #[serde(default, deserialize_with = "merge_ttl")]
    ttl_seconds: Option<u64>,
}

fn merge_target<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<Option<MergeTarget>, D::Error> {
    use serde::Deserialize;
    let object = Value::deserialize(de)?;
    if !object.is_object() {
        return Err(serde::de::Error::custom("expected merge target object"));
    }
    MergeTarget::deserialize(object)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

fn merge_ttl<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<Option<u64>, D::Error> {
    <u64 as serde::Deserialize>::deserialize(de).map(Some)
}

// Keep the same request parser for a CLI manifest and an MCP array. Only
// omission selects the consumer. A supplied null is an invalid request list.
fn request_list<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<Option<String>, D::Error> {
    let jobs = <Value as serde::Deserialize>::deserialize(de)?;
    if !jobs.is_array() {
        return Err(serde::de::Error::custom(
            "expected from_partials.requests array",
        ));
    }
    Ok(Some(jobs.to_string()))
}

enum Upstream {
    Select(FromSelect),
    Partials(FromPartials),
}

impl Upstream {
    fn check(
        &self,
        source: &str,
        fields: Option<&str>,
        args: &plan::Arguments<'_>,
        integers: JsonIntegers,
        options: CheckOptions<'_>,
        from_same_plan: Option<(&str, &[&str])>,
    ) -> Result<(String, Preflight)> {
        let CheckOptions {
            pin,
            requests,
            same_plan,
        } = options;
        ensure!(
            same_plan.is_some() == from_same_plan.is_some(),
            "a paired check needs both same_plan and from_same_plan or neither"
        );
        ensure!(pin || requests.is_none(), "requests require pin");
        let producer_jobs = match self {
            Self::Partials(p) => p.requests.as_deref(),
            Self::Select(_) => None,
        };
        if producer_jobs.is_some() {
            ensure!(pin, "from_partials.requests require pin");
            ensure!(
                requests.is_none(),
                "choose requests for either the producer or the consumer"
            );
        }
        let merge = match self {
            Self::Partials(p) => p.merge.as_ref(),
            Self::Select(_) => None,
        };
        ensure!(
            merge.is_none() || producer_jobs.is_some(),
            "merge requires from_partials.requests and pin"
        );
        let (key, label, script, pairs) = match self {
            Self::Select(s) => ("from_select", "upstream selection", &s.script, &s.args),
            Self::Partials(p) => ("from_partials", "partial producer", &p.script, &p.args),
        };
        let mut values = plan::arguments(pairs).context(label)?;
        let trusted = plan::trusted_arguments(
            from_same_plan.map_or(&[][..], |(_, args)| args),
            &mut values,
        )
        .context("invalid from_same_plan arguments")?;
        let (upstream, _) = program::check_plan(
            script,
            &values,
            from_same_plan.map(|(source, _)| Reference {
                source,
                args: &trusted,
            }),
            |s| plan::prepare(s, fields),
            false,
        )
        .context(label)?;
        let output =
            upstream.output_integers(if matches!(self, Self::Select(s) if s.quote_wide_ints) {
                JsonIntegers::QuoteWide
            } else {
                JsonIntegers::Numbers
            });
        // Use the same checked sender for both receivers, including the
        // rule attached to a consumer of partial receipts.
        let downstream = |source: &str| match self {
            Self::Select(s) if s.preserve_matches => {
                plan::prepare_preserving_matches(source, &upstream, output)
            }
            Self::Select(_) => plan::prepare_after(source, &upstream, output),
            Self::Partials(_) => plan::prepare_from_partials(source, &upstream),
        };
        let (next, _) =
            program::check_plan(source, args, same_plan, downstream, false).context("consumer")?;
        // Use the effective sender mode, including --from-quote-wide-ints.
        // Both plans share a JSON document, but keep separate output pins.
        let display = match output {
            JsonIntegers::QuoteWide => JsonIntegers::QuoteWide,
            JsonIntegers::Numbers => next.output_integers(integers),
        };
        if pin && matches!(self, Self::Partials(_)) {
            #[derive(serde::Serialize)]
            struct Pair<'a> {
                from_partials: &'a program::Checked,
                consumer: &'a program::Checked,
            }
            if let Some(jobs) = producer_jobs {
                if let Some(target) = merge {
                    let digests = (
                        upstream.program_sha256(script, &values, output)?,
                        next.program_sha256(source, args, integers)?,
                    );
                    let mode = next.output_integers(integers);
                    return Preflight::encode_merge(
                        ReportProgram::new(script, &values, upstream.into_report()?),
                        ReportProgram::new(source, args, next.into_report()?),
                        digests,
                        jobs,
                        target,
                        mode,
                    );
                }
                let consumer = program::describe(source, args, &next, integers, None, display)?;
                return Preflight::encode_pin(
                    script,
                    &values,
                    upstream,
                    output,
                    Some(jobs),
                    display,
                    |from_partials| {
                        display.encode(&Pair {
                            from_partials,
                            consumer: &consumer,
                        })
                    },
                );
            }
            let from_partials =
                program::describe(script, &values, &upstream, output, None, display)?;
            return Preflight::encode_pin(
                source,
                args,
                next,
                integers,
                requests,
                display,
                |consumer| {
                    display.encode(&Pair {
                        from_partials: &from_partials,
                        consumer,
                    })
                },
            );
        }
        let mut checked = json!({});
        if pin {
            checked[key] = plan::ordered_plan(&program::describe(
                script,
                &values,
                &upstream,
                output,
                None,
                JsonIntegers::Numbers,
            )?)?;
            checked["consumer"] = plan::ordered_plan(&program::describe(
                source,
                args,
                &next,
                integers,
                requests,
                JsonIntegers::Numbers,
            )?)?;
        } else {
            checked[key] = serde_json::from_str(&upstream.json(JsonIntegers::Numbers)?)?;
            checked["output_integers"] = json!(output);
            checked["plan"] = serde_json::from_str(&next.json(JsonIntegers::Numbers)?)?;
        }
        if matches!(self, Self::Select(s) if s.preserve_matches) {
            checked["preserves_matches"] = Value::Bool(true);
        }
        Ok((display.encode(&checked)?, Preflight::Empty))
    }
}

#[derive(Args, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct Check {
    #[command(flatten)]
    script: Script,
    #[command(flatten)]
    values: Values,
    /// Return a program_sha256 for this source, bound arguments, plan and integer output.
    #[arg(long)]
    pin: bool,
    /// Predict request IDs without reading current input files. @report loads a saved summary.
    #[arg(
        long,
        conflicts_with = "scripts",
        requires = "pin",
        value_name = "FILE"
    )]
    requests: Option<PathBuf>,
    /// Original JSONL fields, e.g. ".extension: text, .bytes: int".
    #[arg(long, conflicts_with = "scripts")]
    fields: Option<String>,
    /// Match trusted source. For a pair include --from-same-plan.
    #[arg(
        long,
        group = "policy",
        value_name = "SOURCE",
        conflicts_with = "scripts"
    )]
    same_plan: Option<String>,
    /// Trusted value or NAME@digest=HEX for the approved SHA-256 of an inline --arg value.
    #[arg(long = "same-arg", requires = "policy", value_name = "NAME=VALUE")]
    same_args: Vec<String>,
    /// Match trusted source for the upstream stage.
    #[arg(long, value_name = "SOURCE", requires_all = ["producer", "policy"])]
    from_same_plan: Option<String>,
    /// Trusted upstream value or NAME@digest=HEX for the corresponding --from-arg.
    #[arg(
        long = "from-same-arg",
        requires = "from_same_plan",
        value_name = "NAME=VALUE"
    )]
    from_same_args: Vec<String>,
    /// Check input against the output of this upstream jsonl.select script.
    #[arg(
        long,
        conflicts_with = "scripts",
        groups = ["producer", "selection"],
        value_name = "SCRIPT"
    )]
    from_select: Option<PathBuf>,
    /// Check a totals consumer against complete quote_wide group reports.
    #[arg(long, groups = ["producer", "partial_producer"], value_name = "SCRIPT",
          conflicts_with_all = ["from_quote_wide_ints", "preserve_matches", "scripts"])]
    from_partials: Option<PathBuf>,
    /// Predict producer requests in the paired check. Omit --requests.
    #[arg(long, group = "producer_requests", requires_all = ["partial_producer", "pin"], conflicts_with = "requests", value_name = "FILE")]
    from_requests: Option<PathBuf>,
    /// Predict one final request over all the approved producer jobs, in order.
    #[arg(long, requires = "producer_requests", value_name = "ID")]
    merge_id: Option<String>,
    /// Optional reply deadline for --merge-id.
    #[arg(long, requires = "merge_id", value_name = "SECONDS")]
    ttl_seconds: Option<u64>,
    /// Bind an upstream value as NAME=VALUE or NAME@SHA256=VALUE.
    #[arg(long = "from-arg", requires = "producer", value_name = "NAME=VALUE")]
    from_args: Vec<String>,
    /// The upstream selection will emit wide integers as decimal strings.
    #[arg(long, requires = "selection")]
    from_quote_wide_ints: bool,
    /// Require the selection to keep all possible downstream matches and required rows.
    #[arg(long, requires = "selection")]
    preserve_matches: bool,
}

#[derive(Args, Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
#[command(group(clap::ArgGroup::new("session_options")
    .multiple(true)
    .args(["session", "summary_text", "rankings", "allow_select"])
    .conflicts_with_all(["inputs", "manifest", "parts", "partials", "top_only", "input_sha256"])))]
struct Run {
    #[command(flatten)]
    script: Script,
    #[command(flatten)]
    values: Values,
    /// Require the exact program from check --pin. Use the same integer output mode.
    #[arg(long, conflicts_with = "scripts", value_name = "HEX")]
    program_sha256: Option<String>,
    /// Read 1-100 {id,input} jobs under HOME/inputs instead of stdin.
    #[arg(long, conflicts_with = "scripts")]
    manifest: Option<PathBuf>,
    /// Read 1-100 independent {id,jsonl,input_sha256?} inputs as a JSON array on stdin.
    #[arg(long, conflicts_with_all = ["manifest", "parts", "partials", "top_only", "scripts"])]
    inputs: bool,
    /// Run 1-100 independent named inputs (or --scripts entries), one request and reply per line.
    #[arg(long, group = "receipt_source")]
    session: bool,
    /// Require program pins. Confirm each session reply or the entire --inputs/--scripts array with --input-sha256.
    #[arg(long, requires = "receipt_source")]
    receipts: bool,
    /// Return each full report as the exact run output in summary_text, including its final LF.
    #[arg(long, requires = "session")]
    summary_text: bool,
    /// Keep groups and top with the ID and any receipts, after full report validation.
    #[arg(long, requires = "session", conflicts_with_all = ["summary_text", "allow_select"])]
    rankings: bool,
    /// Also allow jsonl.select to return exact JSONL in the reply's jsonl string.
    #[arg(long, requires = "session")]
    allow_select: bool,
    /// One scan over a JSON list of {input, input_sha256?} files under HOME/inputs.
    #[arg(long, conflicts_with_all = ["manifest", "scripts"], value_name = "FILE")]
    parts: Option<PathBuf>,
    /// Combine saved reports by ordered producer receipts {"partials":[{"id","request"},...]}.
    #[arg(long, group = "partial_input", conflicts_with_all = ["manifest","parts", "scripts"], value_name = "FILE")]
    partials: Option<PathBuf>,
    #[command(flatten)]
    producer: PartialApproval,
    /// Check stdin bytes (including a --scripts or --inputs array), the ordered file list or receipts.
    #[arg(
        long,
        group = "receipt_source",
        conflicts_with = "manifest",
        value_name = "HEX"
    )]
    input_sha256: Option<InputSha256>,
    /// Print only top (an array, or two named arrays for separate or changes).
    #[arg(long, conflicts_with_all = ["manifest", "scripts"])]
    top_only: bool,
}

#[derive(Subcommand)]
#[command(defer = true)]
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Command {
    /// Experimental typed applications. Requires an explicit stdin grant.
    App(app::Args),
    /// Type-check a Mica script and show its execution plan.
    Check(Check),
    /// Summarize or select from stdin or --parts. Use --inputs or --manifest for separate reports.
    Run(Run),
    /// Stream an input and create or replay a task.
    Submit {
        id: String,
        #[arg(required_unless_present_any = ["parts","partials"])]
        input: Option<String>,
        /// One job over a JSON list of {input, input_sha256?} files under HOME/inputs.
        /// First successful save upgrades the store to format 4. Older clients cannot open it.
        #[arg(long, conflicts_with = "input", value_name = "FILE")]
        parts: Option<PathBuf>,
        /// Combine saved reports by ordered producer receipts {"partials":[{"id","request"},...]}.
        #[arg(long, group = "partial_input", conflicts_with_all = ["input","parts"], value_name = "FILE")]
        partials: Option<PathBuf>,
        #[command(flatten)]
        producer: PartialApproval,
        /// Check file bytes, the ordered file list or the ordered receipt list.
        #[arg(long, value_name = "HEX")]
        input_sha256: Option<InputSha256>,
        /// Require this request ID before creating or replaying the job.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
        /// Return only id, request, state and created. Read the saved report with show.
        #[arg(long)]
        receipt_only: bool,
        #[arg(long)]
        script: Option<PathBuf>,
        #[command(flatten)]
        values: Values,
        /// Require the exact program from check --pin. Use the same integer output mode.
        #[arg(long, value_name = "HEX")]
        program_sha256: Option<String>,
        /// Expire a pending model reply after 1..604800 seconds. Default: no expiry.
        #[arg(long)]
        ttl_seconds: Option<u64>,
    },
    /// Read a JSON array of {id,input} jobs. Each job is atomic and retryable.
    Batch {
        manifest: PathBuf,
        #[arg(long)]
        script: Option<PathBuf>,
        #[command(flatten)]
        values: Values,
        /// Require the exact program from check --pin. Use the same integer output mode.
        #[arg(long, value_name = "HEX")]
        program_sha256: Option<String>,
        /// Expire a pending model reply after 1..604800 seconds. Default: no expiry.
        #[arg(long)]
        ttl_seconds: Option<u64>,
        #[arg(long, default_value_t = 4)]
        workers: usize,
    },
    #[command(flatten)]
    Stored(Stored),
    /// Start a single MCP session on stdin/stdout.
    Serve,
    /// Serve MCP sessions sequentially on HOME/mica.sock.
    Daemon,
}

// Store operations that have no program to validate before opening the database.
#[derive(Subcommand)]
#[command(defer = true)]
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Stored {
    /// Create a private store and inputs directory. Does not overwrite existing jobs.
    Init,
    /// Inspect recorded evidence and a final answer.
    Show {
        id: String,
        /// Return the job only if its saved request ID matches.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
    },
    /// List tasks parked on an external reply.
    Pending {
        #[arg(long, default_value = "")]
        after: String,
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// Include saved summaries and a next_after cursor, up to 24 KiB of items.
        #[arg(long)]
        details: bool,
    },
    /// Complete a waiting job. Read the answer on stdin when omitted.
    Resolve {
        id: String,
        request: String,
        /// Text, or increasing 1-based positions such as '[1,3]' for reply=positions.
        answer: Option<String>,
        /// Check [id,request,summary,answer] on commit and replay. A job: digest
        /// includes input and expires_at_ms before summary and is required for positions.
        #[arg(long)]
        review_sha256: Option<String>,
        /// Return the verified review digest with the commit or replay receipt.
        #[arg(long, requires = "review_sha256")]
        confirm_review: bool,
    },
    /// Cancel a waiting job.
    Cancel { id: String, request: String },
    /// Print counters and storage usage.
    Status,
    /// Inspect storage or change persistent admission and database limits.
    Quota {
        /// Combined logical size of regular files directly under inputs/.
        #[arg(long)]
        input_bytes: Option<u64>,
        /// SQLite page cap, at least the current page count and at most 8192.
        #[arg(long)]
        db_pages: Option<u64>,
    },
    /// Preview reclaiming an input used by completed jobs. Supply its SHA-256 to remove it.
    PruneInput {
        input: String,
        #[arg(long, value_name = "SHA256")]
        apply: Option<String>,
    },
}
fn bounded(reader: impl Read, limit: usize) -> Result<String> {
    let mut s = String::new();
    reader.take(limit as u64 + 1).read_to_string(&mut s)?;
    ensure!(s.len() <= limit, "size limit exceeded");
    Ok(s)
}
fn file(path: &Path, limit: usize) -> Result<String> {
    let f = fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    ensure!(f.metadata()?.is_file(), "expected a regular file");
    bounded(f, limit)
}
fn read_manifest(path: &Path) -> Result<Vec<Job>> {
    let text = file(path, 256 * 1024)?;
    // A positional pair could swap the job ID and input and still name
    // a valid file. Keep the original object so duplicate fields fail.
    let items: Vec<&serde_json::value::RawValue> = serde_json::from_str(&text)?;
    items
        .into_iter()
        .enumerate()
        .map(|(i, item)| {
            ensure!(
                item.get().starts_with('{'),
                "manifest job {} must be an object",
                i + 1
            );
            serde_json::from_str(item.get()).with_context(|| format!("manifest job {}", i + 1))
        })
        .collect()
}

fn read_parts(path: &Path, expected: Option<&InputSha256>) -> Result<PartList> {
    PartList::from_json(&file(path, 256 * 1024)?, expected)
}

fn read_partials(path: &Path, expected: Option<&InputSha256>) -> Result<PartialList> {
    PartialList::from_json(&file(path, 256 * 1024)?, expected)
}

fn source(path: Option<PathBuf>) -> Result<String> {
    match path {
        Some(p) => file(&p, plan::LIMIT),
        None => Ok(plan::DEFAULT.to_owned()),
    }
}
fn execute(cli: Cli, integers: JsonIntegers) -> Result<Option<Value>> {
    let wait = std::time::Duration::from_millis(cli.slot_wait_ms);
    let open = || -> Result<Store> {
        let mut db = Store::init(&cli.home, wait)?;
        db.integers = integers;
        Ok(db)
    };
    let load = |receipt: &mica_runtime::ExpectedRequest| Store::read_reference(&cli.home, receipt);
    let report = |script, values: Values, expected: Option<String>| {
        ReportProgram::compile(
            &source(script)?,
            &plan::arguments_with_reports(&values.pairs, &load)?,
            integers,
            expected.as_deref(),
        )
    };
    let command = match cli.command {
        Command::App(args) => {
            app::dispatch(args, integers)?;
            return Ok(None);
        }
        Command::Stored(command) => command,
        Command::Serve => {
            protocol::stdio(&cli.home, wait, integers)?;
            return Ok(None);
        }
        Command::Daemon => {
            protocol::daemon(&mut open()?)?;
            return Ok(None);
        }
        Command::Submit {
            id,
            input,
            parts,
            partials,
            producer,
            input_sha256,
            request,
            receipt_only,
            script,
            values,
            program_sha256,
            ttl_seconds,
        } => {
            let source = source(script)?;
            let args = plan::arguments_with_reports(&values.pairs, &load)?;
            let plan = producer
                .compile(&source, &args, integers, program_sha256.as_deref())?
                .into_report()?;
            let program = ReportProgram::new(&source, &args, plan);
            let submission = if let Some(path) = partials {
                Submission::Partials(
                    id,
                    read_partials(&path, input_sha256.as_ref())?.into(),
                    request,
                )
            } else if let Some(path) = parts {
                Submission::Parts(id, read_parts(&path, input_sha256.as_ref())?, request)
            } else {
                Submission::Single(Job {
                    id,
                    input: input.context("missing input")?,
                    input_sha256,
                    request,
                })
            };
            return Ok(Some(open()?.submit(
                submission,
                &program,
                ttl_seconds,
                receipt_only,
            )?));
        }
        Command::Batch {
            manifest,
            script,
            values,
            program_sha256,
            workers,
            ttl_seconds,
        } => {
            let program = report(script, values, program_sha256)?;
            let jobs = read_manifest(&manifest)?;
            return Ok(Some(open()?.batch(jobs, &program, workers, ttl_seconds)?));
        }

        Command::Check(Check {
            script,
            fields,
            same_plan,
            same_args,
            from_same_plan,
            from_same_args,
            pin,
            requests,
            values,
            from_select,
            from_partials,
            from_requests,
            merge_id,
            ttl_seconds,
            from_args,
            from_quote_wide_ints,
            preserve_matches,
        }) => {
            if script.scripts {
                let checked = mica_runtime::check_scripts(io::stdin().lock(), integers, pin)?;
                io::stdout().lock().write_all(&checked)?;
                return Ok(None);
            }
            let source = script.source()?;
            let (args, trusted) = plan::checked_arguments(
                &values.pairs,
                same_plan.as_ref().map(|_| same_args.as_slice()),
                &load,
            )?;
            let same_plan = same_plan.as_deref().map(|source| Reference {
                source,
                args: &trusted,
            });
            let from_values: Vec<_> = from_same_args.iter().map(String::as_str).collect();
            let from_same_plan = from_same_plan
                .as_deref()
                .map(|source| (source, from_values.as_slice()));
            let jobs = requests
                .as_deref()
                .map(|p| file(p, 256 * 1024))
                .transpose()?;
            let from = if let Some(path) = from_select {
                Some(Upstream::Select(FromSelect {
                    script: file(&path, plan::LIMIT)?,
                    args: from_args,
                    quote_wide_ints: from_quote_wide_ints,
                    preserve_matches,
                }))
            } else if let Some(path) = from_partials {
                Some(Upstream::Partials(FromPartials {
                    script: file(&path, plan::LIMIT)?,
                    args: from_args,
                    merge: merge_id.map(|id| MergeTarget { id, ttl_seconds }),
                    requests: from_requests
                        .as_deref()
                        .map(|p| file(p, 256 * 1024))
                        .transpose()?,
                }))
            } else {
                None
            };
            let checked = if let Some(from) = from {
                from.check(
                    &source,
                    fields.as_deref(),
                    &args,
                    integers,
                    CheckOptions {
                        pin,
                        requests: jobs.as_deref(),
                        same_plan,
                    },
                    from_same_plan,
                )?
                .0
            } else {
                let (local, _) = program::check_plan(
                    &source,
                    &args,
                    same_plan,
                    |s| plan::prepare(s, fields.as_deref()),
                    false,
                )?;
                let checked = if pin {
                    plan::ordered_plan(&program::describe(
                        &source,
                        &args,
                        &local,
                        integers,
                        jobs.as_deref(),
                        JsonIntegers::Numbers,
                    )?)?
                } else {
                    serde_json::from_str(&local.json(JsonIntegers::Numbers)?)?
                };
                local.output_integers(integers).encode(&checked)?
            };
            println!("{checked}");
            return Ok(None);
        }
        Command::Run(Run {
            script,
            values,
            manifest,
            inputs,
            session,
            receipts,
            summary_text,
            rankings,
            allow_select,
            parts,
            partials,
            producer,
            top_only,
            input_sha256,
            program_sha256,
        }) => {
            ensure!(
                !receipts || session || script.scripts || inputs,
                "--receipts needs --session, --scripts or --inputs"
            );
            ensure!(
                !receipts || script.scripts || program_sha256.is_some(),
                "--receipts needs --program-sha256 for a fixed rule"
            );
            if session {
                let fixed = if script.scripts {
                    None
                } else {
                    let local = program::compile(
                        &script.source()?,
                        &plan::arguments_with_reports(&values.pairs, &load)?,
                        integers,
                        program_sha256.as_deref(),
                    )?;
                    match &local {
                        plan::Local::Report(plan) => {
                            ensure!(!plan.wait, "--session cannot wait for a reply")
                        }
                        plan::Local::Rows(_) => {
                            ensure!(allow_select, "--session needs a synchronous report")
                        }
                    }
                    Some(local)
                };
                storage::prepare_dir(&cli.home, "home")?;
                let lanes = slots::Session::default();
                let errors = mica_runtime::cli::session(
                    io::stdin().lock(),
                    io::stdout().lock(),
                    fixed
                        .as_ref()
                        .map(|local| (local, program_sha256.as_deref())),
                    mica_runtime::cli::SessionOptions {
                        integers,
                        receipts,
                        summary_text,
                        rankings,
                        allow_select,
                    },
                    || lanes.acquire(&cli.home, wait),
                )?;
                if errors != 0 {
                    std::process::exit(2);
                }
                return Ok(None);
            }
            let approved_array = if receipts {
                Some(
                    input_sha256
                        .as_ref()
                        .context("--receipts needs --input-sha256")?,
                )
            } else {
                None
            };
            if script.scripts {
                storage::prepare_dir(&cli.home, "home")?;
                let _grant = slots::acquire(&cli.home, 1, wait)?;
                let output = match approved_array {
                    Some(array) => {
                        mica_runtime::run_scripts_with_receipt(io::stdin().lock(), array, integers)?
                    }
                    None => mica_runtime::run_scripts(
                        io::stdin().lock(),
                        input_sha256.as_ref(),
                        integers,
                    )?,
                };
                io::stdout().lock().write_all(&output)?;
                return Ok(None);
            }
            let local = producer.compile(
                &script.source()?,
                &plan::arguments_with_reports(&values.pairs, &load)?,
                integers,
                program_sha256.as_deref(),
            )?;
            match &local {
                plan::Local::Report(plan) => ensure!(
                    !plan.wait,
                    "run cannot wait for a reply. Use submit for scripts with await"
                ),
                plan::Local::Rows(_) => {
                    ensure!(!inputs, "--inputs needs a synchronous report");
                    ensure!(
                        manifest.is_none() && partials.is_none() && !top_only,
                        "jsonl.select needs stdin or --parts without --top-only"
                    );
                }
            }
            storage::prepare_dir(&cli.home, "home")?;
            if let Some(path) = manifest {
                let plan = local.into_report()?;
                store::run_manifest(
                    &cli.home,
                    wait,
                    &plan,
                    &read_manifest(&path)?,
                    integers,
                    io::stdout(),
                )?;
                return Ok(None);
            }
            let output = if inputs {
                let _grant = slots::acquire(&cli.home, 1, wait)?;
                match approved_array {
                    Some(array) => parts::run_inputs_with_receipt(
                        io::stdin().lock(),
                        &local,
                        integers,
                        array,
                        program_sha256.as_deref().context("missing program pin")?,
                    )?,
                    None => parts::run_inputs(
                        io::stdin().lock(),
                        &local,
                        integers,
                        input_sha256.as_ref(),
                    )?,
                }
            } else if let Some(path) = partials {
                let list = read_partials(&path, input_sha256.as_ref())?;
                open()?.run_partials(&list, &local.into_report()?)?
            } else if let Some(path) = parts {
                let parts = read_parts(&path, input_sha256.as_ref())?;
                let _inputs = storage::admit(&cli.home, None)?;
                let _grant = slots::acquire(&cli.home, 1, wait)?;
                parts::run(&parts, &cli.home, &local, integers)?
            } else {
                let _grant = slots::acquire(&cli.home, 1, wait)?;
                stream::run_local(
                    &mut io::stdin().lock(),
                    &local,
                    integers,
                    input_sha256.as_ref(),
                )?
            };
            // Project only after the full summary has passed validation and size limits.
            if top_only {
                let top = serde_json::from_slice::<
                    mica_runtime::cli::Ranking<&serde_json::value::RawValue>,
                >(&output)?
                .top;
                println!("{top}");
            } else {
                io::stdout().lock().write_all(&output)?;
            }
            return Ok(None);
        }
    };
    let mut db = open()?;
    Ok(Some(match command {
        Stored::Init => json!({"home":db.home,"inputs":db.home.join("inputs")}),
        Stored::Status => db.status()?,
        Stored::Quota {
            input_bytes,
            db_pages,
        } => db.quota(input_bytes, db_pages)?,
        Stored::PruneInput { input, apply } => db.prune(&input, apply.as_deref())?,
        Stored::Pending {
            after,
            limit,
            details,
        } => {
            println!("{}", db.pending_json(&after, limit, details)?);
            return Ok(None);
        }
        Stored::Show { id, request } => db.show_checked(&id, request.as_deref())?,
        Stored::Cancel { id, request } => db.settle(&id, &request, None)?,
        Stored::Resolve {
            id,
            request,
            answer,
            review_sha256,
            confirm_review,
        } => {
            let text = match answer {
                Some(s) => s,
                None => bounded(io::stdin().lock(), 4096)?,
            };
            db.settle_checked(
                &id,
                &request,
                Some(&text),
                review_sha256.as_deref(),
                confirm_review,
            )?
        }
    }))
}

impl Run {
    // Walk the arguments in order. A fixed script may carry its own
    // approval. With --scripts the approvals belong to the individual
    // entries. Leave ambiguous invocations and diagnostics to clap.
    fn plain(args: &[OsString], quote: &mut bool) -> Option<Self> {
        let mut run = Self::default();
        let mut source = false;
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            if !source && plain_value(flag) {
                run.script.script = Some(flag.into());
                source = true;
                continue;
            }
            let mut value = || args.next().filter(|s| plain_value(s));
            let slot = match flag.to_str()? {
                "--quote-wide-ints" => &mut *quote,
                "--scripts" if !source => {
                    run.script.scripts = true;
                    source = true;
                    continue;
                }
                "-e" | "--code" if !source => {
                    run.script.code = Some(value()?.to_str()?.to_owned());
                    source = true;
                    continue;
                }
                "--arg" => {
                    run.values.pairs.push(value()?.to_str()?.to_owned());
                    continue;
                }
                "--parts" if run.parts.is_none() => {
                    run.parts = Some(value()?.into());
                    continue;
                }
                "--manifest" if run.manifest.is_none() => {
                    run.manifest = Some(value()?.into());
                    continue;
                }
                "--program-sha256" if run.program_sha256.is_none() => {
                    let pin = value()?.to_str()?;
                    plan::Local::validate_program_id(pin).ok()?;
                    run.program_sha256 = Some(pin.to_owned());
                    continue;
                }
                "--input-sha256" if run.input_sha256.is_none() => {
                    run.input_sha256 = Some(value()?.to_str()?.parse().ok()?);
                    continue;
                }
                "--top-only" => &mut run.top_only,
                "--inputs" => &mut run.inputs,
                "--session" => &mut run.session,
                "--receipts" => &mut run.receipts,
                "--allow-select" => &mut run.allow_select,
                "--summary-text" => &mut run.summary_text,
                "--rankings" => &mut run.rankings,
                _ => return None,
            };
            if std::mem::replace(slot, true) {
                return None;
            }
        }
        let scripts = run.script.scripts;
        let manifest = run.manifest.is_some();
        let parts = run.parts.is_some();
        let digest = run.input_sha256.is_some();
        // Independent arrays, a manifest and a list of parts are
        // alternative sources. Only a single report can use --top-only.
        let many = scripts || run.inputs || manifest;
        if !source
            || (scripts
                && (!run.values.pairs.is_empty() || run.program_sha256.is_some() || run.inputs))
            || (manifest && (scripts || run.inputs || digest))
            || (many && (parts || run.top_only))
            || (run.session && (manifest || parts || run.inputs || run.top_only || digest))
            || (!run.session && (run.summary_text || run.allow_select || run.rankings))
            || (run.receipts && !run.session && !digest)
            || (run.rankings && (run.allow_select || run.summary_text))
        {
            return None;
        }
        Some(run)
    }
}

fn plain_value(s: &OsStr) -> bool {
    !s.is_empty() && !s.as_encoded_bytes().starts_with(b"-")
}

impl Check {
    // A single consumer may be checked against a selection or partial
    // reports. Keep candidate and trusted arguments in source order.
    // Leave incomplete pairs, merge requests and conflicts to clap.
    fn single(&mut self, args: &[OsString]) -> Option<()> {
        let mut args = args.iter();
        let mut source = false;
        while let Some(flag) = args.next() {
            if !source && plain_value(flag) {
                self.script.script = Some(flag.into());
                source = true;
                continue;
            }
            let name = flag.to_str()?;
            match name {
                "--pin" if !self.pin => {
                    self.pin = true;
                    continue;
                }
                "--preserve-matches" if !self.preserve_matches => {
                    self.preserve_matches = true;
                    continue;
                }
                "--from-quote-wide-ints" if !self.from_quote_wide_ints => {
                    self.from_quote_wide_ints = true;
                    continue;
                }
                _ => {}
            }
            let value = args.next().filter(|s| plain_value(s))?;
            let text = || value.to_str().map(str::to_owned);
            match name {
                "--requests" if self.requests.is_none() => self.requests = Some(value.into()),
                "--from-select" if self.from_select.is_none() => {
                    self.from_select = Some(value.into())
                }
                "--from-partials" if self.from_partials.is_none() => {
                    self.from_partials = Some(value.into())
                }
                "-e" | "--code" if !source => {
                    self.script.code = Some(text()?);
                    source = true;
                }
                "--fields" if self.fields.is_none() => self.fields = Some(text()?),
                "--same-plan" if self.same_plan.is_none() => self.same_plan = Some(text()?),
                "--from-same-plan" if self.from_same_plan.is_none() => {
                    self.from_same_plan = Some(text()?)
                }
                "--arg" => self.values.pairs.push(text()?),
                "--from-arg" => self.from_args.push(text()?),
                "--same-arg" => self.same_args.push(text()?),
                "--from-same-arg" => self.from_same_args.push(text()?),
                _ => return None,
            }
        }
        let selection = self.from_select.is_some();
        let partials = self.from_partials.is_some();
        let paired = selection || partials;
        // A paired policy must cover both stages. The full parser and
        // checker retain the diagnostics for missing options.
        (source
            && (self.pin || self.requests.is_none())
            && (self.same_args.is_empty() || self.same_plan.is_some())
            && (self.from_same_args.is_empty() || self.from_same_plan.is_some())
            && (self.from_same_plan.is_some() == (paired && self.same_plan.is_some()))
            && !(selection && partials)
            && (selection || !(self.preserve_matches || self.from_quote_wide_ints))
            && (paired || self.from_args.is_empty()))
        .then_some(())
    }
}

impl Cli {
    // Recognize simple script calls with their output flags. Leave all
    // diagnostics, extra options and ambiguous forms to clap.
    fn plain(args: &[OsString]) -> Option<Self> {
        let (home, tail) = match args.get(1..)? {
            [key, path, tail @ ..] if key == "--home" && plain_value(path) => {
                (path.as_os_str(), tail)
            }
            tail => (OsStr::new(DEFAULT_HOME), tail),
        };
        let (name, args, mut quote_wide_ints) = match tail {
            [flag, name, args @ ..] | [name, flag, args @ ..] | [name, args @ .., flag]
                if flag == "--quote-wide-ints" =>
            {
                (name, args, true)
            }
            [name, args @ ..] => (name, args, false),
            [] => return None,
        };
        let command = match name.to_str()? {
            "serve" if args.is_empty() => Command::Serve,
            "show" if args.len() == 1 && plain_value(&args[0]) => Command::Stored(Stored::Show {
                id: args[0].to_str()?.to_owned(),
                request: None,
            }),
            "check" => {
                let mut check = Check::default();
                match args {
                    [flag] if flag == "--scripts" => check.script.scripts = true,
                    [left, right]
                        if (left == "--scripts" && right == "--pin")
                            || (left == "--pin" && right == "--scripts") =>
                    {
                        check.script.scripts = true;
                        check.pin = true;
                    }
                    _ => check.single(args)?,
                }
                Command::Check(check)
            }
            "run" => Command::Run(Run::plain(args, &mut quote_wide_ints)?),
            _ => return None,
        };
        Some(Self {
            home: home.into(),
            slot_wait_ms: DEFAULT_WAIT_MS,
            quote_wide_ints,
            command,
        })
    }
}

#[cold]
fn parse_full(args: Vec<OsString>) -> Cli {
    Cli::parse_from(args)
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    let cli = Cli::plain(&args).unwrap_or_else(|| parse_full(args));
    let integers = if cli.quote_wide_ints {
        JsonIntegers::QuoteWide
    } else {
        JsonIntegers::Numbers
    };
    if let Some(value) = execute(cli, integers)? {
        println!("{}", integers.encode(&value)?);
        if value["errors"].as_u64().unwrap_or(0) > 0 {
            std::process::exit(2)
        }
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{}", json!({"error":format!("{e:#}")}));
        std::process::exit(1)
    }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
