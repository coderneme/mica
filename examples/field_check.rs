//! Check a proposal before opening the host's input. No external tools or model.
use anyhow::{ensure, Result};
use mica_runtime::{
    FieldError, FieldType, GroupLimit, JsonIntegers, MatchConditions, Metric, Program, ReportSpec,
};
use serde::Deserialize;
use std::collections::BTreeMap;

const RULE: &str = include_str!("paid-check.mica");
const TOOLS: &str = "jsonl.at_least(.units, 1)\njsonl.sum_by(.tool, .units, 3)";
const LOG: &[u8] = include_bytes!("usage.jsonl");
const SEPARATE: &[u8] = br#"{"tool":"test","stage":"check","duration_ms":70,"units":0}
{"tool":"test","stage":"check","duration_ms":30,"units":2}"#;
const EDGE: &[u8] = br#"{"tool":"test","stage":"check","duration_ms":50,"units":1}"#;

fn usage(name: &str) -> Option<FieldType> {
    match name {
        "stage" | "tool" => Some(FieldType::Text),
        "units" | "duration_ms" => Some(FieldType::Int),
        _ => None,
    }
}

fn decide<'a>(source: &str, open: impl FnOnce() -> &'a [u8]) -> Result<String> {
    let program = match Program::compile_for(source, usage) {
        Ok(program) => program,
        Err(err) => {
            return Ok(match err.downcast_ref::<FieldError>() {
                Some(field) => field.to_string(),
                None => "check script".into(),
            })
        }
    };
    let Some(spec) = program.report_spec() else {
        return Ok("expected a JSONL report".into());
    };
    if !spec.per_group.is_empty() {
        return Ok("no per-group thresholds approved".into());
    }
    if spec.require_sum.is_some() {
        return Ok("no sum range approved".into());
    }
    let conditions = spec.conditions;
    if conditions.input_integers != JsonIntegers::Numbers {
        return Ok("expected JSON numbers".into());
    }
    if conditions.input_counted {
        return Ok("expected plain JSONL".into());
    }
    if conditions.require_selection.is_some() {
        return Ok("no selection digest approved".into());
    }
    if !conditions.require_unique.is_empty() {
        return Ok("no identity constraint approved".into());
    }
    if !conditions.require_rows.is_empty() {
        return Ok("no required rows approved".into());
    }
    if !conditions.require_ranges.is_empty() {
        return Ok("no input ranges approved".into());
    }
    if !conditions.equals_int.is_empty() {
        return Ok("no integer equality approved".into());
    }
    if !conditions.above.is_empty() || !conditions.compare_int.is_empty() {
        return Ok("no additional integer comparisons approved".into());
    }
    // Public controls: separate calls do not qualify. The exact boundary does.
    for (sample, expected, hint) in [
        (SEPARATE, 0, "check that both conditions hold on one call"),
        (EDGE, 1, "check the inclusive 50 ms boundary"),
    ] {
        match program.matched(sample) {
            Ok(n) if n == expected => (),
            Ok(_) => return Ok(hint.into()),
            Err(_) => return Ok("check script".into()),
        }
    }
    if conditions.equals != BTreeMap::from([("stage", "check"), ("tool", "test")]) {
        return Ok("check the tool and stage".into());
    }
    if conditions.at_least != BTreeMap::from([("duration_ms", 50), ("units", 1)]) {
        return Ok("check the duration and unit thresholds".into());
    }
    // Runtime errors stay with the host. Never turn an unreadable row into a pass.
    let hits = program.matched(open())?;
    Ok(if hits == 0 { "clear" } else { "review" }.into())
}

fn tools_for_review<'a>(source: &str, open: impl FnOnce() -> &'a [u8]) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Tool {
        key: String,
    }
    #[derive(Deserialize)]
    struct Report {
        top: Vec<Tool>,
    }

    let program = Program::compile_for(source, usage)?;
    let approved = ReportSpec {
        output_integers: JsonIntegers::Numbers,
        conditions: MatchConditions {
            input_integers: JsonIntegers::Numbers,
            input_counted: false,
            require_selection: None,
            inventory_sha256: None,
            require_unique: BTreeMap::new(),
            require_rows: &[],
            require_ranges: &[],
            equals_int: BTreeMap::new(),
            equals: BTreeMap::new(),
            at_least: BTreeMap::from([("units", 1)]),
            above: BTreeMap::new(),
            compare_int: &[],
        },
        group_by: vec!["tool"],
        group_types: vec![FieldType::Text],
        metric: Metric::Sum("units"),
        require_sum: None,
        require_groups: None,
        group_keys_sha256: None,
        change_keys_sha256: None,
        require_top: &[],
        require_pairs: BTreeMap::new(),
        pair_before_filter: false,
        per_group: &[],
        min_growth_rate: None,
        min_prior_count: None,
        min_excess: None,
        min_headroom: None,
        min_count_share: None,
        min_sum_share: None,
        max_count_share: None,
        max_sum_share: None,
        max_count: None,
        max_sum: None,
        max_mean: None,
        min_total: None,
        limit: GroupLimit::Top(3),
    };
    ensure!(
        program.report_spec() == Some(approved),
        "expected the top three tools by positive units"
    );
    let report: Report = serde_json::from_slice(&program.run(open())?)?;
    Ok(report.top.into_iter().map(|tool| tool.key).collect())
}

fn main() -> Result<()> {
    let typo = RULE.replace(".units", ".unit");
    let off_by_one = RULE.replace("50)", "51)");
    let any_tool = RULE.replace(r#"count_value(.tool, "test")"#, "count_by(.tool, 1)");
    let missing = br#"{"tool":"test","stage":"check","duration_ms":62}"#;
    for (case, source, input) in [
        ("spelling", typo.as_str(), LOG),
        ("boundary", off_by_one.as_str(), LOG),
        ("any tool", any_tool.as_str(), LOG),
        ("missing data", RULE, missing.as_slice()),
        ("corrected", RULE, LOG),
        ("paid", RULE, EDGE),
    ] {
        let mut opened = false;
        let decision = decide(source, || {
            opened = true;
            input
        });
        println!(
            "{case} | opened={opened} | {}",
            decision.as_deref().unwrap_or("hold")
        );
    }
    println!("tools for review | {:?}", tools_for_review(TOOLS, || LOG)?);
    Ok(())
}

#[test]
fn check_selection_before_opening_input() -> Result<()> {
    use mica_runtime::SelectionSpec;

    const COLUMNS: &str = "jsonl.select(.tool: text, .units: int)";
    const REVIEW: &str = r#"jsonl.read("quote_wide")
jsonl.group_by(.tool, .units, .sum, 1, count_if(.units >= 1))
jsonl.at_least(.count, 2)
jsonl.at_least(.sum, 9)"#;
    let wire = JsonIntegers::QuoteWide;
    // The host owns REVIEW and approves exactly two columns and every row.
    let review = |source: &str, open: fn() -> &'static [u8]| -> Result<usize> {
        let sender = Program::compile_for(source, usage)?;
        let approved = SelectionSpec {
            output_integers: JsonIntegers::Numbers,
            output_counted: false,
            conditions: MatchConditions {
                input_integers: JsonIntegers::Numbers,
                input_counted: false,
                require_selection: None,
                inventory_sha256: None,
                require_unique: BTreeMap::new(),
                require_rows: &[],
                require_ranges: &[],
                equals_int: BTreeMap::new(),
                equals: BTreeMap::new(),
                at_least: BTreeMap::new(),
                above: BTreeMap::new(),
                compare_int: &[],
            },
            fields: vec![("tool", FieldType::Text), ("units", FieldType::Int)],
        };
        ensure!(
            sender.selection_spec() == Some(approved),
            "unexpected columns or row filters"
        );
        let receiver = Program::compile_after(REVIEW, &sender, wire)?;
        let rows = sender.run_with_integers(open(), wire)?;
        Ok(receiver.counts(rows.as_slice())?.groups)
    };
    assert_eq!(review(COLUMNS, || LOG)?, 0);
    let dropped = format!("jsonl.at_least(.units, 1)\n{COLUMNS}");
    // Type-compatible, but the sum now omits the -2 adjustment.
    let sender = Program::compile(&dropped)?;
    let receiver = Program::compile_after(REVIEW, &sender, wire)?;
    let rows = sender.run_with_integers(LOG, wire)?;
    assert_eq!(receiver.counts(rows.as_slice())?.groups, 1);
    // Check the proposed selection against the original review rule before
    // opening the log. A conditional count does not narrow the sum.
    let err = Program::compile_preserving_matches(REVIEW, &sender, wire)
        .err()
        .unwrap();
    assert!(err
        .to_string()
        .contains(".units may discard downstream matches"));
    // A publisher may safely send a wider time window than the reader needs.
    let sender = Program::compile_for(include_str!("slow-tools.mica"), usage)?;
    let receiver = Program::compile_preserving_matches(
        "jsonl.at_least(.duration_ms, 80)\njsonl.group_by(.tool, .duration_ms, .mean, 1)",
        &sender,
        JsonIntegers::Numbers,
    )?;
    let rows = sender.run(LOG)?;
    assert_eq!(receiver.counts(rows.as_slice())?, receiver.counts(LOG)?);
    for proposed in [
        dropped,
        format!("jsonl.require_range(.duration_ms, 0, 1000)\n{COLUMNS}"),
        COLUMNS.replace("int)", "int, \"counted\")"),
        COLUMNS.replace("int)", "int, \"quote_wide\")"),
        format!("jsonl.equals(.duration_ms, 40)\n{COLUMNS}"),
        format!("jsonl.require_unique(.duration_ms: int)\n{COLUMNS}"),
        format!("jsonl.require_row(.tool == \"build\")\n{COLUMNS}"),
        COLUMNS.replace(".tool:", ".stage: text, .tool:"),
        COLUMNS.replace(".units: int", ".duration_ms: int"),
    ] {
        assert!(review(&proposed, || panic!("opened input")).is_err());
    }
    Ok(())
}

#[test]
fn check_ranking_before_opening_input() -> Result<()> {
    let approved = Program::compile_for(TOOLS, usage)?;
    for source in [
        TOOLS.replace(".tool, .units", ".tool, .duration_ms"),
        TOOLS.replace(".tool", ".stage"),
        TOOLS.replace(".tool, .units", "[.stage, .tool], .units"),
        TOOLS.replace("sum_by(.tool, .units,", "count_by(.tool,"),
        TOOLS.replace("3)", "2)"),
        TOOLS.replace("3)", "4)"),
        TOOLS.replace("3)", "all)"),
        format!("{TOOLS}\njsonl.at_least(.sum, 9)"),
        format!("{TOOLS}\njsonl.at_most(share(.sum), ratio(1, 3))"),
        format!("{TOOLS}\njsonl.require_range(top(.sum), 0, 100)"),
        format!("{TOOLS}\njsonl.require_range(.sum, 0, 10)"),
        format!("{TOOLS}\njsonl.report(\"quote_wide\")"),
    ] {
        let proposal = Program::compile_for(&source, usage)?;
        assert_eq!(proposal.match_conditions(), approved.match_conditions());
        assert_eq!(proposal.matched(LOG)?, 5);
        let mut opened = false;
        let result = tools_for_review(&source, || {
            opened = true;
            LOG
        });
        assert!(!opened && result.is_err(), "{source} gave {result:?}");
    }
    let threshold = TOOLS.replace(".units, 1)", ".units, 0)");
    assert!(tools_for_review(&threshold, || panic!("opened input")).is_err());
    let wire = format!("jsonl.read(\"quote_wide\")\n{TOOLS}");
    assert!(tools_for_review(&wire, || panic!("opened input")).is_err());
    assert_eq!(tools_for_review(TOOLS, || LOG)?, ["build", "lint", "test"]);
    let free = br#"{"tool":"test","units":0}"#;
    assert!(tools_for_review(TOOLS, || free)?.is_empty());
    let incomplete = [LOG, br#"{"tool":"test"}"#].concat();
    let error = tools_for_review(TOOLS, || &incomplete).unwrap_err();
    assert!(format!("{error:#}").contains("row 9"));
    Ok(())
}

#[test]
fn check_rules_before_opening_input() -> Result<()> {
    let any_tool = RULE.replace(r#"count_value(.tool, "test")"#, "count_by(.tool, 1)");
    let too_low = RULE.replace("50)", "40)");
    for (source, hits) in [(&any_tool, 2), (&too_low, 1)] {
        let candidate = Program::compile_for(source, usage)?;
        assert_eq!(candidate.matched(SEPARATE)?, 0);
        assert_eq!(candidate.matched(EDGE)?, 1);
        assert_eq!(candidate.matched(LOG)?, hits);
    }
    for (source, message) in [
        (
            RULE.replace("jsonl.at_least(.units, 1)", "jsonl.equals(.units, 1)"),
            "no integer equality approved",
        ),
        (
            RULE.replace("jsonl.at_least(.units, 1)", "jsonl.above(.units, 0)"),
            "no additional integer comparisons approved",
        ),
        (
            RULE.replace(
                "jsonl.at_least(.units, 1)",
                "jsonl.above(.units, .duration_ms)",
            ),
            "no additional integer comparisons approved",
        ),
        (
            format!("jsonl.require_unique(.duration_ms: int)\n{RULE}"),
            "no identity constraint approved",
        ),
        (
            format!("jsonl.require_row(.stage == \"check\")\n{RULE}"),
            "no required rows approved",
        ),
        (
            format!("jsonl.require_range(.duration_ms, 0, 1000)\n{RULE}"),
            "no input ranges approved",
        ),
        (
            format!("jsonl.read(\"quote_wide\")\n{RULE}"),
            "expected JSON numbers",
        ),
        (
            format!("jsonl.read(\"counted\")\n{RULE}"),
            "expected plain JSONL",
        ),
        (any_tool, "check the tool and stage"),
        (too_low, "check the duration and unit thresholds"),
        (
            RULE.replace(".units", ".unit"),
            "line 3, argument 1: unknown field .unit",
        ),
        (
            RULE.replace(".units", ".stage"),
            "line 3, argument 1: .stage is text, used as int",
        ),
        (
            RULE.replace("50)", "51)"),
            "check the inclusive 50 ms boundary",
        ),
        (
            RULE.replace("jsonl.at_least(.units, 1)", ""),
            "check that both conditions hold on one call",
        ),
        (
            RULE.replace(".duration_ms", ".tool"),
            "line 2, argument 1: .tool is text, used as int",
        ),
    ] {
        let mut opened = false;
        let response = decide(&source, || {
            opened = true;
            LOG
        })?;
        assert!(!opened);
        assert_eq!(response, message);
    }
    let missing = br#"{"tool":"test","stage":"check","duration_ms":62}"#;
    let err = decide(RULE, || missing).unwrap_err();
    assert!(format!("{err:#}").contains("missing integer field .units"));
    let equivalent = RULE.replace(
        r#"count_value(.tool, "test")"#,
        "equals(.tool, \"test\")\njsonl.count_by(.tool, 1)",
    );
    assert_eq!(decide(&equivalent, || LOG)?, "clear");
    assert_eq!(decide(&equivalent, || EDGE)?, "review");
    assert_eq!(decide(RULE, || LOG)?, "clear");
    assert_eq!(decide(RULE, || EDGE)?, "review");
    Ok(())
}
