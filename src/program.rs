//! A host may identify exactly the program it inspected, independently of
//! which input or job it approves. Nothing here opens an input or grants work.
use crate::plan;
use anyhow::{bail, ensure, Context, Result};
use mica_runtime::{ExpectedRequest, JsonIntegers, PartialList, RequestPlan};
use serde::Serialize;
use serde_json::value::RawValue;
use std::sync::Arc;

#[derive(Serialize)]
pub struct Checked {
    // RawValue bypasses outer number formatting. Encode the plan for the
    // whole document, but bind the digest to this program's output mode.
    plan: Box<RawValue>,
    output_integers: JsonIntegers,
    program_sha256: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    requests: Vec<ExpectedRequest>,
    // A session can reuse the binding that predicted these IDs. None of
    // the caller's input names or digests needs to survive the check.
    #[serde(skip)]
    binding: Option<RequestPlan>,
}

pub fn describe(
    source: &str,
    args: &plan::Arguments<'_>,
    local: &plan::Local,
    output: JsonIntegers,
    requests: Option<&str>,
    display: JsonIntegers,
) -> Result<Checked> {
    let (requests, binding) = match requests {
        Some(jobs) => {
            let plan::Local::Report(report) = local else {
                bail!("request IDs require a report");
            };
            let binding = RequestPlan::for_report_binding(source, args, report);
            (binding.requests(jobs)?, Some(binding))
        }
        None => (Vec::new(), None),
    };
    Ok(Checked {
        plan: RawValue::from_string(local.json(display)?)?,
        output_integers: local.output_integers(output),
        program_sha256: local.program_sha256(source, args, output)?,
        requests,
        binding,
    })
}

#[derive(Clone, Copy)]
pub struct Reference<'a> {
    pub source: &'a str,
    pub args: &'a plan::Arguments<'a>,
}

pub fn check_plan(
    source: &str,
    args: &plan::Arguments<'_>,
    reference: Option<Reference<'_>>,
    prepare: impl Fn(&str) -> Result<plan::Prepared>,
    retain: bool,
) -> Result<(plan::Local, Option<plan::Prepared>)> {
    let template = prepare(source)?;
    // Both argument lists have been verified independently. One binding
    // suffices only for the very same template and resolved values.
    let shared = reference.is_some_and(|r| r.source == source && args == r.args);
    let approved = match reference {
        None => None,
        Some(_) if shared => None,
        Some(r) => Some(
            if r.source == source {
                template.bind(r.args)
            } else {
                prepare(r.source).and_then(|t| t.finish(r.args))
            }
            .context("invalid same_plan script")?,
        ),
    };
    let (bound, template) = if retain {
        (template.bind(args), Some(template))
    } else {
        (template.finish(args), None)
    };
    // Preserve the original error location for a failed trusted binding.
    let local = if shared && !args.is_empty() {
        bound.context("invalid same_plan script")?
    } else {
        bound?
    };
    if let Some(approved) = approved {
        local.require_same_plan(&approved)?;
    }
    Ok((local, template))
}

pub fn compile(
    source: &str,
    args: &plan::Arguments<'_>,
    output: JsonIntegers,
    expected: Option<&str>,
) -> Result<plan::Local> {
    bind(plan::prepare(source, None)?, source, args, output, expected)
}

pub fn bind(
    prepared: plan::Prepared,
    source: &str,
    args: &plan::Arguments<'_>,
    output: JsonIntegers,
    expected: Option<&str>,
) -> Result<plan::Local> {
    let local = prepared.finish(args)?;
    if let Some(expected) = expected {
        local.verify_program(source, args, output, expected)?;
    }
    Ok(local)
}

// Derive the existing request-key bytes once per binding. No script, argument
// or program digest needs to be added to the database or the stored summary.
pub struct ReportProgram {
    pub plan: plan::Plan,
    pub requests: RequestPlan,
}

impl ReportProgram {
    pub fn new(source: &str, args: &plan::Arguments<'_>, plan: plan::Plan) -> Self {
        Self {
            requests: RequestPlan::for_report_binding(source, args, &plan),
            plan,
        }
    }

    pub fn compile(
        source: &str,
        args: &plan::Arguments<'_>,
        output: JsonIntegers,
        expected: Option<&str>,
    ) -> Result<Self> {
        Ok(Self::new(
            source,
            args,
            compile(source, args, output, expected)?.into_report()?,
        ))
    }
}

// A joint check retains only the expected receipts, not paths or rows.
// One consumer pin is good for exactly its approved merge and retries.
pub struct MergePin {
    digest: String,
    program: ReportProgram,
    pub input: Arc<PartialList>,
    pub request: String,
}

// A program digest alone does not identify a set of input jobs. Only
// explicit joint approvals narrow the two pins to their respective jobs.
pub enum Approval<'a> {
    Program,
    Sources(&'a PartialList),
    Merge(&'a MergePin),
}

impl Approval<'_> {
    pub fn check_source(&self, id: &str, request: Option<&str>) -> Result<()> {
        if let Self::Sources(input) = self {
            ensure!(
                input
                    .receipts()
                    .iter()
                    .any(|r| r.id == id && Some(r.request.as_str()) == request),
                "checked producer needs an approved source id and request for {id}"
            );
        }
        Ok(())
    }
}

// Keep one check per connection. Only an explicit merge target adds a
// consumer to the producer pin. The next check clears both together.
#[derive(Default)]
pub enum Preflight {
    #[default]
    Empty,
    Template(String, Box<plan::Prepared>),
    Pinned(String, Box<ReportProgram>, Option<Box<MergePin>>),
}

#[derive(Clone, Copy, Default)]
pub struct CheckOptions<'a> {
    pub pin: bool,
    pub requests: Option<&'a str>,
    pub same_plan: Option<Reference<'a>>,
}

impl Preflight {
    // Publish only after the full reply has been encoded.
    pub fn encode_pin(
        source: &str,
        args: &plan::Arguments<'_>,
        local: plan::Local,
        output: JsonIntegers,
        requests: Option<&str>,
        display: JsonIntegers,
        encode: impl FnOnce(&Checked) -> Result<String>,
    ) -> Result<(String, Self)> {
        let description = describe(source, args, &local, output, requests, display)?;
        let encoded = encode(&description)?;
        let id = description.program_sha256;
        let binding = description.binding;
        let state = match local {
            plan::Local::Rows(_) => Self::Empty,
            plan::Local::Report(plan) => {
                let requests =
                    binding.unwrap_or_else(|| RequestPlan::for_report_binding(source, args, &plan));
                Self::Pinned(id, Box::new(ReportProgram { plan, requests }), None)
            }
        };
        Ok((encoded, state))
    }

    pub fn encode_merge(
        producer: ReportProgram,
        consumer: ReportProgram,
        digests: (String, String),
        jobs: &str,
        target: &crate::MergeTarget,
        mode: JsonIntegers,
    ) -> Result<(String, Self)> {
        let input = producer.requests.partial_list(jobs)?;
        let approval = ExpectedRequest {
            id: target.id.clone(),
            request: consumer
                .requests
                .for_partials(&target.id, &input, target.ttl_seconds)?,
        };
        // Borrow the same ordered requests for the reply and later execution.
        #[derive(Serialize)]
        struct Bound<'a> {
            plan: Box<RawValue>,
            output_integers: JsonIntegers,
            program_sha256: &'a str,
            requests: &'a [ExpectedRequest],
        }
        #[derive(Serialize)]
        struct Pair<'a> {
            from_partials: Bound<'a>,
            consumer: Bound<'a>,
        }
        let (sender, receiver) = digests;
        let encoded = JsonIntegers::QuoteWide.encode(&Pair {
            from_partials: Bound {
                plan: RawValue::from_string(producer.plan.json(JsonIntegers::QuoteWide)?)?,
                output_integers: JsonIntegers::QuoteWide,
                program_sha256: &sender,
                requests: input.receipts(),
            },
            consumer: Bound {
                plan: RawValue::from_string(consumer.plan.json(JsonIntegers::QuoteWide)?)?,
                output_integers: mode,
                program_sha256: &receiver,
                requests: std::slice::from_ref(&approval),
            },
        })?;
        let merge = MergePin {
            digest: receiver,
            program: consumer,
            input: Arc::new(input),
            request: approval.request,
        };
        Ok((
            encoded,
            Self::Pinned(sender, Box::new(producer), Some(Box::new(merge))),
        ))
    }

    pub fn check(
        &mut self,
        source: &str,
        fields: Option<&str>,
        args: &plan::Arguments<'_>,
        output: JsonIntegers,
        options: CheckOptions<'_>,
    ) -> Result<String> {
        *self = Self::Empty;
        let CheckOptions {
            pin,
            requests,
            same_plan,
        } = options;
        ensure!(pin || requests.is_none(), "requests require pin");
        let (local, template) =
            check_plan(source, args, same_plan, |s| plan::prepare(s, fields), !pin)?;
        let local_display = local.output_integers(output);
        if pin {
            let (encoded, state) = Self::encode_pin(
                source,
                args,
                local,
                output,
                requests,
                local_display,
                |description| description.output_integers.encode(description),
            )?;
            *self = state;
            return Ok(encoded);
        }
        let encoded = local.json(local_display)?;
        if let (Some(template), plan::Local::Report(_)) = (template, &local) {
            *self = Self::Template(source.to_owned(), Box::new(template));
        }
        Ok(encoded)
    }

    pub fn pinned(&self, id: &str) -> Result<(&ReportProgram, Approval<'_>)> {
        plan::Local::validate_program_id(id)?;
        match self {
            Self::Pinned(key, program, pair) if key.eq_ignore_ascii_case(id) => {
                let approval = match pair {
                    Some(merge) => Approval::Sources(&merge.input),
                    None => Approval::Program,
                };
                Ok((program, approval))
            }
            Self::Pinned(_, _, Some(merge)) if merge.digest.eq_ignore_ascii_case(id) => {
                Ok((&merge.program, Approval::Merge(merge)))
            }
            _ => {
                bail!("no matching pinned report in this session. Check the script again with pin")
            }
        }
    }

    fn matching(&mut self, source: &str) -> Option<plan::Prepared> {
        if !matches!(self, Self::Template(..)) {
            return None;
        }
        let Self::Template(checked, template) = std::mem::take(self) else {
            unreachable!()
        };
        (checked == source).then_some(*template)
    }

    pub fn compile(&mut self, source: &str, args: &plan::Arguments<'_>) -> Result<ReportProgram> {
        let template = self
            .matching(source)
            .map_or_else(|| plan::prepare(source, None), Ok)?;
        Ok(ReportProgram::new(
            source,
            args,
            template.finish(args)?.into_report()?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_partial_bindings_match_rust() -> Result<()> {
        use crate::{FromPartials, Upstream};
        use mica_runtime::{FieldType, InputSha256, ReportTemplate};
        use serde_json::{json, Value};
        let output = JsonIntegers::Numbers;
        let source = r#"jsonl.require_range(.offset,$lo,$hi,"complete")
jsonl.group_by(.route,indicator(.ms >= 80),.count,all)
jsonl.report("quote_wide")"#;
        let receiver = r#"jsonl.read("quote_wide","counted")
jsonl.require_row(.sum >= -9007199254740993)
jsonl.group_by(.key,totals(.sum,.count),.mean,all)
jsonl.above(.mean,ratio($n,10))"#;
        let calls = std::cell::Cell::new(0);
        let template = ReportTemplate::compile_for(source, |field| {
            calls.set(calls.get() + 1);
            match field {
                "offset" | "ms" => Some(FieldType::Int),
                "route" => Some(FieldType::Text),
                _ => None,
            }
        })?;
        let before = calls.get();
        assert!(before >= 3);
        assert!(ReportTemplate::compile("jsonl.select(.n:int)").is_err());
        assert!(ReportTemplate::compile(plan::DEFAULT).is_err());
        let first = 1i64 << 53;
        let data = |i| format!(r#"{{"offset":{i},"route":"cart","ms":80}}"#);
        let mut saved = Vec::new();
        for n in [first, first + 1] {
            let lo = format!("lo={n}");
            let hi = format!("hi={n}");
            let (local, jobs, digest) = template.bind(&[&hi, &lo], output)?;
            let input = data(n);
            let hash = InputSha256::of(input.as_bytes());
            let request = jobs.for_input("s", "slice.jsonl", &hash, None)?;
            let manifest = json!([{"id":"s","input":"slice.jsonl","input_sha256":hash.as_str()}]);
            let from = Upstream::Partials(FromPartials {
                script: source.into(),
                args: vec![lo, hi],
                requests: Some(manifest.to_string()),
                merge: None,
            });
            let (reply, slot) = from.check(
                receiver,
                None,
                &plan::arguments(&["n=7"])?,
                output,
                CheckOptions {
                    pin: true,
                    requests: None,
                    same_plan: Some(Reference {
                        source: receiver,
                        args: &plan::arguments(&["n=7"])?,
                    }),
                },
                Some((source, &[&format!("lo={n}"), &format!("hi={n}")])),
            )?;
            let pair: Value = serde_json::from_str(&reply)?;
            let producer = &pair["from_partials"];
            assert_eq!(producer["program_sha256"], digest);
            assert_eq!(producer["plan"]["require_ranges"][0]["min"], n.to_string());
            assert_eq!(producer["requests"][0]["request"], request);
            assert!(slot.pinned(&digest)?.0.requests == jobs);
            assert_eq!(local.counts(input.as_bytes())?.matched, 1);
            let downstream = ReportTemplate::compile_from_partials(receiver, &local)?;
            assert!(downstream.bind(&["n=11"], output).is_err());
            let (_, _, consumer) = downstream.bind(&["n=7"], output)?;
            // Only the sender requires quoted output. Its display mode
            // covers both plans without changing the consumer's binding.
            let checked = &pair["consumer"];
            assert_eq!(
                checked["plan"]["require_rows"][0]["at_least"]["value"],
                "-9007199254740993"
            );
            assert_eq!(checked["output_integers"], "numbers");
            assert_eq!(checked["program_sha256"], consumer);
            assert!(slot.pinned(&consumer).is_err());

            let review = r#"r = jsonl.read(run,"quote_wide","counted")
g = jsonl.group_by(r,.key,totals(.sum,.count),excess(.mean),1)
u = jsonl.above(g,.mean,same_metric($prior))
a = await llm.analyze(u)
return report(run,u,a,"quote_wide")"#;
            let prior = format!(
                "prior={}",
                String::from_utf8(local.run(input.as_bytes())?)?.trim_end()
            );
            let (target, digest_review) =
                RequestPlan::compile_from_partials(review, &local, &[&prior], output)?;
            let list = jobs.partial_list(&manifest.to_string())?;
            let expected = target.for_partials("review", &list, Some(60))?;
            let Upstream::Partials(mut spec) = from else {
                unreachable!()
            };
            spec.merge = Some(crate::MergeTarget {
                id: "review".into(),
                ttl_seconds: Some(60),
            });
            let (result, _) = Upstream::Partials(spec).check(
                review,
                None,
                &plan::arguments(&[&prior])?,
                output,
                CheckOptions {
                    pin: true,
                    ..Default::default()
                },
                None,
            )?;
            let checked: Value = serde_json::from_str(&result)?;
            assert_eq!(checked["consumer"]["program_sha256"], digest_review);
            assert_eq!(checked["consumer"]["requests"][0]["request"], expected);
            saved.push((local, digest, jobs));
        }
        assert!(template.bind(&["lo=1", "hi=0"], output).is_err());
        assert_ne!(saved[0].1, saved[1].1);
        assert!(saved[0].2 != saved[1].2);
        assert_eq!(saved[0].0.counts(data(first).as_bytes())?.matched, 1);
        assert!(saved[0].0.counts(data(first + 1).as_bytes()).is_err());
        assert_eq!(calls.get(), before);
        Ok(())
    }

    #[test]
    fn pinned_program_matches_rust_and_reuses_the_binding() -> Result<()> {
        use mica_runtime::{Program, ReportTemplate};
        let source = "jsonl.at_least(.bytes, $n)\njsonl.sum_by(.extension, .bytes, $k)";
        let values = ["n=9007199254740993", "k=3"];
        let mode = JsonIntegers::QuoteWide;
        let (local, id) = Program::compile_with_digest(source, &values, mode)?;
        // Independently encoded with the exact integer in the typed plan.
        assert_eq!(
            id,
            "c133a33424dfdd6bea1e75525de468761e3b2332e1aa26b919307bf6d3e7a3e2"
        );
        let row = br#"{"bytes":9007199254740993,"extension":"js"}"#;
        let result: serde_json::Value = serde_json::from_slice(&local.run(row.as_slice())?)?;
        assert_eq!(result["top"][0]["sum"], "9007199254740993");
        let mut slot = Preflight::default();
        let options = CheckOptions {
            pin: true,
            ..Default::default()
        };
        let reversed = [values[1], values[0]];
        let args = plan::arguments(&reversed)?;
        let checked: serde_json::Value = serde_json::from_str(&slot.check(
            source,
            Some(".bytes: int, .extension: text"),
            &args,
            mode,
            options,
        )?)?;
        assert_eq!(checked["program_sha256"], id);
        assert_eq!(checked["plan"]["at_least"]["value"], "9007199254740993");
        let (bound, _) = slot.pinned(&id)?;
        assert!(std::ptr::eq(bound, slot.pinned(&id)?.0));
        assert!(bound.requests == ReportProgram::compile(source, &args, mode, Some(&id))?.requests);
        // Reuse one parsed report with two independent argument lists.
        let report = ReportTemplate::compile(source)?;
        let check = |proposal: &[&str]| {
            report.bind_checked_with_reports(proposal, &report, &values, mode, |_| {
                panic!("unexpected saved report")
            })
        };
        let (verified, requests, pin) = check(&reversed)?;
        assert_eq!(pin, id);
        assert!(requests == bound.requests);
        verified.require_same_plan(&local)?;
        let rounded = ["n=9007199254740992", "k=3"];
        assert!(check(&rounded).is_err());
        assert!(verified
            .run_with_integers(row.as_slice(), JsonIntegers::Numbers)
            .is_err());
        assert_eq!(verified.run(row.as_slice())?, local.run(row.as_slice())?);
        let near = plan::arguments(&rounded)?;
        assert!(compile(source, &near, mode, Some(&id)).is_err());
        assert!(compile(source, &args, JsonIntegers::Numbers, Some(&id)).is_err());
        assert!(compile(&format!("{source}\n"), &args, mode, Some(&id)).is_err());
        // An ordinary call can bind new values but cannot alter the pinned rule.
        assert_ne!(slot.compile(source, &near)?.plan, slot.pinned(&id)?.0.plan);
        assert!(slot
            .check(source, None, &plan::Arguments::new(), mode, options)
            .is_err());
        assert!(slot.pinned(&id).is_err());
        Ok(())
    }

    #[test]
    fn reuse_only_the_last_checked_source() -> Result<()> {
        let source = include_str!("../examples/size.mica");
        let fields = Some(".extension: text, .bytes: int");
        let options = CheckOptions::default();
        let mut slot = Preflight::default();
        let empty = plan::Arguments::new();
        slot.check(source, fields, &empty, JsonIntegers::Numbers, options)?;
        assert!(slot.matching(source).is_some());
        assert!(slot.matching(source).is_none());
        slot.check(source, fields, &empty, JsonIntegers::Numbers, options)?;
        assert!(slot.matching(&format!("{source}\n")).is_none());
        slot.check(source, fields, &empty, JsonIntegers::Numbers, options)?;
        assert!(slot
            .check(
                source,
                Some(".extension: text"),
                &empty,
                JsonIntegers::Numbers,
                options,
            )
            .is_err());
        assert!(slot.matching(source).is_none());
        Ok(())
    }
}
