use super::*;
use anyhow::Result;
use cli::plan;
use std::collections::BTreeMap;

// Check the documented wire limit independently of the implementation.
const MAX_SUMMARY: usize = 8 * 1024;

#[test]
fn approved_list_binds_names_order_and_bytes() -> Result<()> {
    let debit = b"{\"tool\":\"lint\",\"units\":9007199254740993}\n".as_slice();
    let refund = br#"{"tool":"lint","units":-9007199254740992}"#.as_slice();
    let first = InputSha256::of(debit).to_string().to_uppercase();
    let second = InputSha256::of(refund);
    let text = format!(
        r#"[
            {{"input_sha256":"{first}", "input":"a.jsonl"}},
            {{"input":"b.jsonl", "input_sha256":"{second}"}}
        ]"#
    );
    // Independently computed from compact JSON with lower-case hex.
    let expected: InputSha256 = "5efe4c97cd3c74a5a1b5fdfd8b026c36c36c84843149bad4199f4d0bbaea8566"
        .parse()
        .unwrap();
    assert_eq!(PartList::from_json(&text, None)?.sha256()?, expected);
    let list = PartList::from_json(&text, Some(&expected))?;
    for bad in [
        text.replace("b.jsonl", "previous.jsonl"),
        text.replace(&first, second.as_str()),
        text.replace("a.jsonl", "b.jsonl"),
        text.replace("a.jsonl", "nested/a.jsonl"),
        format!(r#"[{{"input":"a.jsonl","input_sha256":"{first}"}}]"#),
        r#"[{"input":"a.jsonl"},{"input":"b.jsonl"}]"#.to_owned(),
    ] {
        assert!(PartList::from_json(&bad, Some(&expected)).is_err(), "{bad}");
    }

    let query = Program::compile("jsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, 1)")?;
    let mut opened = Vec::new();
    let result = query.run_part_list(
        &list,
        |name| {
            opened.push(name.to_owned());
            Ok(if name == "a.jsonl" { debit } else { refund })
        },
        JsonIntegers::QuoteWide,
    )?;
    assert_eq!(opened, ["a.jsonl", "b.jsonl"]);
    let report: serde_json::Value = serde_json::from_slice(&result)?;
    assert_eq!(report["top"], serde_json::json!([{"key":"lint","sum":1}]));
    let err = query.counts_part_list(&list, |_| Ok(debit)).unwrap_err();
    assert!(format!("{err:#}").contains("input part 2: input SHA-256 mismatch"));
    let counts = query.counts_part_list(&list, |name| {
        Ok(if name == "a.jsonl" { debit } else { refund })
    })?;
    assert_eq!((counts.matched, counts.groups), (2, 1));
    Ok(())
}

#[test]
fn counted_selection_distinguishes_empty_from_missing() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let producer = Template::compile(
        r#"jsonl.at_least(.build, $id)
jsonl.select(.tool: text, .build: int, "counted")"#,
    )?
    .bind(&["id=9007199254740993"])?;
    let spec = producer.selection_spec().unwrap();
    assert!(spec.output_counted && !spec.conditions.input_counted);
    let query = r#"jsonl.read("quote_wide", "counted")
jsonl.equals(.build, $id: int)
jsonl.count_by(.tool, 1)"#;
    let receiver = Template::compile_preserving_matches(query, &producer, QuoteWide)?
        .bind(&["id=9007199254740993"])?;
    assert!(receiver.match_conditions().unwrap().input_counted);
    assert!(Template::compile_after(query, &producer, Numbers).is_err());
    let row = br#"{"tool":"test","build":9007199254740993}"#;
    let wire = producer.run_with_integers(&row[..], QuoteWide)?;
    assert_eq!(
        wire,
        b"{\"tool\":\"test\",\"build\":\"9007199254740993\"}\n[\"rows\",1]\n"
    );
    assert_eq!(receiver.matched(&wire[..])?, 1);
    let other = br#"{"tool":"test","build":9007199254740992}"#;
    let empty = producer.run_with_integers(&other[..], QuoteWide)?;
    assert_eq!(empty, b"[\"rows\",0]\n");
    assert_eq!(
        receiver.counts_verified(&empty[..], &InputSha256::of(&empty))?,
        ReportCounts {
            matched: 0,
            groups: 0
        }
    );
    assert!(receiver.run(&b""[..]).is_err());
    assert!(producer.run(&b""[..]).is_err());
    let plain = Program::compile("jsonl.count_by(.tool, 1)")?;
    assert!(plain.run(&empty[..]).is_err());
    assert!(Program::compile_after("jsonl.count_by(.tool, 1)", &producer, QuoteWide).is_err());
    let raw = Program::compile("jsonl.select(.tool: text)")?;
    assert!(Program::compile_after(
        "jsonl.read(\"counted\")\njsonl.count_by(.tool, 1)",
        &raw,
        Numbers
    )
    .is_err());
    let required = Program::compile(
        "jsonl.read(\"counted\")\njsonl.require_row(.tool == \"test\")\njsonl.count_by(.tool, 1)",
    )?;
    assert!(required.counts(&empty[..]).is_err());
    Ok(())
}

#[test]
fn check_filtered_rows_and_group_names() -> Result<()> {
    let script = "jsonl.equals(.state,\"ok\")\njsonl.at_least(.n,1)\njsonl.count_by(.k,1)";
    let program = Program::compile(script)?;
    // The first predicate fails. Even skipped records must have exactly
    // one correctly typed value for each referenced field.
    for invalid in [
        r#"{"state":"skip","k":"a"}"#,
        r#"{"state":"skip","n":"1","k":"a"}"#,
        r#"{"state":"skip","n":1,"\u006e":2,"k":"a"}"#,
        r#"{"state":"skip","state":"ok","n":1,"k":"a"}"#,
    ] {
        assert!(program.run(invalid.as_bytes()).is_err(), "{invalid}");
    }
    let row = |key: &str| serde_json::json!({"k":key, "n":1, "state":"ok"}).to_string();
    for key in [
        "",
        "   ",
        "a\t",
        "a\u{7f}",
        "\u{3000}",
        " \u{3000} ",
        "a\u{85}b",
        "a\t甲",
        "甲\u{85}",
        &"a".repeat(129),
    ] {
        assert!(program.run(row(key).as_bytes()).is_err(), "{key:?}");
    }
    for key in [" a ", " 甲 ", "a\u{3000}", &"a".repeat(128)] {
        let bytes = program.run(row(key).as_bytes())?;
        let report: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(report["top"][0]["key"], key);
    }
    // An ignored note must not put a row the host cannot decode in first place.
    let first = b"{\"state\":\"ok\",\"k\":\"a\",\"n\":65}\n";
    let bad = b"{\"state\":\"ok\",\"k\":\"b\",\"n\":80,\"note\":\"\xff\"}";
    let input = [first.as_slice(), bad].concat();
    let sum = Program::compile("jsonl.sum_by(.k,.n,1)")?;
    let select = Program::compile("jsonl.select(.k:text)")?;
    for rule in [&program, &sum, &select] {
        let err = rule.run(&input[..]).unwrap_err();
        assert_eq!(err.to_string(), "invalid record at row 2");
    }
    assert!(sum.counts(&input[..]).is_err());
    let skipped = b"{\"state\":\"skip\",\"k\":\"a\",\"n\":1,\"extra\":[\"\xc3\"]}\n";
    let parts = [first.as_slice(), skipped].map(InputPart::new);
    let err = program.run_parts(parts, JsonIntegers::Numbers).unwrap_err();
    assert!(format!("{err:#}").contains("input part 2: invalid record at row 2"));
    let ci = Program::compile("r = ci.read(run)\ns = ci.top(r, 1)\nreturn report(run, s)")?;
    let event = b"{\"status\":\"failed\",\"signature\":\"x\",\"duration_ms\":5,\"note\":\"\xff\"}";
    assert_eq!(
        ci.run(&event[..]).unwrap_err().to_string(),
        "invalid record at row 1"
    );
    Ok(())
}

#[test]
fn counted_rows_survive_every_read_boundary() -> Result<()> {
    use std::io::Read;

    let rule = "jsonl.read(\"counted\")\njsonl.sum_by(.k,.n,1)";
    let program = Program::compile(rule)?;
    let data = "{\"k\":\"甲\",\"n\":8}\r\n{\"k\":\"甲\",\"n\":-3}\n[\"rows\",2]".as_bytes();
    let digest = InputSha256::of(data);
    let expected = program.run(data)?;
    let report: serde_json::Value = serde_json::from_slice(&expected)?;
    assert_eq!(report["top"][0], serde_json::json!({"key":"甲","sum":5}));
    assert_eq!(report["input_bytes"], data.len());
    for split in 1..data.len() {
        let (left, right) = data.split_at(split);
        let reply = program.run_verified(left.chain(right), &digest, JsonIntegers::Numbers)?;
        assert_eq!(reply, expected, "split at byte {split}");
    }
    // A malformed byte in an unused field must not hide an earlier error
    // or turn the next row into a continuation of this one.
    let bad = b"{\"k\":\"b\",\"n\":9,\"note\":\"\xff\"}\n[\"rows\",2]\n";
    for (first, message) in [
        ("{\"k\":\"甲\",\"n\":8}\n", "invalid record at row 2"),
        ("{\"k\":\"甲\"}\n", "invalid record at row 1"),
        ("[\"rows\",0]\n", "unexpected data after final row count"),
    ] {
        let input = [first.as_bytes(), bad].concat();
        for split in 1..=input.len() {
            let (left, right) = input.split_at(split);
            let err = program.run(left.chain(right)).unwrap_err();
            assert_eq!(err.to_string(), message, "split at byte {split}");
        }
    }
    Ok(())
}

#[test]
fn counted_parts_check_each_end_before_delivery() -> Result<()> {
    let rows = Program::compile(
        r#"jsonl.read("counted")
jsonl.at_least(.n, 2)
jsonl.select(.n: int, "counted")"#,
    )?;
    let report = Program::compile(
        r#"jsonl.read("counted")
jsonl.at_least(.n, 2)
jsonl.sum_by(.k, .n, 1)"#,
    )?;
    let data = b"{\"k\":\"x\",\"n\":1}\r\n{\"k\":\"x\",\"n\":2}\n [ \"rows\", 2 ]\r\n";
    let empty = b"[\"rows\",0]";
    let inputs = || [empty.as_slice(), data, empty].map(InputPart::new);
    assert_eq!(
        rows.run_parts(inputs(), JsonIntegers::Numbers)?,
        b"{\"n\":2}\n[\"rows\",1]\n"
    );
    let bytes = report.run_parts(inputs(), JsonIntegers::Numbers)?;
    let result: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(result["rows"], 2);
    assert_eq!(result["matched"], 1);
    assert_eq!(result["input_bytes"], data.len() + 2 * empty.len());
    assert_eq!(result["top"][0]["sum"], 2);
    for bad in [
        "",
        "0",
        "[]",
        r#"["rows",-1]"#,
        r#"["rows",0.0]"#,
        r#"["rows","0"]"#,
        r#"["unknown",0]"#,
        r#"["rows",0,0]"#,
        r#"["rows",1]"#,
        "{\"k\":\"x\",\"n\":1}\n",
        "{\"k\":\"x\",\"n\":1}\n[\"rows\",0]",
        "[\"rows\",0]\n[\"rows\",0]",
        "[\"rows\",0]\n{\"k\":\"x\",\"n\":1}",
    ] {
        let parts = || [data.as_slice(), bad.as_bytes()].map(InputPart::new);
        let err = report.counts_parts(parts()).unwrap_err();
        assert!(format!("{err:#}").contains("input part 2"), "{bad}");
        assert!(
            rows.run_parts(parts(), JsonIntegers::Numbers).is_err(),
            "{bad}"
        );
    }
    Ok(())
}

#[test]
fn rank_once_across_parts() -> Result<()> {
    let query = Program::compile("jsonl.group_by(.tool, .units, [.sum, .count], 1,\n count_if(.units >= 1))\njsonl.at_least(.count, 2)\njsonl.at_least(.sum, 9)")?;
    let a = b"{\"tool\":\"build\",\"units\":6}\r\n{\"tool\":\"lint\",\"units\":9}";
    let b = b"{\"tool\":\"test\",\"units\":5}\n{\"tool\":\"build\",\"units\":4}\n{\"tool\":\"build\",\"units\":-1}\n";
    let inputs = [a.as_slice(), b.as_slice()];
    for src in inputs {
        assert_eq!(query.counts(src)?.groups, 0);
    }
    let parts = || {
        inputs.map(|reader| InputPart {
            reader,
            expected: Some(InputSha256::of(reader)),
        })
    };
    let counts = query.counts_parts(parts())?;
    assert_eq!((counts.matched, counts.groups), (5, 1));
    let out = query.run_parts(parts(), JsonIntegers::Numbers)?;
    let report: serde_json::Value = serde_json::from_slice(&out)?;
    assert_eq!(report["input_bytes"], a.len() + b.len());
    assert_eq!(
        report["top"],
        serde_json::json!([{"key":"build","count":2,"sum":9}])
    );

    // Only the final, combined sum must fit i64. Never finalize a part in isolation.
    let big = br#"{"tool":"a","units":9223372036854775807}
{"tool":"a","units":1}"#;
    let refund = br#"{"tool":"a","units":-1}"#;
    assert!(query.run(big.as_slice()).is_err());
    let run =
        |inputs: [&[u8]; 2]| query.run_parts(inputs.map(InputPart::new), JsonIntegers::QuoteWide);
    let paid = run([big, refund])?;
    assert_eq!(paid, run([refund, big])?);
    let report: serde_json::Value = serde_json::from_slice(&paid)?;
    assert_eq!(report["top"][0]["sum"], i64::MAX.to_string());
    assert!(run([big, a]).is_err());
    Ok(())
}

#[test]
fn parts_keep_boundaries_and_share_identity_checks() -> Result<()> {
    let query = Program::compile("jsonl.require_unique(.id: int)\njsonl.select(.id: int)")?;
    let a = br#"{"id":1}"#.as_slice();
    let b = br#"{"id":2}"#.as_slice();
    let run = |parts: &[&[u8]]| {
        query.run_parts(
            parts.iter().copied().map(InputPart::new),
            JsonIntegers::Numbers,
        )
    };
    assert_eq!(run(&[a, b])?, b"{\"id\":1}\n{\"id\":2}\n");
    let err = run(&[a, b, a]).unwrap_err();
    assert!(format!("{err:#}").contains("input part 3: duplicate identity at rows 1 and 3"));
    assert!(run(&[]).is_err());
    assert!(run(&[a, b""]).is_err());
    assert!(run(&[&a[..5], &a[5..]]).is_err());
    let altered = InputPart {
        reader: b,
        expected: Some(InputSha256::of(a)),
    };
    let err = query
        .run_parts([InputPart::new(a), altered], JsonIntegers::Numbers)
        .unwrap_err();
    assert!(format!("{err:#}").contains("input part 2: input SHA-256 mismatch"));
    Ok(())
}

#[test]
fn approve_a_report_before_choosing_its_consumer() -> Result<()> {
    let data = include_bytes!("../examples/usage.jsonl").as_slice();
    let summary =
        Program::compile("jsonl.group_by(.tool,.units,.sum,all)\njsonl.report(\"quote_wide\")")?
            .run(data)?;
    let hash = InputSha256::of(&summary);
    let raw = std::str::from_utf8(&summary)?;
    let simple = format!("prior={raw}");
    let checked = format!("prior@{hash}={raw}");
    let damaged = checked.replace("\"sum\":8", "\"sum\":7");
    assert_ne!(checked, damaged);
    let digest = InputSha256::of(data);
    let mut keys = Vec::new();
    for src in [
            "jsonl.sum_by(.tool,.units,1)\njsonl.above(.sum,per_group($prior))",
            "jsonl.group_by(.tool,.units,excess(.mean),all)\njsonl.at_least(.count,same_metric($prior))\njsonl.above(.mean,same_metric($prior))",
        ] {
            let t = ReportTemplate::compile(src)?;
            let bind = |arg: &str| t.bind(&[arg], JsonIntegers::Numbers);
            let (good, plan, key) = bind(&checked)?;
            for guard in good.report_spec().unwrap().per_group {
                assert_eq!(guard.reference.as_ref().unwrap().sha256, hash);
            }
            assert!(bind(&damaged).is_err());
            assert!(bind(checked.trim_end()).is_err());
            let (old, original, previous) = bind(&simple)?;
            assert_eq!(previous, key);
            assert_eq!(plan.for_input("cost","now.jsonl",&digest,None)?,original.for_input("cost","now.jsonl",&digest,None)?);
            assert_eq!(old.run(data)?,good.run(data)?);
            assert_eq!(good.counts(data)?.groups,0);
            keys.push(key);
        }
    assert_ne!(keys[0], keys[1]);
    Ok(())
}

#[test]
fn approve_inline_arguments_by_digest_before_binding() -> Result<()> {
    let data = include_bytes!("../examples/usage.jsonl").as_slice();
    let raw = Program::compile(
        "jsonl.group_by(.tool,.units,.sum,all,count_if(.units > 0))\njsonl.report(\"quote_wide\")",
    )?
    .run(data)?;
    let value = format!("base={}", std::str::from_utf8(&raw)?);
    let proof = format!("base@digest={}", InputSha256::of(&raw));
    let src = "jsonl.group_by(.tool,.units,.sum,1,count_if(.units > 0))\njsonl.above(.count,same_metric($base))";
    let policy = ReportTemplate::compile(src)?;
    let proposal = src.replace(".sum,1", ".sum,$k");
    let candidate = ReportTemplate::compile(&proposal)?;
    let mode = JsonIntegers::QuoteWide;
    let check = |arg: &str, k: &str, approved: &[&str]| {
        candidate.bind_checked_with_reports(&[arg, k], &policy, approved, mode, |_| {
            panic!("must not load a report")
        })
    };
    let (good, requests, pin) = check(&value, "k=1", &[&proof])?;
    let (full, expected, other) = check(&value, "k=1", &[&value])?;
    assert_eq!(pin, other);
    assert!(requests == expected);
    assert_eq!(good.run(data)?, full.run(data)?);
    assert!(check(value.trim_end(), "k=1", &[&proof]).is_err());
    assert!(check(&value, "k=2", &[&proof]).is_err());
    assert!(check(&value, "k=1", &[&proof, &value]).is_err());
    assert!(check(&value, "k=1", &["base@digest=0"]).is_err());
    assert!(check(&value, "k=1", &[]).is_err());
    assert!(check(&proof, "k=1", &[&proof]).is_err());
    let receipt = format!("history:{}", "1".repeat(64));
    let saved = format!("base@report={receipt}");
    let receipt_hash = format!("base@digest={}", InputSha256::of(receipt.as_bytes()));
    assert!(check(&saved, "k=1", &[&receipt_hash]).is_err());
    assert_eq!(good.counts(data)?.groups, 0);

    // A separately checked proposal can't supply the host's approval.
    let text = "运行@A=B\n";
    let hash = InputSha256::of(text.as_bytes());
    let pair = format!("name@{hash}={text}");
    let trusted = format!("name@digest={}", hash.to_string().to_uppercase());
    let rule = Template::compile("jsonl.equals(.tool,$name)\njsonl.count_by(.tool,1)")?;
    let bind =
        |proof: &str| rule.bind_checked_with_reports(&[&pair], &rule, &[proof], |_| unreachable!());
    bind(&trusted)?;
    assert!(bind(&trusted.replace("name@", "other@")).is_err());
    assert!(bind(&format!(
        "name@digest={}",
        InputSha256::of(text.trim().as_bytes())
    ))
    .is_err());
    let large = "x".repeat(plan::LIMIT - 2);
    let proposal = [format!("v={large}")];
    let trusted = format!("v@digest={}", InputSha256::of(large.as_bytes()));
    let values = [trusted.as_str(), "k=1"];
    let mut args = plan::arguments(&proposal)?;
    plan::trusted_arguments(&values[..1], &mut args)?;
    assert!(plan::trusted_arguments(&values, &mut args).is_err());
    Ok(())
}

#[test]
fn bind_checked_rules_without_reparsing() -> Result<()> {
    let source = "jsonl.at_least(.bytes, 1024)\njsonl.sum_by(.extension, .bytes, 3)\njsonl.at_least(.sum, $floor)";
    let lookups = std::cell::Cell::new(0);
    let template = Template::compile_for(source, |name| {
        lookups.set(lookups.get() + 1);
        match name {
            "extension" => Some(FieldType::Text),
            "bytes" => Some(FieldType::Int),
            _ => None,
        }
    })?;
    assert_eq!(lookups.get(), 3);
    let input = include_bytes!("../examples/files.jsonl").as_slice();
    let first = template.bind(&["floor=1024"])?;
    let review = template.bind(&["floor=5120"])?;
    let expected = Program::compile(&source.replace("$floor", "5120"))?;
    assert_eq!(review.report_spec(), expected.report_spec());
    assert_eq!(first.match_conditions(), review.match_conditions());
    assert_eq!(first.counts(input)?.groups, 3);
    assert_eq!(review.counts(input)?.groups, 2);
    assert_eq!(review.run(input)?, expected.run(input)?);
    assert!(template.bind(&["floor=bad"]).is_err());
    assert!(template.bind(&["floor=9223372036854775808"]).is_err());
    assert!(template.bind(&["floor=1", "floor=2"]).is_err());
    assert!(template.bind(&["floor=1", "k=3"]).is_err());
    assert!(template.bind(&[]).is_err());
    assert!(Program::compile(source).is_err());
    assert_eq!(first.counts(input)?.groups, 3);
    assert_eq!(lookups.get(), 3);
    Ok(())
}

#[test]
fn bind_only_scalar_operands() -> Result<()> {
    let src = "jsonl.equals(.tool, $name)\njsonl.sum_value(.tool, .units, $key)";
    let rule = Template::compile(src)?;
    let key = r#"a, "cost" = $name)"#;
    let name_arg = format!("name={key}");
    let key_arg = format!("key={key}");
    let program = rule.bind(&[&key_arg, &name_arg])?;
    let data = serde_json::to_vec(&serde_json::json!({"tool":key,"units":-1}))?;
    assert_eq!(program.matched(data.as_slice())?, 1);
    assert_eq!(program.match_conditions().unwrap().equals["tool"], key);
    assert!(rule.bind(&[&name_arg, "key=x"]).is_err());
    assert!(rule.bind(&["name=", "key="]).is_err());
    assert!(rule.bind(&["name=x", "key=x\n"]).is_err());
    let same = Template::compile(&src.replace("$key", "$name"))?;
    assert!(same.bind(&[&format!("name={}", "a".repeat(129))]).is_err());
    assert_eq!(
        same.bind(&[&name_arg])?.run(data.as_slice())?,
        program.run(data.as_slice())?
    );
    // A value valid for the filter can still be invalid at a later use.
    let repeated =
        Template::compile("jsonl.at_least(.units, $n: int)\njsonl.count_by(.tool, $n: int)")?;
    let err = repeated.bind(&["n=0"]).err().unwrap();
    assert_eq!(
        format!("{err:#}"),
        "invalid value for $n: line 2, argument 2 (limit) must be an integer from 1 to 20"
    );
    let conflict =
        "jsonl.equals(.tool, $x: text)\njsonl.at_least(\n.units,\n$x\n)\njsonl.count_by(.tool,1)";
    assert_eq!(
        Template::compile(conflict).err().unwrap().to_string(),
        "line 4, argument 2: $x cannot be both text and integer"
    );
    let literal = Template::compile(r#"jsonl.count_value(.tool, "$key")"#)?;
    assert!(literal.bind(&["key=test"]).is_err());
    assert_eq!(
        literal.bind(&[])?.match_conditions().unwrap().equals["tool"],
        "$key"
    );
    let projection = Template::compile(
        "jsonl.at_least(.units, $n)\njsonl.equals(.tool, $name)\njsonl.select(.units: int)",
    )?;
    assert_eq!(
        projection
            .bind(&[&name_arg, "n=-1"])?
            .run(data.as_slice())?,
        b"{\"units\":-1}\n"
    );
    for bad in [
        "jsonl.at_least(.units, $x)\njsonl.count_value(.tool, $x)",
        "jsonl.count_by($field, 1)",
        "jsonl.$op(.tool, 1)",
        "jsonl.at_least(.units, $floor+1)\njsonl.count_by(.tool, 1)",
        "jsonl.count_by(.tool, $)",
        include_str!("../examples/net-review.mica"),
    ] {
        assert!(Template::compile(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn bound_criteria_must_fit_the_report() -> Result<()> {
    let mut source = String::new();
    for i in 0..11 {
        source.push_str(&format!("jsonl.equals(.tag{i}, $label)\n"));
    }
    source.push_str("jsonl.count_by(.tool, 1)");
    let rule = Template::compile(&source)?;
    // Each escaped control byte takes six JSON bytes at each site.
    let too_long = format!("label={}", "\u{1}".repeat(128));
    let error = rule.bind(&[&too_long]).err().unwrap();
    assert!(error.to_string().contains("8 KiB"));
    let plain = format!("label={}", "a".repeat(128));
    assert_eq!(
        rule.bind(&[&plain])?
            .match_conditions()
            .unwrap()
            .equals
            .len(),
        11
    );

    // An empty counted stream really can produce an empty ranking. Leave
    // exactly enough room for all the required fields, then add one byte.
    let source = source.replace(".tag10, $label", ".tag10, $tail");
    let build = format!("jsonl.read(\"counted\")\njsonl.at_least(.build, $id)\n{source}");
    let safe = "id=9007199254740991";
    let wide = "id=9007199254740993";
    let minimum = "bound criteria and minimum report fields exceed the 8 KiB summary limit";
    let empty = br#"["rows",0]"#.as_slice();
    for (suffix, room) in [("", 40), ("\njsonl.report(\"quote_wide\")", 7)] {
        let rule = Template::compile(&format!("{build}{suffix}"))?;
        let mut tail = format!("tail={}{}", "\u{1}".repeat(room / 6), "a".repeat(room % 6));
        let exact = rule.bind(&[&too_long, &tail, wide])?;
        let bytes = exact.run(empty)?;
        assert_eq!(bytes.len(), MAX_SUMMARY + 1); // trailing newline
        let report: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(report["top"], serde_json::json!([]));
        assert_eq!(report["input_bytes"], 10);
        assert_eq!(report.get("output_integers").is_some(), !suffix.is_empty());

        // Larger counters at run time still have to fit.
        let padded = format!("{}[\"rows\",0]", " ".repeat(90));
        assert!(exact.run(padded.as_bytes()).is_err());
        tail.push('x');
        let err = rule.bind(&[&too_long, &tail, wide]).err().unwrap();
        assert_eq!(err.to_string(), minimum);
        if !suffix.is_empty() {
            // A safe integer of the same width needs no quotes.
            rule.bind(&[&too_long, &tail, safe])?.run(empty)?;
        }
        tail.pop();
        assert_eq!(rule.bind(&[&too_long, &tail, wide])?.run(empty)?, bytes);
    }

    // A two-digit cutoff adds one byte to the delivered tie policy.
    // Failed bindings must not invalidate the previously approved one.
    for (name, room) in [("with_ties", 16), ("reject_split_ties", 8)] {
        let source = build.replace(".tool, 1", &format!(".tool, {name}($k)"));
        let rule = Template::compile(&source)?;
        let tail = format!("tail={}", "a".repeat(room));
        let exact = rule.bind(&[&too_long, &tail, wide, "k=9"])?;
        let err = rule.bind(&[&too_long, &tail, wide, "k=10"]).err().unwrap();
        assert_eq!(err.to_string(), minimum);
        let bytes = exact.run(empty)?;
        assert_eq!(bytes.len(), MAX_SUMMARY + 1);
        let report: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(report["limit"][name], 9);
    }

    // The minimal top value need not be an array. Use the real wire size
    // for each shape, independently of the compiler's counting pass.
    let label = format!("label={}", "\u{1}".repeat(118));
    for aggregate in [
        "jsonl.count_by(.tool, all)",
        "jsonl.group_by(.tool, .n, separate, 1)",
        "jsonl.group_by(.tool, .n, merged(2), 1)",
        "jsonl.group_by(.tool, .n, changes(.sum, per_group(.budget)), 1)",
    ] {
        let rule = Template::compile(&build.replace("jsonl.count_by(.tool, 1)", aggregate))?;
        let sample = rule.bind(&[&label, "tail=x", wide])?.run(empty)?;
        let room = MAX_SUMMARY + 2 - sample.len();
        let mut tail = format!("tail={}{}", "\u{1}".repeat(room / 6), "a".repeat(room % 6));
        let full = rule.bind(&[&label, &tail, wide])?.run(empty)?;
        assert_eq!(full.len(), MAX_SUMMARY + 1);
        tail.push('x');
        let err = rule.bind(&[&label, &tail, wide]).err().unwrap();
        assert_eq!(err.to_string(), minimum);
    }

    // A compact identity list expands into one object per column. A
    // literal limit and the same bound limit must agree before input.
    let fields = (0..275)
        .map(|i| format!(".d{i}:int"))
        .collect::<Vec<_>>()
        .join(",");
    let identity = format!("jsonl.require_unique({fields})");
    let layout = (0..275)
        .map(|i| serde_json::json!({"field":format!("d{i}"),"kind":"int"}))
        .collect::<Vec<_>>();
    let report =
        |key: &str, limit: &str| format!("{identity}\njsonl.sum_by(.{key},.amount,{limit})");
    for (key, size) in [("reg", MAX_SUMMARY), ("area", MAX_SUMMARY + 1)] {
        let expected = serde_json::json!({"sum_by":key,"value":"amount","require_unique":layout});
        assert_eq!(serde_json::to_vec(&expected)?.len(), size);
        let fixed = report(key, "1");
        let parameterized = Template::compile(&report(key, "$top"))?;
        let one = Program::compile(&fixed);
        let bound = parameterized.bind(&["top=1"]);
        let reason = if size == MAX_SUMMARY {
            minimum
        } else {
            "bound criteria alone exceed the 8 KiB summary limit"
        };
        for error in [one.err().unwrap(), bound.err().unwrap()] {
            assert_eq!(error.to_string(), reason);
        }
        let waiting = format!("{fixed}\nawait llm.analyze()");
        assert!(RequestPlan::compile_with_digest(&waiting, &[], JsonIntegers::Numbers).is_err());
        let checks = serde_json::json!([
            {"id":"ready","script":"jsonl.count_by(.region,1)"},
            {"id":"oversize","script":waiting}
        ]);
        let err =
            check_scripts(checks.to_string().as_bytes(), JsonIntegers::Numbers, true).unwrap_err();
        assert!(format!("{err:#}").contains(&format!("script oversize: {reason}")));
    }
    // A digest has a fixed encoded width, even when the host supplies
    // its value later. An impossible template cannot be made to fit.
    let too_big = format!("{identity}\njsonl.count_by(.key,1)\njsonl.require_group_keys($pin)");
    let error = Template::compile(&too_big).err().unwrap();
    assert!(error.to_string().contains("8 KiB"), "{error}");

    // A selection checks the same fields but never emits report criteria.
    Program::compile(&format!("{identity}\njsonl.select(.area:text)"))?;
    Ok(())
}

#[test]
fn digest_binds_report_output() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let rule = include_str!("../examples/size-short.mica");
    let data = br#"{"extension":"map","bytes":4503599627370496}
{"extension":"map","bytes":4503599627370497}"#
        .as_slice();
    let (program, digest) = Program::compile_with_digest(rule, &[], QuoteWide)?;
    let (bound, requests, id) = ReportTemplate::compile(rule)?.bind(&[], QuoteWide)?;
    assert_eq!(id, digest);
    let (plain, reference, other) = ReportTemplate::compile(rule)?.bind(&[], Numbers)?;
    assert_ne!(id, other);
    assert!(requests == reference);
    let expected = Program::compile(rule)?.run_with_integers(data, QuoteWide)?;
    let report: serde_json::Value = serde_json::from_slice(&expected)?;
    assert_eq!(report["top"][0]["sum"], "9007199254740993");
    assert!(report.get("output_integers").is_none());
    for p in [program, bound] {
        let bytes = p.run(data)?;
        let delivered: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(delivered["top"][0]["sum"], report["top"][0]["sum"]);
        assert_eq!(bytes, expected);
        assert_eq!(p.run_with_integers(data, QuoteWide)?, expected);
        assert_eq!(
            p.run_verified(data, &InputSha256::of(data), QuoteWide)?,
            expected
        );
        assert_eq!(p.run_parts([InputPart::new(data)], QuoteWide)?, expected);
        assert_eq!(p.output_integers(Numbers), QuoteWide);
        assert_eq!(p.report_spec().unwrap().output_integers, Numbers);
    }
    assert_eq!(plain.run(data)?, Program::compile(rule)?.run(data)?);
    Ok(())
}

#[test]
fn digest_binds_selection_output() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let source = r#"jsonl.select(.build:int,"counted")"#;
    let (selection, _) = Program::compile_with_digest(source, &[], QuoteWide)?;
    let input = br#"{"build":9007199254740992}
{"build":9007199254740993}"#
        .as_slice();
    let raw = selection.run(input)?;
    let wire = String::from_utf8(raw)?;
    assert_eq!(
        wire,
        "{\"build\":\"9007199254740992\"}\n{\"build\":\"9007199254740993\"}\n[\"rows\",2]\n"
    );
    assert_eq!(selection.selection_spec().unwrap().output_integers, Numbers);
    assert_eq!(selection.output_integers(Numbers), QuoteWide);
    let receiver = r#"jsonl.read("quote_wide","counted")
jsonl.equals(.build,9007199254740993)
jsonl.count_by(.build:int,1)"#;
    let run = Program::compile_after(receiver, &selection, QuoteWide)?;
    assert_eq!(run.matched(wire.as_bytes())?, 1);
    Ok(())
}

#[test]
fn reject_output_changes_before_reading() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let data = br#"{"tool":"build","n":9007199254740993}"#.as_slice();
    let hash = InputSha256::of(data);
    let list = PartList::from_json(r#"[{"input":"usage.jsonl"}]"#, None)?;
    let rule = "jsonl.sum_by(.tool,.n,all)";
    let select = "jsonl.select(.n:int)";
    for (mode, other) in [(Numbers, QuoteWide), (QuoteWide, Numbers)] {
        let (program, _, _) = ReportTemplate::compile(rule)?.bind(&[], mode)?;
        let mut bytes = std::io::Cursor::new(data);
        let mut opened = false;
        for e in [
            program.run_with_integers(&mut bytes, other).unwrap_err(),
            program.run_verified(&mut bytes, &hash, other).unwrap_err(),
            program
                .run_parts([InputPart::new(&mut bytes)], other)
                .unwrap_err(),
            program
                .run_part_list(
                    &list,
                    |_| {
                        opened = true;
                        Ok(data)
                    },
                    other,
                )
                .unwrap_err(),
        ] {
            assert!(e.to_string().contains("pinned program"), "{e}");
        }
        assert_eq!(bytes.position(), 0);
        assert!(!opened);
        let ok = program.run_part_list(&list, |_| Ok(data), mode)?;
        assert_eq!(ok, program.run(data)?);
        assert_eq!(ok, Program::compile(rule)?.run_with_integers(data, mode)?);

        let (producer, _) = Program::compile_with_digest(select, &[], mode)?;
        let dest = match other {
            Numbers => "jsonl.count_by(.n:int,1)",
            QuoteWide => "jsonl.read(\"quote_wide\")\njsonl.count_by(.n:int,1)",
        };
        // The unpinned pipeline is valid. The pinned producer has a
        // different wire format, even when this input has no wide values.
        Program::compile_after(dest, &Program::compile(select)?, other)?;
        assert!(Program::compile_after(dest, &producer, other).is_err());
        assert!(Template::compile_after(dest, &producer, other).is_err());
        assert!(Program::compile_preserving_matches(dest, &producer, other).is_err());
        assert!(Template::compile_preserving_matches(dest, &producer, other).is_err());
    }
    // Explicit requests that resolve to the same format are compatible.
    let declared = format!("{rule}\njsonl.report(\"quote_wide\")");
    let (program, id) = Program::compile_with_digest(&declared, &[], Numbers)?;
    assert_eq!(
        id,
        Program::compile_with_digest(&declared, &[], QuoteWide)?.1
    );
    assert_eq!(
        program.run_with_integers(data, Numbers)?,
        program.run_with_integers(data, QuoteWide)?
    );
    // A local preference cannot guarantee what a later reader of a saved
    // partial will receive. Only a declaration makes this handoff durable.
    let writer = "jsonl.group_by(.tool,.n,.count,all)";
    let reader = r#"jsonl.read("quote_wide","counted")
jsonl.group_by(.key,totals(.sum,.count),.mean,all)"#;
    let (temporary, _) = Program::compile_with_digest(writer, &[], QuoteWide)?;
    assert!(ReportTemplate::compile_from_partials(reader, &temporary).is_err());
    let durable = format!("{writer}\njsonl.report(\"quote_wide\")");
    let (declared, _) = Program::compile_with_digest(&durable, &[], Numbers)?;
    ReportTemplate::compile_from_partials(reader, &declared)?;
    Ok(())
}

#[test]
fn declared_integer_output_survives_handoffs() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::{Numbers, QuoteWide};

    let pick = r#"jsonl.select(.id: int, .n: int, "quote_wide", "counted")"#;
    let read = r#"jsonl.read("quote_wide", "counted")"#;
    let rule = r#"jsonl.sum_by(.id: int, .n, all)"#;
    let dest = format!("{read}\n{rule}\njsonl.report(\"quote_wide\")");
    let plain = Program::compile(&format!("{read}\n{rule}"))?;
    let source = Program::compile(pick)?;
    assert_eq!(source.input_integers(), Some(Numbers));
    assert_eq!(source.selection_spec().unwrap().output_integers, QuoteWide);
    assert_eq!(source.output_integers(Numbers), QuoteWide);
    let wrong = dest.replace("\"quote_wide\", \"counted\"", "\"counted\"");
    assert!(Program::compile_after(&wrong, &source, Numbers).is_err());
    let receiver = Program::compile_preserving_matches(&dest, &source, Numbers)?;
    assert_eq!(receiver.input_integers(), Some(QuoteWide));
    assert_eq!(receiver.report_spec().unwrap().output_integers, QuoteWide);
    assert_ne!(receiver.report_spec(), plain.report_spec());
    assert_eq!(receiver.match_conditions(), plain.match_conditions());
    let raw = br#"{"id":9007199254740993,"n":9007199254740993}
{"id":9007199254740992,"n":-9223372036854775808}
{"id":2,"n":9007199254740991}"#
        .as_slice();
    let wire = source.run(raw)?;
    assert_eq!(wire, source.run_with_integers(raw, QuoteWide)?);
    assert!(receiver.run(raw).is_err());
    let out = receiver.run(&wire[..])?;
    let report: Value = serde_json::from_slice(&out)?;
    assert_eq!(report["input_integers"], "quote_wide");
    assert_eq!(report["output_integers"], "quote_wide");
    assert_eq!(
        report["top"],
        json!([
            {"key":"9007199254740993","sum":"9007199254740993"},
            {"key":2,"sum":9007199254740991_i64},
            {"key":"9007199254740992","sum":"-9223372036854775808"}
        ])
    );
    assert_eq!(receiver.run_with_integers(&wire[..], QuoteWide)?, out);
    assert_eq!(
        receiver.run_parts([InputPart::new(&wire[..])], Numbers)?,
        out
    );
    let full = r#"r = jsonl.read(run, "quote_wide", "counted")
g = jsonl.sum_by(r, .id: int, .n, all)
return report(run, g,
  "quote_wide")"#;
    assert_eq!(Program::compile(full)?.run(&wire[..])?, out);
    // A redundant host preference does not change the effective output.
    let digest = |s: &str, hint| Program::compile_with_digest(s, &[], hint).map(|p| p.1);
    for script in [pick, &dest, full] {
        assert_eq!(digest(script, Numbers)?, digest(script, QuoteWide)?);
    }
    let unmarked = r#"jsonl.select(.id: int, .n: int, "counted")"#;
    assert_ne!(digest(pick, Numbers)?, digest(unmarked, QuoteWide)?);
    assert_ne!(digest(rule, Numbers)?, digest(rule, QuoteWide)?);
    for bad in [
        r#"jsonl.report("quote_wide")"#,
        "jsonl.sum_by(.k,.n,1)\njsonl.report($format)",
        "jsonl.sum_by(.k,.n,1)\njsonl.report(\"quote_wide\")\njsonl.at_least(.sum,5)",
        "jsonl.sum_by(.k,.n,1)\njsonl.report(\"quote_wide\",\"quote_wide\")",
        r#"jsonl.select(.n: int, "counted", "quote_wide")"#,
        r#"jsonl.select(.n: int, "quote_wide", "quote_wide")"#,
        r#"jsonl.select("quote_wide")"#,
        r#"jsonl.select(.n: int, $format)"#,
    ] {
        assert!(Template::compile(bad).is_err(), "{bad}");
    }
    let bad = full.replace("  \"quote_wide\"", "  $format");
    let err = Template::compile(&bad).err().unwrap();
    assert!(err
        .to_string()
        .contains("line 4, argument 3: expected \"quote_wide\""));
    let reversed = "jsonl.select(.id: int,\n  \"counted\", \"quote_wide\")";
    let err = Template::compile(reversed).err().unwrap();
    assert!(err.to_string().contains(
        "line 2, argument 2: expected \"quote_wide\" or \"counted\", or both in that order"
    ));
    Ok(())
}

#[test]
fn quote_only_wide_integer_results() -> Result<()> {
    let format = JsonIntegers::QuoteWide;
    let edge = 1_i64 << 53;
    let select = Program::compile("jsonl.select(.label: text, .id: int)")?;
    let sum = Program::compile("jsonl.sum_by(.label, .id, 1)")?;
    for number in [
        i64::MIN,
        -edge - 1,
        -edge,
        -edge + 1,
        0,
        edge - 1,
        edge,
        edge + 1,
        i64::MAX,
    ] {
        let input = format!("{{\"label\":\"9007199254740993\",\"id\":{number}}}\n");
        let raw = input.as_bytes();
        let expected = if number > -edge && number < edge {
            serde_json::json!(number)
        } else {
            serde_json::json!(number.to_string())
        };
        let rows = select.run_with_integers(raw, format)?;
        let row: serde_json::Value = serde_json::from_slice(&rows)?;
        assert_eq!(row["id"], expected);
        assert_eq!(row["label"], "9007199254740993");
        let bytes = sum.run_with_integers(raw, format)?;
        let report: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(report["top"][0]["sum"], expected);
        assert_eq!(report["matched"], 1);
        assert_eq!(select.run(raw)?, raw);
        if expected.is_number() {
            assert_eq!(sum.run(raw)?, bytes);
        }
    }
    let overflow = b"{\"label\":\"a\",\"id\":9223372036854775807}\n{\"label\":\"a\",\"id\":1}\n";
    assert!(sum.run_with_integers(&overflow[..], format).is_err());
    let missing = b"{\"label\":\"a\",\"id\":9007199254740993}\n{\"label\":\"b\"}\n";
    assert!(select.run_with_integers(&missing[..], format).is_err());
    Ok(())
}

#[test]
fn approve_bound_plans_before_input() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let original = include_str!("../examples/size.mica");
    let short = include_str!("../examples/size-short.mica");
    let proposed = short.replace("1024", "$n:int");
    let template = Template::compile(&proposed)?;
    let approved = Program::compile(original)?;
    let bound = template.bind(&["n=1024"])?;
    bound.require_same_plan(&approved)?;
    let changed = template.bind(&["n=1025"])?;
    let error = changed
        .require_same_plan(&approved)
        .unwrap_err()
        .to_string();
    assert!(error.contains("at_least") && !error.contains("1025"));
    // Today's results agree even with a wider cutoff.
    let four = Program::compile(&short.replace("3)", "4)"))?;
    let data = include_bytes!("../examples/files.jsonl").as_slice();
    assert_eq!(four.run(data)?, approved.run(data)?);
    assert!(four.require_same_plan(&approved).is_err());
    let (fixed, id) = Program::compile_with_digest(original, &[], Numbers)?;
    let (other, next) = Program::compile_with_digest(&proposed, &["n=1024"], Numbers)?;
    fixed.require_same_plan(&other)?;
    assert_ne!(id, next);
    let (quoted, _) = Program::compile_with_digest(short, &[], QuoteWide)?;
    assert!(fixed.require_same_plan(&quoted).is_err());
    assert!(approved.require_same_plan(&fixed).is_err());
    // One host needs only a decision, another needs a repair hint. Source
    // digests may differ, but the output pin is part of the comparison.
    let select = Program::compile("jsonl.select(.id:int,.name:text)")?;
    for (candidate, trusted, expected) in [
        (&bound, &approved, true),
        (&changed, &approved, false),
        (&four, &approved, false),
        (&fixed, &other, true),
        (&fixed, &quoted, false),
        (&approved, &fixed, false),
        (&select, &select, true),
        (&select, &approved, false),
    ] {
        assert_eq!(candidate.same_plan(trusted), expected);
        assert_eq!(trusted.same_plan(candidate), expected);
        assert_eq!(candidate.require_same_plan(trusted).is_ok(), expected);
    }
    for altered in [
        "jsonl.select(.name:text,.id:int)",
        "jsonl.select(.id:text,.name:text)",
        "jsonl.select(.id:int,.name:text,\"counted\")",
        "jsonl.count_by(.name,1)",
    ] {
        let candidate = Program::compile(altered)?;
        assert!(!candidate.same_plan(&select));
        assert!(candidate.require_same_plan(&select).is_err());
    }
    Ok(())
}

#[test]
fn compare_script_plans_with_independent_bindings() -> Result<()> {
    use serde_json::{json, Value};
    let template = "jsonl.equals(.account,$id:int)\njsonl.count_by(.tool,1)";
    let approved = template.replace("$id:int", "9007199254740993");
    let item =
        json!({"id":"first","script":template,"args":["id=9007199254740993"],"same_plan":approved});
    let mut jobs = json!([item, item]);
    jobs[1]["id"] = json!("second");
    let check = |v: &Value| check_scripts(v.to_string().as_bytes(), JsonIntegers::Numbers, true);
    let result: Value = serde_json::from_slice(&check(&jobs)?)?;
    assert_eq!(result["scripts_compiled"], 2);
    assert_eq!(result["items"][0]["plan"], result["items"][1]["plan"]);
    // One source is first a reference, then a candidate with a different
    // argument. A field declaration creates a distinct template.
    let mut mixed = json!([
        {"id":"audit","script":approved,"same_plan":template,"same_args":["id=9007199254740993"]},
        {"id":"typed","script":template,"fields":".account:int,.tool:text","args":["id=9007199254740993"]},
        {"id":"next","script":template,"args":["id=9007199254740992"]}
    ]);
    let checked: Value = serde_json::from_slice(&check(&mixed)?)?;
    assert_eq!(checked["scripts_compiled"], 3);
    let items = &checked["items"];
    assert_eq!(items[0]["plan"], items[1]["plan"]);
    assert_ne!(items[0]["plan"], items[2]["plan"]);
    assert_ne!(items[1]["program_sha256"], items[2]["program_sha256"]);
    mixed[1]["fields"] = json!(".account:text,.tool:text");
    let error = format!("{:#}", check(&mixed).unwrap_err());
    assert!(error.contains("script typed") && error.contains("account"));

    jobs[1]["args"] = json!(["id=9007199254740992"]);
    let error = format!("{:#}", check(&jobs).unwrap_err());
    assert!(error.contains("script second: plan differs") && !error.contains("900719925474099"));
    for invalid in [json!(null), json!(template), json!(""), json!(123)] {
        jobs[1]["same_plan"] = invalid;
        assert!(check(&jobs).is_err());
    }
    // Reuse one template across both sides and both entries. Binding
    // the candidate's earlier ID on both sides would mask this change.
    for i in 0..2 {
        jobs[i]["same_plan"] = json!(template);
        jobs[i]["same_args"] = jobs[0]["args"].clone();
    }
    assert!(format!("{:#}", check(&jobs).unwrap_err()).contains("script second: plan differs"));
    jobs[1]["args"] = jobs[0]["args"].clone();
    let guarded: Value = serde_json::from_slice(&check(&jobs)?)?;
    assert_eq!(guarded["scripts_compiled"], 1);
    assert_eq!(guarded["items"], result["items"]);
    for invalid in [
        json!(null),
        json!(["id=1", "id=2"]),
        json!([1]),
        json!([]),
        json!([format!("id@report=ref:{}", "0".repeat(64))]),
    ] {
        jobs[1]["same_args"] = invalid;
        assert!(check(&jobs).is_err());
    }
    jobs[1].as_object_mut().unwrap().remove("same_plan");
    jobs[1]["same_args"] = json!([]);
    assert!(check(&jobs).is_err());
    assert!(run_scripts(
        json!([{"id":"run","script":approved,"same_args":[],"jsonl":""}])
            .to_string()
            .as_bytes(),
        None,
        JsonIntegers::Numbers
    )
    .is_err());
    let mut execution = item;
    execution["jsonl"] = json!(r#"{"account":1,"tool":"test"}"#);
    let err = run_scripts(
        json!([execution]).to_string().as_bytes(),
        None,
        JsonIntegers::Numbers,
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("same_plan is for check only"));
    Ok(())
}

#[test]
fn scripts_reuse_only_the_checked_template() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::{Numbers, QuoteWide};
    let source = "jsonl.equals(.name,$name)\njsonl.sum_by(.tool,.n,1)";
    let fields = ".name:text,.tool:text,.n:int";
    let mut jobs = json!([
        {"id":"z","script":source,"args":["name=one"],"fields":fields},
        {"id":"a","script":source,"args":["name=two"],"fields":fields},
        {"id":"b","script":source,"args":["name=two"]}
    ]);
    let checked: Value = serde_json::from_slice(&check_scripts(
        jobs.to_string().as_bytes(),
        QuoteWide,
        true,
    )?)?;
    assert_eq!(checked["scripts_compiled"], 2);
    let raw = r#"{"name":"one","tool":"x","n":9007199254740993}
{"name":"two","tool":"y","n":-9007199254740993}"#;
    let mut expected = vec![];
    for (i, name) in ["one", "two", "two"].iter().enumerate() {
        let (program, digest) =
            Program::compile_with_digest(source, &[&format!("name={name}")], QuoteWide)?;
        let pin = &checked["items"][i];
        assert_eq!(pin["program_sha256"], digest);
        assert_eq!(pin["id"], jobs[i]["id"]);
        assert_eq!(pin["output_integers"], "quote_wide");
        jobs[i]["program_sha256"] = json!(digest);
        jobs[i]["input_sha256"] = json!(InputSha256::of(raw.as_bytes()));
        jobs[i]["jsonl"] = json!(raw);
        let summary: Value = serde_json::from_slice(&program.run(raw.as_bytes())?)?;
        expected.push(json!({"id":jobs[i]["id"],"summary":summary}));
    }
    let wire = serde_json::to_vec(&jobs)?;
    let outer = InputSha256::of(&wire);
    let output: Value =
        serde_json::from_slice(&run_scripts(wire.as_slice(), Some(&outer), QuoteWide)?)?;
    assert_eq!(
        output,
        json!({"scripts_compiled":2,"input_scans":3,"items":expected})
    );
    assert_eq!(
        output["items"][0]["summary"]["top"][0]["sum"],
        "9007199254740993"
    );
    assert_eq!(
        output["items"][1]["summary"]["top"][0]["sum"],
        "-9007199254740993"
    );
    assert!(run_scripts(wire.as_slice(), Some(&outer), Numbers).is_err());
    // A repeat after a different binding must still check its own
    // declaration, argument annotations, approval and input.
    let mut again = jobs[0].clone();
    again["id"] = json!("repeat");
    for (field, value, why) in [
        (
            "fields",
            json!(".name:text,.tool:text,.n:text"),
            ".n is text",
        ),
        (
            "script",
            json!(format!("{source}\n")),
            "program SHA-256 mismatch",
        ),
        ("args", json!(["name=two"]), "program SHA-256 mismatch"),
        (
            "args",
            json!([format!("name@{}=one", "0".repeat(64))]),
            "argument $name SHA-256 mismatch",
        ),
        ("same_plan", json!(source), "same_plan is for check only"),
        ("same_args", json!([]), "same_args is for check only"),
        (
            "input_sha256",
            json!(InputSha256::of(b"")),
            "input SHA-256 mismatch",
        ),
    ] {
        let mut batch = jobs.clone();
        let mut changed = again.clone();
        changed[field] = value;
        batch.as_array_mut().unwrap().push(changed);
        let err = run_scripts(batch.to_string().as_bytes(), None, QuoteWide).unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("script repeat:") && err.contains(why), "{err}");
    }

    jobs[1]["args"] = json!([]);
    let err = run_scripts(jobs.to_string().as_bytes(), None, QuoteWide).unwrap_err();
    assert!(format!("{err:#}").contains("missing argument $name"));
    jobs[1]["args"] = json!(["name=one"]);
    let err = run_scripts(jobs.to_string().as_bytes(), None, QuoteWide).unwrap_err();
    assert!(format!("{err:#}").contains("script a: program SHA-256 mismatch"));

    // A repeated literal may reuse a verified ID. Each item still needs
    // its own approval and input, even when the two plans are identical.
    let source = "jsonl.count_by(.tool,1)";
    let (_, id) = Program::compile_with_digest(source, &[], Numbers)?;
    let mut jobs = json!([
        {"id":"a","script":source,"program_sha256":id,"jsonl":r#"{"tool":"a"}"#},
        {"id":"b","script":source,"program_sha256":id.to_uppercase(),"jsonl":r#"{"tool":"b"}"#}
    ]);
    let result = |items: &Value| run_scripts(items.to_string().as_bytes(), None, Numbers);
    let output: Value = serde_json::from_slice(&result(&jobs)?)?;
    assert_eq!(output["scripts_compiled"], 1);
    assert_eq!(output["items"][1]["summary"]["top"][0]["key"], "b");
    let approved = jobs[1].clone();
    jobs[1]["program_sha256"] = json!("0".repeat(64));
    let err = result(&jobs).unwrap_err();
    assert!(format!("{err:#}").contains("script b: program SHA-256 mismatch"));
    let mut input_changed = approved.clone();
    input_changed["id"] = json!("c");
    input_changed["input_sha256"] = json!(InputSha256::of(b""));
    let mut again = approved;
    again["id"] = json!("d");
    let frames = format!("{}\n{}\n{input_changed}\n{again}\n", jobs[0], jobs[1]);
    let mut replies = vec![];
    assert_eq!(
        cli::session(
            frames.as_bytes(),
            &mut replies,
            None,
            cli::SessionOptions::default(),
            || Ok(())
        )?,
        2
    );
    let replies = std::str::from_utf8(&replies)?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<Vec<Value>>>()?;
    assert_eq!(replies[0]["summary"]["top"][0]["key"], "a");
    assert_eq!(replies[1]["error"], "program SHA-256 mismatch");
    assert_eq!(replies[2]["error"], "input SHA-256 mismatch");
    assert_eq!(replies[3]["summary"]["top"][0]["key"], "b");

    jobs[1]["program_sha256"] = json!(id);
    jobs[1]["script"] = json!(format!("{source}\n"));
    let err = result(&jobs).unwrap_err();
    assert!(format!("{err:#}").contains("script b: program SHA-256 mismatch"));
    Ok(())
}

#[test]
fn scripts_check_all_contracts_before_any_scan() -> Result<()> {
    use serde_json::json;
    use JsonIntegers::Numbers;
    let source = "jsonl.count_by(.k,1)";
    let bad_data = json!({"id":"early","script":source,"jsonl":"not JSON"});
    let valid = json!({"id":"later","script":source,"jsonl":"{\"k\":\"v\"}"});
    for (field, value, message) in [
        (
            "script",
            json!("jsonl.select(.k:text)"),
            "synchronous report",
        ),
        (
            "script",
            json!(format!("{source}\nawait llm.analyze()")),
            "cannot wait",
        ),
        ("fields", json!(".k:int"), ".k is int"),
        ("args", json!(["unused=7"]), "unused argument $unused"),
        (
            "program_sha256",
            json!("0".repeat(64)),
            "program SHA-256 mismatch",
        ),
        (
            "input_sha256",
            json!("0".repeat(64)),
            "input SHA-256 mismatch",
        ),
    ] {
        let mut later = valid.clone();
        later[field] = value;
        let data = json!([bad_data, later]);
        let err = run_scripts(data.to_string().as_bytes(), None, Numbers).unwrap_err();
        let reason = format!("{err:#}");
        assert!(
            reason.contains("script later:") && reason.contains(message),
            "{reason}"
        );
    }
    let first = json!({"id":"a","script":source});
    for invalid in [
        json!([]),
        json!([first, first]),
        json!([valid]),
        json!([["id", source]]),
        json!([{"id":"a","script":source,"fields":null}]),
        json!([{"id":"a","script":source,"program_sha256":null}]),
        json!([{"id":"a","script":source,"input_sha256":null}]),
        json!([{"id":"a","script":source,"jsonl":null}]),
        json!([{"id":"a","script":source,"input":"file"}]),
    ] {
        assert!(
            check_scripts(invalid.to_string().as_bytes(), Numbers, false).is_err(),
            "{invalid}"
        );
    }
    let data = json!([valid, bad_data]);
    let err = run_scripts(data.to_string().as_bytes(), None, Numbers).unwrap_err();
    assert_eq!(err.to_string(), "script early");
    Ok(())
}

#[test]
fn batch_receipts_bind_program_array_and_reply() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::{Numbers, QuoteWide};
    let rule = "jsonl.sum_by(.tool,.units,1)";
    let raw = "{\"tool\":\"编译\",\"units\":9007199254740993}\n";
    let data = json!([{"id":"latest","jsonl":raw},{"id":"again","jsonl":raw}]);
    let inputs = serde_json::to_vec(&data)?;
    let array = InputSha256::of(&inputs);
    let (fixed, pin) = Program::compile_with_digest(rule, &[], Numbers)?;
    let bytes = fixed.run_inputs_with_receipt(&inputs[..], &array)?;
    let output = verify_batch_receipt(&bytes, &array, Some(&pin.to_uppercase()))?;
    assert_eq!(output, fixed.run_inputs(&inputs[..], None, Numbers)?);
    let report: Value = serde_json::from_slice(&output)?;
    assert_eq!(report["input_scans"], 1);
    let items = report["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "latest");
    assert_eq!(items[1]["id"], "again");
    assert_eq!(items[0]["summary"], items[1]["summary"]);
    assert_eq!(items[0]["summary"]["top"][0]["sum"], 9007199254740993_i64);
    assert!(verify_batch_receipt(&bytes, &array, None).is_err());
    assert!(verify_batch_receipt(&bytes, &array, Some("")).is_err());
    assert!(verify_batch_receipt(&output, &array, Some(&pin)).is_err());
    assert!(Program::compile(rule)?
        .run_inputs_with_receipt(&inputs[..], &array)
        .is_err());

    // Same plan and identical reports, but a different approved source.
    let (other, _, next) = ReportTemplate::compile(&format!("{rule}\n"))?.bind(&[], Numbers)?;
    fixed.require_same_plan(&other)?;
    assert_ne!(pin, next);
    let changed = other.run_inputs_with_receipt(&inputs[..], &array)?;
    assert_eq!(verify_batch_receipt(&changed, &array, Some(&next))?, output);
    assert!(verify_batch_receipt(&changed, &array, Some(&pin)).is_err());
    let newline = InputSha256::of(&[&inputs[..], b"\n"].concat());
    assert!(verify_batch_receipt(&bytes, &newline, Some(&pin)).is_err());
    assert!(fixed
        .run_inputs_with_receipt(&inputs[..], &newline)
        .is_err());
    let altered = String::from_utf8(bytes)?.replace("9007199254740993", "9007199254740992");
    assert!(verify_batch_receipt(altered.as_bytes(), &array, Some(&pin)).is_err());

    let mut scripts = data;
    for item in scripts.as_array_mut().unwrap() {
        item["script"] = json!(rule);
        item["program_sha256"] = json!(pin);
    }
    let wire = serde_json::to_vec(&scripts)?;
    let digest = InputSha256::of(&wire);
    let envelope = run_scripts_with_receipt(&wire[..], &digest, Numbers)?;
    let recovered = verify_batch_receipt(&envelope, &digest, None)?;
    assert_eq!(recovered, run_scripts(&wire[..], None, Numbers)?);
    // The script array scans twice and delivers the same ordered items.
    let separate: Value = serde_json::from_slice(&recovered)?;
    assert_eq!(separate["input_scans"], 2);
    assert_eq!(separate["items"], report["items"]);
    assert!(verify_batch_receipt(&envelope, &digest, Some(&pin)).is_err());
    assert!(run_scripts_with_receipt(&wire[..], &digest, QuoteWide).is_err());
    // Escaping the nested report can outgrow its original capacity.
    let key = "\\\"".repeat(40);
    let row = json!({"tool": key, "units": 9007199254740993_i64}).to_string();
    scripts[1]["jsonl"] = json!(row);
    let escaped = serde_json::to_vec(&scripts)?;
    let array = InputSha256::of(&escaped);
    let receipt = run_scripts_with_receipt(&escaped[..], &array, Numbers)?;
    let recovered = verify_batch_receipt(&receipt, &array, None)?;
    assert_eq!(recovered, run_scripts(&escaped[..], None, Numbers)?);
    let result: Value = serde_json::from_slice(&recovered)?;
    assert_eq!(result["items"][1]["summary"]["top"][0]["key"], key);

    scripts[0]["jsonl"] = json!("invalid");
    scripts[1].as_object_mut().unwrap().remove("program_sha256");
    let bad = serde_json::to_vec(&scripts)?;
    let err = run_scripts_with_receipt(&bad[..], &InputSha256::of(&bad), Numbers).unwrap_err();
    assert!(err
        .to_string()
        .contains("script again: --receipts needs program_sha256"));
    Ok(())
}

#[test]
fn separate_inline_reports() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::{Numbers, QuoteWide};
    let rule = "jsonl.equals(.tool,$name)\njsonl.sum_by(.account:int,.units,all)";
    let (p, _) = Program::compile_with_digest(rule, &["name=x"], QuoteWide)?;
    let a = "{\"tool\":\"x\",\"account\":9007199254740993,\"units\":9007199254740993}\n";
    let b = "{\"tool\":\"x\",\"account\":9007199254740993,\"units\":-9007199254740992}\n";
    let data = json!([
        {"id":"z","jsonl":a},
        {"id":"a","jsonl":b,"input_sha256": InputSha256::of(b.as_bytes())},
        {"id":"b","jsonl":a,"input_sha256": InputSha256::of(a.as_bytes())},
        {"id":"end","jsonl":a.trim_end()}
    ]);
    let wire = serde_json::to_vec(&data)?;
    let expected = InputSha256::of(&wire);
    let output = p.run_inputs(&wire[..], Some(&expected), QuoteWide)?;
    let result: Value = serde_json::from_slice(&output)?;
    assert_eq!(result["input_scans"], 3);
    assert_eq!(result["items"].as_array().unwrap().len(), 4);
    for (i, item) in data.as_array().unwrap().iter().enumerate() {
        let direct: Value =
            serde_json::from_slice(&p.run(item["jsonl"].as_str().unwrap().as_bytes())?)?;
        assert_eq!(
            result["items"][i],
            json!({"id":item["id"],"summary":direct})
        );
    }
    let first = &result["items"][0]["summary"]["top"][0];
    assert_eq!(first["key"], "9007199254740993");
    assert_eq!(first["sum"], "9007199254740993");
    let joined: Value = serde_json::from_slice(&p.run(format!("{a}{b}").as_bytes())?)?;
    assert_eq!(joined["top"][0]["sum"], 1);
    let mut swapped = data.clone();
    swapped.as_array_mut().unwrap().swap(0, 1);
    assert!(p
        .run_inputs(swapped.to_string().as_bytes(), Some(&expected), QuoteWide)
        .is_err());
    let mut bad = data;
    bad[2]["input_sha256"] = json!(InputSha256::of(b.as_bytes()));
    let err = p
        .run_inputs(bad.to_string().as_bytes(), None, QuoteWide)
        .unwrap_err();
    assert!(format!("{err:#}").contains("input b: input SHA-256 mismatch"));
    assert_eq!(output, p.run_inputs(&wire[..], None, QuoteWide)?);
    let (numbers, _) = Program::compile_with_digest(rule, &["name=x"], Numbers)?;
    assert!(numbers.run_inputs(&wire[..], None, QuoteWide).is_err());
    Ok(())
}

#[test]
fn inline_inputs_have_independent_checks() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::Numbers;
    let reader = Program::compile(
        r#"jsonl.read("counted")
jsonl.require_unique(.id:int)
jsonl.require_range(.id,1,1,"complete")
jsonl.sum_by(.tool,.units,1)"#,
    )?;
    let good = "{\"id\":1,\"tool\":\"x\",\"units\":2}\n[\"rows\",1]";
    let duplicate = format!(
        "{}\n{}",
        good.lines().next().unwrap(),
        good.replace("rows\",1", "rows\",2")
    );
    let wire = |last: &str| {
        serde_json::to_vec(&json!([
            {"id":"first","jsonl":good},
            {"id":"second","jsonl":last}
        ]))
        .unwrap()
    };
    for bad in [
        duplicate.as_str(),
        good.lines().next().unwrap(),
        r#"["rows",0]"#,
        "",
    ] {
        let err = reader
            .run_inputs(&wire(bad)[..], None, Numbers)
            .unwrap_err();
        assert!(format!("{err:#}").contains("input second"));
    }
    let rows = wire(&good.replace("units\":2", "units\":3"));
    let report: Value = serde_json::from_slice(&reader.run_inputs(&rows[..], None, Numbers)?)?;
    assert_eq!(report["items"][1]["summary"]["top"][0]["sum"], 3);
    let select = Program::compile("jsonl.select(.id:int)")?;
    assert!(select.run_inputs(&rows[..], None, Numbers).is_err());
    let one = Program::compile("jsonl.count_by(.tool,1)")?;
    let valid = r#"{"tool":"x"}"#;
    for bad in [
        json!([]),
        json!([["first", valid]]),
        json!([["first", valid, InputSha256::of(valid.as_bytes())]]),
        json!([{"id":"a","jsonl":valid},{"id":"a","jsonl":valid}]),
        json!([{"id":"bad id","jsonl":valid}]),
        json!([{"id":"a","jsonl":valid,"input_sha256":null}]),
        json!([{"id":"a","jsonl":valid,"input":"file.jsonl"}]),
        json!([{"id":"a","jsonl":{"tool":"x"}}]),
    ] {
        assert!(
            one.run_inputs(bad.to_string().as_bytes(), None, Numbers)
                .is_err(),
            "{bad}"
        );
    }
    // A copy without a pin cannot approve a later one. Equal pins
    // cannot approve different bytes, even with the same JSON value.
    let pin = InputSha256::of(valid.as_bytes());
    let mut copies = json!([
        {"id":"free","jsonl":valid},
        {"id":"first","jsonl":valid,"input_sha256":pin},
        {"id":"again","jsonl":valid,"input_sha256":pin.as_str().to_uppercase()}
    ]);
    let run = |batch: &Value| one.run_inputs(batch.to_string().as_bytes(), None, Numbers);
    let checked: Value = serde_json::from_slice(&run(&copies)?)?;
    assert_eq!(checked["input_scans"], 1);
    assert_eq!(checked["items"][2]["id"], "again");
    let changed = format!("{valid}\n");
    for (i, context) in [(1, "input first"), (2, "input again")] {
        let mut stale = copies.clone();
        stale[i]["input_sha256"] = json!(InputSha256::of(changed.as_bytes()));
        let err = run(&stale).unwrap_err();
        assert_eq!(err.to_string(), context);
        assert_eq!(err.root_cause().to_string(), "input SHA-256 mismatch");
    }
    copies[2]["jsonl"] = json!(changed);
    assert_eq!(run(&copies).unwrap_err().to_string(), "input again");
    copies[2]["input_sha256"] = json!(InputSha256::of(changed.as_bytes()));
    let checked: Value = serde_json::from_slice(&run(&copies)?)?;
    assert_eq!(checked["input_scans"], 2);

    // In-memory batches and a streaming reader must agree at the line
    // limit, including CRLF and a final row without a newline.
    let plain = "{\"tool\":\"茶\"}";
    let full = format!("{}{}\r\n", " ".repeat(16384 - plain.len() - 2), plain);
    let input = format!("{full}{full}{plain}");
    let batch = |text: &str| {
        let payload = json!([{"id":"first","jsonl":valid},{"id":"last","jsonl":text}]);
        one.run_inputs(payload.to_string().as_bytes(), None, Numbers)
    };
    let direct: Value = serde_json::from_slice(&one.run(input.as_bytes())?)?;
    let reports: Value = serde_json::from_slice(&batch(&input)?)?;
    assert_eq!(reports["items"][1]["summary"], direct);
    assert_eq!(direct["top"][0]["count"], 3);
    assert_eq!(direct["input_bytes"], input.len());
    for tail in [
        format!(" {full}"),
        format!(" {plain}{}", " ".repeat(16384 - plain.len())),
        "{\"tool\":1}".to_string(),
    ] {
        let bad = format!("{full}{full}{tail}");
        let error = one.run(bad.as_bytes()).unwrap_err();
        let inline = batch(&bad).unwrap_err();
        assert!(format!("{inline:#}").contains("input last"));
        assert!(error.to_string().contains("row 3"));
        assert_eq!(format!("{inline:#}"), format!("input last: {error:#}"));
    }
    Ok(())
}

#[test]
fn check_selection_before_filtering() -> Result<()> {
    use serde_json::{json, Value};
    let writer = Program::compile(
        r#"jsonl.select(.tool:text,.units:int,.note:text,"quote_wide","counted")"#,
    )?;
    let input = br#"{"tool":"build","units":9007199254740993,"note":"\u03b2\n"}
{"tool":"build","units":-9007199254740992,"note":""}
{"tool":"test","units":3,"note":"unused"}"#;
    let sent = writer.run(&input[..])?;
    let digest = InputSha256::of(&sent);
    let source = r#"jsonl.read("quote_wide","counted")
jsonl.require_selection($original,.tool:text,.units:int,.note:text)
jsonl.equals(.tool,"build")
jsonl.sum_by(.tool,.units,1)"#;
    let template = Template::compile_after(source, &writer, JsonIntegers::Numbers)?;
    let approved = format!("original={digest}");
    let reader = template.bind(&[&approved])?;
    let rule = reader
        .match_conditions()
        .unwrap()
        .require_selection
        .unwrap();
    assert_eq!(rule.sha256, digest);
    assert_eq!(rule.fields[1].field.as_ref(), "units");
    assert_eq!(rule.fields[1].kind, FieldType::Int);
    let forwarded = concat!(
        "{ \"note\":\"β\\u000a\", \"units\":\"9007199254740993\", \"tool\":\"build\" }\r\n",
        "{\"units\":\"-9007199254740992\", \"tool\":\"build\", \"note\":\"\"}\r\n",
        "{\"note\":\"unused\",\"units\":3,\"extra\":1,\"tool\":\"test\"}\r\n",
        "[\"rows\", 3]"
    );
    let actual = forwarded.as_bytes();
    assert_ne!(InputSha256::of(actual), digest);
    assert!(reader.counts_verified(actual, &digest).is_err());
    let output = reader.run_verified(actual, &InputSha256::of(actual), JsonIntegers::Numbers)?;
    let report: Value = serde_json::from_slice(&output)?;
    assert_eq!(report["top"], json!([{"key":"build","sum":1}]));
    assert_eq!(report["require_selection"], json!(rule));
    assert_eq!(report["input_bytes"], actual.len());
    let pass = source.replace("jsonl.sum_by(.tool,.units,1)", "jsonl.select(.units:int)");
    let pass = Template::compile(&pass)?.bind(&[&approved])?;
    let out = pass.run(actual)?;
    assert_eq!(
        out,
        b"{\"units\":9007199254740993}\n{\"units\":-9007199254740992}\n"
    );
    for changed in [
        forwarded.replace("9007199254740993", "9007199254740992"),
        forwarded.replace("unused", "changed"),
        forwarded.replace("\"test\"", "\"build\""),
        forwarded.replace("\"units\":3", "\"units\":3,\"units\":3"),
        forwarded.replace("\"note\":\"unused\",", ""),
    ] {
        assert!(reader.counts(changed.as_bytes()).is_err());
        assert!(pass.run(changed.as_bytes()).is_err());
    }
    let other = template.bind(&[&format!("original={}", InputSha256::of(actual))])?;
    assert!(other.run(actual).is_err());
    assert_eq!(reader.run(actual)?, output);
    let mut approved_upper = digest.to_string();
    approved_upper.make_ascii_uppercase();
    let literal = source.replace("$original", &format!("\"{approved_upper}\""));
    assert_eq!(Program::compile(&literal)?.run(actual)?, output);
    Ok(())
}

#[test]
fn selection_digest_checks_combined_rows() -> Result<()> {
    let writer = Program::compile(r#"jsonl.select(.id:int,.tool:text,"counted")"#)?;
    let a = br#"{"tool":"a","id":9223372036854775807}"#.as_slice();
    let b = br#"{"tool":"b","id":-9223372036854775808}"#.as_slice();
    let numbers = JsonIntegers::Numbers;
    let sent = writer.run_parts([a, b].map(InputPart::new), numbers)?;
    let source = r#"r = jsonl.read(run,"counted")
c = jsonl.require_selection(r,$h:text,.id:int,.tool:text)
u = jsonl.require_unique(c,.id:int)
g = jsonl.count_by(u,.tool,all)
return report(run,g)"#;
    let template = Template::compile_after(source, &writer, numbers)?;
    let bind = |data: &[u8]| template.bind(&[&format!("h={}", InputSha256::of(data))]);
    let reader = bind(&sent)?;
    let first = writer.run(a)?;
    let last = writer.run(b)?;
    let empty = b"[\"rows\",0]\n".as_slice();
    let parts = |x, y| [x, empty, y].map(InputPart::new);
    assert_eq!(
        reader.counts_parts(parts(&first[..], &last[..]))?,
        reader.counts(&sent[..])?
    );
    assert!(reader
        .run_parts(parts(&last[..], &first[..]), numbers)
        .is_err());
    assert!(reader.run_parts(parts(&first[..], empty), numbers).is_err());
    assert!(reader.run_parts(parts(&first[..], b), numbers).is_err());
    let zero = bind(empty)?;
    assert_eq!(zero.matched(&b"[ \"rows\", 0 ]"[..])?, 0);
    assert!(zero.run(&b""[..]).is_err());
    assert!(reader.run(empty).is_err());
    Ok(())
}

#[test]
fn check_selection_contract() -> Result<()> {
    let numbers = JsonIntegers::Numbers;
    let short = "jsonl.require_selection($h,.k:text,.n:int)";
    let source = format!("{short}\njsonl.sum_by(.k,.n,1)");
    let template = Template::compile(&source)?;
    for invalid in ["h=", "h=1", &format!("h={}", "x".repeat(64))] {
        assert!(template.bind(&[invalid]).is_err());
    }
    for bad in [
        ".k:text,.n:int,.extra:text",
        ".n:int,.k:text",
        ".k:text,.n:int,.id:int",
    ] {
        let sender = Program::compile(&format!("jsonl.select({bad})"))?;
        assert!(Template::compile_after(&source, &sender, numbers).is_err());
    }
    let writer = Program::compile("jsonl.select(.k:text,.n:int)")?;
    let sent = writer.run(&br#"{"n":4,"k":"ok"}"#[..])?;
    let approved = format!("h={}", InputSha256::of(&sent));
    let reader = Template::compile_after(&source, &writer, numbers)?.bind(&[&approved])?;
    assert_eq!(reader.matched(&br#"{ "n":4, "k":"ok" }"#[..])?, 1);
    for bad in [
        source.replace("$h", "\"bad\""),
        source.replace("$h", "$h:int"),
        source.replace(".k:text,.n:int", ".n:int,.n:int"),
        source.replace(".k:text,.n:int", ".k:text"),
        source.replace(".k:text,.n:int", ".k:int,.n:int"),
        format!("{short}\n{source}"),
        format!("jsonl.equals(.k,\"a\")\n{source}"),
        format!("jsonl.require_range(.n,1,9)\n{source}"),
        format!("{short}\njsonl.select(.hidden:int)"),
        format!("{short}\njsonl.equals(.extra,\"yes\")\njsonl.count_by(.k,1)"),
        format!("{short}\njsonl.require_row(.n > .bound)\njsonl.sum_by(.k,.n,1)"),
        format!("{short}\njsonl.require_range(.n,0,.max)\njsonl.sum_by(.k,.n,1)"),
        format!("{short}\njsonl.group_by(.k,indicator(.n > .cap),.sum,1)"),
        format!("{short}\njsonl.group_by(.k,totals(.n,.count),.sum,1)"),
        format!("{short}\njsonl.sum_by(.k,.n,1)\njsonl.above(.sum,per_group(.budget))"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn verify_approved_bytes_before_returning_results() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let select = Program::compile("jsonl.select(.tool: text, .units: int)")?;
    let rule = Program::compile_after(
        "jsonl.sum_by(.tool, .units, all)\njsonl.at_least(.sum, 9)",
        &select,
        Numbers,
    )?;
    let charged: &[u8] = b"{\"tool\":\"build\",\"units\":10}\n";
    let refund: &[u8] = b"{\"tool\":\"build\",\"units\":-2}\n";
    let original = [charged, refund].concat();
    let approved = InputSha256::of(&original);
    let replaced = charged.repeat(2);
    assert_eq!(original.len(), replaced.len());
    assert_eq!(rule.counts(&replaced[..])?.groups, 1);
    assert_eq!(rule.counts_verified(&original[..], &approved)?.groups, 0);
    // Row order and the final newline also belong to the approval.
    for changed in [
        replaced,
        charged.to_vec(),
        [refund, charged].concat(),
        original[..original.len() - 1].to_vec(),
    ] {
        for p in [&select, &rule] {
            let err = p
                .run_verified(&changed[..], &approved, Numbers)
                .unwrap_err();
            assert_eq!(err.to_string(), "input SHA-256 mismatch");
        }
        assert!(rule.counts_verified(&changed[..], &approved).is_err());
    }

    // The digest covers input bytes, independent of read boundaries,
    // projected columns, escapes, filtered rows and output encoding.
    let row = r#"{"tool":"b\u0075ild","units":9007199254740993,"stage":"scan"}"#;
    let input = format!("{}{}", format!("{row}\r\n").repeat(540), row);
    assert!(input.len() > 32768);
    let input = input.as_bytes();
    let digest = InputSha256::of(input);
    let split = std::io::Read::chain(&input[..11], &input[11..]);
    let sent = select.run_verified(split, &digest, QuoteWide)?;
    assert_eq!(sent, select.run_with_integers(input, QuoteWide)?);
    let text = digest.to_string().to_ascii_uppercase();
    assert_eq!(text.parse::<InputSha256>().unwrap(), digest);
    let skip = Program::compile("jsonl.equals(.stage, \"other\")\njsonl.select(.tool: text)")?;
    assert!(skip.run_verified(input, &digest, Numbers)?.is_empty());
    let modified = std::str::from_utf8(input)?.replacen("scan", "skip", 1);
    assert!(skip
        .run_verified(modified.as_bytes(), &digest, Numbers)
        .is_err());
    Ok(())
}

#[test]
fn check_ranges_before_selection_and_counting() -> Result<()> {
    use serde_json::{json, Value};
    let checks = r#"jsonl.read("quote_wide")
jsonl.require_range(.id, $first, $last)
jsonl.require_row(.id == $first: int, .bytes == 1)
jsonl.require_range(.bytes, 0, $cap)
jsonl.require_unique(.id: int)
jsonl.equals(.ext, "js")
jsonl.at_least(.bytes, 1)"#;
    let args = [
        "cap=4294967295",
        "first=9007199254740993",
        "last=9223372036854775807",
    ];
    let select = Template::compile(&format!("{checks}\njsonl.select(.id: int)"))?.bind(&args)?;
    let report = Template::compile(&format!(
        "{checks}\njsonl.group_by(.ext,.bytes,.sum,1,count_if(.bytes >= 1))"
    ))?;
    let p = report.bind(&args)?;
    let spec = select.selection_spec().unwrap();
    assert_eq!(spec.conditions, p.match_conditions().unwrap());
    assert_eq!(
        spec.conditions.require_ranges,
        &[
            InputRange {
                field: "id".into(),
                complete: false,
                bounds: IntegerBounds {
                    min: InputBound::Integer(9007199254740993),
                    max: InputBound::Integer(i64::MAX)
                }
            },
            InputRange {
                field: "bytes".into(),
                complete: false,
                bounds: IntegerBounds {
                    min: InputBound::Integer(0),
                    max: InputBound::Integer(i64::from(u32::MAX))
                }
            },
        ]
    );
    let first = br#"{"ext":"js","bytes":1,"id":"9007199254740993"}"#.as_slice();
    let last = br#"{"id":"9223372036854775807","bytes":4294967295,"ext":"js"}"#.as_slice();
    let result: Value = serde_json::from_slice(
        &p.run_parts([first, last].map(InputPart::new), JsonIntegers::QuoteWide)?,
    )?;
    assert_eq!(result["require_ranges"][0]["min"], "9007199254740993");
    // Bounds on individual inputs never clamp an aggregate.
    assert_eq!(
        result["top"],
        json!([{"key":"js","count":2,"sum":4294967296u64}])
    );
    let smaller = report.bind(&["cap=1", args[1], args[2]])?;
    assert!(smaller
        .counts_parts([first, last].map(InputPart::new))
        .is_err());
    assert_eq!(
        p.counts_parts([first, last].map(InputPart::new))?.matched,
        2
    );
    for (id, bytes, field) in [
        (9007199254740994i64, -1i64, ".bytes"),
        (9007199254740994, 4294967296, ".bytes"),
        (9007199254740992, 0, ".id"),
    ] {
        let raw = format!(
            "{}\n{}",
            std::str::from_utf8(first)?,
            json!({"ext":"css","bytes":bytes,"id":id.to_string()})
        );
        for error in [
            p.run(raw.as_bytes()).unwrap_err(),
            p.counts(raw.as_bytes()).unwrap_err(),
            select.run(raw.as_bytes()).unwrap_err(),
        ] {
            let msg = format!("{error:#}");
            assert!(
                msg.contains("row 2") && msg.contains(field) && msg.contains("require_range"),
                "{msg}"
            );
            assert!(!msg.contains(&id.to_string()));
        }
    }
    Ok(())
}

#[test]
fn check_range_declarations_and_handoffs() -> Result<()> {
    use JsonIntegers::Numbers;
    let tail = "jsonl.equals(.ext, \"js\")\njsonl.count_by(.ext, 1)";
    let script = |min: &str, max: &str| format!("jsonl.require_range(.n, {min}, {max})\n{tail}");
    let source = script("0", "10");
    let invalid = script("1", "\n 0");
    let error = Template::compile(&invalid).err().unwrap();
    assert_eq!(
        error.to_string(),
        "line 2: jsonl.require_range on .n: minimum exceeds maximum"
    );
    for invalid in [
        script("1", "0"),
        script("-9223372036854775809", "0"),
        script("0", "9223372036854775808"),
        script("0", "$x: text"),
        script("0", "3.5"),
        format!("jsonl.require_range(.n, 0, 10)\n{source}"),
        format!("jsonl.at_least(.n, 1)\n{source}"),
        format!("jsonl.require_row(.n == \"a\")\n{source}"),
        source.replace(".ext", ".n"),
    ] {
        assert!(Template::compile(&invalid).is_err(), "{invalid}");
    }
    assert!(Program::compile_for(&source, |_| Some(FieldType::Text)).is_err());
    let full = "jsonl.select(.n: int, .ext: text)";
    let filtered = format!("jsonl.equals(.ext, \"js\")\n{full}");
    Program::compile_preserving_matches(&source, &Program::compile(full)?, Numbers)?;
    let unchecked = Program::compile(&filtered)?;
    Program::compile_after(&source, &unchecked, Numbers)?;
    assert!(Program::compile_preserving_matches(&source, &unchecked, Numbers).is_err());
    let sender = Program::compile(&format!("jsonl.require_range(.n, 0, 10)\n{filtered}"))?;
    let t = Template::compile_preserving_matches(&script("$lo", "$hi"), &sender, Numbers)?;
    for bad in [["lo=1", "hi=10"], ["lo=0", "hi=9"], ["lo=1", "hi=0"]] {
        assert!(t.bind(&bad).is_err());
    }
    let p = t.bind(&["lo=0", "hi=10"])?;
    t.bind(&["lo=-9223372036854775808", "hi=9223372036854775807"])?;
    assert_eq!(
        p.match_conditions().unwrap().require_ranges[0].bounds.min,
        InputBound::Integer(0)
    );
    assert!(Template::compile(&script("5", "$n"))?
        .bind(&["n=4"])
        .is_err());
    assert!(Template::compile(&script("$n", "-1"))?
        .bind(&["n=-1"])
        .is_ok());
    Ok(())
}

#[test]
fn complete_intervals_span_parts_before_filters() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::QuoteWide;
    let checks = r#"jsonl.read("quote_wide","counted")
jsonl.require_range(.n, 0, 100)
jsonl.require_range(.offset, 9007199254740991, 9007199254740993, "complete")
jsonl.require_range(.other, -1, 1, "complete")
jsonl.at_least(.n, 1)"#;
    let report = Program::compile(&format!("{checks}\njsonl.sum_by(.k, .n, 1)"))?;
    let select = Program::compile(&format!("{checks}\njsonl.select(.n:int)"))?;
    let ranges = report.match_conditions().unwrap().require_ranges;
    assert!(!ranges[0].complete && ranges[1].complete && ranges[2].complete);
    let first = br#"{"k":"a","n":7,"offset":"9007199254740993","other":0}
{"k":"x","n":0,"offset":9007199254740991,"other":1}
["rows",2]"#
        .as_slice();
    let last = r#"{"k":"b","n":0,"offset":"9007199254740992","other":-1}
["rows",1]"#;
    let empty = r#"["rows",0]"#;
    let parts = || [first, empty.as_bytes(), last.as_bytes()].map(InputPart::new);
    assert_eq!(select.run_parts(parts(), QuoteWide)?, b"{\"n\":7}\n");
    let result: Value = serde_json::from_slice(&report.run_parts(parts(), QuoteWide)?)?;
    assert_eq!(result["top"], json!([{"key":"a","sum":7}]));
    assert_eq!(
        result["require_ranges"][1],
        json!({
            "field":"offset","min":9007199254740991i64,"max":"9007199254740993","complete":true
        })
    );
    for (bad, expected) in [
        (empty.to_owned(), "incomplete .offset"),
        (last.replace("0992", "0993"), "duplicate .offset"),
        (last.replace("-1", "1"), "duplicate .other"),
        (last.replace("0992", "0994"), "outside required range"),
    ] {
        let broken = || [first, bad.as_bytes()].map(InputPart::new);
        for error in [
            report.run_parts(broken(), QuoteWide).unwrap_err(),
            report.counts_parts(broken()).unwrap_err(),
            select.run_parts(broken(), QuoteWide).unwrap_err(),
        ] {
            let message = format!("{error:#}");
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("9007199"));
        }
    }
    assert!(select.run(empty.as_bytes()).is_err());
    assert_eq!(report.counts_parts(parts())?.matched, 1);
    Ok(())
}

#[test]
fn bind_complete_intervals_without_rounding() -> Result<()> {
    let query = r#"jsonl.require_range(.n, $lo, $hi, "complete")
jsonl.count_by(.k, 1)"#;
    let template = Template::compile(query)?;
    for lo in [i64::MIN, -32, i64::MAX - 64] {
        let hi = lo + 64;
        let p = template.bind(&[&format!("lo={lo}"), &format!("hi={hi}")])?;
        let mut data = String::new();
        for n in (lo..=hi).rev() {
            data.push_str(&format!("{{\"k\":\"s\",\"n\":{n}}}\n"));
        }
        assert_eq!(p.counts(data.as_bytes())?.matched, 65);
        data.push_str(&format!("{{\"k\":\"s\",\"n\":{hi}}}\n"));
        assert!(p.counts(data.as_bytes()).is_err());
    }
    let one = template.bind(&["lo=9223372036854775807", "hi=9223372036854775807"])?;
    assert_eq!(
        one.counts(br#"{"k":"x","n":9223372036854775807}"#.as_slice())?
            .matched,
        1
    );
    template.bind(&["lo=-1", "hi=499998"])?;
    for args in [
        ["lo=0", "hi=500000"],
        ["lo=1", "hi=0"],
        ["lo=-9223372036854775808", "hi=9223372036854775807"],
    ] {
        assert!(template.bind(&args).is_err());
    }
    let fixed = query.replace("$lo", "1").replace("$hi", "2");
    for bad in [
        fixed.replace(", 2,", ", 500001,"),
        fixed.replace(", 2,", ", .max,"),
        fixed.replace("complete", "unknown"),
        String::from("jsonl.sum_by(.k,.n,1)\njsonl.require_range(.sum,1,2,\"complete\")"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let select = "jsonl.select(.n:int,.k:text)";
    Program::compile_preserving_matches(&fixed, &Program::compile(select)?, JsonIntegers::Numbers)?;
    // Identical filters preserve the matches but can hide a duplicate.
    let filter = "jsonl.equals(.k,\"keep\")";
    let subset = Program::compile(&format!("jsonl.require_range(.n,1,2)\n{filter}\n{select}"))?;
    let check = fixed.replace("jsonl.count_by", &format!("{filter}\njsonl.count_by"));
    let raw = br#"{"k":"keep","n":2}
{"k":"skip","n":1}
{"k":"keep","n":1}"#
        .as_slice();
    let selected = subset.run(raw)?;
    assert!(Program::compile(&check)?.run(raw).is_err());
    Program::compile_after(&check, &subset, JsonIntegers::Numbers)?.run(&selected[..])?;
    let err = Program::compile_preserving_matches(&check, &subset, JsonIntegers::Numbers)
        .err()
        .unwrap();
    assert!(err.to_string().contains("complete interval"));
    let ordinary = check.replace(", \"complete\"", "");
    Program::compile_preserving_matches(&ordinary, &subset, JsonIntegers::Numbers)?;
    Ok(())
}

#[test]
fn pair_checks_keep_all_observations() -> Result<()> {
    use serde_json::{json, Value};
    let first = br#"{"k":"a","ms":90,"budget":90}
{"k":"b","ms":90,"budget":80}"#
        .as_slice();
    let second = br#"{"budget":40,"k":"a","ms":45}
{"budget":80,"k":"b","ms":80}
{"budget":40,"k":"a","ms":45}
{"budget":80,"k":"b","ms":10}"#
        .as_slice();
    let parts = || [first, second].map(InputPart::new);
    let compare = ColumnTest {
        field: "ms".into(),
        op: ColumnOp::Above,
        other: "budget".into(),
    };
    let by_share = "jsonl.group_by(.k,indicator(.ms > .budget),.mean,all)";
    let p = Program::compile(&format!("{by_share}\njsonl.above(.mean,ratio(1,2))"))?;
    let spec = p.report_spec().unwrap();
    assert!(spec.conditions.compare_int.is_empty());
    let Metric::Indicator { indicator, .. } = spec.metric else {
        panic!("expected share")
    };
    assert_eq!(*indicator, CountIf::CompareInt(compare.clone()));
    let run = |p: &Program| -> Result<Value> {
        Ok(serde_json::from_slice(
            &p.run_parts(parts(), JsonIntegers::Numbers)?,
        )?)
    };
    let result = run(&p)?;
    assert_eq!(result["top"], json!([{"key":"a","count":3,"sum":2}]));
    assert_eq!(
        p.counts_parts(parts())?,
        ReportCounts {
            matched: 6,
            groups: 1
        }
    );
    let charge = Program::compile("jsonl.group_by(.k,.ms,.count,all,count_if(.ms > .budget))")?;
    assert_eq!(
        run(&charge)?["top"],
        json!([
            {"key":"a","count":2,"sum":180},{"key":"b","count":1,"sum":180}
        ])
    );
    let over = Program::compile("jsonl.above(.ms,.budget)\njsonl.sum_by(.k,.ms,all)")?;
    assert_eq!(over.match_conditions().unwrap().compare_int, &[compare]);
    assert_eq!(over.counts_parts(parts())?.matched, 3);
    assert_eq!(
        run(&over)?["top"],
        json!([{"key":"a","sum":90},{"key":"b","sum":90}])
    );
    for (op, expected) in [(">=", 3), ("==", 1), (">", 2)] {
        let p = Program::compile(&by_share.replace(">", op))?;
        let report = run(&p)?;
        assert_eq!(
            report["top"][0],
            json!({"key":"a","count":3,"sum":expected})
        );
    }
    // A zero-hit group is legitimate, even for contradictory conditions.
    let opposite = format!("jsonl.at_least(.budget,.ms)\n{by_share}");
    assert_eq!(run(&Program::compile(&opposite)?)?["top"][0]["sum"], 0);
    assert!(Program::compile(&format!("{opposite}\njsonl.above(.sum,0)")).is_err());

    // A forced zero affects the hit count, not the unfiltered sum or population.
    let base = "jsonl.at_least(.cap,.budget)\njsonl.at_least(.budget,.ms)";
    let row = br#"{"k":"a","ms":3,"budget":4,"cap":5}"#.as_slice();
    for (measure, expected, bound) in [
        (
            ".ms,.sum,all,count_if(.ms > .cap)",
            json!({"key":"a","count":0,"sum":3}),
            ".count",
        ),
        (
            "indicator(.ms > .cap),.mean,all",
            json!({"key":"a","count":1,"sum":0}),
            ".sum",
        ),
    ] {
        let source = format!("{base}\njsonl.group_by(.k,{measure})\njsonl.at_least({bound},$min)");
        let template = Template::compile(&source)?;
        let result = template.bind(&["min=0"])?.run(row)?;
        assert_eq!(
            serde_json::from_slice::<Value>(&result)?["top"][0],
            expected
        );
        assert!(template.bind(&["min=1"]).is_err());
    }
    // Indirect ceilings can force zero hits. The numerator must not
    // exclude rows that still contribute to a sum or denominator.
    let ranges = "jsonl.require_range(.ms,0,.budget)\njsonl.require_range(.budget,0,$limit)\njsonl.require_range(.cap,5,8)";
    for (measure, bound) in [
        ("indicator(.ms > .cap),.mean,all", ".sum"),
        (".ms,.sum,all,count_if(.ms > .cap)", ".count"),
    ] {
        let rule = format!("{ranges}\njsonl.group_by(.k,{measure})");
        let t = Template::compile(&rule)?;
        assert_eq!(t.bind(&["limit=5"])?.counts(row)?.matched, 1);
        let positive = Template::compile(&format!("{rule}\njsonl.above({bound},0)"))?;
        assert!(positive.bind(&["limit=5"]).is_err());
        positive.bind(&["limit=6"])?;
    }
    // The strict edge can belong to the filter, not the measure.
    let source = "jsonl.above(.ms,.budget)\njsonl.at_least(.budget,.min)\njsonl.group_by(.k,indicator(.min == .ms),.mean,all)";
    Program::compile(source)?;
    assert!(Program::compile(&format!("{source}\njsonl.above(.mean,0)")).is_err());

    // The placeholder on a third column must neither approve nor reject
    // the hit. Reuse this template across both sides of the cutoff.
    let rule = "jsonl.equals(.paid,80)\njsonl.at_least(.due,.minimum)\njsonl.at_least(.minimum,$floor)\njsonl.group_by(.supplier,.paid,.sum,all,count_if(.paid > .due))";
    let counts = Template::compile(&format!("{rule}\njsonl.above(.count,0)"))?;
    let invoice = br#"{"supplier":"A","paid":80,"due":80,"minimum":80}"#.as_slice();
    assert!(counts.bind(&["floor=80"]).is_err());
    assert_eq!(counts.bind(&["floor=79"])?.counts(invoice)?.groups, 0);
    assert!(counts.bind(&["floor=81"]).is_err());
    let zero = Template::compile(rule)?.bind(&["floor=80"])?.run(invoice)?;
    assert_eq!(
        serde_json::from_slice::<Value>(&zero)?["top"],
        json!([{"key":"A","count":0,"sum":80}])
    );

    // A positive sum does not prove a conditional count is possible.
    // A zero threshold in one group must not exempt another group.
    let rule = format!(
        "{rule}\njsonl.at_least(.sum,per_group(.price))\njsonl.at_least(.count,per_group(.need))"
    );
    let p = Template::compile(&rule)?.bind(&["floor=80"])?;
    let ok = r#"{"supplier":"A","paid":80,"due":80,"minimum":80,"price":1,"need":0}"#;
    let other = r#"{"supplier":"B","paid":80,"due":80,"minimum":80,"price":1,"need":1}"#;
    assert_eq!(p.counts(ok.as_bytes())?.groups, 1);
    let err = p.run(format!("{ok}\n{other}").as_bytes()).unwrap_err();
    assert!(
        format!("{err:#}").contains("per_group threshold .need: a positive result is impossible")
    );
    assert_eq!(p.counts(ok.as_bytes())?.groups, 1);
    Ok(())
}

#[test]
fn column_filter_coverage_and_errors() -> Result<()> {
    use JsonIntegers::Numbers;
    let select = "jsonl.select(.k:text,.x:int,.y:int,.z:int)";
    let sender = |op: &str| Program::compile(&format!("jsonl.{op}(.x,.y)\n{select}"));
    let tail = "jsonl.count_by(.k,1)";
    let covers = |rule: &str, producer: &Program| {
        Program::compile_preserving_matches(&format!("{rule}\n{tail}"), producer, Numbers).is_ok()
    };
    let ge = sender("at_least")?;
    let gt = sender("above")?;
    assert!(covers("jsonl.above(.x,.y)", &ge));
    assert!(covers("jsonl.equals(.y,.x)", &ge));
    assert!(covers("jsonl.above(.x,.y)", &gt));
    assert!(!covers("jsonl.at_least(.x,.y)", &gt));
    assert!(!covers("jsonl.equals(.x,.y)", &gt));
    assert!(!covers("jsonl.above(.y,.x)", &ge));
    assert!(!covers("jsonl.above(.x,.z)", &ge));
    // A strict step anywhere in a chain suffices. Equalities can be
    // traversed either way, but a non-strict chain still permits ties.
    let chain = "jsonl.at_least(.x,.z)\njsonl.above(.z,.y)";
    assert!(covers(chain, &gt));
    let tied = "jsonl.at_least(.x,.z)\njsonl.at_least(.z,.y)";
    assert!(covers(tied, &ge));
    assert!(!covers(tied, &gt));
    assert!(covers("jsonl.equals(.y,.z)\njsonl.above(.x,.z)", &gt));
    assert!(!covers("jsonl.at_least(.y,.z)\njsonl.above(.x,.z)", &ge));
    // Each strict integer step adds one. Equality at the producer
    // requires a single possible value, not merely a lower bound.
    let at = |op: &str, n: i64| Program::compile(&format!("jsonl.{op}(.x,{n})\n{select}"));
    let both = "jsonl.above(.x,.y)\njsonl.above(.y,.z)\njsonl.at_least(.z,100)";
    assert!(covers(both, &at("at_least", 102)?));
    assert!(covers(both, &at("above", 101)?));
    assert!(!covers(both, &at("above", 102)?));
    assert!(!covers(both, &at("equals", 102)?));
    let bounded = Template::compile_preserving_matches(
        &format!("{}\n{tail}", both.replace("100", "$n")),
        &at("at_least", 102)?,
        Numbers,
    )?;
    bounded.bind(&["n=100"])?;
    assert!(bounded.bind(&["n=99"]).is_err());
    assert!(bounded.bind(&["n=9223372036854775806"]).is_err());
    bounded.bind(&["n=101"])?;
    let fixed = "jsonl.equals(.x,.y)\njsonl.equals(.y,.z)\njsonl.equals(.z,102)";
    assert!(covers(fixed, &at("equals", 102)?));
    assert!(!covers(
        &fixed.replace("equals(.y", "at_least(.y"),
        &at("equals", 102)?
    ));
    assert!(covers("jsonl.above(.x,.y)", &at("above", i64::MIN)?));
    assert!(covers(
        &both.replace("100", &(i64::MAX - 2).to_string()),
        &at("equals", i64::MAX)?
    ));
    let ties = "jsonl.at_least(.x,.y)\njsonl.at_least(.y,.x)";
    assert!(!covers(ties, &at("at_least", 0)?));
    let required = format!("jsonl.require_row(.x >= .y,.y >= 101)\n{both}");
    assert!(!covers(&required, &at("at_least", 102)?));
    assert!(covers(&required, &at("at_least", 101)?));
    let eq = sender("equals")?;
    let cycle = format!("{tied}\njsonl.at_least(.y,.x)");
    assert!(covers(&cycle, &eq));
    assert!(!covers(&cycle, &gt));
    assert!(!covers(tied, &eq));
    // A presence check may use a different witness. Neither it nor a
    // measure can supply a missing step to the main filter.
    let need = "jsonl.require_row(.x >= .z,.z > .y)";
    assert!(covers(&format!("{need}\n{chain}"), &gt));
    assert!(!covers(&format!("{need}\njsonl.at_least(.x,.z)"), &gt));
    assert!(!covers(
        &format!("jsonl.require_row(.x >= .z)\n{chain}"),
        &gt
    ));
    let missing = "jsonl.at_least(.x,.z)\njsonl.group_by(.k,indicator(.z > .y),.mean,1)";
    assert!(Program::compile_preserving_matches(missing, &gt, Numbers).is_err());
    assert!(!covers(
        "jsonl.require_row(.k == \"a\")\njsonl.above(.x,.y)",
        &gt
    ));
    assert!(covers(
        "jsonl.require_row(.k == \"a\",.x > .y)\njsonl.above(.x,.y)",
        &gt
    ));
    let share = "jsonl.group_by(.k,indicator(.x > .y),.mean,all)";
    Program::compile_after(share, &gt, Numbers)?;
    assert!(Program::compile_preserving_matches(share, &gt, Numbers).is_err());
    let from = Program::compile(&format!("jsonl.above(.x,40)\n{select}"))?;
    let t = Template::compile_preserving_matches(
        &format!("jsonl.at_least(.x,$n)\n{tail}"),
        &from,
        Numbers,
    )?;
    assert!(t.bind(&["n=40"]).is_err());
    t.bind(&["n=41"])?;
    let e = Program::compile_for(&share.replace("> .y", ">\n .y"), |name| {
        Some(if name == "x" {
            FieldType::Int
        } else {
            FieldType::Text
        })
    })
    .err()
    .unwrap();
    assert_eq!(
        e.downcast_ref::<FieldError>(),
        Some(&FieldError {
            name: "y".into(),
            line: 2,
            argument: 2,
            requested: FieldType::Int,
            declared: Some(FieldType::Text)
        })
    );
    for bad in [
        "jsonl.above(.x,.x)",
        "jsonl.above(.x,.y)\njsonl.at_least(.y,.x)",
        "jsonl.require_range(.x,0,.y)\njsonl.above(.x,.y)",
        "jsonl.require_row(.x > .y)\njsonl.require_range(.y,.x,20)",
        "jsonl.require_row(.x == .y,.y == \"abc\")",
        "jsonl.require_row(.y == \"abc\",.x == .y)",
        "jsonl.equals(.y,\"a\")\njsonl.above(.x,.y)",
        "jsonl.above(.x,.y)\njsonl.equals(.y,\"a\")",
        "jsonl.equals(.x,.y)\njsonl.above(.x,0)",
        "jsonl.require_unique(.y:text)\njsonl.above(.x,.y)",
    ] {
        assert!(
            Template::compile(&format!("{bad}\n{tail}")).is_err(),
            "{bad}"
        );
    }

    // All order types of three integers have a representative in 0..3.
    // Enumerate actual values independently of the compiler's proof.
    type Compare = fn(i32, i32) -> bool;
    let ops: [(&str, Compare); 3] = [
        ("above", |a, b| a > b),
        ("at_least", |a, b| a >= b),
        ("equals", |a, b| a == b),
    ];
    let mut accepted = 0;
    for (a, ab) in ops {
        for (b, bc) in ops {
            for (c, ca) in ops {
                let possible = (0..3)
                    .any(|x| (0..3).any(|y| (0..3).any(|z| ab(x, y) && bc(y, z) && ca(z, x))));
                let source =
                    format!("jsonl.{a}(.x,.y)\njsonl.{b}(.y,.z)\njsonl.{c}(.z,.x)\n{tail}");
                let compiled = Template::compile(&source);
                assert_eq!(compiled.is_ok(), possible, "{source}");
                if let Err(e) = compiled {
                    assert!(e.to_string().contains("row filter cannot match"), "{e}");
                } else {
                    accepted += 1;
                }
            }
        }
    }
    assert_eq!(accepted, 8);

    // A fixed budget and a separately bound threshold can prove a
    // comparison. Include ties and a value beyond both fixed operands.
    for (op, keep) in ops {
        let upstream = sender(op)?;
        for (filter, matches) in ops {
            let rule = format!(
                "jsonl.{filter}(.x,.z)\njsonl.equals(.z,$floor:int)\njsonl.equals(.y,1)\n{tail}"
            );
            let check = Template::compile_preserving_matches(&rule, &upstream, Numbers)?;
            for floor in [2, 1, 0] {
                let safe = (0..=3).all(|x| !matches(x, floor) || keep(x, 1));
                assert_eq!(
                    check.bind(&[&format!("floor={floor}")]).is_ok(),
                    safe,
                    "{op} {filter} {floor}"
                );
            }
        }
    }
    // A lower bound on the right is not a ceiling. Equality transfers both.
    let cap = "jsonl.above(.x,100)\njsonl.equals(.y,.z)\njsonl.equals(.z,100)";
    assert!(covers(cap, &gt));
    assert!(!covers(&cap.replace("equals(.y", "at_least(.y"), &gt));
    assert!(!covers(&cap.replace("equals(.z", "at_least(.z"), &gt));
    assert!(covers(
        &format!("jsonl.require_row(.x > 100,.y == 100)\n{cap}"),
        &gt
    ));
    assert!(!covers(
        &format!("jsonl.require_row(.x >= 100,.y == 100)\n{cap}"),
        &gt
    ));

    // A strict step costs a whole integer even when the path never
    // returns to its start. Check against actual triples, including ties.
    for (a, ab) in ops {
        for (b, bc) in ops {
            let rule = format!(
                "jsonl.require_range(.x,0,$cap)\njsonl.require_range(.z,1,3)\njsonl.{a}(.x,.y)\njsonl.{b}(.y,.z)\n{tail}"
            );
            let t = Template::compile(&rule)?;
            for cap in [3, 0, 1, 2] {
                let possible =
                    (0..=cap).any(|x| (0..=3).any(|y| (1..=3).any(|z| ab(x, y) && bc(y, z))));
                assert_eq!(
                    t.bind(&[&format!("cap={cap}")]).is_ok(),
                    possible,
                    "{rule}, cap={cap}"
                );
                assert_eq!(
                    Program::compile(&rule.replace("$cap", &cap.to_string())).is_ok(),
                    possible
                );
            }
        }
    }
    let edge = format!(
        "jsonl.at_least(.y,{})\njsonl.above(.x,.y)\n{tail}",
        i64::MAX
    );
    let message = Program::compile(&edge).err().unwrap().to_string();
    assert!(message.contains("9223372036854775808"), "{message}");
    Program::compile(&edge.replace("above", "at_least"))?;
    let pay = format!("jsonl.require_row(.k == \"a\", .paid > 100)\njsonl.require_range(.paid,0,.invoice)\njsonl.require_range(.invoice,0,100)\n{select}");
    let message = Template::compile(&pay).err().unwrap().to_string();
    assert!(
        message.contains("line 1, argument 2: jsonl.require_row #1"),
        "{message}"
    );
    assert!(message.contains(".invoice >= .paid"), "{message}");
    let two = "jsonl.require_row(.x == 0)\njsonl.require_range(.x,0,1)\njsonl.require_row(.x == 1)\njsonl.equals(.x,0)";
    let p = Program::compile(&format!("{two}\n{tail}"))?;
    let data = b"{\"k\":\"a\",\"x\":0}\n{\"k\":\"b\",\"x\":1}\n";
    assert_eq!(p.counts(&data[..])?.matched, 1);

    let ranges =
        "jsonl.require_range(.paid,0,.invoiced)\njsonl.require_range(.invoiced,0,.approved)";
    let rule = format!("{ranges}\njsonl.above(.paid,.approved)\njsonl.sum_by(.supplier,.paid,all)");
    let message = Program::compile(&rule).err().unwrap().to_string();
    assert!(message.contains("line 3, argument 1"));
    assert!(message.contains(".paid > .approved >= .invoiced >= .paid"));
    // The second requirement depends on a range declared later.
    let required = format!(
        "jsonl.require_row(.paid == 1)\njsonl.require_row(.k == \"a\",\n# overpayment\n .paid > .approved)\n{ranges}\n{select}"
    );
    let message = Template::compile(&required).err().unwrap().to_string();
    assert!(
        message.contains("line 4, argument 2: jsonl.require_row #2"),
        "{message}"
    );
    assert!(message.contains("jsonl.require_range"));

    // The equality is traversed right to left. Point at the actual
    // operand in the named form even across comments and line breaks.
    let reversed = "rows = jsonl.read(run)
low = jsonl.require_range(rows,.x,.y,10)
high = jsonl.require_range(low,.z,.w,10)
linked = jsonl.equals(high,.z,.y)
hits = jsonl.above(linked,
# compare the endpoints
 .w,.x)
groups = jsonl.count_by(hits,.k,1)
return report(run,groups)";
    let message = Program::compile(reversed).err().unwrap().to_string();
    assert!(message.contains("line 7, argument 2"), "{message}");
    assert!(message.contains(".w > .x >= .y == .z >= .w"), "{message}");

    // Neither the filter nor another requirement has to use the same row.
    let source = "jsonl.require_row(.x > .y)\njsonl.require_row(.y >= .z)\njsonl.equals(.z,.x)";
    let bytes = b"{\"k\":\"a\",\"x\":2,\"y\":1,\"z\":3}\n{\"k\":\"a\",\"x\":1,\"y\":3,\"z\":2}\n";
    let result = Program::compile(&format!("{source}\n{tail}"))?.run(&bytes[..])?;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result)?["matched"],
        0
    );
    Ok(())
}

#[test]
fn comparison_roles_and_exact_bounds() -> Result<()> {
    use serde_json::{json, Value};
    // Targets are kept in name order, while right operands can be
    // shared or have their own independent condition.
    let comparisons = "jsonl.above(.z,.floor)\njsonl.at_least(.a,.limit)\njsonl.equals(.m,.floor)";
    let group = "jsonl.count_by(.team,all)";
    let rule = format!("{comparisons}\njsonl.at_least(.floor,$min)\n{group}");
    let template = Template::compile(&rule)?;
    let row = br#"{"team":"build","z":4,"floor":2,"a":3,"limit":1,"m":2}"#.as_slice();
    assert_eq!(template.bind(&["min=2"])?.matched(row)?, 1);
    assert_eq!(template.bind(&["min=3"])?.matched(row)?, 0);
    for name in ["z", "a", "m"] {
        let duplicate = format!("{comparisons}\njsonl.above(.{name},0)\n{group}");
        let err = Program::compile(&duplicate).err().unwrap();
        assert_eq!(
            err.to_string(),
            format!("line 4: duplicate jsonl.above on .{name}")
        );
    }
    for name in ["limit", "floor"] {
        let mixed = format!("{comparisons}\njsonl.equals(.{name},\"open\")\n{group}");
        let err = Program::compile(&mixed).err().unwrap();
        assert!(err.to_string().contains("cannot be both text and integer"));
    }

    let conditions = r#"jsonl.read("quote_wide")
jsonl.require_row(.id == .expected, .n > 1)
jsonl.equals(.id,.expected)
jsonl.above(.n,$min)"#;
    let select = Template::compile(&format!("{conditions}\njsonl.select(.n:int)"))?;
    let report = Template::compile(&format!(
            "{conditions}\njsonl.group_by(.id:int,indicator(.n > $target),.mean,all)\njsonl.report(\"quote_wide\")"
        ))?;
    let data = br#"{"id":"9007199254740992","expected":"9007199254740993","n":9}
{"n":2,"expected":"9007199254740993","id":"9007199254740993"}
{"n":1,"id":"9007199254740993","expected":"9007199254740993"}"#
        .as_slice();
    let p = report.bind(&["min=1", "target=1"])?;
    let s = select.bind(&["min=1"])?;
    let spec = s.selection_spec().unwrap().conditions;
    assert_eq!(spec.above["n"], 1);
    assert_eq!(spec.compare_int[0].op, ColumnOp::Equals);
    assert_eq!(spec, p.match_conditions().unwrap());
    assert_eq!(s.run(data)?, b"{\"n\":2}\n");
    let output: Value = serde_json::from_slice(&p.run(data)?)?;
    assert_eq!(
        output["top"],
        json!([{"key":"9007199254740993","count":1,"sum":1}])
    );
    let second = report.bind(&["min=0", "target=2"])?;
    assert_eq!(second.matched(data)?, 2);
    assert_eq!(p.matched(data)?, 1);
    assert!(select.bind(&["min=9223372036854775807"]).is_err());
    let split = std::str::from_utf8(data)?.replace("\"n\":2", "\"n\":1");
    assert!(p
        .run(split.as_bytes())
        .unwrap_err()
        .to_string()
        .contains("require_row"));
    for invalid in [
        r#"{"n":0,"id":2}"#,
        r#"{"n":0,"id":2,"expected":2,"expected":3}"#,
        r#"{"n":0,"id":2,"expected":9007199254740993}"#,
        r#"{"n":0,"id":2,"expected":true}"#,
    ] {
        let raw = [data, b"\n", invalid.as_bytes()].concat();
        assert!(p.matched(raw.as_slice()).is_err());
        assert!(s.run(raw.as_slice()).is_err());
    }
    let raw = br#"{"k":"a","n":9223372036854775807,"cap":-9223372036854775808}"#.as_slice();
    let src = "jsonl.above(.n,.cap)\njsonl.group_by(.k,.n,.count,1,count_if(.n > 0))";
    let value: Value = serde_json::from_slice(&Program::compile(src)?.run(raw)?)?;
    assert_eq!(value["top"][0]["count"], 1);
    Ok(())
}

#[test]
fn compare_columns_before_selecting_or_grouping() -> Result<()> {
    use serde_json::{json, Value};
    let bounds = r#"jsonl.read("quote_wide")
jsonl.require_range(.when, .start, .end)
jsonl.require_range(.hits, $min, .calls)
jsonl.require_row(.agent == "build", .hits == 1)
jsonl.equals(.agent, "build")"#;
    let select = Template::compile(&format!("{bounds}\njsonl.select(.agent:text,.hits:int)"))?;
    let report = Template::compile(&format!(
        "{bounds}\njsonl.group_by(.agent,totals(.hits,.calls),.mean,1)"
    ))?;
    let (s, p) = (select.bind(&["min=0"])?, report.bind(&["min=0"])?);
    let conditions = p.match_conditions().unwrap();
    assert_eq!(s.selection_spec().unwrap().conditions, conditions);
    assert_eq!(
        conditions.require_ranges[1].bounds,
        IntegerBounds {
            min: InputBound::Integer(0),
            max: InputBound::Field {
                field: "calls".into()
            }
        }
    );
    let first = br#"{"agent":"build","start":0,"when":0,"end":1,"hits":1,"calls":1}"#.as_slice();
    let last = br#"{"calls":2,"end":"9007199254740993","hits":0,"agent":"lint","when":"9007199254740993","start":"9007199254740992"}"#.as_slice();
    let parts = || [first, last].map(InputPart::new);
    let v: Value = serde_json::from_slice(&p.run_parts(parts(), JsonIntegers::Numbers)?)?;
    assert_eq!(v["top"], json!([{"key":"build","sum":1,"count":1}]));
    assert_eq!(
        v["require_ranges"][0],
        json!({
            "field":"when","min":{"field":"start"},"max":{"field":"end"}
        })
    );
    assert_eq!(
        s.run_parts(parts(), JsonIntegers::Numbers)?,
        b"{\"agent\":\"build\",\"hits\":1}\n"
    );
    assert!(report.bind(&["min=1"])?.counts_parts(parts()).is_err());
    assert_eq!(p.counts_parts(parts())?.matched, 1);
    // The required row was already found. A rejected last record still
    // invalidates the complete result, in either JSON field order.
    let tail = std::str::from_utf8(last)?;
    for malformed in [
        tail.replace("\"hits\":0", "\"hits\":3"),
        tail.replace("\"hits\":0", "\"hits\":-1"),
        tail.replace(
            "\"start\":\"9007199254740992\"",
            "\"start\":\"9007199254740994\"",
        ),
        tail.replace(
            "\"end\":\"9007199254740993\"",
            "\"end\":\"9007199254740992\"",
        ),
        tail.replace("\"start\":", "\"absent\":"),
        tail.replace("\"end\":", "\"end\":2,\"end\":"),
        tail.replace("\"9007199254740992\"", "9007199254740992"),
    ] {
        let input = || [first, malformed.as_bytes()].map(InputPart::new);
        for err in [
            s.run_parts(input(), JsonIntegers::Numbers).unwrap_err(),
            p.run_parts(input(), JsonIntegers::Numbers).unwrap_err(),
            p.counts_parts(input()).unwrap_err(),
        ] {
            let msg = format!("{err:#}");
            assert!(
                msg.contains("row 2") && !msg.contains("9007199254"),
                "{msg}"
            );
        }
    }
    Ok(())
}

#[test]
fn check_column_bounds_across_scripts() -> Result<()> {
    use JsonIntegers::Numbers;
    let tail = "jsonl.equals(.agent,\"build\")\njsonl.count_by(.agent,1)";
    let check = |a: &str, b: &str| format!("jsonl.require_range(.hits,{a},{b})\n{tail}");
    for bad in [
        check(".hits", "5"),
        check("0", ".hits"),
        check(".agent", "5"),
        check("0", ".agent"),
        check("0", ".n: int"),
        format!("jsonl.require_unique(.n:text)\n{}", check(".n", "3")),
        "jsonl.sum_by(.agent,.hits,1)\njsonl.require_range(.sum,0,.calls)".to_string(),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let err = Program::compile_for(&check("0", "\n.calls"), |f| match f {
        "calls" => Some(FieldType::Text),
        _ => Some(FieldType::Int),
    })
    .err()
    .unwrap();
    assert_eq!(
        err.downcast_ref::<FieldError>(),
        Some(&FieldError {
            line: 2,
            argument: 3,
            name: "calls".to_string(),
            requested: FieldType::Int,
            declared: Some(FieldType::Text)
        })
    );
    let send = |guard: &str| {
        Program::compile(&format!(
            "{guard}\njsonl.equals(.agent,\"build\")\njsonl.select(.agent:text,.hits:int,.calls:int,.all:int)"
        ))
    };
    let from = send("jsonl.require_range(.hits,1,.calls)")?;
    let t = Template::compile_preserving_matches(&check("$min", ".calls"), &from, Numbers)?;
    t.bind(&["min=0"])?;
    assert!(t.bind(&["min=2"]).is_err());
    assert!(t.bind(&["min=.calls"]).is_err());
    for (a, b) in [("0", ".all"), (".calls", "9"), ("0", "9")] {
        assert!(Program::compile_preserving_matches(&check(a, b), &from, Numbers).is_err());
    }
    let fixed = send("jsonl.require_range(.hits,1,9)")?;
    assert!(Program::compile_preserving_matches(&check("0", ".calls"), &fixed, Numbers).is_err());
    // The cap need not cross the boundary. Recheck its bound on every bind.
    let select = "jsonl.above(.used,.cap)\njsonl.select(.vendor:text,.used:int)";
    let rule = Template::compile(&format!("jsonl.require_range(.cap,0,$max)\n{select}"))?;
    let review = "jsonl.above(.used,100)\njsonl.sum_by(.vendor,.used,1)";
    let sender = rule.bind(&["max=100"])?;
    Program::compile_preserving_matches(review, &sender, Numbers)?;
    let wider = rule.bind(&["max=101"])?;
    assert!(Program::compile_preserving_matches(review, &wider, Numbers).is_err());
    let need = format!("jsonl.require_row(.used >= 100)\n{review}");
    let err = Program::compile_preserving_matches(&need, &sender, Numbers)
        .err()
        .unwrap();
    assert!(err.to_string().contains("require_row #1"));
    Program::compile_preserving_matches(&need.replace(">=", ">"), &sender, Numbers)?;
    let one = Program::compile(&format!("jsonl.require_row(.cap == 100)\n{select}"))?;
    assert!(Program::compile_preserving_matches(review, &one, Numbers).is_err());

    // A checked column endpoint links two comparisons on the same row.
    let timed = Program::compile(
        "jsonl.require_range(.warning,.budget,1000)
jsonl.above(.duration,.budget)
jsonl.select(.team:text,.duration:int,.warning:int)",
    )?;
    let late = "jsonl.above(.duration,.warning)\njsonl.count_by(.team,all)";
    Program::compile_preserving_matches(late, &timed, Numbers)?;
    assert!(Program::compile_preserving_matches(
        &late.replace("above", "at_least"),
        &timed,
        Numbers
    )
    .is_err());

    let missing = Program::compile("jsonl.select(.agent:text,.hits:int)")?;
    assert!(Program::compile_after(&check("0", ".calls"), &missing, Numbers).is_err());
    Ok(())
}

#[test]
fn absolute_cutoff_precedes_relative_order_and_ties() -> Result<()> {
    use serde_json::{json, Value};
    let source = "jsonl.group_by(.ext,.bytes,growth_rate(.sum),reject_split_ties(1))
jsonl.above(.excess,$bytes)
jsonl.at_least(.count,per_group(.low))
jsonl.above(.sum,per_group(.old))
jsonl.above(.growth_rate,ratio($increase,$scale))";
    let t = ReportTemplate::compile(source)?;
    let bind = |bytes| t.bind(&[bytes, "increase=1", "scale=5"], JsonIntegers::Numbers);
    let (p, _, digest) = bind("bytes=2048")?;
    let spec = p.report_spec().unwrap();
    assert_eq!(
        spec.min_excess,
        Some(GroupBound::Above(MeanBound::Integer(2048)))
    );
    assert_eq!(spec.min_growth_rate.unwrap().value().parts(), (1, 5));
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    // svg grows fastest. css ties js at 2/3 but misses the absolute cutoff.
    let a = br#"{"ext":"svg","bytes":1000,"old":380,"low":1}
{"ext":"js","bytes":8192,"old":6144,"low":2}
{"ext":"css","bytes":5120,"old":3072,"low":1}"#;
    let b = br#"{"ext":"js","bytes":2048,"old":6144,"low":2}
{"ext":"map","bytes":18000,"old":15000,"low":1}"#;
    let parts = [a.as_slice(), b.as_slice()];
    let out = p.run_parts(parts.map(InputPart::new), JsonIntegers::Numbers)?;
    let r: Value = serde_json::from_slice(&out)?;
    assert_eq!(
        (r["groups"].as_u64(), r["matched"].as_u64()),
        (Some(1), Some(5))
    );
    assert_eq!(r["min_excess"], json!({"above":2048}));
    assert_eq!(
        r["top"],
        json!([{"key":"js","sum":10240,"count":2,"thresholds":{"count":2,"sum":6144}}])
    );
    let (split, _, changed) = bind("bytes=2047")?;
    assert_ne!(changed, digest);
    let err = split
        .run_parts(parts.map(InputPart::new), JsonIntegers::Numbers)
        .unwrap_err();
    assert!(err.downcast_ref::<SplitTie>().unwrap().by_growth_rate);
    let (none, _, _) = bind("bytes=4096")?;
    assert_eq!(none.counts_parts(parts.map(InputPart::new))?.groups, 0);
    assert!(bind("bytes=-1").is_err());
    assert!(bind("bytes=9223372036854775808").is_err());
    let bad = br#"{"ext":"tiny","bytes":1,"old":0,"low":2}"#;
    assert!(p
        .counts(bad.as_slice())
        .unwrap_err()
        .to_string()
        .contains("positive"));
    Ok(())
}

#[test]
fn exact_excess_of_shares_and_means() -> Result<()> {
    use serde_json::Value;
    let script = "jsonl.group_by(.stage,indicator(.slow == 1),excess(.mean),1)
jsonl.above(.mean,per_group(ratio(.hits,.n)))
jsonl.above(.excess,ratio($points,$scale))";
    let data = (0..20)
        .map(|i| {
            format!(
                "{{\"stage\":\"verify\",\"slow\":{},\"hits\":10,\"n\":20}}\n",
                u8::from(i < 11)
            )
        })
        .collect::<String>();
    let t = Template::compile(script)?;
    let args = ["points=5", "scale=100"];
    let strict = t.bind(&args)?;
    assert_eq!(strict.counts(data.as_bytes())?.groups, 0);
    let inclusive =
        Template::compile(&script.replace("above(.excess", "at_least(.excess"))?.bind(&args)?;
    assert_eq!(inclusive.counts(data.as_bytes())?.groups, 1);
    let lower = t.bind(&["points=4", "scale=100"])?;
    assert_eq!(lower.counts(data.as_bytes())?.groups, 1);
    for bad in [
        ["points=-1", "scale=100"],
        ["points=1", "scale=0"],
        ["points=1", "scale=4294967296"],
        ["points=1", "scale=1"],
        ["points=101", "scale=100"],
    ] {
        assert!(t.bind(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(strict.counts(data.as_bytes())?.groups, 0);

    // A difference of 1/6 exceeds 1/10, even though the two means
    // appear equal at this magnitude in binary64.
    let rule = "jsonl.group_by(.k,totals(.s,.n),excess(.mean),all)
jsonl.at_least(.mean,per_group(ratio(.b,.d)))
jsonl.above(.excess,ratio(1,10))";
    let p = Program::compile(rule)?;
    let rows = br#"{"k":"equal","s":3,"n":5,"b":1,"d":2}
{"k":"above","s":8106479329266893,"n":3,"b":5404319552844595,"d":2}
{"k":"negative","s":0,"n":3,"b":-1,"d":6}"#;
    let out: Value = serde_json::from_slice(&p.run(rows.as_slice())?)?;
    assert_eq!(out["groups"], 2);
    assert_eq!(
        (out["top"][0]["key"].as_str(), out["top"][1]["key"].as_str()),
        (Some("above"), Some("negative"))
    );
    let wide = Program::compile(
        "jsonl.group_by(.k,.s,excess(.sum),1)
jsonl.above(.sum,per_group(.b))
jsonl.above(.excess,9223372036854775807)",
    )?;
    let rows = br#"{"k":"refund","s":9223372036854775807,"b":-9223372036854775808}"#;
    let out: Value = serde_json::from_slice(&wide.run(rows.as_slice())?)?;
    assert_eq!(out["min_excess"]["above"], i64::MAX.to_string());
    assert_eq!(out["top"][0]["key"], "refund");
    Ok(())
}

#[test]
fn validate_excess_in_the_ranked_measure() -> Result<()> {
    let source = "jsonl.group_by(.k,.v,excess(.sum),1)
jsonl.above(.sum,per_group(.base))
jsonl.above(.excess,1)";
    for bad in [
            source.replace("excess(.sum)",".sum"),
            source.replace("excess(.sum)","separate"),
            source.replace(".excess,1",".excess,ratio(1,2)"),
            source.replace(".excess,1",".excess,-1"),
            source.replace(".excess,1",".excess,per_group(.other)"),
            format!("{source}\njsonl.at_least(.excess,2)"),
            source.replace("jsonl.above(.sum,per_group(.base))","jsonl.require_range(.sum,0,4)"),
            source.replace(".v,excess(.sum)","indicator(.v > 0),excess(.mean)").replace("(.sum,","(.mean,").replace(".excess,1",".excess,5"),
            "jsonl.group_by(.k,.v,excess(.count),1)\njsonl.above(.excess,1)\njsonl.require_range(.sum,0,2)\njsonl.above(.count,per_group(.base))".to_owned(),
        ] {
            assert!(Template::compile(&bad).is_err(),"{bad}");
        }
    let pairs = "jsonl.require_pairs(.id:int)
jsonl.equals(.p,2)
jsonl.group_by(.k,.v,excess(.count),1)
jsonl.at_least(.count,same_metric(.p == 1))
jsonl.at_least(.excess,$n)";
    let t = Template::compile(pairs)?;
    assert!(t.bind(&["n=1"]).is_err());
    t.bind(&["n=0"])?;
    let rate = pairs
        .replace("excess(.count)", "growth_rate(.count)")
        .replace(".excess,$n", ".growth_rate,ratio($n,100)");
    let r = Template::compile(&rate)?;
    r.bind(&["n=0"])?;
    assert!(r.bind(&["n=1"]).is_err());
    let impossible = rate.replace(
        "at_least(.growth_rate,ratio($n",
        "above(.growth_rate,ratio(0",
    );
    assert!(Template::compile(&impossible).is_err());
    let share = "jsonl.group_by(.k,indicator(.v > 0),growth_rate(.mean),1)
jsonl.above(.mean,per_group(.base))
jsonl.at_least(.excess,ratio(1,1))";
    assert!(Template::compile(share).is_err());
    assert!(Template::compile(&share.replace("growth_rate", "excess")).is_ok());
    let conditional = Template::compile(&pairs.replace("count),1)", "count),1,count_if(.v > 2))"))?
        .bind(&["n=1"])?;
    let data = br#"{"id":1,"k":"a","p":1,"v":1}
{"id":1,"k":"a","p":2,"v":3}"#;
    assert_eq!(conditional.counts(data.as_slice())?.groups, 1);
    Ok(())
}

#[test]
fn growth_rate_compares_before_ranking_and_pins_the_cutoff() -> Result<()> {
    use serde_json::{json, Value};
    let code = "jsonl.group_by(.ext,.bytes,growth_rate(.sum),1)
jsonl.above(.sum,per_group(.old))
jsonl.above(.growth_rate,ratio($increase,$scale))";
    let t = ReportTemplate::compile(code)?;
    let (p, _, digest) = t.bind(&["increase=1", "scale=2"], JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    let Metric::CountAndSum { rank_by, .. } = spec.metric else {
        panic!()
    };
    assert_eq!(rank_by, GroupOrder::GrowthRate(GroupField::Sum));
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    let Some(GroupBound::Above(cutoff)) = spec.min_growth_rate else {
        panic!()
    };
    assert_eq!(cutoff.parts(), (1, 2));
    // Both integers survive a binary64 round trip. Division rounds
    // this growth down to 50%, exactly equal to the cutoff.
    let data = br#"{"ext":"map","bytes":9000000000000000,"old":6000000000000000}
{"ext":"js","bytes":8106479329266893,"old":5404319552844595}"#
        .as_slice();
    let r: Value = serde_json::from_slice(&p.run(data)?)?;
    assert_eq!(r["groups"], 1);
    assert_eq!(r["top"][0]["key"], "js");
    assert_eq!(r["rank_by"], json!({"growth_rate":"sum"}));
    assert_eq!(
        r["min_growth_rate"],
        json!({"above":{"numerator":1,"denominator":2}})
    );
    let (other, _, changed) = t.bind(&["increase=2", "scale=3"], JsonIntegers::Numbers)?;
    assert_ne!(changed, digest);
    assert_eq!(other.counts(data)?.groups, 0);
    let inclusive = code.replace("above(.growth_rate", "at_least(.growth_rate");
    let equal = Template::compile(&inclusive)?.bind(&["increase=1", "scale=2"])?;
    assert_eq!(equal.counts(data)?.groups, 2);
    for bad in [
        ["increase=-1", "scale=2"],
        ["increase=1", "scale=0"],
        ["increase=1", "scale=4294967296"],
    ] {
        assert!(t.bind(&bad, JsonIntegers::Numbers).is_err());
    }
    assert_eq!(p.counts(data)?.groups, 1);
    for bad in [
            code.replace("growth_rate(.sum)", "excess(.sum)"),
            code.replace("growth_rate(.sum)", "growth_rate(.count)"),
            code.replace("ratio($increase,$scale)", "50"),
            code.replace("ratio($increase,$scale)", "ratio(-1,2)"),
            format!("{code}\njsonl.at_least(.growth_rate, ratio(1,2))"),
            "jsonl.group_by(.k,.v,growth_rate(.mean),1,count_if(.v > 0))\njsonl.above(.mean,per_group(.old))".to_owned(),
        ] {
            assert!(Template::compile(&bad).is_err(), "{bad}");
        }
    Ok(())
}

#[test]
fn growth_rate_preserves_extreme_fractions_and_true_ties() -> Result<()> {
    use serde_json::{json, Value};
    let code = "jsonl.group_by(.k,totals(.v,.n),growth_rate(.mean),reject_split_ties(1))
jsonl.above(.mean,per_group(ratio(.b,.m)))";
    let p = Program::compile(code)?;
    // (2b+1)/b grows by 1+1/b. The unreduced fractions need
    // products wider than 128 bits, even when the exact rates tie.
    let q = 1i64 << 61;
    let row =
        |k, b, extra| json!({"k":k,"v":2i64*b+extra,"b":b,"n":u32::MAX,"m":u32::MAX}).to_string();
    let a = row("a", q + 1, 1);
    let z = row("z", q, 1);
    let parts = [InputPart::new(a.as_bytes()), InputPart::new(z.as_bytes())];
    let result: Value = serde_json::from_slice(&p.run_parts(parts, JsonIntegers::Numbers)?)?;
    assert_eq!(
        result["top"][0],
        json!({"key":"z","sum":(2*q+1).to_string(),"count":u32::MAX,
            "thresholds":{"mean":{"numerator":q.to_string(),"denominator":u32::MAX}}})
    );
    let tie = format!("{}\n{}", row("z", q, 0), row("a", q + 1, 0));
    let err = p.counts(tie.as_bytes()).unwrap_err();
    let split = err.downcast_ref::<SplitTie>().unwrap();
    assert!(split.by_growth_rate && !split.by_excess);
    assert_eq!(
        err.to_string(),
        "reject_split_ties(1): limit splits a tie on growth_rate(.mean)"
    );
    let peers = Program::compile(&code.replace("reject_split_ties", "with_ties"))?;
    let r: Value = serde_json::from_slice(&peers.run(tie.as_bytes())?)?;
    assert_eq!(r["top"].as_array().unwrap().len(), 2);
    assert_eq!(r["top"][0]["key"], "a");
    Ok(())
}

#[test]
fn growth_rate_validates_all_reference_values() -> Result<()> {
    let code = "jsonl.group_by(.k,.v,growth_rate(.sum),1)
jsonl.at_least(.count,per_group(.floor))
jsonl.above(.sum,per_group(.base))";
    let p = Program::compile(code)?;
    let previous = Program::compile("jsonl.sum_by(.k,.base,all)\njsonl.report(\"quote_wide\")")?;
    let t = Template::compile(&code.replace("(.base)", "($before)"))?;
    for b in [0, -1, 1] {
        let data = format!(
            r#"{{"k":"x","v":3,"base":1,"floor":0}}
{{"k":"hidden","v":1,"base":{b},"floor":9}}"#
        );
        let raw = data.as_bytes();
        let arg = format!("before={}", String::from_utf8(previous.run(raw)?)?);
        if b > 0 {
            assert_eq!(p.counts(raw)?.groups, 1);
            assert_eq!(t.bind(&[&arg])?.counts(raw)?.groups, 1);
        } else {
            let err = p.counts(raw).unwrap_err();
            assert!(err.to_string().contains("positive per_group reference"));
            assert!(t.bind(&[&arg]).is_err());
        }
    }
    Ok(())
}

#[test]
fn overall_before_change_cutoffs() -> Result<()> {
    use serde_json::{json, Value};
    let rule = r#"jsonl.group_by(.k,.n,changes(.sum,per_group(.old),"overall"),1)
jsonl.at_most(.sum,12)"#;
    let rows = br#"{"k":"a","n":10,"old":0}
{"k":"b","n":-9,"old":0}
{"k":"c","n":-9,"old":0}
{"k":"flat","n":2,"old":2}
{"k":"excluded","n":13,"old":-100}"#;
    let p = Program::compile(rule)?;
    let r: Value = serde_json::from_slice(&p.run(rows.as_slice())?)?;
    assert_eq!(r["groups"], 3);
    assert_eq!(p.counts(rows.as_slice())?.groups, 3);
    assert_eq!(r["top"]["increases"][0]["delta"], 10);
    assert_eq!(r["top"]["decreases"][0]["delta"], -9);
    // Adding the two visible deltas alone gives the wrong sign.
    assert_eq!(
        r["overall"],
        json!({"groups":4,"current":-6,"reference":2,
            "delta":-8,"increases":10,"decreases":-18})
    );
    for limit in ["all", "with_ties(1)"] {
        let program = Program::compile(&rule.replace(",1)", &format!(",{limit})")))?;
        let all: Value = serde_json::from_slice(&program.run(rows.as_slice())?)?;
        assert_eq!(all["overall"], r["overall"]);
        assert_eq!(all["top"]["decreases"].as_array().unwrap().len(), 2);
    }
    let strict = Program::compile(&rule.replace(",1)", ",reject_split_ties(1))"))?;
    assert!(strict.run(rows.as_slice()).unwrap_err().is::<SplitTie>());
    let excluded = br#"{"k":"a","n":13,"old":2}"#;
    let zero: Value = serde_json::from_slice(&p.run(excluded.as_slice())?)?;
    assert!(p.run(&b""[..]).is_err());
    assert_eq!(
        zero["overall"],
        json!({"groups":0,"current":0,"reference":0,
            "delta":0,"increases":0,"decreases":0})
    );
    let wide = br#"{"k":"a","n":9223372036854775807,"old":-9223372036854775808}
{"k":"b","n":9223372036854775807,"old":-9223372036854775808}"#;
    let p = Program::compile(rule.lines().next().unwrap())?;
    let r: Value = serde_json::from_slice(&p.run(wide.as_slice())?)?;
    assert_eq!(
        r["overall"],
        json!({"groups":2,"current":"18446744073709551614",
            "reference":"-18446744073709551616","delta":"36893488147419103230",
            "increases":"36893488147419103230","decreases":0})
    );
    Ok(())
}

#[test]
fn overall_mean_pools_the_same_keys() -> Result<()> {
    use serde_json::{json, Value};
    let prior = br#"{"k":"fast","n":10}
{"k":"fast","n":10}
{"k":"slow","n":100}"#;
    let now = br#"{"k":"fast","n":10}
{"k":"slow","n":100}
{"k":"slow","n":100}"#;
    let baseline =
        Program::compile("jsonl.group_by(.k,.n,.mean,all)\njsonl.report(\"quote_wide\")")?;
    let arg = format!(
        "ref={}",
        String::from_utf8(baseline.run(prior.as_slice())?)?
    );
    let rule = r#"jsonl.group_by(.k,.n,changes(.mean,same_metric($ref),"overall"),1)"#;
    for source in [rule.to_owned(), rule.replace("same_metric", "per_group")] {
        let p = Template::compile(&source)?.bind(&[&arg])?;
        let r: Value = serde_json::from_slice(&p.run(now.as_slice())?)?;
        assert_eq!(r["groups"], 0);
        assert_eq!(
            r["overall"],
            json!({"groups":2,"current":{"numerator":210,"denominator":3},
                "reference":{"numerator":120,"denominator":3},"delta":{"numerator":270,"denominator":9}})
        );
    }
    let share = format!("{rule}\njsonl.at_least(share(.count),ratio(1,2))");
    let p = Template::compile(&share)?.bind(&[&arg])?;
    let r: Value = serde_json::from_slice(&p.run(now.as_slice())?)?;
    assert_eq!(
        r["overall"],
        json!({"groups":1,"current":{"numerator":200,"denominator":2},
            "reference":{"numerator":100,"denominator":1},"delta":{"numerator":0,"denominator":2}})
    );
    let empty = Template::compile(&format!("{rule}\njsonl.at_least(.count,3)"))?.bind(&[&arg])?;
    assert!(empty
        .run(now.as_slice())
        .unwrap_err()
        .to_string()
        .contains("overall mean"));
    assert!(empty.counts(now.as_slice()).is_err());
    Ok(())
}

#[test]
fn overall_contract_checked_before_reading() -> Result<()> {
    use serde_json::{json, Value};
    let rule = r#"jsonl.equals(.p,"now")
jsonl.group_by(.k,.n,changes(.count,
  same_metric(.p == "old), left"),
  "overall"),1)"#;
    let bind = |s| ReportTemplate::compile(s)?.bind(&[], JsonIntegers::Numbers);
    let (new, _, key) = bind(rule)?;
    assert!(matches!(
        new.report_spec().unwrap().metric,
        Metric::CountAndSum {
            rank_by: GroupOrder::ChangesWithOverall(GroupField::Count),
            ..
        }
    ));
    let (old, _, old_key) = bind(&rule.replace(",\n  \"overall\"", ""))?;
    assert_ne!(old_key, key);
    let a = br#"{"k":"a","n":1,"p":"old), left"}"#;
    let b = br#"{"k":"a","n":1,"p":"now"}
{"k":"a","n":1,"p":"now"}"#;
    let parts = [a.as_slice(), b.as_slice()].map(InputPart::new);
    let r: Value = serde_json::from_slice(&new.run_parts(parts, JsonIntegers::Numbers)?)?;
    assert_eq!(
        r["overall"],
        json!({"groups":1,"current":2,"reference":1,
            "delta":1,"increases":1,"decreases":0})
    );
    let parts = [a.as_slice(), b.as_slice()].map(InputPart::new);
    let legacy: Value = serde_json::from_slice(&old.run_parts(parts, JsonIntegers::Numbers)?)?;
    assert_eq!(r["top"], legacy["top"]);
    assert!(legacy.get("overall").is_none());
    for bad in [
        rule.replace("\"overall\"", "\"overall\",\"overall\""),
        rule.replace("\"overall\"", "overall"),
        format!("{rule}\nawait llm.analyze(\"positions\")"),
        format!("{rule}\njsonl.require_range(top(.count),0,5)"),
        format!("{rule}\njsonl.require_range(selected(.sum),0,5)"),
    ] {
        assert!(plan::compile(&bad).is_err(), "{bad}");
    }
    for source in [".budget", "ratio(.old,.n)", "ratio(.old,100)"] {
        let bad =
            format!(r#"jsonl.group_by(.k,.n,changes(.mean,per_group({source}),"overall"),1)"#);
        assert!(plan::compile(&bad)
            .unwrap_err()
            .to_string()
            .contains("observation counts"));
    }
    Ok(())
}

#[test]
fn changes_over_union_account_for_entries_and_exits() -> Result<()> {
    use serde_json::{json, Value};
    let rule = r#"jsonl.at_least(.ms,100)
jsonl.equals(.period,"now")
jsonl.group_by(.name,.ms,changes(.sum,same_metric(.period == "old"),"union"),1)"#;
    let p = Program::compile(rule)?;
    assert!(matches!(
        p.report_spec().unwrap().metric,
        Metric::CountAndSum {
            rank_by: GroupOrder::ChangesOverUnion(GroupField::Sum),
            ..
        }
    ));
    let before = br#"{"period":"old","name":"a","ms":181}
{"period":"old","name":"b","ms":113}
{"period":"old","name":"c","ms":99}
{"period":"old","name":"d","ms":100}"#;
    let after = br#"{"period":"now","name":"a","ms":150}
{"period":"now","name":"b","ms":99}
{"period":"now","name":"c","ms":429}
{"period":"now","name":"d","ms":90}"#;
    let run = |program: &Program| {
        let parts = [after.as_slice(), before.as_slice()].map(InputPart::new);
        program.run_parts(parts, JsonIntegers::Numbers)
    };
    let r: Value = serde_json::from_slice(&run(&p)?)?;
    let reversed = [before.as_slice(), after.as_slice()].map(InputPart::new);
    let reversed = p.run_parts(reversed, JsonIntegers::Numbers)?;
    assert_eq!(r, serde_json::from_slice::<Value>(&reversed)?);
    assert_eq!(r["rows"], 8);
    assert_eq!(r["matched"], 2);
    assert_eq!(r["prior_matched"], 3);
    assert_eq!(r["groups"], 4);
    assert_eq!(r["change_counts"], json!({"increases":1, "decreases":3}));
    assert_eq!(
        r["overall"],
        json!({"groups":4, "current":579, "reference":394,
            "delta":185, "increases":429, "decreases":-244,
            "by_presence":{"both":{"groups":1,"delta":-31},
                "current_only":{"groups":1,"delta":429},
                "prior_only":{"groups":2,"delta":-213}}})
    );
    assert_eq!(
        r["top"],
        json!({
            "increases":[{"key":"c","count":1,"sum":429,"thresholds":{"sum":0},"delta":429,"presence":"current_only"}],
            "decreases":[{"key":"b","count":0,"sum":0,"thresholds":{"sum":113},"delta":-113,"presence":"prior_only"}]
        })
    );
    for strict in [
        rule.replace("\"union\"", "\"overall\""),
        rule.replace(",\"union\"", ""),
    ] {
        assert!(
            format!("{:#}", run(&Program::compile(&strict)?).unwrap_err())
                .contains("identical current and prior")
        );
    }
    for data in [before.as_slice(), after.as_slice()] {
        assert!(p.counts(data).is_err());
    }
    let paired = Program::compile(&format!("jsonl.require_pairs(.name:text)\n{rule}"))?;
    assert!(run(&paired).is_err());
    for bad in [
        rule.replace(".sum,", ".mean,"),
        rule.replace("same_metric(.period == \"old\")", "per_group(.budget)"),
        rule.replace("same_metric(.period == \"old\")", "same_metric($ref)"),
        rule.replace("\"union\"", "\"union\",\"overall\""),
        format!("{rule}\njsonl.at_least(.count,1)"),
        format!("{rule}\nawait llm.analyze(\"positions\")"),
    ] {
        assert!(ReportTemplate::compile(&bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn union_presence_is_independent_of_the_score() -> Result<()> {
    use serde_json::{json, Value};
    let source = r#"jsonl.equals(.p,2)
jsonl.group_by(.k,.n,changes(.count,same_metric(.p == 1),"union"),all,count_if(.n > 0))"#;
    let rows = br#"{"p":1,"k":"a","n":0}
{"p":2,"k":"a","n":1}
{"p":2,"k":"b","n":0}
{"p":1,"k":"c","n":-9223372036854775808}
{"p":1,"k":"d","n":2}
{"p":2,"k":"d","n":2}"#;
    let run = |s: &str| -> Result<Value> {
        Ok(serde_json::from_slice(
            &Program::compile(s)?.run(rows.as_slice())?,
        )?)
    };
    let r = run(source)?;
    assert_eq!(r["top"]["increases"][0]["presence"], "both");
    assert_eq!(
        r["overall"]["by_presence"],
        json!({"both":{"groups":2,"delta":1},
            "prior_only":{"groups":1,"delta":0}, "current_only":{"groups":1,"delta":0}})
    );
    let sums = source.replace(".count,", ".sum,");
    let r = run(&sums)?;
    assert_eq!(r["overall"]["delta"], "9223372036854775809");
    assert_eq!(
        r["overall"]["by_presence"]["prior_only"]["delta"],
        "9223372036854775808"
    );
    assert_eq!(r["top"]["increases"][0]["presence"], "prior_only");
    assert_eq!(r["top"]["increases"][0]["delta"], "9223372036854775808");
    let tie = sums.replace("all,", "reject_split_ties(1),");
    let rows = br#"{"p":1,"k":"a","n":-1}
{"p":2,"k":"b","n":1}"#;
    assert!(Program::compile(&tie)?
        .run(rows.as_slice())
        .unwrap_err()
        .is::<SplitTie>());
    Ok(())
}

#[test]
fn changes_preserve_paired_periods_and_wide_deltas() -> Result<()> {
    use serde_json::{json, Value};
    let source = r#"jsonl.require_pairs(.seq:int)
jsonl.equals(.cycle,$now:int)
jsonl.group_by(.tool,.v,changes(.sum, same_metric(.cycle == $old:int)),1)
jsonl.at_least(.count,per_group(.min))"#;
    let template = ReportTemplate::compile(source)?;
    let args = ["now=9007199254740993", "old=9007199254740992"];
    let (p, _, digest) = template.bind(&args, JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    assert!(matches!(
        spec.metric,
        Metric::CountAndSum {
            rank_by: GroupOrder::Changes(GroupField::Sum),
            ..
        }
    ));
    assert_eq!(
        spec.per_group[0].bound,
        ReferenceBound::Different("cycle".into())
    );
    assert_eq!(
        spec.per_group[0].prior.as_deref(),
        Some(&PriorValue::Int(9007199254740992))
    );
    assert_ne!(
        digest,
        template.bind(&[args[0], "old=1"], JsonIntegers::Numbers)?.2
    );
    assert!(template
        .bind(&[args[0], "old=9007199254740993"], JsonIntegers::Numbers)
        .is_err());
    let rows = |cycle: i64, values: [i64; 5]| {
        values
            .into_iter()
            .enumerate()
            .map(|(seq, v)| {
                let tool = ["up", "down", "equal", "other", "filtered"][seq];
                format!(
                    "{}\n",
                    json!({"seq":seq,"cycle":cycle,"tool":tool,"v":v,"min":if seq==4 {2} else {1}})
                )
            })
            .collect::<String>()
    };
    let old = rows(9007199254740992, [i64::MIN, i64::MAX, 1, 100, 0]);
    let now = rows(9007199254740993, [i64::MAX, i64::MIN, 1, 101, 3]);
    let run = |a: &str, b: &str| {
        p.run_parts(
            [a.as_bytes(), b.as_bytes()].map(InputPart::new),
            JsonIntegers::Numbers,
        )
    };
    let raw = run(&old, &now)?;
    assert_eq!(raw, run(&now, &old)?);
    let result: Value = serde_json::from_slice(&raw)?;
    assert_eq!(result["groups"], 3);
    assert_eq!(result["prior_matched"], 5);
    assert_eq!(result["matched"], 5);
    let up = &result["top"]["increases"][0];
    assert_eq!(up["delta"], "18446744073709551615");
    assert_eq!(up["sum"], i64::MAX.to_string());
    assert_eq!(up["thresholds"]["sum"], i64::MIN.to_string());
    assert_eq!(
        result["top"]["decreases"][0]["delta"],
        "-18446744073709551615"
    );
    assert!(run(&old, &now.replace("filtered", "moved")).is_err());
    assert!(run(&old, &now.replace("\"seq\":3", "\"seq\":1")).is_err());
    Ok(())
}

#[test]
fn changes_apply_each_cutoff_to_exact_scores() -> Result<()> {
    use serde_json::{json, Value};
    let template =
        Template::compile("jsonl.group_by(.k,.n,changes(.sum,per_group(.prior)),with_ties($k))")?;
    let up = "{\"k\":\"z\",\"n\":100,\"prior\":95}\n{\"k\":\"a\",\"n\":-2,\"prior\":-7}\n";
    let down = "{\"k\":\"y\",\"n\":1,\"prior\":2}\n{\"k\":\"b\",\"n\":-2,\"prior\":-1}\n";
    let neutral = "{\"k\":\"flat\",\"n\":4,\"prior\":4}\n";
    let data = format!("{up}{down}{neutral}");
    let p = template.bind(&["k=1"])?;
    let r: Value = serde_json::from_slice(&p.run(data.as_bytes())?)?;
    assert_eq!(r["groups"], 4);
    for (dir, keys, delta) in [("increases", ["a", "z"], 5), ("decreases", ["b", "y"], -1)] {
        let items = r["top"][dir].as_array().unwrap();
        assert_eq!(items.len(), 2);
        for (item, key) in items.iter().zip(keys) {
            assert_eq!(item["key"], key);
            assert_eq!(item["delta"], delta);
        }
    }
    let strict = Program::compile(
        "jsonl.group_by(.k,.n,changes(.sum,per_group(.prior)),reject_split_ties(1))",
    )?;
    for (input, upward) in [(up, true), (down, false)] {
        let err = strict.run(input.as_bytes()).unwrap_err();
        let split = err.downcast_ref::<SplitTie>().unwrap();
        assert_eq!((split.by_excess, split.by_headroom), (upward, !upward));
        assert!(strict.counts(input.as_bytes()).is_err());
    }
    let unchanged: Value = serde_json::from_slice(&strict.run(neutral.as_bytes())?)?;
    assert_eq!(unchanged["top"], json!({"increases":[],"decreases":[]}));
    assert_eq!(
        unchanged["change_counts"],
        json!({"increases":0,"decreases":0})
    );
    assert_eq!(strict.counts(neutral.as_bytes())?.groups, 0);
    // The same two leaders and same total can hide opposite omissions.
    let compare = |tail: i32| -> Result<Value> {
        let data = format!(
            r#"{{"k":"a","n":9,"prior":5}}
{{"k":"b","n":1,"prior":5}}
{{"k":"c","n":{tail},"prior":5}}"#
        );
        Ok(serde_json::from_slice(&strict.run(data.as_bytes())?)?)
    };
    let (higher, lower) = (compare(6)?, compare(4)?);
    assert_eq!(higher["top"], lower["top"]);
    assert_eq!(higher["groups"], lower["groups"]);
    assert_eq!(
        higher["change_counts"],
        json!({"increases":2,"decreases":1})
    );
    assert_eq!(lower["change_counts"], json!({"increases":1,"decreases":2}));
    let zero = Program::compile(
        r#"jsonl.equals(.kind,"other")
jsonl.group_by(.k,.n,changes(.count,per_group(.base)),1,count_if(.kind == "paid"))"#,
    )?;
    let none = br#"{"kind":"other","k":"flat","n":3,"base":0}
{"kind":"other","k":"lost","n":5,"base":1}"#;
    let count: Value = serde_json::from_slice(&zero.run(none.as_slice())?)?;
    assert_eq!(count["groups"], 1);
    assert_eq!(count["top"]["decreases"][0]["delta"], -1);
    let fractions = Program::compile(
        "jsonl.group_by(.k,totals(.n,.d),changes(.mean,per_group(ratio(.old,.den))),1)",
    )?;
    let data = br#"{"k":"z","n":1,"d":4294967294,"old":1,"den":4294967295}
{"k":"a","n":1,"d":4294967295,"old":1,"den":4294967294}
{"k":"b","n":9223372036854775807,"d":1,"old":-9223372036854775808,"den":4000000000}"#;
    let r: Value = serde_json::from_slice(&fractions.run(data.as_slice())?)?;
    assert_eq!(
        r["top"]["increases"][0]["delta"],
        json!({"numerator":"36893488156642475264854775808","denominator":4000000000u32})
    );
    assert_eq!(
        r["top"]["decreases"][0]["delta"],
        json!({"numerator":-1,"denominator":"18446744060824649730"})
    );
    Ok(())
}

#[test]
fn change_keys_before_both_cutoffs() -> Result<()> {
    use serde_json::{json, Value};
    let base = "jsonl.group_by(.tool,.amount,changes(.sum,per_group(.budget),\"overall\"),1)";
    let input = br#"{"tool":"build","amount":45,"budget":30}
{"tool":"lint","amount":15,"budget":30}
{"tool":"test","amount":33,"budget":30}
{"tool":"format","amount":27,"budget":30}"#;
    let other = std::str::from_utf8(input)?
        .replace(r#""test","amount":33"#, r#""test","amount":27"#)
        .replace(r#""format","amount":27"#, r#""format","amount":33"#);
    let up = InputSha256::of(b"{\"tool\":\"build\"}\n{\"tool\":\"test\"}\n");
    let down = InputSha256::of(b"{\"tool\":\"format\"}\n{\"tool\":\"lint\"}\n");
    let combined = InputSha256::of(
        b"{\"tool\":\"build\"}\n{\"tool\":\"format\"}\n{\"tool\":\"lint\"}\n{\"tool\":\"test\"}\n",
    );
    let all = format!(
        r#"{base}
jsonl.require_group_keys("{combined}")"#
    );
    let original = Program::compile(&all)?;
    assert_eq!(
        original.run(input.as_slice())?,
        original.run(other.as_bytes())?
    );
    let code = format!("{all}\njsonl.require_group_keys(.increases,$up)\njsonl.require_group_keys(.decreases,$down:text)");
    let tpl = Template::compile(&code)?;
    let rule = tpl.bind(&[&format!("down={down}"), &format!("up={up}")])?;
    let spec = rule.report_spec().unwrap();
    let pins = spec.change_keys_sha256.unwrap();
    assert_eq!(pins.increases.as_ref(), Some(&up));
    assert_eq!(pins.decreases.as_ref(), Some(&down));
    assert_eq!(spec.group_keys_sha256, Some(&combined));
    let result: Value = serde_json::from_slice(&rule.run(input.as_slice())?)?;
    assert_eq!(
        result["change_keys_sha256"],
        json!({"increases":up,"decreases":down})
    );
    assert_eq!(result["groups"], 4);
    for error in [
        rule.run(other.as_bytes()).unwrap_err(),
        rule.counts(other.as_bytes()).unwrap_err(),
        rule.matched(other.as_bytes()).unwrap_err(),
    ] {
        assert!(format!("{error:#}").contains(".increases"));
    }
    let lower = Program::compile(&format!(
        "{base}\njsonl.require_group_keys(.decreases,\"{down}\")"
    ))?;
    let parts = input.split(|b| *b == b'\n').rev().map(InputPart::new);
    let merged: Value = serde_json::from_slice(&lower.run_parts(parts, JsonIntegers::Numbers)?)?;
    assert_eq!(merged["change_keys_sha256"], json!({"decreases":down}));
    assert!(format!("{:#}", lower.run(other.as_bytes()).unwrap_err()).contains(".decreases"));
    assert!(tpl.bind(&[&format!("up={up}"), "down=invalid"]).is_err());
    for bad in [
        "jsonl.sum_by(.tool,.amount,1)\njsonl.require_group_keys(.decreases,$down)".into(),
        format!("{base}\njsonl.require_group_keys(.sum,$keys)"),
        format!("{base}\njsonl.require_group_keys(.increases,$keys:int)"),
        format!("{code}\njsonl.require_group_keys(.decreases,$other)"),
        format!("{code}\njsonl.above(.count,2)"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn change_keys_follow_exact_scores() -> Result<()> {
    // The two fractions round to the same binary64 value. The integer
    // keys would also collide if a host parsed them as binary64.
    let up = InputSha256::of(b"{\"id\":9007199254740993}\n");
    let down = InputSha256::of(b"{\"id\":9007199254740992}\n");
    let empty = InputSha256::of(b"");
    let src = format!(
        r#"jsonl.group_by(.id:int,totals(.n,.d),changes(.mean,per_group(ratio(.old,.d))),1)
jsonl.require_group_keys(.increases,"{up}")
jsonl.require_group_keys(.decreases,"{down}")"#
    );
    let rows = br#"{"id":9007199254740993,"n":9007199254740993,"old":9007199254740992,"d":2}
{"id":9007199254740992,"n":9007199254740992,"old":9007199254740993,"d":2}
{"id":1,"n":2,"old":2,"d":2}"#;
    let rule = Program::compile(&src)?;
    assert_eq!(rule.counts(rows.as_slice())?.groups, 2);
    let first = rows.split(|&b| b == b'\n').next().unwrap();
    assert!(rule.run(first).is_err());
    let one = Program::compile(&src.replace(&down.to_string(), &empty.to_string()))?;
    assert_eq!(one.counts(first)?.groups, 1);
    // A departed negative balance increases to zero. A new debt decreases.
    let union = format!(
        r#"jsonl.equals(.period,2)
jsonl.group_by(.id:int,.v,changes(.sum,same_metric(.period == 1),"union"),1)
jsonl.require_group_keys(.increases,"{up}")
jsonl.require_group_keys(.decreases,"{down}")"#
    );
    let data = br#"{"id":9007199254740993,"v":-1,"period":1}
{"id":9007199254740992,"v":-1,"period":2}"#;
    assert_eq!(Program::compile(&union)?.counts(data.as_slice())?.groups, 2);
    Ok(())
}

#[test]
fn changes_require_checked_references_and_two_lists() -> Result<()> {
    use serde_json::{json, Value};
    let script = "jsonl.group_by(.k,.n,changes(.sum,per_group(.old)),all)";
    for bad in [
            script.replace("per_group(.old)","5"),
            script.replace(".sum,per_group(.old)",".sum"),
            script.replace(".sum",".delta"),
            script.replace("per_group(.old)",r#"same_metric(.period == "old")"#),
            format!("{script}\njsonl.at_least(.sum,per_group(.min))"),
            format!("{script}\njsonl.above(.excess,1)"),
            format!("{script}\njsonl.require_range(top(.sum),0,2)"),
            format!("{script}\njsonl.require_range(selected(.sum),0,2)\nawait llm.analyze(\"positions\")"),
            format!("{script}\nawait llm.analyze(\"positions\")"),
            "jsonl.require_pairs(.id:int)\njsonl.equals(.p,1)\njsonl.group_by(.k,.n,changes(.count,same_metric(.p == 2)),1)".into(),
        ] {
            assert!(plan::compile(&bad).is_err(),"{bad}");
        }
    let old = br#"{"k":"b","n":9}
{"k":"a","n":-5}"#;
    let summary = Program::compile("jsonl.sum_by(.k,.n,all)\njsonl.report(\"quote_wide\")")?
        .run(old.as_slice())?;
    let arg = format!("prior={}", String::from_utf8(summary)?);
    let t = Template::compile(&script.replace("per_group(.old)", "same_metric($prior)"))?;
    assert!(t
        .bind(&[&arg.replace(",\"output_integers\":\"quote_wide\"", "")])
        .is_err());
    let p = t.bind(&[&arg])?;
    let rows = br#"{"k":"a","n":5}
{"k":"b","n":1}"#;
    let report: Value = serde_json::from_slice(&p.run(rows.as_slice())?)?;
    assert_eq!(report["top"]["increases"][0]["delta"], 10);
    assert_eq!(report["top"]["decreases"][0]["delta"], -8);
    assert!(p.run(br#"{"k":"b","n":1}"#.as_slice()).is_err());
    assert!(t.bind(&[&arg.replace("\"n\"", "\"wrong\"")]).is_err());
    let both = Program::compile(script)?;
    let large = (0..64)
        .map(|i| {
            format!(
                "{}\n",
                json!({"k":format!("{i}.{}","x".repeat(90)), "n":if i%2==0 {1}else{-1},"old":0})
            )
        })
        .collect::<String>();
    for e in [
        both.run(large.as_bytes()).unwrap_err(),
        both.counts(large.as_bytes()).unwrap_err(),
    ] {
        assert!(e.to_string().contains("summary over 8 KiB"), "{e}");
    }
    Ok(())
}

#[test]
fn rank_budget_headroom_after_refunds() -> Result<()> {
    use serde_json::{json, Value};
    let script = "jsonl.group_by(.tool,.units,headroom(.sum),1)\n\
                      jsonl.at_least(.count,per_group(.required))\n\
                      jsonl.at_most(.sum,per_group(.budget))\n\
                      jsonl.at_least(.headroom,$need)";
    let t = Template::compile(script)?;
    let p = t.bind(&["need=5"])?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    assert_eq!(
        spec.min_headroom,
        Some(GroupBound::AtLeast(MeanBound::Integer(5)))
    );
    assert!(matches!(
        spec.metric,
        Metric::CountAndSum {
            rank_by: GroupOrder::Headroom(GroupField::Sum),
            ..
        }
    ));
    // The largest potential budget fails the independent count filter.
    // Overspending must never qualify, even with a large absolute gap.
    let early = br#"{"tool":"build","units":6,"budget":14,"required":2}
{"tool":"lint","units":9,"budget":13,"required":1}
{"tool":"out","units":100,"budget":1,"required":1}
{"tool":"test","units":0,"budget":200,"required":2}"#;
    let later = br#"{"tool":"build","units":4,"budget":14,"required":2}
{"tool":"build","units":-2,"budget":14,"required":2}"#;
    let parts = || {
        [
            InputPart::new(early.as_slice()),
            InputPart::new(later.as_slice()),
        ]
    };
    let report: Value = serde_json::from_slice(&p.run_parts(parts(), JsonIntegers::Numbers)?)?;
    assert_eq!(report["rank_by"], json!({"headroom":"sum"}));
    assert_eq!(report["min_headroom"], 5);
    assert_eq!(
        report["top"],
        json!([{"key":"build","sum":8,"count":3,"thresholds":{"count":2,"sum":14}}])
    );
    for (need, groups) in [(0, 2), (4, 2), (5, 1), (6, 1), (7, 0)] {
        assert_eq!(
            t.bind(&[&format!("need={need}")])?
                .counts_parts(parts())?
                .groups,
            groups
        );
    }
    assert!(t.bind(&["need=-1"]).is_err());
    let broken = br#"{"tool":"out","units":1,"budget":2,"required":1}"#;
    assert!(p
        .counts_parts([
            InputPart::new(early.as_slice()),
            InputPart::new(broken.as_slice())
        ])
        .is_err());
    Ok(())
}

#[test]
fn headroom_preserves_extremes_and_ties() -> Result<()> {
    use serde_json::{json, Value};
    let script = "jsonl.group_by(.k,.v,headroom(.sum),reject_split_ties(1))\njsonl.at_most(.sum,per_group(.cap))";
    let rows = br#"{"k":"z","v":-9223372036854775808,"cap":9223372036854775807}
{"k":"a","v":-9223372036854775808,"cap":9223372036854775806}
{"k":"b","v":9223372036854775807,"cap":-9223372036854775808}"#;
    let p = Program::compile(&format!(
        "{script}\njsonl.above(.headroom,9223372036854775807)"
    ))?;
    let r: Value = serde_json::from_slice(&p.run(rows.as_slice())?)?;
    assert_eq!(r["groups"], 2);
    assert_eq!(r["top"][0]["key"], "z");
    assert_eq!(r["top"][0]["thresholds"]["sum"], i64::MAX.to_string());
    let ties = br#"{"k":"z","v":8,"cap":14}
{"k":"a","v":3,"cap":9}"#;
    let e = Program::compile(script)?.run(ties.as_slice()).unwrap_err();
    let tie = e.downcast_ref::<SplitTie>().unwrap();
    assert!(tie.by_headroom && !tie.by_excess && !tie.by_growth_rate);
    assert!(tie.to_string().contains("headroom(.sum)"));
    let both = Program::compile(&script.replace("reject_split_ties", "with_ties"))?;
    let r: Value = serde_json::from_slice(&both.run(ties.as_slice())?)?;
    assert_eq!(
        json!([r["top"][0]["key"], r["top"][1]["key"]]),
        json!(["a", "z"])
    );
    let zero = br#"{"k":"a","v":5,"cap":5}"#;
    assert_eq!(both.counts(zero.as_slice())?.groups, 1);
    assert_eq!(
        Program::compile(&script.replace("at_most", "below"))?
            .counts(zero.as_slice())?
            .groups,
        0
    );
    Ok(())
}

#[test]
fn check_headroom_before_reading() -> Result<()> {
    let rows = "jsonl.equals(.p,2)\njsonl.group_by(.k,.v,headroom(.count),1)\n\
            jsonl.at_most(.count,same_metric(.p == 1))\njsonl.at_least(.headroom,$n)";
    let t = Template::compile(rows)?;
    t.bind(&["n=499998"])?;
    assert!(t.bind(&["n=499999"]).is_err());
    assert!(t.bind(&["n=9223372036854775807"]).is_err());
    let paired = Template::compile(&format!("jsonl.require_pairs(.id:int)\n{rows}"))?;
    paired.bind(&["n=0"])?;
    assert!(paired.bind(&["n=1"]).is_err());
    let ratio = "jsonl.group_by(.k,indicator(.v>0),headroom(.mean),1)\n\
            jsonl.above(.headroom,ratio($n,100))\njsonl.below(.mean,per_group(ratio(.pct,100)))";
    let t = Template::compile(ratio)?;
    t.bind(&["n=99"])?;
    assert!(t.bind(&["n=100"]).is_err());
    let cap = "jsonl.group_by(.k,.v,headroom(.sum),1)\njsonl.at_most(.sum,per_group(.budget))";
    for code in [
            cap.replace("at_most","at_least"),
            cap.replace(".sum,per_group",".count,per_group"),
            cap.replace("per_group(.budget)","20"),
            format!("{cap}\njsonl.at_least(.headroom,ratio(1,2))"),
            format!("{cap}\njsonl.above(.headroom,-1)"),
            format!("{cap}\njsonl.above(.headroom,4)\njsonl.at_least(.headroom,2)"),
            format!("{cap}\njsonl.at_least(.excess,1)"),
            format!("{cap}\njsonl.at_least(.growth_rate,ratio(1,2))"),
            "jsonl.group_by(.k,.v,headroom(.mean),1,count_if(.v>0))\njsonl.at_most(.mean,per_group(.cap))".into(),
        ] { assert!(Template::compile(&code).is_err(),"{code}"); }
    Ok(())
}

#[test]
fn excess_uses_the_corresponding_group_minimum() -> Result<()> {
    use serde_json::{json, Value};
    let script = "jsonl.group_by(.tool,.units,excess(.sum),$k)
jsonl.at_least(.count,per_group(.required))
jsonl.above(.sum,per_group(.budget))";
    let rule = ReportTemplate::compile(script)?;
    let (p, _, digest) = rule.bind(&["k=1"], JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    let Metric::CountAndSum { rank_by, .. } = spec.metric else {
        panic!()
    };
    assert_eq!(rank_by, GroupOrder::Excess(GroupField::Sum));
    let ordinary = script.replace("excess(.sum)", ".sum");
    let (plain, _, other) =
        ReportTemplate::compile(&ordinary)?.bind(&["k=1"], JsonIntegers::QuoteWide)?;
    assert_ne!(digest, other);
    let early = br#"{"tool":"build","units":6,"budget":5,"required":2}
{"tool":"lint","units":9,"budget":7,"required":1}
{"tool":"audit","units":80,"budget":1,"required":2}"#;
    let late = br#"{"tool":"build","units":4,"budget":5,"required":2}
{"tool":"build","units":-2,"budget":5,"required":2}"#;
    let parts = || {
        [
            InputPart::new(early.as_slice()),
            InputPart::new(late.as_slice()),
        ]
    };
    let actual: Value = serde_json::from_slice(&p.run_parts(parts(), JsonIntegers::Numbers)?)?;
    let previous: Value =
        serde_json::from_slice(&plain.run_parts(parts(), JsonIntegers::QuoteWide)?)?;
    assert_eq!(previous["top"][0]["key"], "lint");
    assert_eq!(actual["groups"], 2);
    assert_eq!(actual["rank_by"], json!({"excess":"sum"}));
    assert_eq!(
        actual["top"],
        json!([{"key":"build","count":3,"sum":8,"thresholds":{"count":2,"sum":5}}])
    );
    assert_eq!(p.counts_parts(parts())?.groups, 2);
    let counts =
        Template::compile(&script.replace("excess(.sum)", "excess(.count)"))?.bind(&["k=1"])?;
    let report: Value = serde_json::from_slice(&counts.run_parts(parts(), JsonIntegers::Numbers)?)?;
    assert_eq!(report["top"][0]["key"], "build");
    let invalid =
        "jsonl.group_by(.tool,.units,\n excess(.mean),1)\njsonl.above(.sum,per_group(.budget))";
    let Err(err) = Template::compile(invalid) else {
        panic!("missing per-group mean")
    };
    assert!(err
        .to_string()
        .contains("line 2, argument 3: excess(.mean) needs"));
    for bad in [
        "jsonl.group_by(.k,.v,excess(.sum),1)\njsonl.above(.sum,2)",
        "jsonl.group_by(.k,.v,excess(.v),1)",
        "jsonl.group_by(.k,.v,excess(.mean),1,count_if(.v > 1))\njsonl.above(.mean,per_group(.m))",
        "jsonl.group_by(.k,.v,excess(.count),1)\njsonl.above(.sum,per_group(.m))",
    ] {
        assert!(Template::compile(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn excess_compares_fractional_gaps_without_rounding() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.group_by(.s,totals(.total,.n),excess(.mean),reject_split_ties(1))
jsonl.above(.mean,per_group(ratio(.old_sum,.old_count)))";
    let program = Program::compile(src)?;
    // Each gap is 2^31 - 1 / (n * (n+1)). The numerators need 95
    // bits and cross products 159. Neither gap rounds distinctly in f64.
    let n = i64::from(u32::MAX) - 1;
    let mut data = String::new();
    for (s, c) in [("a", n - 1), ("z", n)] {
        data.push_str(&format!(
            "{}\n",
            json!({"s":s,"total":(c<<31)-1,"n":c,"old_sum":-1,"old_count":c+1})
        ));
    }
    let out: Value = serde_json::from_slice(&program.run(data.as_bytes())?)?;
    assert_eq!(
        out["top"],
        json!([{"key":"z","count":n,"sum":((n<<31)-1).to_string(),
            "thresholds":{"mean":{"numerator":-1,"denominator":n+1}}}])
    );
    let tied = br#"{"s":"a","total":7,"n":3,"old_sum":3,"old_count":2}
{"s":"z","total":2,"n":2,"old_sum":1,"old_count":6}"#
        .as_slice();
    // Different actual means and reference fractions, both up 5/6.
    for error in [
        program.run(tied).unwrap_err(),
        program.counts(tied).unwrap_err(),
    ] {
        let split = error.downcast_ref::<SplitTie>().unwrap();
        assert_eq!((split.limit, split.primary), (1, GroupField::Mean));
        assert!(split.by_excess);
        assert!(format!("{error:#}").contains("excess(.mean)"));
    }
    let peers = Program::compile(&src.replace("reject_split_ties", "with_ties"))?;
    let out: Value = serde_json::from_slice(&peers.run(tied)?)?;
    assert_eq!(out["top"].as_array().unwrap().len(), 2);
    assert_eq!(out["top"][0]["key"], "a");
    let wide=Program::compile("jsonl.group_by(.s,.total,excess(.sum),reject_split_ties(1))\njsonl.at_least(.sum,per_group(.old_sum))")?;
    let input = br#"{"s":"a","total":9223372036854775807,"old_sum":-9223372036854775807}
{"s":"z","total":9223372036854775807,"old_sum":-9223372036854775808}"#;
    let out: Value = serde_json::from_slice(&wide.run(input.as_slice())?)?;
    assert_eq!(
        out["top"],
        json!([{"key":"z","count":1,"sum":"9223372036854775807","thresholds":{"sum":"-9223372036854775808"}}])
    );
    Ok(())
}

#[test]
fn excess_accepts_past_maxima_and_rejects_invalid_shares() -> Result<()> {
    use serde_json::{json, Value};
    let script = "jsonl.group_by(.ext,indicator(.size >= 8192),excess(.mean),all)
jsonl.above(.mean,per_group(ratio(.hits,.files)))";
    let input = r#"{"ext":"map","size":8192,"hits":1,"files":1}
{"ext":"js","size":8192,"hits":0,"files":2}
{"ext":"js","size":2048,"hits":0,"files":2}"#;
    let strict = Program::compile(script)?;
    let result: Value = serde_json::from_slice(&strict.run(input.as_bytes())?)?;
    assert_eq!(
        result["top"],
        json!([{"key":"js","sum":1,"count":2,"thresholds":{"mean":{"numerator":0,"denominator":2}}}])
    );
    let inclusive = Program::compile(&script.replace("above", "at_least"))?;
    let result: Value = serde_json::from_slice(&inclusive.run(input.as_bytes())?)?;
    assert_eq!(result["groups"], 2);
    assert_eq!(result["top"][0]["key"], "js");
    assert_eq!(result["top"][1]["key"], "map");
    for bad in [-1, 2] {
        let rows = input.replace("\"hits\":1", &format!("\"hits\":{bad}"));
        assert!(strict.counts(rows.as_bytes()).is_err());
    }
    assert!(Program::compile(
        "jsonl.group_by(.ext,indicator(.size >= 8192),.mean,1)\njsonl.above(.mean,1)"
    )
    .is_err());
    Ok(())
}

#[test]
fn pair_input_before_filtering_either_period() -> Result<()> {
    use serde_json::{json, Value};
    let script = r#"jsonl.require_pairs(.id:int,"before_filter")
jsonl.at_least(.ms,.budget)
jsonl.equals(.cycle,"now")
jsonl.equals(.stage,"test")
jsonl.group_by(.pool,.ms,changes(.count,same_metric(.cycle == "old"),"union"),all)"#;
    // Both raw periods exist. The shared filter allows only old rows.
    let union = r#"jsonl.require_pairs(.id:int,"before_filter")
jsonl.require_range(.ms,0,2)
jsonl.equals(.cycle,2)
jsonl.above(.ms,.cycle)
jsonl.group_by(.pool,.ms,changes(.count,same_metric(.cycle == 1),"union"),all)"#;
    let rows = b"{\"id\":1,\"cycle\":1,\"ms\":2,\"pool\":\"x\"}\n{\"id\":1,\"cycle\":2,\"ms\":2,\"pool\":\"x\"}\n";
    let out: Value = serde_json::from_slice(&Program::compile(union)?.run(&rows[..])?)?;
    assert_eq!(
        (out["matched"].as_u64(), out["prior_matched"].as_u64()),
        (Some(0), Some(1))
    );

    let p = Program::compile(script)?;
    assert!(p.report_spec().unwrap().pair_before_filter);
    let old = r#"{"id":1,"stage":"test","ms":8,"budget":8,"cycle":"old","pool":"a"}
{"id":2,"stage":"other","ms":9,"budget":8,"cycle":"old","pool":"b"}
{"id":3,"stage":"test","ms":2,"budget":8,"cycle":"old","pool":"a"}"#;
    let now = r#"{"cycle":"now","budget":8,"ms":0,"stage":"test","id":3,"pool":"a"}
{"cycle":"now","budget":8,"ms":1,"stage":"other","id":2,"pool":"b"}
{"cycle":"now","budget":8,"ms":7,"stage":"test","id":1,"pool":"a"}"#;
    let other = r#"{"id":8,"cycle":"else","stage":"test","ms":9,"budget":8,"pool":"c"}"#;
    let run = |a: &str, b: &str| -> Result<Value> {
        let parts = [a.as_bytes(), other.as_bytes(), b.as_bytes()].map(InputPart::new);
        Ok(serde_json::from_slice(
            &p.run_parts(parts, JsonIntegers::Numbers)?,
        )?)
    };
    let r = run(old, now)?;
    assert_eq!(r, run(now, old)?);
    assert_eq!(r["rows"], 7);
    assert_eq!(r["input_pairs"], 3);
    assert_eq!(r["matched"], 0);
    assert_eq!(r["prior_matched"], 1);
    assert_eq!(r["overall"]["groups"], 1);
    assert_eq!(r["overall"]["delta"], -1);
    assert_eq!(
        r["top"]["decreases"],
        json!([{"key":"a","presence":"prior_only",
            "sum":0,"count":0,"thresholds":{"count":1},"delta":-1}])
    );
    let none = old.replace("\"ms\":8", "\"ms\":0");
    let empty = run(&none, now)?;
    assert_eq!(empty["input_pairs"], 3);
    assert_eq!(empty["overall"]["groups"], 0);
    assert_eq!(
        empty["overall"]["by_presence"]["both"],
        json!({"groups":0,"delta":0})
    );
    let entering = run(&none, &now.replace("\"ms\":7", "\"ms\":9"))?;
    assert_eq!(
        entering["overall"]["by_presence"]["current_only"]["delta"],
        1
    );
    assert!(p.run(other.as_bytes()).is_err());
    for bad in [
        now.replace("\"id\":2", "\"id\":4"),
        now.replace("\"pool\":\"b\"", "\"pool\":\"c\""),
        format!("{now}\n{}", now.lines().next().unwrap()),
        now.lines().skip(1).collect::<Vec<_>>().join("\n"),
    ] {
        assert!(run(old, &bad).is_err(), "{bad}");
        assert!(p.counts(format!("{old}\n{bad}").as_bytes()).is_err());
    }
    let strict = script.replace("changes(.count", "changes(.sum");
    let paired_matches = Program::compile(&strict.replace(",\"before_filter\"", ""))?;
    assert!(!paired_matches.report_spec().unwrap().pair_before_filter);
    assert!(paired_matches
        .run(format!("{old}\n{now}").as_bytes())
        .is_err());
    let identical = Program::compile(&strict.replace("\"union\"", "\"overall\""))?;
    assert!(identical.run(format!("{old}\n{now}").as_bytes()).is_err());
    // Both periods still need matching group keys outside union mode.
    // Paired inputs, however, need not yield equal filtered counts.
    let counts = Program::compile(&script.replace("\"union\"", "\"overall\""))?;
    let two = now
        .replace("\"ms\":7", "\"ms\":9")
        .replace("\"ms\":0", "\"ms\":8");
    let report: Value = serde_json::from_slice(&counts.run(format!("{two}\n{old}").as_bytes())?)?;
    assert_eq!(report["input_pairs"], 3);
    assert_eq!(report["overall"]["groups"], 1);
    assert_eq!(report["overall"]["delta"], 1);
    assert!(report["overall"].get("by_presence").is_none());
    let new_key = two
        .replace("\"stage\":\"other\"", "\"stage\":\"test\"")
        .replace("\"ms\":1", "\"ms\":8");
    assert!(counts.run(format!("{new_key}\n{old}").as_bytes()).is_err());

    // Grow the group table, then remove keys filtered out of both periods.
    // The remaining keys must still refer to their own prior counts.
    let accounts = Program::compile(
        r#"jsonl.require_pairs(.id:int,"before_filter")
jsonl.at_least(.ms,1)
jsonl.equals(.cycle,"now")
jsonl.group_by([.account:int,.team],.ms,changes(.count,same_metric(.cycle == "old"),"union"),2)
jsonl.report("quote_wide")"#,
    )?;
    let period = |cycle: &str, active| {
        let mut rows = String::new();
        for id in 0..73 {
            let ms = i32::from(id == 17 || id == active);
            let account = (1_i64 << 53) + id;
            let team = if id % 2 == 0 { "海外" } else { "海" };
            rows.push_str(&format!(
                r#"{{"id":{id},"cycle":"{cycle}","account":{account},"team":"{team}","ms":{ms}}}"#
            ));
            rows.push('\n');
        }
        rows
    };
    let a = period("old", 31);
    let b = period("now", 72);
    for parts in [[&a, &b], [&b, &a]] {
        let inputs = parts.map(|s| InputPart::new(s.as_bytes()));
        let out: Value =
            serde_json::from_slice(&accounts.run_parts(inputs, JsonIntegers::Numbers)?)?;
        assert_eq!(out["input_pairs"], 73);
        assert_eq!(out["overall"]["groups"], 3);
        assert_eq!(out["overall"]["delta"], 0);
        assert_eq!(
            out["top"]["increases"][0]["key"],
            json!(["9007199254741064", "海外"])
        );
        assert_eq!(
            out["top"]["decreases"][0]["key"],
            json!(["9007199254741023", "海"])
        );
        assert_eq!(out["top"]["decreases"][0]["thresholds"]["count"], 1);
    }
    Ok(())
}

#[test]
fn preserve_unfiltered_pairs_before_binding() -> Result<()> {
    let src = r#"jsonl.require_pairs(.id:int,"before_filter")
jsonl.at_least(.ms,100)
jsonl.equals(.p,$now:int)
jsonl.group_by(.k,.ms,changes(.sum,same_metric(.p == $old:int),"union"),1)"#;
    let sender = |filter: &str| {
        Program::compile(&format!(
            "{filter}\njsonl.select(.p:int,.ms:int,.id:int,.k:text)"
        ))
    };
    let numbers = JsonIntegers::Numbers;
    let early = sender("jsonl.at_least(.ms,100)")?;
    let args = ["old=2", "now=3"];
    let checked = Template::compile_preserving_matches(src, &early, numbers)?;
    assert!(checked.bind(&args).is_err());
    Template::compile_preserving_matches(&src.replace(",\"before_filter\"", ""), &early, numbers)?
        .bind(&args)?;
    let dated = sender("jsonl.at_least(.p,2)")?;
    let checked = Template::compile_preserving_matches(src, &dated, numbers)?;
    checked.bind(&args)?;
    assert!(checked.bind(&["old=1", "now=3"]).is_err());
    assert!(checked.bind(&["old=3", "now=1"]).is_err());
    for bad in [
        src.replace(".id:int,", ""),
        src.replace("before_filter", "before"),
        src.replace("require_pairs", "require_unique"),
        src.replace(".id:int", ".p:int"),
        src.replace(".sum,", ".count,")
            .replace("jsonl.at_least(.ms,100)\n", ""),
        src.replace(".sum,", ".count,")
            .replace(".ms,100", ".id,100"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn require_pairs_compares_exact_ids_and_full_groups() -> Result<()> {
    use serde_json::{json, Value};
    let script = r#"jsonl.read("quote_wide")
jsonl.require_unique(.cycle:text,.id:int,.suite:text)
jsonl.require_pairs(.suite:text,.id:int)
jsonl.equals(.cycle,$now)
jsonl.group_by([.project:int,.stage],.ms,excess(.mean),1)
jsonl.above(.mean,same_metric(.cycle == $old))"#;
    let bind = |s: &str| Template::compile(s)?.bind(&["now=dec", "old=nov"]);
    let p = bind(script)?;
    let unchecked = bind(&script.replace("jsonl.require_pairs(.suite:text,.id:int)", ""))?;
    let reordered = bind(&script.replace("(.suite:text,.id:int)", "(.id:int,.suite:text)"))?;
    let spec = p.report_spec().unwrap();
    assert_eq!(
        spec.require_pairs,
        BTreeMap::from([("suite", FieldType::Text), ("id", FieldType::Int)])
    );
    assert_eq!(p.report_spec(), reordered.report_spec());
    assert_ne!(p.report_spec(), unchecked.report_spec());
    let old = r#"{"cycle":"nov","id":"9007199254740992","suite":"ci","project":1,"stage":"build","ms":10}
{"cycle":"nov","id":"9007199254740993","suite":"ci","project":2,"stage":"build","ms":40}"#;
    let now = r#"{"stage":"build","ms":44,"id":"9007199254740993","project":2,"cycle":"dec","suite":"ci"}
{"suite":"c\u0069","cycle":"dec","project":1,"stage":"build","ms":40,"id":"9007199254740992"}"#;
    let run = |p: &Program, left: &str, right: &str| {
        p.run_parts(
            [left.as_bytes(), right.as_bytes()].map(InputPart::new),
            JsonIntegers::Numbers,
        )
    };
    let report = run(&p, old, now)?;
    assert_eq!(report, run(&p, now, old)?);
    let r: Value = serde_json::from_slice(&report)?;
    assert_eq!(
        r["require_pairs"],
        json!([{"field":"id","kind":"int"},{"field":"suite","kind":"text"}])
    );
    assert_eq!(r["top"][0]["key"], json!([1, "build"]));
    assert!(!String::from_utf8(report)?.contains("900719925474099"));
    let moved = now
        .replace("0993", "0994")
        .replace("0992", "0993")
        .replace("0994", "0992");
    let replaced = now.replace("0993", "0994");
    for (changed, why) in [(&moved, "changed groups"), (&replaced, "no current match")] {
        assert_eq!(run(&unchecked, old, now)?, run(&unchecked, old, changed)?);
        let err = run(&p, old, changed).unwrap_err();
        assert!(format!("{err:#}").contains(why), "{err:#}");
    }
    // One observation per period. Re-quoting an ID after rounding can
    // manufacture a valid pair. Only a pre-forwarding digest detects it.
    let original = format!(
        "{}\n{}",
        old.lines().next().unwrap(),
        now.lines().last().unwrap().replace("0992", "0993")
    );
    let digest = InputSha256::of(original.as_bytes());
    assert!(p.counts(original.as_bytes()).is_err());
    let rounded = original.replace("0993", "0992");
    assert_eq!(p.counts(rounded.as_bytes())?.groups, 1);
    let err = p.counts_verified(rounded.as_bytes(), &digest).unwrap_err();
    assert_eq!(err.to_string(), "input SHA-256 mismatch");
    Ok(())
}

#[test]
fn require_pairs_checks_every_match_before_cutoff() -> Result<()> {
    let script = r#"jsonl.require_pairs(.a:text,.b:text)
jsonl.equals(.p,2)
jsonl.above(.v,.min)
jsonl.group_by(.k,.v,.sum,1,count_if(.v > 4))
jsonl.above(.count,same_metric(.p == 1))"#;
    let p = Program::compile(script)?;
    let rows = r#"{"k":"yes","p":1,"v":2,"min":1,"a":"ab","b":"c"}
{"k":"yes","p":2,"v":5,"min":1,"a":"ab","b":"c"}
{"k":"no","p":2,"v":3,"min":1,"a":"a","b":"bc"}
{"k":"no","p":1,"v":3,"min":1,"a":"a","b":"bc"}"#;
    let skip = r#"{"k":"x","p":2,"v":1,"min":1,"a":"a","b":"bc"}"#;
    let other = skip
        .replace("\"p\":2", "\"p\":3")
        .replace("\"min\":1", "\"min\":0");
    let valid = format!("{skip}\n{rows}\n{other}\n{skip}");
    let counts = p.counts(valid.as_bytes())?;
    assert_eq!((counts.matched, counts.groups), (2, 1));
    for bad in [
        format!("{rows}\n{}", rows.lines().next().unwrap()),
        format!("{rows}\n{}", rows.lines().last().unwrap()),
        rows.replacen("\"bc\"", "\"x\"", 1),
        rows.replacen("\"v\":3", "\"v\":1", 1),
        format!("{rows}\n{}", skip.replace(",\"a\":\"a\"", "")),
        format!("{rows}\n{}", skip.replace("\"bc\"", "\" \"")),
        format!("{rows}\n{}", skip.replace("\"bc\"", "3")),
        format!("{rows}\n{}", other.replace("\"bc\"", r#""bc","b":"x""#)),
    ] {
        assert!(p.counts(bad.as_bytes()).is_err(), "{bad}");
        assert!(p.run(bad.as_bytes()).is_err(), "{bad}");
    }
    assert_eq!(p.counts(rows.as_bytes())?.groups, 1);
    Ok(())
}

#[test]
fn check_pair_contract_before_reading() -> Result<()> {
    let guard = "jsonl.require_pairs(.id:int)";
    let report =
        "jsonl.equals(.p,2)\njsonl.sum_by(.k,.v,1)\njsonl.above(.sum,same_metric(.p == $old: int))";
    let rule = format!("{guard}\n{report}");
    // The volume may change only if it is free to differ within a pair.
    let fixed = rule.replace(".id:int", ".id:int,.v:int");
    let err = Template::compile(&fixed).err().unwrap();
    assert!(err.to_string().contains(".sum cannot differ"));
    let inclusive = fixed.replace("above(.sum", "at_least(.sum");
    let scored = inclusive.replace("sum_by(.k,.v,1)", "group_by(.k,.v,excess(.sum),1)");
    let threshold = Template::compile(&format!("{scored}\njsonl.at_least(.excess,$min)"))?;
    threshold.bind(&["old=1", "min=0"])?;
    assert!(threshold.bind(&["old=1", "min=1"]).is_err());
    threshold.bind(&["old=1", "min=0"])?;

    let hits = r#"jsonl.require_pairs(.id:int,.fee:int)
jsonl.equals(.p,2)
jsonl.group_by(.k,.v,changes(.count,same_metric(.p == 1)),1,count_if(.fee > .cap))"#;
    let rows = br#"{"p":1,"k":"x","id":1,"fee":4,"cap":5,"v":8}
{"p":2,"k":"x","id":1,"fee":4,"cap":3,"v":8}"#;
    assert_eq!(Program::compile(hits)?.counts(rows.as_slice())?.groups, 1);
    for impossible in [
        hits.replace(".fee:int", ".fee:int,.cap:int"),
        hits.replace(".fee > .cap", r#".k == "paid""#),
        hits.replace(".fee > .cap", ".fee >= 0"),
        hits.replace(".v,changes(.count", "indicator(.fee > 0),changes(.mean")
            .replace(",count_if(.fee > .cap)", ""),
    ] {
        let err = Template::compile(&impossible).err().unwrap();
        assert!(err.to_string().contains("cannot differ"), "{err}");
    }
    // A row equality can carry a fixed price through several columns.
    let by_rate = rule.replace(".id:int", ".id:int,.rate:int");
    for condition in [
        "jsonl.equals(.v,.rate)",
        "jsonl.equals(.rate,.v)",
        "jsonl.equals(.v,.bill)\njsonl.equals(.bill,.rate)",
        "jsonl.require_range(.v,.rate,.rate)",
        "jsonl.require_range(.bill,.v,.v)\njsonl.equals(.bill,.rate)",
        "jsonl.require_range(.v,7,7)",
    ] {
        let tied = by_rate.replace("jsonl.equals(.p", &format!("{condition}\njsonl.equals(.p"));
        let err = Template::compile(&tied).err().unwrap();
        assert!(err.to_string().contains(".sum cannot differ"), "{err}");
        Template::compile(&tied.replace("above(.sum", "at_least(.sum"))?;
    }
    let range = Template::compile(&format!("jsonl.require_range(.v,7,$cap)\n{rule}"))?;
    let amounts = br#"{"id":1,"k":"a","p":1,"v":7}
{"id":1,"k":"a","p":2,"v":8}"#;
    for cap in [8, 7, 9] {
        let args = format!("cap={cap}");
        let result = range.bind(&["old=1", &args]);
        if cap == 7 {
            let err = result.err().unwrap();
            assert!(err.to_string().contains(".sum cannot differ"));
        } else {
            assert_eq!(result?.counts(amounts.as_slice())?.groups, 1);
        }
    }
    // The period changes. A one-sided bound also allows a genuine increase.
    for condition in ["jsonl.equals(.v,.p)", "jsonl.at_least(.v,.id)"] {
        let query = rule.replace("jsonl.equals(.p", &format!("{condition}\njsonl.equals(.p"));
        Template::compile(&query)?.bind(&["old=1"])?;
    }
    let tenant = format!("jsonl.require_unique(.org:text,.id:int)\n{rule}").replace(
        "jsonl.equals(.p",
        "jsonl.equals(.org,\"a\")\njsonl.equals(.p",
    );
    let err = Template::compile(&tenant).err().unwrap();
    assert!(err.to_string().contains("reject every pair"));
    Template::compile(&tenant.replace("pairs(.id:int)", "pairs(.id:int,\"before_filter\")"))?;
    // A test on the period itself can distinguish the two rows.
    Program::compile(&hits.replace(".fee > .cap", ".p == 2"))?;
    for bad in [
        format!("{guard}\njsonl.select(.id:int)"),
        format!("{guard}\njsonl.count_by(.k,1)"),
        format!("{guard}\n{rule}"),
        format!("jsonl.equals(.x,1)\n{rule}"),
        format!("jsonl.require_unique(.id:int,.k:text)\n{rule}"),
        format!("jsonl.require_unique(.id:text)\n{rule}"),
        rule.replace(".id:int", ".p:int"),
        rule.replace(".id:int", ".k:int"),
        rule.replace(".id:int", ".v:text"),
        rule.replace(".id:int", ".id:int,.id:int"),
        rule.replace(".id:int", ".id"),
        rule.replace(".p == $old: int", "$prior"),
        rule.replace("sum_by(.k,.v", "count_by(.k")
            .replace(".sum,", ".count,"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let sender = |id| {
        Program::compile(&format!(
            "jsonl.at_least(.p,1)\njsonl.select(.p:int,.k:text,.v:int{id})"
        ))
    };
    for col in ["", ",.id:text"] {
        assert!(
            Template::compile_preserving_matches(&rule, &sender(col)?, JsonIntegers::Numbers)
                .is_err()
        );
    }
    let t =
        Template::compile_preserving_matches(&rule, &sender(",.id:int")?, JsonIntegers::Numbers)?;
    t.bind(&["old=1"])?;
    assert!(t.bind(&["old=0"]).is_err());
    Ok(())
}

#[test]
fn prior_rows_span_parts_and_preserve_exact_ids() -> Result<()> {
    use serde_json::{json, Value};
    let script = r#"jsonl.equals(.kind, "paid")
jsonl.equals(.cycle, $now: int)
jsonl.group_by([.project:int,.tool],.units,growth_rate(.sum),1)
jsonl.at_least(.count,per_group(.min))
jsonl.above(.sum,same_metric(.cycle == $old: int))
jsonl.above(.growth_rate,ratio(1,2))"#;
    let template = ReportTemplate::compile(script)?;
    let args = ["now=9007199254740993", "old=9007199254740992"];
    let (p, _, digest) = template.bind(&args, JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    assert_eq!(spec.conditions.equals_int["cycle"], 9007199254740993);
    let prior = &spec.per_group[1];
    assert_eq!(prior.field(), "cycle");
    assert_eq!(
        prior.prior.as_deref(),
        Some(&PriorValue::Int(9007199254740992))
    );
    let (other, _, changed) = template.bind(&[args[0], "old=2"], JsonIntegers::Numbers)?;
    assert_ne!(digest, changed);
    assert!(template
        .bind(&[args[0], "old=9007199254740993"], JsonIntegers::Numbers)
        .is_err());
    let a = br#"{"project":9007199254740993,"tool":"t","kind":"paid","cycle":9007199254740992,"units":3,"min":9}
{"project":9007199254740993,"tool":"t","kind":"paid","cycle":9007199254740993,"units":6,"min":2}
{"project":1,"tool":"skip","kind":"free","cycle":9007199254740992,"units":9,"min":3}"#;
    let b = br#"{"project":9007199254740993,"tool":"t","kind":"paid","cycle":9007199254740993,"units":-1,"min":2}
{"project":2,"tool":"skip","cycle":9007199254740992,"kind":"free","units":9,"min":3}
{"project":3,"tool":"skip","cycle":1,"kind":"paid","units":9,"min":3}"#;
    let parts = [a.as_slice(), b.as_slice()];
    let result = p.run_parts(parts.map(InputPart::new), JsonIntegers::Numbers)?;
    assert_eq!(
        result,
        p.run_parts(
            [parts[1], parts[0]].map(InputPart::new),
            JsonIntegers::Numbers
        )?
    );
    let r: Value = serde_json::from_slice(&result)?;
    assert_eq!(r["matched"], 2);
    assert_eq!(r["prior_matched"], 1);
    assert_eq!(r["rows"], 6);
    assert_eq!(
        r["per_group"][1]["prior"],
        json!({"int":"9007199254740992"})
    );
    assert_eq!(
        r["top"],
        json!([{"key":["9007199254740993","t"],"count":2,"sum":5,
            "thresholds":{"sum":3,"count":2}}])
    );
    assert!(other
        .run_parts(parts.map(InputPart::new), JsonIntegers::Numbers)
        .is_err());
    Ok(())
}

#[test]
fn prior_rows_compare_means_counts_and_shares() -> Result<()> {
    use serde_json::{json, Value};
    let script = r#"jsonl.equals(.phase,"new")
jsonl.group_by(.k,.v,excess(.mean),reject_split_ties(1))
jsonl.above(.mean,same_metric(.phase == "old"))
jsonl.at_least(.count,same_metric(.phase == $prev))"#;
    let t = Template::compile(script)?;
    assert!(t.bind(&["prev=other"]).is_err());
    let p = t.bind(&["prev=old"])?;
    let data = br#"{"k":"a","phase":"old","v":5}
{"k":"b","phase":"new","v":8}
{"k":"a","phase":"new","v":6}
{"k":"a","phase":"new","v":7}
{"k":"b","phase":"old","v":6}
{"k":"b","phase":"old","v":6}"#
        .as_slice();
    let r: Value = serde_json::from_slice(&p.run(data)?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"a","sum":13,"count":2,"thresholds":{
            "mean":{"numerator":5,"denominator":1},"count":1}}])
    );
    let hits = Template::compile(&script.replace(".k,.v,", ".k,indicator(.v > 5),"))?
        .bind(&["prev=old"])?;
    let r: Value = serde_json::from_slice(&hits.run(data)?)?;
    assert_eq!(r["top"][0]["key"], "a");
    assert_eq!(r["top"][0]["sum"], 2);
    let count = Program::compile(
        r#"jsonl.equals(.phase,"new")
jsonl.group_by(.k,.v,excess(.count),1,count_if(.v > 5))
jsonl.above(.count,same_metric(.phase == "old"))"#,
    )?;
    let r: Value = serde_json::from_slice(&count.run(data)?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"a","sum":13,"count":2,"thresholds":{"count":0}}])
    );
    let by_count = Program::compile(
        r#"jsonl.equals(.phase,"new")
jsonl.count_by(.k,1)
jsonl.above(.count,same_metric(.phase == "old"))"#,
    )?;
    assert_eq!(by_count.counts(data)?.groups, 1);
    Ok(())
}

#[test]
fn prior_count_precedes_cutoff_and_ties() -> Result<()> {
    use serde_json::{json, Value};
    let data = br#"{"period":1,"k":"a","n":10}
{"period":2,"k":"b","n":35}
{"period":1,"k":"b","n":8}
{"period":2,"k":"a","n":20}
{"period":1,"k":"b","n":12}"#;
    let base = "jsonl.equals(.period,2)
jsonl.group_by(.k,.n,growth_rate(.sum),1)
jsonl.above(.sum,same_metric(.period == 1))";
    let source = format!("{base}\njsonl.at_least(.prior_count,$samples)");
    let t = Template::compile(&source)?;
    let filtered = t.bind(&["samples=2"])?;
    assert_eq!(
        filtered.report_spec().unwrap().min_prior_count,
        Some(GroupBound::AtLeast(2))
    );
    let (a, b) = data.split_at(data.iter().position(|c| *c == b'\n').unwrap() + 1);
    let report: Value = serde_json::from_slice(&filtered.run_parts(
        [InputPart::new(a), InputPart::new(b)],
        JsonIntegers::Numbers,
    )?)?;
    assert_eq!(
        report["top"],
        json!([{"key":"b","count":1,"sum":35,"prior_count":2,"thresholds":{"sum":20}}])
    );
    assert_eq!(report["prior_matched"], 3);
    assert_eq!(report["min_prior_count"], 2);
    assert_eq!(report["groups"], 1);
    assert_eq!(t.bind(&["samples=3"])?.counts(data.as_slice())?.groups, 0);
    let strict = Program::compile(&format!("{base}\njsonl.above(.prior_count,2)"))?;
    assert_eq!(strict.counts(data.as_slice())?.groups, 0);
    let tied = std::str::from_utf8(data)?.replace("35", "40");
    let guarded = base.replace("),1)", "),reject_split_ties(1))");
    assert!(Program::compile(&guarded)?.counts(tied.as_bytes()).is_err());
    let check = format!("{guarded}\njsonl.at_least(.prior_count,2)");
    assert_eq!(Program::compile(&check)?.counts(tied.as_bytes())?.groups, 1);
    // The prior floor must never suppress a broken key set, invalid
    // growth denominator or invalid final sum in a discarded group.
    let text = std::str::from_utf8(data)?;
    for bad in [
        text.replacen("\"a\"", "\"c\"", 1),
        text.replacen(":10", ":0", 1),
        format!("{text}\n{{\"period\":2,\"k\":\"a\",\"n\":9223372036854775807}}"),
    ] {
        assert!(filtered.run(bad.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn prior_count_checks_the_prior_predicate() -> Result<()> {
    use serde_json::Value;
    // A lower bound on .amount comes from the period being counted.
    let past = Template::compile(
        "jsonl.equals(.period,$now:int)
jsonl.at_least(.amount,.period)
jsonl.group_by(.k,.amount,.sum,1,count_if(.amount == 2))
jsonl.above(.sum,same_metric(.period == $old:int))
jsonl.at_least(.prior_count,1)",
    )?;
    past.bind(&["now=3", "old=1"])?;
    let err = past.bind(&["now=1", "old=3"]).err().unwrap();
    assert!(
        err.to_string().contains(".prior_count cannot be positive"),
        "{err}"
    );

    let src = "jsonl.equals(.period,2)
jsonl.group_by(.k,.n,.sum,1,count_if(.period == $phase: int))
jsonl.above(.sum,same_metric(.period == $old: int))
jsonl.at_least(.prior_count,$n)";
    let t = Template::compile(src)?;
    let rows = br#"{"k":"a","period":1,"n":3}
{"k":"a","period":2,"n":4}"#
        .as_slice();
    let check = |phase: &str, n: &str| t.bind(&[phase, "old=1", n]);
    let ok = check("phase=1", "n=1")?;
    let item = |p: Program| -> Result<Value> {
        let report: Value = serde_json::from_slice(&p.run(rows)?)?;
        Ok(report["top"][0].clone())
    };
    let past = item(ok)?;
    assert_eq!(past["count"], 0);
    assert_eq!(past["prior_count"], 1);
    assert!(check("phase=2", "n=1").is_err());
    let current = item(check("phase=2", "n=0")?)?;
    assert_eq!(current["count"], 1);
    assert_eq!(current["prior_count"], 0);
    // Binding the upper endpoint must recheck the prior population.
    let history = "jsonl.require_range(.n,0,$max)
jsonl.equals(.period,2)
jsonl.group_by(.k,.n,.sum,1,count_if(.n >= 3))
jsonl.above(.sum,same_metric(.period == 1))
jsonl.at_least(.prior_count,1)";
    let t = Template::compile(history)?;
    let err = t.bind(&["max=2"]).err().unwrap();
    assert!(err.to_string().contains(".prior_count cannot be positive"));
    assert_eq!(item(t.bind(&["max=4"])?)?["prior_count"], 1);
    let base = src
        .replace("$phase: int", "2")
        .replace("$old: int", "1")
        .replace("$n", "1");
    assert!(Template::compile(&base).is_err());
    assert!(Template::compile(&base.replace(".period == 2", ".period > 1")).is_err());

    // Comparing counts can require a current hit even without a fixed
    // count floor. The prior period uses its own equality in the proof.
    let src = "jsonl.equals(.period,$now:int)\njsonl.at_least(.limit,2)\njsonl.group_by(.k,.n,.count,1,count_if(.period > .limit))";
    let growing = Template::compile(&format!(
        "{src}\njsonl.above(.count,same_metric(.period == $old:int))"
    ))?;
    let prior = Template::compile(&format!(
        "{src}\njsonl.above(.sum,same_metric(.period == $old:int))\njsonl.at_least(.prior_count,1)"
    ))?;
    let months = ["now=3", "old=2"];
    let reversed = ["now=2", "old=3"];
    growing.bind(&months)?;
    assert!(growing.bind(&reversed).is_err());
    prior.bind(&reversed)?;
    assert!(prior.bind(&months).is_err());
    Ok(())
}

#[test]
fn prior_count_checks_population_and_budget() -> Result<()> {
    let a = "jsonl.equals(.p,2)\njsonl.group_by(.k,.v,.sum,all)";
    let compare = "\njsonl.above(.sum,same_metric(.p == 1))";
    let rule = format!("{a}\njsonl.at_least(.prior_count,2)");
    for bad in [
            rule.clone(),
            format!("{rule}\njsonl.above(.sum,per_group(.budget))"),
            format!("{rule}\njsonl.above(.mean,per_group(ratio(.sum,.n)))"),
            format!("{rule}{compare}\njsonl.above(.prior_count,1)"),
            format!("{rule}{compare}\njsonl.above(.mean,same_metric($other))"),
            format!("{rule}\njsonl.above(.sum,same_metric($a))\njsonl.at_least(.count,per_group($b))"),
            format!("{rule}{compare}\njsonl.require_range(.sum,1,50)"),
            format!("{rule}{compare}").replace("group_by(.k,.v,.sum", "sum_by(.k,.v"),
            format!("{rule}{compare}").replace(".prior_count,2", ".prior_count,ratio(1,2)"),
            format!("{rule}{compare}").replace(".prior_count,2", ".prior_count,500000"),
            format!("jsonl.require_pairs(.id:int)\n{rule}{compare}").replace(".prior_count,2", ".prior_count,250001"),
            "jsonl.equals(.p,2)\njsonl.count_by(.k,1)\njsonl.above(.count,same_metric(.p == 1))\njsonl.at_least(.prior_count,250000)".to_owned(),
        ] {
            assert!(Template::compile(&bad).is_err(),"{bad}");
        }
    let typed =
        format!("{a}{compare}\njsonl.above(.prior_count,$n: int)\njsonl.at_least(.count,$current)");
    let t = Template::compile(&typed)?;
    t.bind(&["n=499997", "current=2"])?;
    for bad in ["-1", "499998", "500000", "1.0", "9223372036854775807"] {
        assert!(
            t.bind(&[&format!("n={bad}"), "current=2"]).is_err(),
            "{bad}"
        );
    }
    // Binding a shared parameter must not incorrectly apply two independent stand-ins.
    let both = Template::compile(&typed.replace("$current", "$n"))?;
    both.bind(&["n=249999"])?;
    assert!(both.bind(&["n=250000"]).is_err());

    // Both periods can separately reach two receipts, but the same
    // three numbers cannot serve four globally unique observations.
    let samples = format!("{rule}{compare}\njsonl.above(.count,1)");
    let range = "jsonl.require_range(.id,1,$last)";
    let shared = format!("jsonl.require_unique(.id:int,.k:text)\n{range}\n{samples}");
    let ids = Template::compile(&shared)?;
    ids.bind(&["last=4"])?;
    let err = ids.bind(&["last=3"]).err().unwrap();
    assert!(err.to_string().contains("together cannot exceed 3"));
    ids.bind(&["last=4"])?;
    let complete = format!("jsonl.require_range(.id,1,3,\"complete\")\n{samples}");
    let err = Program::compile(&complete).err().unwrap();
    assert!(err.to_string().contains("together cannot exceed 3"));

    // From two to three is exactly 50%. Check after binding the
    // denominator, even when its stand-in would make the rule impossible.
    let growth = "jsonl.equals(.p,2)
jsonl.group_by(.k,.v,growth_rate(.count),1)
jsonl.above(.count,same_metric(.p == 1))
jsonl.at_least(.prior_count,2)
jsonl.at_most(.count,3)
jsonl.at_least(.growth_rate,ratio(1,$d))";
    let rate = Template::compile(growth)?;
    rate.bind(&["d=2"])?;
    let err = rate.bind(&["d=1"]).err().unwrap();
    assert!(err.to_string().contains("need at least 4"));
    rate.bind(&["d=3"])?;
    let strict = growth.replace("at_least(.growth_rate", "above(.growth_rate");
    let rate = Template::compile(&strict)?;
    assert!(rate.bind(&["d=2"]).is_err());
    rate.bind(&["d=3"])?;
    let huge = growth.replace("1,$d", "9223372036854775807,4294967295");
    let err = Template::compile(&huge).err().unwrap();
    assert!(err.to_string().contains("required by .growth_rate"));

    // An unresolved rate must not hide an impossible fixed count.
    assert!(Template::compile(&growth.replace("prior_count,2", "prior_count,3")).is_err());

    // Count growth needs a positive base, even when the prior
    // conditional count can be zero. An absolute increase can start at zero.
    let hits = "jsonl.equals(.p,2)
jsonl.group_by(.k,.v,growth_rate(.count),1,count_if(.p == 2))
jsonl.above(.count,same_metric(.p == 1))";
    assert!(Template::compile(hits).is_err());
    Template::compile(&hits.replace("growth_rate", "excess"))?;

    // Period-local numbering, including an alias, allows IDs to restart.
    let reset = shared.replace(".k:text", ".k:text,.p:int");
    let rows = br#"{"p":1,"k":"a","id":1,"v":4}
{"p":1,"k":"a","id":2,"v":6}
{"p":2,"k":"a","id":1,"v":9}
{"p":2,"k":"a","id":2,"v":11}"#;
    let reset = Template::compile(&reset)?.bind(&["last=2"])?;
    assert_eq!(reset.counts(rows.as_slice())?.groups, 1);
    let alias = shared.replace(".k:text", ".k:text,.cycle:int").replace(
        "jsonl.equals(.p,2)",
        "jsonl.equals(.cycle,.p)\njsonl.equals(.p,2)",
    );
    Template::compile(&alias)?.bind(&["last=2"])?;
    let paired = shared.replace("require_unique", "require_pairs");
    Template::compile(&paired)?.bind(&["last=2"])?;
    Ok(())
}

#[test]
fn prior_count_uses_checked_report_counts() -> Result<()> {
    use serde_json::{json, Value};
    let rows = br#"{"k":"a","n":7}
{"k":"b","n":2}
{"k":"b","n":3}"#
        .as_slice();
    let make = |body: &str| -> Result<String> {
        let p = Program::compile(&format!("{body}\njsonl.report(\"quote_wide\")"))?;
        Ok(format!("prev={}", String::from_utf8(p.run(rows)?)?))
    };
    let full = make("jsonl.group_by(.k,.n,.mean,all)")?;
    let sums = make("jsonl.sum_by(.k,.n,all)")?;
    let script = "jsonl.group_by(.k,.n,.sum,1)
jsonl.at_least(.prior_count,2)
jsonl.at_least(.sum,same_metric($prev))";
    let t = Template::compile(script)?;
    assert!(t.bind(&[&sums]).is_err());
    let bound = format!("{script}\njsonl.at_least(.count,per_group($prev))\njsonl.at_least(.mean,same_metric($prev))");
    let p = Template::compile(&bound)?.bind(&[&full])?;
    let r: Value = serde_json::from_slice(&p.run(rows)?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"b","count":2,"sum":5,"prior_count":2,
            "thresholds":{"sum":5,"count":2,"mean":{"numerator":5,"denominator":2}}}])
    );
    let counts = make("jsonl.count_by(.k,all)")?;
    let simple = Template::compile("jsonl.count_by(.k,all)\njsonl.at_least(.count,same_metric($prev))\njsonl.above(.prior_count,1)")?;
    let r: Value = serde_json::from_slice(&simple.bind(&[&counts])?.run(rows)?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"b","count":2,"prior_count":2,"thresholds":{"count":2}}])
    );
    assert_eq!(r["min_prior_count"], json!({"above":1}));
    let separate = script.replace(".prior_count,2", ".prior_count,500000");
    assert_eq!(
        Template::compile(&separate)?
            .bind(&[&full])?
            .counts(rows)?
            .groups,
        0
    );
    assert!(t
        .bind(&[&full])?
        .counts(br#"{"k":"b","n":7}"#.as_slice())
        .is_err());
    Ok(())
}

#[test]
fn prior_rows_check_every_group_before_ranking() -> Result<()> {
    let script = "jsonl.equals(.cycle,2)
jsonl.group_by(.k,.v,growth_rate(.sum),reject_split_ties(1))
jsonl.at_least(.count,2)
jsonl.above(.sum,same_metric(.cycle == 1))";
    let p = Program::compile(script)?;
    let rows = r#"{"cycle":1,"k":"a","v":4}
{"cycle":2,"k":"a","v":8}
{"cycle":2,"k":"a","v":0}"#;
    assert_eq!(p.counts(rows.as_bytes())?.groups, 1);
    for data in [
        String::new(),
        rows.replace("\"cycle\":1", "\"cycle\":0"),
        rows.replace("\"cycle\":2", "\"cycle\":0"),
        rows.replacen("\"a\"", "\"b\"", 1),
        format!("{rows}\n{}", r#"{"cycle":1,"k":"hidden","v":1}"#),
        format!("{rows}\n{}", r#"{"cycle":2,"k":"hidden","v":1}"#),
        format!(
            "{rows}\n{}",
            r#"{"cycle":1,"k":"b","v":0}
{"cycle":2,"k":"b","v":1}"#
        ),
        format!(
            "{rows}\n{}",
            r#"{"cycle":1,"k":"a","v":9223372036854775807}"#
        ),
    ] {
        assert!(p.run(data.as_bytes()).is_err(), "{data}");
        assert!(p.counts(data.as_bytes()).is_err(), "{data}");
    }
    let range = script.replace(
        "jsonl.at_least",
        "jsonl.require_range(.sum,5,10)\njsonl.at_least",
    );
    assert!(Program::compile(&range)?.counts(rows.as_bytes()).is_err());
    let tie = format!("{rows}\n{}", rows.replace("\"a\"", "\"b\""));
    let error = p.counts(tie.as_bytes()).unwrap_err();
    assert!(error.downcast_ref::<SplitTie>().unwrap().by_growth_rate);
    let net = Program::compile(
        "jsonl.equals(.cycle,2)
jsonl.sum_by(.k,.v,1)
jsonl.above(.sum,same_metric(.cycle == 1))",
    )?;
    let refund = format!("{rows}\n{}", r#"{"cycle":1,"k":"a","v":-4}"#);
    assert_eq!(net.counts(refund.as_bytes())?.groups, 1);
    Ok(())
}

#[test]
fn prior_rows_must_survive_upstream_selection() -> Result<()> {
    let script = "jsonl.equals(.cycle,3)
jsonl.group_by(.k,.v,.mean,1)
jsonl.above(.mean,same_metric(.cycle == 2))";
    for bad in [
        script.replace("jsonl.equals(.cycle,3)", ""),
        script.replace("equals(.cycle,3)", "at_least(.cycle,3)"),
        script.replace("== 2", "== 3"),
        script.replace("== 2", ">= 2"),
        script.replace("== 2", "== .v"),
        script.replace("== 2", "== \"2\""),
        script.replace(".k,.v", ".cycle:int,.v"),
        format!("{script}\njsonl.above(.count,same_metric(.cycle == 1))"),
        format!("jsonl.equals(.x,3)\n{script}\njsonl.above(.count,same_metric(.x == 2))"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let select = "jsonl.at_least(.cycle,2)\njsonl.select(.k:text,.v:int,.cycle:int)";
    let receiver = script.replace("== 2", "== $old: int");
    let sender = Program::compile(select)?;
    let t = Template::compile_preserving_matches(&receiver, &sender, JsonIntegers::Numbers)?;
    t.bind(&["old=2"])?;
    for bad in ["old=1", "old=3", "old=abc"] {
        assert!(t.bind(&[bad]).is_err());
    }
    let current = Program::compile(&select.replace("at_least(.cycle,2)", "equals(.cycle,3)"))?;
    assert!(Program::compile_preserving_matches(script, &current, JsonIntegers::Numbers).is_err());
    Ok(())
}

#[test]
fn same_metric_checks_only_the_requested_measures() -> Result<()> {
    use serde_json::{json, Value};
    let rows = include_bytes!("../examples/usage.jsonl").as_slice();
    let make = |field| -> Result<String> {
        let p = Program::compile(&format!(
            "jsonl.group_by(.tool,.{field},.sum,all)\njsonl.report(\"quote_wide\")"
        ))?;
        Ok(format!("old={}", String::from_utf8(p.run(rows)?)?))
    };
    let units = make("units")?;
    let durations = make("duration_ms")?;
    let src = "jsonl.sum_by(.tool,.duration_ms,1)\njsonl.above(.sum,same_metric($old: report))";
    let t = ReportTemplate::compile(src)?;
    let (p, _, hash) = t.bind(&[&durations], JsonIntegers::Numbers)?;
    assert_eq!(p.counts(rows)?.groups, 0);
    assert!(
        p.report_spec().unwrap().per_group[0]
            .reference
            .as_ref()
            .unwrap()
            .same_metric
    );
    assert!(t.bind(&[&units], JsonIntegers::Numbers).is_err());
    let cross_column = src.replace("same_metric", "per_group");
    let loose = ReportTemplate::compile(&cross_column)?;
    let (_, _, other) = loose.bind(&[&durations], JsonIntegers::Numbers)?;
    assert_ne!(hash, other);
    let (wrong, _, _) = loose.bind(&[&units], JsonIntegers::Numbers)?;
    let out: Value = serde_json::from_slice(&wrong.run(rows)?)?;
    assert_eq!(
        out["top"],
        json!([{"key":"build","sum":200,"thresholds":{"sum":8}}])
    );
    assert!(out["per_group"][0]["reference"]
        .get("same_metric")
        .is_none());

    // A count over the same rows is independent of the other summand.
    // Reuse one report for a separately approved cross-column bound.
    let both = "jsonl.group_by(.tool,.duration_ms,.mean,1)
jsonl.above(.sum,per_group($old))
jsonl.at_least(.count,same_metric($old))";
    let m = Template::compile(both)?.bind(&[&units])?;
    let spec = m.report_spec().unwrap();
    assert!(!spec.per_group[0].reference.as_ref().unwrap().same_metric);
    assert!(spec.per_group[1].reference.as_ref().unwrap().same_metric);
    let mean = Template::compile(&format!("{both}\njsonl.above(.mean,same_metric($old))"))?;
    assert!(mean.bind(&[&units]).is_err());
    assert_eq!(mean.bind(&[&durations])?.counts(rows)?.groups, 0);
    for invalid in [
        src.replace("$old: report", ".column"),
        src.replace("$old: report", "$old: int"),
        src.replace("$old: report", "ratio(.total,.count)"),
        both.replace(".duration_ms", "totals(.duration_ms,.n)"),
    ] {
        assert!(Template::compile(&invalid).is_err(), "{invalid}");
    }
    Ok(())
}

#[test]
fn reference_measures_follow_typed_keys() -> Result<()> {
    use serde_json::{json, Value};
    let check = |source: &str, rows: &str, field: &str, changed: Value| -> Result<()> {
        let prior = Program::compile(&format!("{source}\njsonl.report(\"quote_wide\")"))?;
        let good: Value = serde_json::from_slice(&prior.run(rows.as_bytes())?)?;
        let mut bad = good.clone();
        bad["top"][0][field] = changed;
        let measure = if field == "key" { "count" } else { field };
        for mode in ["same_metric", "per_group"] {
            let program =
                Template::compile(&format!("{source}\njsonl.above(.{measure},{mode}($old))"))?;
            let bind = |report: &Value| program.bind(&[&format!("old={report}")]);
            assert!(bind(&bad).is_err(), "{mode}: {bad}");
            let original = bind(&good)?;
            assert_eq!(original.counts(rows.as_bytes())?.groups, 0);
        }
        Ok(())
    };

    // Even with no count, a subtotal for a fixed price must be an exact
    // multiple of that price. Both groups must fit in the matched rows.
    let amounts = r#"{"price":-3}
{"price":-3}
{"price":0}"#;
    let prices = "jsonl.sum_by(.price:int,.price,all)";
    check(prices, amounts, "sum", json!(-1))?;
    let refunds = "{\"price\":-3}\n{\"price\":-3}";
    check(prices, refunds, "sum", json!(-5))?;
    check(prices, refunds, "sum", json!(-9))?;
    check(
        "jsonl.max_by(.price:int,.price,all)",
        refunds,
        "max",
        json!(-2),
    )?;

    let rows = "{\"state\":\"late\",\"ms\":7,\"limit\":5,\"fee\":0}\n".repeat(2);
    check(
        "jsonl.group_by([.state,.ms:int],indicator(.state == \"late\"),.mean,all)",
        &rows,
        "sum",
        json!(1),
    )?;
    check(
        "jsonl.group_by([.limit:int,.ms:int],.fee,.sum,all,count_if(.ms > .limit))",
        &rows,
        "count",
        json!(1),
    )?;
    check(
        "jsonl.group_by(.ms:int,.fee,.sum,all,count_if(.ms == 6))",
        &rows,
        "count",
        json!(1),
    )?;

    // The key and measures can have the right types and still contradict
    // the prior report. Check both directions of a column bound.
    let unit = r#"{"unit":"JPY","paid":99,"cap":100}"#;
    check(
        "jsonl.equals(.unit,\"JPY\")\njsonl.count_by(.unit,all)",
        unit,
        "key",
        json!("USD"),
    )?;
    check(
        "jsonl.above(.cap,.paid)\njsonl.count_by([.paid:int,.cap:int],all)",
        unit,
        "key",
        json!([100, 99]),
    )?;
    check(
        "jsonl.require_range(.cap,1,100)\njsonl.count_by(.cap:int,all)",
        unit,
        "key",
        json!(101),
    )?;
    check(
        "jsonl.require_range(.paid,0,.cap)\njsonl.max_by([.unit,.cap:int],.paid,all)",
        unit,
        "max",
        json!(101),
    )?;
    check(
        "jsonl.require_range(.cap,.paid,200)\njsonl.sum_by(.cap:int,.paid,all)",
        unit,
        "sum",
        json!(101),
    )?;
    check(
        "jsonl.above(.cap,.paid)\njsonl.group_by(.cap:int,.paid,.sum,all)",
        unit,
        "sum",
        json!(100),
    )?;
    check(
        "jsonl.above(.paid,.cap)\njsonl.group_by(.cap:int,.paid,.sum,all)",
        r#"{"cap":1,"paid":2}"#,
        "key",
        json!(i64::MAX.to_string()),
    )?;

    // Each requirement needs a possible row, not a distinct group. The
    // same input can satisfy both, or each can select a different row.
    let required = r#"jsonl.require_row(.k == "x",.ms > .cap)
jsonl.require_row(.k == "y",.ms == 1)
jsonl.require_row(.k == "x",.ms == 4)
jsonl.require_row(.ms == 1)"#;
    let data = r#"{"k":"x","ms":4,"cap":2}
{"k":"y","ms":1,"cap":3}"#;
    for (group, field, wrong) in [
        ("jsonl.max_by(.k,.ms,all)", "max", 0),
        (
            "jsonl.group_by(.k,indicator(.ms > .cap),.sum,all)",
            "sum",
            0,
        ),
        (
            "jsonl.group_by(.k,.ms,.count,all,count_if(.ms > .cap))",
            "count",
            0,
        ),
    ] {
        check(&format!("{required}\n{group}"), data, field, json!(wrong))?;
    }
    let hidden = format!("{required}\njsonl.equals(.k,\"y\")\njsonl.sum_by(.k,.ms,all)");
    let producer = Program::compile(&format!("{hidden}\njsonl.report(\"quote_wide\")"))?;
    let report = String::from_utf8(producer.run(data.as_bytes())?)?;
    // The required x row was filtered out. Only y needs a visible group.
    Template::compile("jsonl.sum_by(.k,.ms,all)\njsonl.above(.sum,per_group($old))")?
        .bind(&[&format!("old={report}")])?;

    // Only the second required row must be in a visible group. Its
    // exact build satisfies the filter even when another row is hidden.
    check(
        r#"jsonl.require_row(.build == 6)
jsonl.require_row(.ext == "js",.bytes == 40,.build == 7)
jsonl.equals(.build,7)
jsonl.max_by(.ext,.bytes,all)"#,
        r#"{"ext":"js","bytes":40,"build":7}
{"ext":"txt","bytes":1,"build":6}"#,
        "max",
        json!(60),
    )?;
    // The chain forces the strict filter. The weaker direction can
    // be satisfied at equality by the omitted record alone.
    let filtered = r#"jsonl.require_row(.a >= .b,.b > .c,.fee == 4)
jsonl.above(.a,.c)
jsonl.sum_by(.k,.fee,all)"#;
    let rows = r#"{"k":"x","a":2,"b":2,"c":1,"fee":4}
{"k":"x","a":1,"b":1,"c":1,"fee":0}"#;
    check(filtered, rows, "sum", json!(0))?;
    let weaker = filtered.replace(".b > .c,.fee == 4", ".b >= .c,.fee == 0");
    let producer = Program::compile(&format!("{weaker}\njsonl.report(\"quote_wide\")"))?;
    let report = String::from_utf8(producer.run(rows.as_bytes())?)?;
    // The current report has no row filter. Only the historical one applies.
    Template::compile("jsonl.sum_by(.k,.fee,all)\njsonl.above(.sum,per_group($old))")?
        .bind(&[&format!("old={report}")])?;

    // A required payment of 100 must pass a positive bill filter.
    // An independent cap of 90 also places that row above its limit.
    let paid = r#"{"tool":"build","v":100,"bill":100,"limit":80}
{"tool":"free","v":0,"bill":0,"limit":0}"#;
    for rule in [
        "jsonl.require_range(.v,0,.bill)\njsonl.above(.bill,0)",
        "jsonl.require_range(.limit,0,90)\njsonl.above(.v,.limit)",
    ] {
        check(
            &format!("jsonl.require_row(.v == 100)\n{rule}\njsonl.sum_by(.tool,.v,all)"),
            paid,
            "sum",
            json!(300),
        )?;
    }
    // Batch 8 cannot be billed on day 7. The first group is too
    // early, so its temporary upper bound must not survive into day 8.
    let usage = r#"jsonl.require_row(.batch == 8,.units == 100)
jsonl.require_range(.batch,1,.day)
jsonl.at_least(.day,7)
jsonl.sum_by(.day:int,.units,all)"#;
    let data = r#"{"day":7,"batch":7,"units":300}
{"day":8,"batch":8,"units":100}
{"day":1,"batch":1,"units":0}"#;
    let prior = Program::compile(&format!("{usage}\njsonl.report(\"quote_wide\")"))?;
    let mut previous: Value = serde_json::from_slice(&prior.run(data.as_bytes())?)?;
    let query =
        Template::compile("jsonl.sum_by(.day:int,.units,all)\njsonl.above(.sum,per_group($old))")?;
    let bind = |report: &Value| query.bind(&[&format!("old={report}")]);
    let original = bind(&previous)?;
    let current = br#"{"day":8,"units":200}
{"day":7,"units":80}"#;
    let result: Value = serde_json::from_slice(&original.run(current.as_slice())?)?;
    assert_eq!(
        result["top"],
        json!([{"key":8,"sum":200,"thresholds":{"sum":100}}])
    );
    previous["top"][0]["key"] = json!(8);
    previous["top"][1]["key"] = json!(7);
    let err = bind(&previous).err().expect("batch on an earlier day");
    assert!(format!("{err:#}").contains("reference require_row 1"));
    // Without the day restriction the swap is feasible.
    previous.as_object_mut().unwrap().remove("require_ranges");
    bind(&previous)?;

    // Both limits are per row. Propagate through a field missing
    // from the report, without using today's value or grouping rules.
    check(
        "jsonl.require_range(.units,0,.allowed)\njsonl.require_range(.allowed,0,.budget)\njsonl.sum_by(.budget:int,.units,all)",
        r#"{"budget":50,"allowed":45,"units":40}"#,
        "sum",
        json!(51),
    )?;
    check(
        r#"jsonl.require_row(.ext == "js",.limit == 40)
jsonl.require_range(.bytes,0,.limit)
jsonl.max_by(.ext,.bytes,all)"#,
        r#"{"ext":"js","limit":40,"bytes":40}"#,
        "max",
        json!(90),
    )?;

    // The same report parameter can now contain a different ceiling.
    // At equality the required row can stay outside the ranking.
    let source = r#"jsonl.require_row(.v == 100)
jsonl.require_range(.limit,0,$cap)
jsonl.above(.v,.limit)
jsonl.sum_by(.tool,.v,all)
jsonl.report("quote_wide")"#;
    let rows = br#"{"tool":"build","v":300,"limit":80}
{"tool":"build","v":100,"limit":100}"#;
    let template = Template::compile(source)?;
    let valid = template.bind(&["cap=100"])?.run(rows.as_slice())?;
    let mut history: Value = serde_json::from_slice(&valid)?;
    let query = Template::compile("jsonl.sum_by(.tool,.v,all)\njsonl.above(.sum,per_group($old))")?;
    let bind = |report: &Value| query.bind(&[&format!("old={report}")]);
    bind(&history)?;
    history["require_ranges"][0]["max"] = json!(99);
    let error = bind(&history).err().expect("required payment must match");
    assert!(format!("{error:#}").contains("reference require_row 1"));
    bind(&serde_json::from_slice(&valid)?)?;

    // Swapping just the counts can hide an increase in the mean.
    // A test and a release cannot share the group's only record.
    let stages = r#"jsonl.require_row(.tool == "build",.stage == "test")
jsonl.require_row(.tool == "build",.stage == "release")"#;
    let data = br#"{"tool":"build","stage":"test","units":50}
{"tool":"build","stage":"release","units":50}
{"tool":"lint","stage":"other","units":300}"#;
    let history = |rules: &str, group: &str, rows: &[u8]| -> Result<Value> {
        let producer =
            Program::compile(&format!("{rules}\n{group}\njsonl.report(\"quote_wide\")"))?;
        Ok(serde_json::from_slice(&producer.run(rows)?)?)
    };
    let means = "jsonl.group_by(.tool,.units,.mean,all)";
    let original = history(stages, means, data)?;
    let mut changed = original.clone();
    assert_eq!(changed["top"][1]["key"], "build");
    changed["top"][0]["count"] = json!(2);
    changed["top"][1]["count"] = json!(1);
    for mode in ["per_group", "same_metric"] {
        let template = Template::compile(&format!("{means}\njsonl.above(.mean,{mode}($old))"))?;
        let bind = |r: &Value| template.bind(&[&format!("old={r}")]);
        let err = bind(&changed).err().expect("two stages in one row");
        assert!(format!("{err:#}").contains("distinct .stage"));
        let current = b"{\"tool\":\"build\",\"units\":75}\n{\"tool\":\"lint\",\"units\":10}";
        assert_eq!(bind(&original)?.counts(current.as_slice())?.groups, 1);
        // Another requirement can share the one record with the test.
        let shared = stages.replace(".stage == \"release\"", ".units == 100");
        let rows = br#"{"tool":"build","stage":"test","units":100}
{"tool":"lint","stage":"other","units":0}
{"tool":"lint","stage":"other","units":300}"#;
        bind(&history(&shared, means, rows)?)?;
    }

    // Build needs two rows. A subtotal of 80 could fit two 40s,
    // but lint would need at least two more rows to reach 140.
    let costs = "jsonl.sum_by(.tool,.units,all)";
    let records = br#"{"tool":"build","stage":"test","units":60}
{"tool":"build","stage":"release","units":80}
{"tool":"lint","stage":"other","units":80}"#;
    let rules = format!("jsonl.require_range(.units,40,80)\n{stages}");
    let original = history(&rules, costs, records)?;
    let mut moved = original.clone();
    assert_eq!(original["top"][0]["key"], "build");
    moved["top"][0]["key"] = json!("lint");
    moved["top"][1]["key"] = json!("build");
    for mode in ["same_metric", "per_group"] {
        let template = Template::compile(&format!("{costs}\njsonl.above(.sum,{mode}($old))"))?;
        let bind = |value: &Value| template.bind(&[&format!("old={value}")]);
        let err = bind(&moved).err().expect("four rows in a three-row report");
        assert!(format!("{err:#}").contains("require_row 2 needs 2 rows for distinct .stage"));
        let today = br#"{"tool":"build","units":100}
{"tool":"lint","units":60}"#;
        assert_eq!(bind(&original)?.counts(today.as_slice())?.groups, 0);
    }

    // Two fields can use the same spare row. Two different groups cannot.
    let both = r#"jsonl.require_range(.units,1,2)
jsonl.require_row(.tool == "a",.stage == "test")
jsonl.require_row(.tool == "a",.stage == "release")
jsonl.require_row(.tool == "a",.slot == 1)
jsonl.require_row(.tool == "a",.slot == 2)
jsonl.require_row(.tool == "b",.stage == "test")
jsonl.require_row(.tool == "b",.stage == "release")"#;
    let rows = br#"{"tool":"a","stage":"test","slot":1,"units":1}
{"tool":"a","stage":"release","slot":2,"units":1}
{"tool":"b","stage":"test","slot":1,"units":1}
{"tool":"b","stage":"release","slot":2,"units":1}"#;
    let original = history(both, costs, rows)?;
    let mut short = original.clone();
    short["rows"] = json!(3);
    short["matched"] = json!(3);
    let template = Template::compile(&format!("{costs}\njsonl.above(.sum,same_metric($old))"))?;
    let bind = |value: &Value| template.bind(&[&format!("old={value}")]);
    bind(&original)?;
    let err = bind(&short).err().expect("one spare row assigned twice");
    assert!(format!("{err:#}").contains("require_row 6 needs 2 rows for distinct .stage"));

    // Conditional counts give a hit budget even when the group sizes
    // are unknown. The first declaration can share the test charge.
    let charges = r#"jsonl.require_row(.tool == "build",.stage == "test")
jsonl.require_row(.tool == "build",.stage == "test",.units > 0)
jsonl.require_row(.tool == "build",.stage == "release",.units > 0)"#;
    let conditional = "jsonl.group_by(.tool,.units,.sum,all,count_if(.units > 0))";
    let previous = history(charges, conditional, data)?;
    let mut swapped = previous.clone();
    assert_eq!(previous["top"][1]["key"], "build");
    swapped["top"][0]["count"] = json!(2);
    swapped["top"][1]["count"] = json!(1);
    let checked = Template::compile(&format!(
        "{conditional}\njsonl.above(.count,same_metric($prior))"
    ))?;
    let bind = |r: &Value| checked.bind(&[&format!("prior={r}")]);
    bind(&previous)?;
    let error = bind(&swapped).err().expect("two charges in one hit");
    assert!(format!("{error:#}").contains("require_row 3 needs 2 hits for distinct .stage"));
    bind(&previous)?;

    // A release that may be a refund does not spend another hit.
    let refunded = charges.replace(
        r#".stage == "release",.units > 0"#,
        r#".stage == "release""#,
    );
    let rows = br#"{"tool":"build","stage":"test","units":50}
{"tool":"build","stage":"release","units":-10}
{"tool":"lint","stage":"other","units":300}"#;
    bind(&history(&refunded, conditional, rows)?)?;

    // A test or release can belong to either singleton. Do not assign
    // both to the first group that passes the individual checks.
    let either = stages.replace(".tool == \"build\",", "");
    let rows = br#"{"tool":"build","stage":"test","units":50}
{"tool":"lint","stage":"release","units":50}"#;
    let old = history(&either, means, rows)?;
    Template::compile(&format!("{means}\njsonl.above(.mean,same_metric($old))"))?
        .bind(&[&format!("old={old}")])?;

    // A hidden stage and a non-hit can both be absent from the count.
    for (rules, aggregate) in [
        (format!("{stages}\njsonl.equals(.stage,\"test\")"), means),
        (
            stages.to_string(),
            "jsonl.group_by(.tool,.units,.sum,all,count_if(.stage == \"test\"))",
        ),
    ] {
        let old = history(&rules, aggregate, data)?;
        Template::compile(&format!("{aggregate}\njsonl.above(.sum,per_group($old))"))?
            .bind(&[&format!("old={old}")])?;
    }

    // Three distinct build numbers cannot fit in two rows. Keep them
    // exact even though the first two round to the same binary64 value.
    let builds = r#"jsonl.require_row(.target == "js",.build == 9007199254740992)
jsonl.require_row(.target == "js",.build == 9007199254740993)
jsonl.require_row(.target == "js",.build == 9007199254740994)"#;
    let rows = br#"{"target":"js","build":9007199254740992}
{"target":"js","build":9007199254740993}
{"target":"js","build":9007199254740994}
{"target":"css","build":1}
{"target":"css","build":2}"#;
    let counts = "jsonl.count_by(.target,all)";
    let mut prior = history(builds, counts, rows)?;
    let query = Template::compile(&format!("{counts}\njsonl.above(.count,same_metric($old))"))?;
    query.bind(&[&format!("old={prior}")])?;
    prior["top"][0]["key"] = json!("css");
    prior["top"][1]["key"] = json!("js");
    let err = query
        .bind(&[&format!("old={prior}")])
        .err()
        .expect("three required builds");
    assert!(format!("{err:#}").contains("distinct .build"));

    // Each amount fits on its own. Together they use two of three
    // records, leaving the bounded third amount to supply the rest.
    let amounts = r#"jsonl.require_range(.units,0,100)
jsonl.require_row(.tool == "build",.units == 60)
jsonl.require_row(.tool == "build",.units == 80)
jsonl.require_row(.stage == "test",.units == 60)"#;
    let records = br#"{"tool":"build","stage":"test","units":60}
{"tool":"build","stage":"release","units":80}
{"tool":"build","stage":"release","units":20}"#;
    let mut report = history(amounts, means, records)?;
    let compare = Template::compile(&format!("{means}\njsonl.above(.mean,same_metric($old))"))?;
    let check = |r: &Value| compare.bind(&[&format!("old={r}")]);
    for sum in [139, 140, 160, 240, 241] {
        report["top"][0]["sum"] = json!(sum);
        if (140..=240).contains(&sum) {
            check(&report)?;
        } else {
            let err = check(&report).err().expect("impossible remaining amount");
            assert!(format!("{err:#}").contains("required .units values in group sum"));
        }
    }

    // The hit count leaves the group size open. Two hits must both
    // cost 3, so a required 2 makes a subtotal of 6 impossible.
    let rules = r#"jsonl.require_range(.units,0,3)
jsonl.require_row(.tool == "build",.units == 2)
jsonl.require_row(.tool == "build",.units == 3)"#;
    let counted = "jsonl.group_by(.tool,.units,.sum,all,count_if(.units > 2))";
    let data = br#"{"tool":"build","units":2}
{"tool":"build","units":3}
{"tool":"lint","units":3}
{"tool":"lint","units":3}
{"tool":"lint","units":0}"#;
    let good = history(rules, counted, data)?;
    let mut swapped = good.clone();
    assert_eq!(swapped["top"][0]["sum"], 6);
    swapped["top"][0]["key"] = json!("build");
    swapped["top"][1]["key"] = json!("lint");
    let query = Template::compile(&format!("{counted}\njsonl.above(.sum,same_metric($old))"))?;
    let bind = |r: &Value| query.bind(&[&format!("old={r}")]);
    bind(&good)?;
    let err = bind(&swapped).err().expect("two hits leave no room for 2");
    assert!(format!("{err:#}").contains("required .units values in group sum 6"));
    bind(&good)?;

    // The amounts and hits fit separately. With a required 4, build
    // must use 2,4,4 to reach 10 with two hits. Lint can only use 2,4.
    // Neither can take the sixth row after the swap.
    let rules = r#"jsonl.require_range(.units,2,5)
jsonl.require_row(.tool == "build",.units == 2)
jsonl.require_row(.tool == "build",.units == 4)"#;
    let data = br#"{"tool":"build","units":2}
{"tool":"build","units":4}
{"tool":"lint","units":2}
{"tool":"lint","units":2}
{"tool":"lint","units":3}
{"tool":"lint","units":3}"#;
    let mut moved = history(rules, counted, data)?;
    bind(&moved)?;
    moved["top"][0]["key"] = json!("build");
    moved["top"][1]["key"] = json!("lint");
    let err = bind(&moved).err().expect("no place for the sixth row");
    assert!(format!("{err:#}").contains("too few places for all matched rows"));
    moved["rows"] = json!(5);
    moved["matched"] = json!(5);
    bind(&moved)?;

    // A required 1 and a sum of 3 need two rows in each group. Neither
    // group may spend the other's second row.
    let rules = r#"jsonl.require_range(.units,1,3)
jsonl.require_row(.tool == "build",.units == 1)
jsonl.require_row(.tool == "lint",.units == 1)"#;
    let data = br#"{"tool":"build","units":1}
{"tool":"build","units":2}
{"tool":"lint","units":1}
{"tool":"lint","units":2}"#;
    let mut report = history(rules, costs, data)?;
    let query = Template::compile(&format!("{costs}\njsonl.above(.sum,per_group($old))"))?;
    let bind = |r: &Value| query.bind(&[&format!("old={r}")]);
    bind(&report)?;
    report["rows"] = json!(3);
    report["matched"] = json!(3);
    let err = bind(&report).err().expect("missing fourth charge");
    assert!(format!("{err:#}").contains("required .units values in group sum 3"));

    // A required value can belong to a different group or to a hidden
    // record. Neither one has to contribute to the first group's sum.
    let either = amounts.replace(".tool == \"build\",", "");
    let split = br#"{"tool":"build","stage":"test","units":60}
{"tool":"build","stage":"test","units":60}
{"tool":"lint","stage":"release","units":80}
{"tool":"lint","stage":"release","units":80}"#;
    check(&history(&either, means, split)?)?;
    let filter = "jsonl.equals(.stage,\"test\")";
    let filtered = history(&format!("{amounts}\n{filter}"), means, records)?;
    Template::compile(&format!(
        "{filter}\n{means}\njsonl.above(.mean,same_metric($old))"
    ))?
    .bind(&[&format!("old={filtered}")])?;

    // The required subtotal exceeds i64. A negative third observation
    // brings it back into range, right at the lowest possible total.
    let large = r#"jsonl.require_row(.units == 9223372036854775807)
jsonl.require_row(.units == 9223372036854775806)"#;
    let rows = br#"{"tool":"a","units":9223372036854775807}
{"tool":"a","units":9223372036854775806}
{"tool":"a","units":-9223372036854775808}"#;
    let mut prior = history(large, means, rows)?;
    assert_eq!(prior["top"][0]["sum"], "9223372036854775805");
    check(&prior)?;
    prior["top"][0]["sum"] = json!("9223372036854775804");
    let err = check(&prior).err().expect("third amount below i64::MIN");
    assert!(format!("{err:#}").contains("required .units values in group sum"));

    // Reserve one known contribution, allowing the other to cancel it.
    let source = r#"jsonl.require_row(.fee == 1)
jsonl.require_range(.fee,-1,1)
jsonl.sum_by(.k,.fee,all)"#;
    let old = Program::compile(&format!("{source}\njsonl.report(\"quote_wide\")"))?;
    let rows = b"{\"k\":\"a\",\"fee\":1}\n{\"k\":\"a\",\"fee\":-1}";
    let mut report: Value = serde_json::from_slice(&old.run(rows.as_slice())?)?;
    let template = Template::compile(&format!("{source}\njsonl.above(.sum,same_metric($old))"))?;
    for sum in -2..=2 {
        report["top"][0]["sum"] = json!(sum);
        let possible = (-1..=1).any(|other| 1 + other == sum);
        assert_eq!(template.bind(&[&format!("old={report}")]).is_ok(), possible);
    }

    // A non-key test can be decided by the prior rows alone. A new
    // selection need not carry the same limits as the old one.
    for (filters, group, change, field, bad) in [
        (
            "jsonl.require_range(.ms,0,50)",
            "jsonl.group_by(.k,indicator(.ms > 50),.mean,all)",
            "mean",
            "sum",
            1,
        ),
        (
            "jsonl.require_range(.paid,0,.approved)\njsonl.at_least(.cap,.approved)",
            "jsonl.group_by(.k,indicator(.paid > .cap),.sum,all)",
            "sum",
            "sum",
            1,
        ),
        (
            "jsonl.equals(.kind,\"paid\")",
            "jsonl.group_by(.k,.paid,.sum,all,count_if(.kind == \"refund\"))",
            "count",
            "count",
            1,
        ),
        (
            "jsonl.equals(.ms,.approved)",
            "jsonl.group_by(.k,.paid,.count,all,count_if(.approved >= .ms))",
            "count",
            "count",
            0,
        ),
        (
            "jsonl.require_range(.ms,0,50)\njsonl.above(.cap,50)",
            "jsonl.group_by(.k,indicator(.cap == .ms),.sum,all)",
            "sum",
            "sum",
            1,
        ),
    ] {
        let row = r#"{"k":"x","ms":45,"cap":60,"approved":45,"paid":1,"kind":"paid"}"#;
        let producer =
            Program::compile(&format!("{filters}\n{group}\njsonl.report(\"quote_wide\")"))?;
        let good: Value = serde_json::from_slice(&producer.run(row.as_bytes())?)?;
        let mut wrong = good.clone();
        assert_ne!(good["top"][0][field], bad);
        wrong["top"][0][field] = json!(bad);
        let consumer =
            Template::compile(&format!("{group}\njsonl.above(.{change},per_group($old))"))?;
        let bind = |r: &Value| consumer.bind(&[&format!("old={r}")]);
        bind(&good)?;
        assert!(bind(&wrong).is_err(), "{wrong}");
        bind(&good)?;
    }

    // Two nonzero adjustments of +/-1 can cancel, but cannot add up
    // to one. Enumerate all possible sums and counts independently.
    let group = "jsonl.group_by(.account,.delta,.count,all,count_if(.delta == 0))";
    let producer = Program::compile(&format!(
        "jsonl.require_range(.delta,-1,1)\n{group}\njsonl.report(\"quote_wide\")"
    ))?;
    let rows = b"{\"account\":\"x\",\"delta\":1}\n{\"account\":\"x\",\"delta\":-1}";
    let mut prior: Value = serde_json::from_slice(&producer.run(rows.as_slice())?)?;
    let rule = Template::compile(&format!("{group}\njsonl.above(.count,same_metric($old))"))?;
    for total in -2..=2 {
        for hits in 0..=2 {
            let possible = (-1..=1).any(|a| {
                let b = total - a;
                (-1..=1).contains(&b) && i32::from(a == 0) + i32::from(b == 0) == hits
            });
            prior["top"][0]["count"] = json!(hits);
            prior["top"][0]["sum"] = json!(total);
            assert_eq!(
                rule.bind(&[&format!("old={prior}")]).is_ok(),
                possible,
                "{prior}"
            );
        }
    }

    // The threshold can vary from row to row. Two identical charges
    // can include both a hit and a miss, including for equality.
    for (op, hits) in [(">", 1), (">=", 2), ("==", 1)] {
        let rule = format!("jsonl.group_by(.k,.n,.sum,all,count_if(.n {op} .cap))");
        let rows = br#"{"k":"a","n":55,"cap":50}
{"k":"a","n":55,"cap":55}"#;
        let prior = history(
            "jsonl.require_range(.n,0,100)\njsonl.require_range(.cap,50,55)",
            &rule,
            rows,
        )?;
        assert_eq!(prior["top"][0]["count"], hits);
        Template::compile(&format!("{rule}\njsonl.above(.count,same_metric($old))"))?
            .bind(&[&format!("old={prior}")])?;
    }

    // The target is the left operand and part of each typed key.
    // api needs at least two runs to reach 150. Moving its one
    // on-time run to db makes db need two as well, to reach 100.
    let fast = "jsonl.group_by([.service,.target:int],.ms,.sum,all,count_if(.target >= .ms))";
    let attempts = br#"{"service":"api","ms":40,"target":50}
{"service":"api","ms":110,"target":50}
{"service":"db","ms":100,"target":60}"#;
    let good = history("jsonl.require_range(.ms,0,120)", fast, attempts)?;
    let mut wrong = good.clone();
    wrong["top"][0]["count"] = json!(0);
    wrong["top"][1]["count"] = json!(1);
    for mode in ["same_metric", "per_group"] {
        let rule = Template::compile(&format!("{fast}\njsonl.above(.count,{mode}($old))"))?;
        let bind = |r: &Value| rule.bind(&[&format!("old={r}")]);
        let error = bind(&wrong).err().expect("four runs in a three-row report");
        assert!(format!("{error:#}").contains("count_if needs at least 4 matched rows"));
        let today = br#"{"service":"api","ms":40,"target":50}
{"service":"db","ms":100,"target":60}"#;
        assert_eq!(bind(&good)?.counts(today.as_slice())?.groups, 0);
    }

    // Without any zero-valued records, a zero subtotal needs at
    // least two contributions. The other group already needs two.
    let units = "jsonl.group_by(.k,.n,.sum,all,count_if(.n == 0))";
    let data = br#"{"k":"a","n":-1}
{"k":"a","n":1}
{"k":"b","n":1}
{"k":"b","n":1}"#;
    let mut summary = history("jsonl.require_range(.n,-1,1)", units, data)?;
    let rule = Template::compile(&format!("{units}\njsonl.above(.sum,same_metric($old))"))?;
    rule.bind(&[&format!("old={summary}")])?;
    summary["rows"] = json!(3);
    summary["matched"] = json!(3);
    let error = rule
        .bind(&[&format!("old={summary}")])
        .err()
        .expect("no zero row");
    assert!(format!("{error:#}").contains("count_if needs at least 4 matched rows"));

    // Both groups could consume more rows, but neither can take
    // exactly one extra nonzero contribution without changing its sum.
    summary["top"][1]["sum"] = json!(1);
    summary["rows"] = json!(4);
    summary["matched"] = json!(4);
    for min in [-1, -2] {
        summary["require_ranges"][0]["min"] = json!(min);
        let error = rule
            .bind(&[&format!("old={summary}")])
            .err()
            .expect("one spare row");
        assert!(format!("{error:#}").contains("cannot fit 4 matched rows"));
    }
    // With -2 available, three extra misses can cancel (-2, 1, 1).
    // With only -1 and 1, extra misses still have to come in pairs.
    summary["rows"] = json!(6);
    summary["matched"] = json!(6);
    rule.bind(&[&format!("old={summary}")])?;
    summary["require_ranges"][0]["min"] = json!(-1);
    assert!(rule.bind(&[&format!("old={summary}")]).is_err());

    // One flexible group can absorb a spare row. Its zero is a miss.
    let mixed = "jsonl.group_by([.k,.t:int],.n,.sum,all,count_if(.t == .n))";
    let prior = history(
        "jsonl.require_range(.n,-1,1)",
        mixed,
        br#"{"k":"a","n":-1,"t":0}
{"k":"a","n":1,"t":0}
{"k":"b","n":0,"t":1}
{"k":"b","n":0,"t":1}"#,
    )?;
    Template::compile(&format!("{mixed}\njsonl.above(.count,per_group($old))"))?
        .bind(&[&format!("old={prior}")])?;

    // A subtotal of four in 1..=4 with no twos allows sizes 1, 2
    // and 4. Another group may be able to give up one row instead.
    let charges = "jsonl.group_by([.team,.rate:int],.amount,.sum,all,count_if(.amount == .rate))";
    let prior = history(
        "jsonl.require_range(.amount,1,4)",
        charges,
        br#"{"team":"a","rate":2,"amount":2}
{"team":"a","rate":2,"amount":2}
{"team":"b","rate":3,"amount":2}
{"team":"b","rate":3,"amount":2}
{"team":"b","rate":3,"amount":2}"#,
    )?;
    let today = br#"{"team":"a","rate":2,"amount":2}
{"team":"a","rate":2,"amount":2}
{"team":"b","rate":3,"amount":3}"#;
    for mode in ["same_metric", "per_group"] {
        let rule = Template::compile(&format!("{charges}\njsonl.above(.count,{mode}($old))"))?;
        let bind = |r: &Value| rule.bind(&[&format!("old={r}")]);
        let mut swapped = prior.clone();
        swapped["top"][0]["count"] = json!(2);
        swapped["top"][1]["count"] = json!(0);
        let error = bind(&swapped)
            .err()
            .expect("b needs two rows, a cannot use three");
        assert!(format!("{error:#}").contains("cannot fit 5 matched rows"));
        let report: Value = serde_json::from_slice(&bind(&prior)?.run(today.as_slice())?)?;
        assert_eq!(report["top"].as_array().unwrap().len(), 1);
        assert_eq!(report["top"][0]["key"], json!(["b", 3]));
        // Four ones in a, and b can contribute a single two instead of two ones.
        let mut flexible = prior.clone();
        flexible["top"] = json!([
            {"key":["a",2],"sum":4,"count":0},
            {"key":["b",3],"sum":2,"count":0}
        ]);
        bind(&flexible)?;
    }

    // With no ones, zero or at least two is possible. Padding a
    // group with zero-valued rows can never rescue a total of one.
    let ones = "jsonl.group_by(.k,.n,.sum,all,count_if(.n == 1))";
    let rule = Template::compile(&format!("{ones}\njsonl.above(.count,same_metric($old))"))?;
    for max in [2, 3] {
        let mut prior = history(
            &format!("jsonl.require_range(.n,0,{max})"),
            ones,
            br#"{"k":"a","n":1}
{"k":"a","n":0}
{"k":"b","n":0}
{"k":"b","n":0}"#,
        )?;
        rule.bind(&[&format!("old={prior}")])?;
        prior["top"][0]["count"] = json!(0);
        let err = rule
            .bind(&[&format!("old={prior}")])
            .err()
            .expect("missing one");
        assert!(format!("{err:#}").contains("inconsistent with the group sum"));
    }

    // One operand outside the key allows a partial hit. A different
    // current summand must not constrain the prior report.
    let rows = b"{\"ms\":7,\"limit\":5,\"fee\":3}\n{\"ms\":7,\"limit\":9,\"fee\":4}";
    let producer = Program::compile(
        "jsonl.group_by(.ms:int,.fee,.sum,all,count_if(.ms > .limit))\njsonl.report(\"quote_wide\")"
    )?;
    let report = String::from_utf8(producer.run(rows.as_slice())?)?;
    let consumer=Template::compile(
        "jsonl.group_by(.ms:int,.ms,.sum,all,count_if(.ms > .limit))\njsonl.above(.sum,per_group($old))"
    )?;
    let now = consumer.bind(&[&format!("old={report}")])?;
    let output: Value = serde_json::from_slice(&now.run(rows.as_slice())?)?;
    assert_eq!(output["top"][0]["sum"], 14);
    assert_eq!(output["top"][0]["count"], 1);
    Ok(())
}

#[test]
fn reference_ranges_cover_every_group() -> Result<()> {
    use serde_json::{json, Value};
    let rows = br#"{"k":"a","seq":1,"n":0,"floor":0}
{"k":"a","seq":2,"n":4,"floor":2}
{"k":"a","seq":3,"n":3,"floor":0}
{"k":"b","seq":4,"n":-2,"floor":-3}"#;
    let consumer = Template::compile("jsonl.sum_by(.k,.now,1)\njsonl.above(.sum,per_group($old))")?;
    let bind = |report: &Value| consumer.bind(&[&format!("old={report}")]);
    for group in ["jsonl.sum_by(.k,.n,all)", "jsonl.group_by(.k,.n,.sum,all)"] {
        let source = format!(
            r#"jsonl.require_range(.seq,1,4,"complete")
jsonl.require_range(.n,.floor,$cap)
jsonl.above(.seq,1)
{group}
jsonl.require_range(.sum,-2,9)
jsonl.report("quote_wide")"#
        );
        let template = Template::compile(&source)?;
        let prior = |cap| -> Result<Value> {
            let program = template.bind(&[&format!("cap={cap}")])?;
            Ok(serde_json::from_slice(&program.run(rows.as_slice())?)?)
        };
        let report = prior(4)?;
        assert_eq!(report["matched"], 3);
        bind(&report)?;
        // Two rows can supply at most 8. Even without explicit counts
        // the other key needs one of the three matched rows.
        let mut changed = report.clone();
        changed["top"][0]["sum"] = json!(9);
        assert!(bind(&changed).is_err());
        changed["require_ranges"] = prior(5)?["require_ranges"].clone();
        bind(&changed)?;

        // A plausible refund can still violate the final sum contract.
        let mut changed = report.clone();
        changed["top"][1]["sum"] = json!(-3);
        let error = bind(&changed).err().unwrap();
        assert!(format!("{error:#}").contains("require_sum"));
        changed["top"][1]["sum"] = json!(-2);
        for bad in [
            json!({"min":10,"max":9}),
            json!({"min":{"field":"floor"},"max":9}),
            json!({"min":null,"max":9}),
            json!([-2, 9]),
        ] {
            changed["require_sum"] = bad;
            assert!(bind(&changed).is_err());
        }
        let mut incomplete = report.clone();
        incomplete["require_ranges"][0]["max"] = json!(3);
        assert!(bind(&incomplete).is_err());
        let raw = report.to_string();
        for name in ["require_ranges", "require_sum"] {
            let duplicate = format!(r#"{{"{name}":{},{}"#, report[name], &raw[1..]);
            assert!(consumer.bind(&[&format!("old={duplicate}")]).is_err());
        }
        bind(&report)?;
    }

    // Different full keys cannot reuse an identity, even without an
    // inventory or after filtering out some of the input rows.
    let group = "jsonl.sum_by([.k,.seq:int],.n,all)";
    let compare = Template::compile(&format!("{group}\njsonl.above(.sum,same_metric($old))"))?;
    let bind = |v: &Value| compare.bind(&[&format!("old={v}")]);
    for identity in [
        "jsonl.require_unique(.seq:int)",
        r#"jsonl.require_range(.seq,1,4,"complete")"#,
    ] {
        let source = format!("{identity}\n{group}\njsonl.report(\"quote_wide\")");
        let report: Value =
            serde_json::from_slice(&Program::compile(&source)?.run(rows.as_slice())?)?;
        bind(&report)?;
        let mut other = report.clone();
        assert_eq!(other["top"][3]["key"], json!(["b", 4]));
        other["top"][3]["key"][1] = json!(1);
        assert!(bind(&other).is_err());
        let mut merged = report.clone();
        merged["groups"] = json!(3);
        merged["top"].as_array_mut().unwrap().pop();
        assert!(bind(&merged).is_err());
        bind(&report)?;
    }

    // The inventory is sorted by bytes, not by the rank in the report.
    // A filter can leave only some of its identities visible.
    let digest = InputSha256::of(b"{\"seq\":1}\n{\"seq\":2}\n{\"seq\":3}\n{\"seq\":4}\n");
    for filter in ["", "jsonl.above(.seq,1)\n", "jsonl.above(.seq,4)\n"] {
        let source = format!("jsonl.require_unique(.seq:int,inventory(\"{digest}\"))\n{filter}{group}\njsonl.report(\"quote_wide\")");
        let report: Value =
            serde_json::from_slice(&Program::compile(&source)?.run(rows.as_slice())?)?;
        let compare = Template::compile(&format!("{group}\njsonl.above(.sum,per_group($old))"))?;
        let bind = |v: &Value| compare.bind(&[&format!("old={v}")]);
        bind(&report)?;
        if report["groups"] != 0 {
            let mut other = report.clone();
            other["top"][0]["key"][1] = json!(8);
            if filter.is_empty() {
                assert!(bind(&other).is_err());
            } else {
                other["top"][2]["key"][1] = json!(8);
                assert!(bind(&other).is_err());
            }
        }
        let mut mistyped = report.clone();
        mistyped["require_unique"][0]["kind"] = json!("text");
        assert!(bind(&mistyped).is_err());
        bind(&report)?;
    }
    Ok(())
}

#[test]
fn reference_filters_must_explain_unmatched_rows() -> Result<()> {
    use serde_json::{json, Value};
    let rows = include_bytes!("../examples/usage.jsonl").as_slice();
    let make = |cutoff| -> Result<Value> {
        let p = Program::compile(&format!(
                "jsonl.above(.units,{cutoff})\njsonl.sum_by(.tool,.units,all)\njsonl.report(\"quote_wide\")"
            ))?;
        Ok(serde_json::from_slice(&p.run(rows)?)?)
    };
    let old = make(0)?;
    assert_eq!(
        (old["rows"].as_u64(), old["matched"].as_u64()),
        (Some(8), Some(5))
    );
    let rule = "jsonl.sum_by(.tool,.units,1)\njsonl.above(.sum,same_metric($prior))";
    let strict = Template::compile(rule)?;
    let loose = Template::compile(&rule.replace("same_metric", "per_group"))?;
    let bind = |t: &Template, v: &Value| t.bind(&[&format!("prior={v}")]);
    // A different, explicitly filtered baseline remains usable for a budget.
    assert!(bind(&strict, &old).is_err());
    assert_eq!(bind(&loose, &old)?.counts(rows)?.groups, 0);
    let filtered = Template::compile(&format!("jsonl.above(.units,0)\n{rule}"))?;
    assert_eq!(bind(&filtered, &old)?.counts(rows)?.groups, 0);
    for mut damaged in [old.clone(), make(100)?] {
        damaged.as_object_mut().unwrap().remove("above");
        for t in [&strict, &loose] {
            assert!(bind(t, &damaged).is_err());
        }
    }
    // A sum_by report omits per-key counts. Each key needs a positive
    // integer number of rows, and together they must account for matched.
    for (test, amount, wrong) in [
        ("equals(.units,-2)", -2, [-3, -3]),
        ("equals(.units,0)", 0, [-1, 1]),
        ("at_least(.units,-2)", -2, [-5, -2]),
        ("above(.units,1)", 2, [3, 3]),
    ] {
        let input = format!(
            r#"{{"tool":"a","units":{amount}}}
{{"tool":"a","units":{amount}}}
{{"tool":"b","units":{amount}}}"#
        );
        let src =
            format!("jsonl.{test}\njsonl.sum_by(.tool,.units,all)\njsonl.report(\"quote_wide\")");
        let mut report: Value =
            serde_json::from_slice(&Program::compile(&src)?.run(input.as_bytes())?)?;
        bind(&loose, &report)?;
        for (item, total) in report["top"].as_array_mut().unwrap().iter_mut().zip(wrong) {
            item["sum"] = json!(total);
        }
        assert!(bind(&loose, &report).is_err(), "{test}");
    }

    // A different value column in the consumer cannot lower the
    // minimum peak promised by the producer.
    let max = Program::compile(
        "jsonl.above(.units,3)\njsonl.max_by(.tool,.units,all)\njsonl.report(\"quote_wide\")",
    )?;
    let mut peak: Value =
        serde_json::from_slice(&max.run(br#"{"tool":"x","units":4}"#.as_slice())?)?;
    let t = Template::compile("jsonl.max_by(.tool,.used,1)\njsonl.above(.max,per_group($prior))")?;
    bind(&t, &peak)?;
    peak["top"][0]["max"] = json!(3);
    assert!(bind(&t, &peak).is_err());
    // Presence alone cannot establish that some input rows were filtered.
    for value in [
        json!(null),
        json!([]),
        json!([old["above"]]),
        json!(["units", 0]),
        json!({"field":"","value":0}),
        json!({"field":"units","value":"0"}),
        json!({"field":"units","value":9007199254740993i64}),
    ] {
        let mut damaged = old.clone();
        damaged["above"] = value;
        assert!(bind(&loose, &damaged).is_err());
    }
    Ok(())
}

#[test]
fn reference_items_require_named_measures() -> Result<()> {
    use serde_json::{json, Value};
    let rows = br#"{"k":"x","n":2}
{"k":"y","n":1}
{"k":"y","n":0}"#
        .as_slice();
    let p = Program::compile("jsonl.group_by(.k,.n,.mean,all)\njsonl.report(\"quote_wide\")")?;
    let old: Value = serde_json::from_slice(&p.run(rows)?)?;
    let mut swapped = old.clone();
    // Both totals still add up to matched. The apparent mean for x
    // drops from 2 to 1/2, inventing a regression on identical input.
    swapped["top"] = json!([["x", 2, 1], ["y", 1, 2]]);
    let mut mixed = old.clone();
    mixed["top"][1] = json!(["y", 2, 1]);
    for mode in ["same_metric", "per_group"] {
        let t = Template::compile(&format!(
            "jsonl.group_by(.k,.n,excess(.mean),1)\njsonl.above(.mean,{mode}($prior))"
        ))?;
        assert!(t.bind(&[&format!("prior={swapped}")]).is_err());
        assert!(t.bind(&[&format!("prior={mixed}")]).is_err());
        let good = t.bind(&[&format!("prior={old}")])?;
        assert_eq!(good.counts(rows)?.groups, 0);
    }
    Ok(())
}

#[test]
fn same_metric_matches_typed_filters_after_binding() -> Result<()> {
    let filters = r#"jsonl.equals(.z, "yes")
jsonl.equals(.kind, "ok")
jsonl.equals(.owner, 9007199254740993)
jsonl.equals(.batch, 7)
jsonl.at_least(.start, -9007199254740993)
jsonl.above(.end, 12)
jsonl.above(.used, .budget)"#;
    let src =
        format!("{filters}\njsonl.group_by(.team,.ns,.sum,all)\njsonl.report(\"quote_wide\")");
    let data = br#"{"team":"t","ns":8,"kind":"ok","z":"yes","owner":9007199254740993,"batch":7,"start":0,"end":13,"used":3,"budget":2}"#.as_slice();
    let old = Program::compile(&src)?.run(data)?;
    let old = format!("prior={}", String::from_utf8(old)?);
    let rule = format!(
        "{}\njsonl.group_by(.team,.ns,.mean,1)\njsonl.at_least(.mean,same_metric($prior))",
        filters.lines().rev().collect::<Vec<_>>().join("\n")
    );
    let t = Template::compile(&rule.replace(".owner, 9007199254740993", ".owner, $tenant: int"))?;
    let bind = |s: &str| t.bind(&[s, "tenant=9007199254740993"]);
    let good = bind(&old)?;
    assert_eq!(good.counts(data)?.groups, 1);
    assert!(t.bind(&[&old, "tenant=9007199254740992"]).is_err());
    for (from, to) in [
        ("\"yes\"", "\"no\""),
        ("\"kind\"", "\"state\""),
        ("\"value\":7", "\"value\":\"7\""),
        ("\"value\":7", "\"value\":6,\"value\":7"),
        ("{\"field\":\"batch\",\"value\":7}", "[\"batch\",7]"),
        ("{\"field\":\"end\",\"value\":12}", "[\"end\",12]"),
        ("\"9007199254740993\"", "9007199254740993"),
        ("\"-9007199254740993\"", "\"-9007199254740992\""),
        ("\"above\":", "\"above\":null,\"above\":"),
        ("\"value\":12", "\"value\":13"),
        ("\"other\":\"budget\"", "\"other\":\"limit\""),
        ("\"op\":\"above\"", "\"op\":\"at_least\""),
    ] {
        assert!(
            old.contains(from) && bind(&old.replace(from, to)).is_err(),
            "{from}"
        );
    }
    for changed in [
        rule.replace("jsonl.equals(.batch, 7)", ""),
        rule.replace(".end, 12", ".end, 13"),
        rule.replace("above(.end, 12)", "at_least(.end, 13)"),
        rule.replace("jsonl.above(.used, .budget)", ""),
        format!("jsonl.equals(.other, 1)\n{rule}"),
    ] {
        assert!(Template::compile(&changed)?.bind(&[&old]).is_err());
    }
    assert_eq!(bind(&old)?.counts(data)?.groups, 1);
    Ok(())
}

#[test]
fn report_bound_selects_by_key_before_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let budgets = Program::compile(
        r#"jsonl.require_unique(.tool:text)
jsonl.sum_by(.tool,.budget,all)
jsonl.report("quote_wide")"#,
    )?;
    let caps = br#"{"tool":"build","budget":7}
{"tool":"lint","budget":9}
{"tool":"test","budget":0}
{"tool":"format, lint","budget":2}"#;
    let raw = budgets.run(caps.as_slice())?;
    let arg = format!("caps={}", std::str::from_utf8(&raw)?);
    let script = "jsonl.sum_by(.tool,.units,1)\njsonl.above(.sum,per_group($caps: report))";
    let rule = ReportTemplate::compile_for(script, |field| match field {
        "tool" => Some(FieldType::Text),
        "units" => Some(FieldType::Int),
        _ => None,
    })?;
    let (p, _, id) = rule.bind(&[&arg], JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    let reference = spec.per_group[0].reference.as_ref().unwrap();
    assert_eq!(reference.sha256, InputSha256::of(&raw));
    assert_eq!(reference.groups, 4);
    let rows = include_bytes!("../examples/usage.jsonl").as_slice();
    let report: Value = serde_json::from_slice(&p.run(rows)?)?;
    assert_eq!(
        report["top"],
        json!([{"key":"build","sum":8,"thresholds":{"sum":7}}])
    );
    assert_eq!(
        report["per_group"],
        json!([{"measure":"sum","bound":{"above":"$caps"},
            "reference":{"sha256":reference.sha256,"groups":4}}])
    );
    let changed = arg.replace("\"sum\":7", "\"sum\":8");
    let (next, _, other) = rule.bind(&[&changed], JsonIntegers::Numbers)?;
    assert_ne!(id, other);
    assert_eq!(next.counts(rows)?.groups, 0);
    assert!(rule.bind(&["caps=7"], JsonIntegers::Numbers).is_err());
    assert_eq!(p.counts(rows)?.groups, 1);
    assert!(Template::compile(&script.replace("1)", "$caps)")).is_err());
    assert!(Template::compile(&script.replace(": report", ": int")).is_err());
    Ok(())
}

#[test]
fn report_bound_requires_exact_keys_and_measures() -> Result<()> {
    use serde_json::{json, Value};
    let src = r#"jsonl.group_by([.team,.id:int],.ns,.mean,all)
jsonl.report("quote_wide")"#;
    let old = br#"{"team":"a","id":9007199254740992,"ns":4}
{"team":"a","id":9007199254740993,"ns":9007199254740993}"#;
    let prior = Program::compile(src)?.run(old.as_slice())?;
    let prior = std::str::from_utf8(&prior)?.trim_end();
    let script = "jsonl.group_by([.team,.id:int],.ns,.mean,1)\njsonl.at_least(.count,2)\njsonl.above(.mean,per_group($previous))";
    let t = Template::compile(script)?;
    let bind = |s: &str| t.bind(&[&format!("previous={s}")]);
    let p = bind(prior)?;
    let extra = br#"{"team":"a","id":9007199254740993,"ns":9007199254740994}"#;
    let parts = [
        InputPart::new(old.as_slice()),
        InputPart::new(extra.as_slice()),
    ];
    let report: Value = serde_json::from_slice(&p.run_parts(parts, JsonIntegers::Numbers)?)?;
    assert_eq!(
        report["top"],
        json!([{"key":["a","9007199254740993"],"sum":"18014398509481987",
            "count":2,"thresholds":{"mean":{"numerator":"9007199254740993","denominator":1}}}])
    );
    // A different key below the sample floor must still stop delivery.
    let wrong = std::str::from_utf8(old)?.replace("0992", "0994");
    for rows in [wrong.as_bytes(), extra.as_slice(), b""] {
        assert!(p.counts(rows).is_err());
        assert!(p.run(rows).is_err());
    }
    for (a, b) in [
        ("\"all\"", "1"),
        ("\"groups\":2", "\"groups\":1"),
        ("\"matched\":2", "\"matched\":1"),
        ("\"count\":1", "\"count\":0"),
        ("\"count\":1", "\"count\":2"),
        ("\"count\":1", "\"count\":1,\"count\":1"),
        ("\"key\":", "\"key\":null,\"key\":"),
        ("\"sum\":4", "\"sum\":\"4\""),
        ("\"sum\":4", "\"sum\":4.0"),
        ("\"sum\":4", "\"sum\":4,\"sum\":4"),
        ("\"sum\":\"9007199254740993\"", "\"sum\":9007199254740993"),
        ("\"9007199254740992\"", "\"9007199254740993\""),
        ("\"9007199254740992\"", "9007199254740992"),
        ("\"9007199254740992\"", "\"09007199254740992\""),
        ("[\"a\",", "["),
        ("\"team\"", "\"other\""),
        (r#"{"field":"id","kind":"int"}"#, r#"["id","int"]"#),
        ("\"int\"", "\"text\""),
        ("\"quote_wide\"", "\"numbers\""),
        ("\"limit\"", "\"min_count\":1,\"limit\""),
        ("\"limit\"", "\"count_if\":{},\"limit\""),
    ] {
        assert!(
            prior.contains(a) && bind(&prior.replace(a, b)).is_err(),
            "{a} -> {b}: {prior}"
        );
    }
    let swapped = Template::compile(&script.replace(".team,.id:int", ".id:int,.team"))?;
    assert!(swapped.bind(&[&format!("previous={prior}")]).is_err());
    Ok(())
}

#[test]
fn bind_saved_reference_once_per_argument() -> Result<()> {
    use serde_json::{json, Value};
    use std::cell::Cell;
    let source = "jsonl.group_by(.k,.n,.sum,all)\njsonl.report(\"quote_wide\")";
    let rule = "jsonl.group_by(.k,.n,excess(.mean),1)\njsonl.above(.mean,same_metric($prior))\njsonl.above(.sum,same_metric($prior))\njsonl.at_least(.prior_count,1)";
    let old = br#"{"k":"a","n":9007199254740992}"#.as_slice();
    let now = br#"{"k":"a","n":9007199254740993}"#.as_slice();
    let raw = String::from_utf8(Program::compile(source)?.run(old)?)?;
    let raw = raw.trim_end();
    let template = ReportTemplate::compile(rule)?;
    let mode = JsonIntegers::Numbers;
    let arg = format!("prior@report=baseline:{}", "a".repeat(64));
    let calls = Cell::new(0);
    let load = |item: &ExpectedRequest| {
        assert_eq!(item.id, "baseline");
        assert_eq!(item.request, "a".repeat(64));
        calls.set(calls.get() + 1);
        Ok(raw.to_owned())
    };
    assert!(template.bind(&[&arg], mode).is_err());
    assert!(
        Template::compile("jsonl.equals(.k,$prior)\njsonl.count_by(.k,1)")?
            .bind_with_reports(&[&arg], load)
            .is_err()
    );
    assert!(template
        .bind_with_reports(&[&arg, "prior=other"], mode, load)
        .is_err());
    assert_eq!(calls.get(), 0);
    let (p, requests, digest) = template.bind_with_reports(&[&arg], mode, load)?;
    let spec = p.report_spec().unwrap();
    for bound in spec.per_group {
        let reference = bound.reference.as_ref().unwrap();
        assert_eq!(reference.sha256, InputSha256::of(raw.as_bytes()));
        assert_eq!(reference.receipt.as_ref().unwrap().id, "baseline");
    }
    let answer = p.run(now)?;
    let report: Value = serde_json::from_slice(&answer)?;
    assert_eq!(report["top"][0]["sum"], json!("9007199254740993"));
    assert_eq!(p.counts(old)?.groups, 0);
    assert_eq!(p.run(now)?, answer);
    assert_eq!(calls.get(), 1);
    let key =
        |plan: &RequestPlan| plan.for_input("current", "now.jsonl", &InputSha256::of(now), None);
    let (checked, hash) = RequestPlan::compile_with_reports(rule, None, &[&arg], mode, load)?;
    assert_eq!(key(&requests)?, key(&checked)?);
    assert_eq!(digest, hash);
    assert_eq!(calls.get(), 2);
    // Equal totals do not make two different periods interchangeable.
    let other = arg.replace("baseline:", "other:");
    let policy = Template::compile(rule)?;
    let rewrite = rule.replace(".prior_count,1", ".prior_count,$min");
    let proposed = Template::compile(&rewrite)?;
    let changed = arg.replace(&"a".repeat(64), &"b".repeat(64));
    for wrong in [
        &other,
        &changed,
        &arg.replace("prior@", "old@"),
        &format!("prior={raw}"),
    ] {
        let err = proposed
            .bind_checked_with_reports(&[wrong, "min=1"], &policy, &[&arg], |_| {
                panic!("loaded a different receipt")
            })
            .err()
            .unwrap();
        assert!(err.to_string().contains("saved report receipt"));
    }
    // Both measures on both sides share one snapshot. A new check
    // must load the approved report again, including after failure.
    assert!(proposed
        .bind_checked_with_reports(&[&arg, "min=2"], &policy, &[&arg], load)
        .is_err());
    assert_eq!(calls.get(), 3);
    let verified = proposed.bind_checked_with_reports(&["min=1", &arg], &policy, &[&arg], load)?;
    assert_eq!(calls.get(), 4);
    assert_eq!(verified.run(now)?, answer);
    assert_eq!(calls.get(), 4);
    // Both the pin and the request belong to the checked rewrite. No
    // second lookup can substitute another period between these steps.
    let report = ReportTemplate::compile(&rewrite)?;
    let check = |receipt: &str| {
        report.bind_checked_with_reports(&["min=1", receipt], &template, &[&arg], mode, load)
    };
    assert!(check(&other).is_err());
    assert_eq!(calls.get(), 4);
    let (bound, predicted, pin) = check(&arg)?;
    let (direct, expected) =
        RequestPlan::compile_with_reports(&rewrite, None, &[&arg, "min=1"], mode, |_| {
            Ok(raw.to_owned())
        })?;
    assert_eq!(pin, expected);
    assert_eq!(key(&predicted)?, key(&direct)?);
    assert_ne!(key(&predicted)?, key(&requests)?);
    assert_ne!(pin, digest);
    assert_eq!(bound.run(now)?, answer);
    assert_eq!(calls.get(), 5);
    for (input, bytes) in [(&other, raw.to_string()), (&arg, format!(" {raw}"))] {
        let (_, another, changed) =
            template.bind_with_reports(&[input], mode, |_| Ok(bytes.clone()))?;
        assert_ne!(digest, changed);
        assert_ne!(key(&requests)?, key(&another)?);
    }
    let excessive = " ".repeat(MAX_SUMMARY + 1);
    assert!(template
        .bind_with_reports(&[&arg], mode, |_| Ok(excessive.clone()))
        .is_err());
    assert_eq!(p.run(now)?, answer);
    Ok(())
}

#[test]
fn saved_hit_counts_must_fit_the_sums_and_row_budget() -> Result<()> {
    use serde_json::{json, Value};
    let group = "jsonl.group_by(.signature,.duration_ms,.sum,all,count_if(.duration_ms >= 1000))";
    let data = include_bytes!("../examples/ci.jsonl").as_slice();
    let producer = Program::compile(&format!("{group}\njsonl.report(\"quote_wide\")"))?;
    let mut prior: Value = serde_json::from_slice(&producer.run(data)?)?;
    let rule = Template::compile(&format!("{group}\njsonl.above(.count,same_metric($old))"))?;
    let bind = |r: &Value| rule.bind(&[&format!("old={r}")]);
    let now = String::from_utf8_lossy(data).replace("850", "1000");
    let r: Value = serde_json::from_slice(&bind(&prior)?.run(now.as_bytes())?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"cache-timeout","count":1,"sum":1710,"thresholds":{"count":0}}])
    );
    // Moving the hit leaves a total of 2100 with every row at most 999.
    // It needs three rows in addition to one for each of the other four keys.
    prior["top"][0]["count"] = json!(0);
    prior["top"][1]["count"] = json!(1);
    let err = bind(&prior).err().unwrap();
    assert!(format!("{err:#}").contains("at least 7 matched rows"));
    prior["rows"] = json!(7);
    prior["matched"] = json!(7);
    bind(&prior)?;

    // One hit and one miss. With the row filter, even the miss must
    // add at least 2. The result is possible with just one matched row.
    let filtered = "jsonl.at_least(.n,2)\njsonl.group_by(.k,.n,.sum,all,count_if(.n >= 3))";
    let input = b"{\"k\":\"x\",\"n\":3}\n{\"k\":\"x\",\"n\":2}";
    let p = Program::compile(&format!("{filtered}\njsonl.report(\"quote_wide\")"))?;
    let mut report: Value = serde_json::from_slice(&p.run(input.as_slice())?)?;
    let t = Template::compile(&format!("{filtered}\njsonl.above(.sum,same_metric($old))"))?;
    let check = |r: &Value| t.bind(&[&format!("old={r}")]);
    check(&report)?;
    report["top"][0]["sum"] = json!(4);
    assert!(check(&report).is_err());
    report["matched"] = json!(1);
    check(&report)?;

    // Both ends of the signed range are real amounts. Check a valid report
    // first, then change only the number of observations it claims to cover.
    for (first, amounts, wrong) in [
        (i64::MAX, vec![i64::MAX, i64::MIN, i64::MAX, i64::MIN], 3),
        (i64::MIN, vec![i64::MIN], 2),
        (0, vec![-2, -1], 4),
        (1, vec![1, -1], 1),
    ] {
        let group = format!("jsonl.group_by(.k,.v,.sum,all,count_if(.v >= {first}))");
        let rows: String = amounts
            .iter()
            .map(|v| format!("{{\"k\":\"a\",\"v\":{v}}}\n"))
            .collect();
        let p = Program::compile(&format!("{group}\njsonl.report(\"quote_wide\")"))?;
        let mut old: Value = serde_json::from_slice(&p.run(rows.as_bytes())?)?;
        let t = Template::compile(&format!("{group}\njsonl.at_least(.count,per_group($r))"))?;
        t.bind(&[&format!("r={old}")])?;
        old["rows"] = json!(wrong);
        old["matched"] = json!(wrong);
        assert!(t.bind(&[&format!("r={old}")]).is_err(), "{first}");
    }
    Ok(())
}

#[test]
fn saved_conditional_counts_keep_zero_and_net_totals() -> Result<()> {
    use serde_json::{json, Value};
    let past = r#"{"k":"a","n":6,"id":9007199254740992}
{"k":"a","n":-2,"id":0}
{"k":"b","n":1,"id":9007199254740993}"#;
    let group = "jsonl.group_by(.k,.n,.sum,all,count_if(.id == $target:int))";
    let exact = "target=9007199254740993";
    let prior = Template::compile(&format!("{group}\njsonl.report(\"quote_wide\")"))?
        .bind(&[exact])?
        .run(past.as_bytes())?;
    let report: Value = serde_json::from_slice(&prior)?;
    assert_eq!(
        report["count_if"]["equals_int"]["value"],
        "9007199254740993"
    );
    assert_eq!(report["top"][0], json!({"key":"a","count":0,"sum":4}));
    let old = format!("old={report}");
    let src =
        format!("{group}\njsonl.above(.count,same_metric($old))\njsonl.at_least(.prior_count,0)");
    let rule = Template::compile(&src)?;
    let p = rule.bind(&[&old, exact])?;
    assert!(rule.bind(&[&old, "target=9007199254740992"]).is_err());
    let now = past.replace("9007199254740992", "9007199254740993");
    let r: Value = serde_json::from_slice(&p.run(now.as_bytes())?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"a","count":1,"sum":4,"thresholds":{"count":0},"prior_count":0}])
    );
    assert!(p.run(now.lines().last().unwrap().as_bytes()).is_err());
    let bind = |code: &str| Template::compile(code)?.bind(&[exact, &old]);
    assert_eq!(
        bind(&src.replace(".prior_count,0", ".prior_count,1"))?
            .counts(now.as_bytes())?
            .groups,
        0
    );
    assert!(bind(&src.replace(".sum,all", "growth_rate(.count),all")).is_err());
    assert!(bind(&src.replace(".id ==", ".n ==")).is_err());
    for damaged in [
        old.replace(r#""count":1"#, r#""count":3"#),
        old.replace(r#""rank_by":"sum""#, r#""rank_by":"mean""#),
        old.replace(r#""9007199254740993""#, "9007199254740993"),
    ] {
        assert!(damaged != old && rule.bind(&[exact, &damaged]).is_err());
    }

    // Plain counts cannot supply hit counts, even through .prior_count.
    let plain = Program::compile("jsonl.group_by(.k,.n,.sum,all)\njsonl.report(\"quote_wide\")")?
        .run(past.as_bytes())?;
    let plain = format!("old={}", String::from_utf8(plain)?);
    let sum = format!("{group}\njsonl.at_least(.sum,same_metric($old))");
    let check = |code: &str| Template::compile(code)?.bind(&[exact, &plain]);
    assert_eq!(check(&sum)?.counts(now.as_bytes())?.groups, 2);
    let count = format!("{group}\njsonl.at_least(.count,same_metric($old))");
    assert!(check(&count).is_err());
    assert!(check(&format!("{sum}\njsonl.at_least(.prior_count,0)")).is_err());

    // A group that drops to zero hits still contributes its full sum.
    let down = bind(&src.replace("above", "below"))?;
    let missed = past.replace("9007199254740993", "9007199254740992");
    let r: Value = serde_json::from_slice(&down.run(missed.as_bytes())?)?;
    assert_eq!(
        r["top"],
        json!([{"key":"b","count":0,"sum":1,"thresholds":{"count":1},"prior_count":1}])
    );
    Ok(())
}

#[test]
fn report_bound_reuses_statistics_and_checks_indicator() -> Result<()> {
    use serde_json::{json, Value};
    let old = br#"{"k":"a","v":2}
{"k":"a","v":1}
{"k":"b","v":1}"#;
    let reference = |group: &str| -> Result<String> {
        let p = Program::compile(&format!("{group}\njsonl.report(\"quote_wide\")"))?;
        Ok(format!(
            "old={}",
            String::from_utf8(p.run(old.as_slice())?)?
        ))
    };
    let count = reference("jsonl.count_by(.k,all)")?;
    let joint = reference("jsonl.group_by(.k,.v,[.sum,.mean],all)")?;
    let src = "jsonl.group_by(.k,.v,.sum,1)
jsonl.at_least(.count,per_group($old))
jsonl.above(.mean,per_group($old))
jsonl.above(.sum,per_group(.budget))";
    let rule = Template::compile(src)?;
    assert!(rule.bind(&[&count]).is_err());
    let input = br#"{"k":"b","v":1,"budget":0}
{"k":"a","v":1,"budget":3}
{"k":"a","v":3,"budget":3}"#
        .as_slice();
    let p = rule.bind(&[&joint])?;
    let r: Value = serde_json::from_slice(&p.run(input)?)?;
    assert_eq!(
        r["top"][0]["thresholds"],
        json!({"count":2,"mean":{"numerator":3,"denominator":2},"sum":3})
    );
    let p = Template::compile("jsonl.count_by(.k,all)\njsonl.at_least(.count,per_group($old))")?
        .bind(&[&count])?;
    assert_eq!(p.counts(input)?.groups, 2);
    let share = reference("jsonl.group_by(.k,indicator(.v >= 2),.mean,all)")?;
    let t = Template::compile(
        "jsonl.group_by(.k,indicator(.v >= $z),.mean,1)\njsonl.above(.mean,per_group($old))",
    )?;
    assert!(t.bind(&[&share, "z=1"]).is_err());
    for damaged in [
        share.replace(r#"{"field":"v","value":2}"#, r#"["v",2]"#),
        share.replace("\"value\":2", "\"value\":1,\"value\":2"),
        share.replace("\"field\":\"v\"", "\"field\":\"w\",\"field\":\"v\""),
    ] {
        assert!(damaged != share && t.bind(&[&damaged, "z=2"]).is_err());
    }
    assert!(t.bind(&[&joint, "z=2"]).is_err());
    assert_eq!(t.bind(&[&share, "z=2"])?.counts(input)?.groups, 0);
    let complete = reference("jsonl.group_by(.k,indicator(.v >= 1),.mean,all)")?;
    assert_eq!(t.bind(&[&complete, "z=1"])?.counts(input)?.groups, 0);
    assert!(t
        .bind(&[&complete.replace("\"sum\":1", "\"sum\":2"), "z=1"])
        .is_err());
    let metric = "jsonl.group_by(.extension,indicator(.bytes >= 8192),.mean,all)";
    let baseline = Program::compile(&format!("{metric}\njsonl.report(\"quote_wide\")"))?
        .run(include_bytes!("../examples/files.jsonl").as_slice())?;
    let rule = Template::compile(&format!("{metric}\njsonl.above(.mean,per_group($old))"))?;
    let p = rule.bind(&[&format!("old={}", String::from_utf8(baseline)?)])?;
    let r: Value = serde_json::from_slice(
        &p.run(include_bytes!("../examples/files-grown.jsonl").as_slice())?,
    )?;
    assert_eq!(
        r["top"],
        json!([{"key":"js","count":2,"sum":1,"thresholds":{"mean":{"numerator":0,"denominator":2}}}])
    );
    Ok(())
}

#[test]
fn share_uses_all_current_groups() -> Result<()> {
    use serde_json::{json, Value};
    let rows = br#"{"k":"a","p":2,"n":6}
{"k":"a","p":2,"n":1}
{"k":"b","p":2,"n":3}
{"k":"c","p":2,"n":2}
{"k":"a","p":2,"n":-2}
{"k":"a","p":1,"n":1}
{"k":"b","p":1,"n":30}
{"k":"c","p":1,"n":20}"#
        .as_slice();
    // Only a passes the group cutoffs. The denominator still includes
    // b and c and excludes all prior observations. Refunds reduce the
    // net amount but do not contribute to the count of positive charges.
    let src = "jsonl.equals(.p,2)
jsonl.group_by(.k,.n,excess(.sum),1,count_if(.n > 0))
jsonl.above(.sum,same_metric(.p == 1))
jsonl.at_least(.count,2)
jsonl.at_least(share(.count),ratio($c,$d))
jsonl.at_least(share(.sum),ratio($s,$d))";
    let t = ReportTemplate::compile(src)?;
    let (p, _, pin) = t.bind(&["c=2", "s=5", "d=10"], JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.min_count_share.unwrap().value().parts(), (2, 10));
    assert_eq!(spec.min_sum_share.unwrap().value().parts(), (5, 10));
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    let out: Value = serde_json::from_slice(&p.run(rows)?)?;
    assert_eq!(out["matched"], 5);
    assert_eq!(out["total_count"], 4);
    assert_eq!(out["total_sum"], 10);
    assert_eq!(
        out["top"],
        json!([{"key":"a","count":2,"sum":5,"thresholds":{"sum":1}}])
    );
    for args in [["c=6", "s=1", "d=10"], ["c=1", "s=6", "d=10"]] {
        let (other, _, changed) = t.bind(&args, JsonIntegers::Numbers)?;
        assert_ne!(pin, changed);
        assert_eq!(other.counts(rows)?.groups, 0);
    }
    let strict = src.replace("at_least(share(.sum)", "above(share(.sum)");
    let p = Template::compile(&strict)?.bind(&["c=1", "s=1", "d=2"])?;
    assert_eq!(p.counts(rows)?.groups, 0);
    Ok(())
}

#[test]
fn share_checks_denominators_before_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let base = "jsonl.sum_by(.k,.n,1)\njsonl.above(.sum,1)\njsonl.above(share(.sum),ratio(1,2))";
    let p = Program::compile(base)?;
    for (rows, why) in [
        (
            "{\"k\":\"a\",\"n\":9}\n{\"k\":\"b\",\"n\":-1}",
            "nonnegative",
        ),
        ("{\"k\":\"a\",\"n\":0}", "positive total"),
        (
            "{\"k\":\"a\",\"n\":9223372036854775807}\n{\"k\":\"b\",\"n\":1}",
            "64-bit",
        ),
    ] {
        assert!(p
            .run(rows.as_bytes())
            .unwrap_err()
            .to_string()
            .contains(why));
        assert!(p.counts(rows.as_bytes()).is_err());
    }
    let none = Program::compile(&format!("jsonl.above(.n,10)\n{base}"))?;
    let empty: Value = serde_json::from_slice(&none.run(br#"{"k":"a","n":0}"#.as_slice())?)?;
    assert_eq!(empty["groups"], 0);
    assert!(empty.get("total_sum").is_none());
    let receiver = Program::compile(
        "jsonl.group_by(.k,totals(.s,.c),.sum,all)
jsonl.above(share(.count),ratio(1,2))
jsonl.at_least(share(.sum),ratio(1,2))",
    )?;
    let wide = br#"{"k":"a","s":1,"c":4294967295}
{"k":"b","s":1,"c":4294967294}"#;
    let out: Value = serde_json::from_slice(&receiver.run(wide.as_slice())?)?;
    assert_eq!(out["total_count"], 8589934589_i64);
    assert_eq!(
        out["top"],
        json!([{"key":"a","sum":1,"count":4294967295_u32}])
    );
    let conditional = Program::compile(
        "jsonl.group_by(.k,.n,.count,1,count_if(.n > 0))\njsonl.above(share(.count),ratio(1,2))",
    )?;
    assert!(conditional.run(br#"{"k":"a","n":-1}"#.as_slice()).is_err());
    Ok(())
}

#[test]
fn share_intervals_resolve_after_combining_groups() -> Result<()> {
    use serde_json::{json, Value};
    // The total is i64::MAX. Multiplying it by a u32 ratio numerator
    // needs promotion. No integer can be exactly half this total.
    let rows = br#"{"k":"a","s":4611686018427387904,"n":4294967295}
{"k":"b","s":4611686018427387903,"n":4294967294}"#
        .as_slice();
    let base = "jsonl.group_by(.k,totals(.s,.n),.sum,1)";
    let half = "jsonl.at_most(share(.sum),ratio(2147483647,4294967294))";
    let src = format!("{base}\n{half}\njsonl.below(share(.count),ratio(1,2))");
    let p = Program::compile(&src)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    assert_eq!(
        spec.max_sum_share.unwrap().value().parts(),
        (2147483647, 4294967294)
    );
    assert!(matches!(
        spec.max_count_share,
        Some(GroupUpperBound::Below(_))
    ));
    let r: Value = serde_json::from_slice(&p.run(rows)?)?;
    assert_eq!(r["total_sum"], "9223372036854775807");
    assert_eq!(r["total_count"], 8589934589_i64);
    assert_eq!(
        r["top"],
        json!([{"key":"b","sum":"4611686018427387903","count":4294967294_u32}])
    );
    let empty = Program::compile(&format!("{src}\njsonl.at_least(share(.sum),ratio(1,2))"))?;
    assert_eq!(empty.counts(rows)?.groups, 0);

    // An inclusive zero may select a group with no hits. A wholly
    // empty denominator still fails even if another cutoff hides it.
    let zeros = "jsonl.group_by(.k,.n,.sum,all,count_if(.n > 0))
jsonl.at_most(share(.count),ratio(0,1))
jsonl.at_most(share(.sum),ratio(0,1))";
    let p = Program::compile(zeros)?;
    let one = br#"{"k":"a","n":0}
{"k":"b","n":1}"#
        .as_slice();
    assert_eq!(p.counts(one)?.groups, 1);
    assert!(p.run(br#"{"k":"a","n":0}"#.as_slice()).is_err());
    let p = Program::compile(&format!(
        "jsonl.sum_by(.k,.n,1)\njsonl.above(.sum,1)\n{half}"
    ))?;
    for bad in [
        "{\"k\":\"a\",\"n\":0}",
        "{\"k\":\"a\",\"n\":-1}\n{\"k\":\"b\",\"n\":2}",
        "{\"k\":\"a\",\"n\":9223372036854775807}\n{\"k\":\"b\",\"n\":1}",
    ] {
        assert!(p.counts(bad.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn check_both_share_bounds_before_reading() -> Result<()> {
    let src = "jsonl.group_by(.k,.n,.count,1)
jsonl.at_most(share(.count),ratio($c,$d))
jsonl.at_least(share(.count),ratio(1,3))
jsonl.below(share(.sum),ratio($s,$d))
jsonl.above(share(.sum),ratio(1,3))";
    let t = ReportTemplate::compile(src)?;
    let bind = |c, s, d| t.bind(&[c, s, d], JsonIntegers::Numbers);
    let (p, _, pin) = bind("c=2", "s=3", "d=6")?;
    let rows = br#"{"k":"a","n":4}
{"k":"b","n":5}
{"k":"c","n":3}"#
        .as_slice();
    assert_eq!(p.counts(rows)?.groups, 1);
    let (again, _, other) = bind("c=4", "s=5", "d=12")?;
    assert_ne!(pin, other);
    assert_eq!(again.counts(rows)?.groups, 0);
    assert_eq!(p.counts(rows)?.groups, 1);
    for args in [
        ["c=1", "s=3", "d=6"],
        ["c=2", "s=2", "d=6"],
        ["c=2", "s=7", "d=6"],
        ["c=2", "s=-1", "d=6"],
        ["c=2", "s=3", "d=0"],
    ] {
        assert!(t.bind(&args, JsonIntegers::Numbers).is_err());
    }
    for rule in [
        "jsonl.below(share(.count),ratio(0,1))",
        "jsonl.at_most(share(.count),ratio(0,1))",
        "jsonl.at_most(share(.sum),ratio(1,2))",
        "jsonl.at_most(share(.mean),ratio(1,2))",
        "jsonl.below(share(.count),1)",
        "jsonl.below(share(.count),ratio(2,4))\njsonl.at_least(share(.count),ratio(1,2))",
        "jsonl.below(share(.count),ratio(1,2))\njsonl.at_most(share(.count),ratio(1,2))",
    ] {
        assert!(
            Template::compile(&format!("jsonl.count_by(.k,1)\n{rule}")).is_err(),
            "{rule}"
        );
    }
    let impossible = "jsonl.equals(.n,0)\njsonl.group_by(.k,indicator(.n > 0),.sum,1)\njsonl.at_most(share(.sum),ratio(1,2))";
    assert!(Template::compile(impossible).is_err());
    Ok(())
}

#[test]
fn check_group_share_arguments() -> Result<()> {
    let src = "jsonl.count_by(.k,1)\njsonl.above(share(.count),ratio($n,$d))";
    let t = Template::compile(src)?;
    t.bind(&["n=1", "d=2"])?;
    for args in [
        ["n=-1", "d=2"],
        ["n=2", "d=1"],
        ["n=1", "d=1"],
        ["n=1", "d=0"],
    ] {
        assert!(t.bind(&args).is_err());
    }
    for bad in [
        src.replace("ratio($n,$d)", "1"),
        src.replace("ratio($n,$d)", "ratio(1,1)"),
        src.replace("ratio($n,$d)", "ratio(3,2)"),
        src.replace(".count)", ".sum)"),
        src.replace(".count)", ".mean)"),
        src.replace("count_by(.k,1)", "count_value(.k,\"a\")"),
        format!("{src}\njsonl.at_least(share(.count),ratio(1,3))"),
        format!("{src}\njsonl.require_range(.sum,0,5)")
            .replace("count_by(.k,1)", "group_by(.k,.n,.sum,1)"),
        src.replace(
            "jsonl.count_by(.k,1)",
            "jsonl.equals(.n,0)\njsonl.group_by(.k,.n,.count,1,count_if(.n > 0))",
        ),
        src.replace(
            "jsonl.count_by(.k,1)",
            "jsonl.equals(.n,0)\njsonl.group_by(.k,indicator(.n > 0),.sum,1)",
        )
        .replace("share(.count)", "share(.sum)"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn fixed_minimum_keeps_the_group_score() -> Result<()> {
    use serde_json::{json, Value};
    // A wins on its own reference. Replacing that reference with the
    // larger of cap and floor would put B first. C ties A but misses
    // the strict floor, so it must not trigger the tie guard.
    let data = br#"{"k":"a","v":12,"cap":7}
{"k":"b","v":14,"cap":11}
{"k":"c","v":10,"cap":5}"#;
    let group = "jsonl.group_by(.k,.v,excess(.sum),reject_split_ties(1))";
    let common = "jsonl.above(.sum,$min)";
    let local = "jsonl.at_least(.sum,per_group(.cap))";
    for (first, second) in [(common, local), (local, common)] {
        let src = format!("{group}\n{first}\n{second}");
        let t = ReportTemplate::compile(&src)?;
        let (p, _, pin) = t.bind(&["min=10"], JsonIntegers::Numbers)?;
        let out: Value = serde_json::from_slice(&p.run(data.as_slice())?)?;
        assert_eq!(out["min_sum"], json!({"above":10}));
        assert_eq!(out["groups"], 2);
        assert_eq!(
            out["top"],
            json!([{"key":"a","count":1,"sum":12,"thresholds":{"sum":7}}])
        );
        let (other, _, changed) = t.bind(&["min=9"], JsonIntegers::Numbers)?;
        assert_ne!(pin, changed);
        assert!(other
            .run(data.as_slice())
            .unwrap_err()
            .to_string()
            .contains("splits a tie"));
        // An ineligible group with conflicting budgets is still invalid.
        let conflict = br#"{"k":"c","v":2,"cap":4}
{"k":"c","v":3,"cap":5}"#;
        assert!(p.run(conflict.as_slice()).is_err());
    }
    Ok(())
}

#[test]
fn same_input_counts_reserve_rows_for_both_periods() -> Result<()> {
    let rule = "jsonl.equals(.p,2)\njsonl.count_by(.k,1)\njsonl.at_least(.count,same_metric(.p == 1))\njsonl.at_least(.count,$min)";
    for (src, limit) in [
        (rule.to_string(), 499_999),
        (format!("{rule}\njsonl.above(.prior_count,1)"), 499_998),
        (format!("jsonl.require_pairs(.id:text)\n{rule}"), 250_000),
    ] {
        let t = Template::compile(&src)?;
        t.bind(&[&format!("min={limit}")])?;
        let over = (limit + 1).to_string();
        assert!(t.bind(&[&format!("min={over}")]).is_err());
        assert!(Template::compile(&src.replace("$min", &over)).is_err());
    }
    // A separate reference does not spend this input's row budget.
    Template::compile("jsonl.count_by(.k,1)\njsonl.at_least(.count,500000)\njsonl.at_least(.count,per_group(.quota))")?;
    Ok(())
}

#[test]
fn per_group_caps_keep_the_current_winner() -> Result<()> {
    use serde_json::{json, Value};
    // Lint exceeds its own budget by one. The refund puts build exactly at its cap.
    let a = br#"{"k":"build","units":9007199254740995,"budget":9007199254740993}
{"k":"lint","units":9007199254740994,"budget":9007199254740993}
{"k":"format","units":3,"budget":4}"#;
    let b = br#"{"k":"build","units":-2,"budget":9007199254740993}"#;
    let rule =
        "jsonl.sum_by(.k,.units,1)\njsonl.at_most(.sum,per_group(.budget))\njsonl.at_least(.sum,1)";
    let parts = || [InputPart::new(a.as_slice()), InputPart::new(b.as_slice())];
    let p = Program::compile(rule)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    assert_eq!(
        spec.per_group[0].bound,
        ReferenceBound::AtMost("budget".into())
    );
    assert!(spec.max_sum.is_none());
    let report = |p: &Program| -> Result<Value> {
        Ok(serde_json::from_slice(
            &p.run_parts(parts(), JsonIntegers::Numbers)?,
        )?)
    };
    let r = report(&p)?;
    assert_eq!(r["groups"], 2);
    assert_eq!(r["per_group"][0]["bound"], json!({"at_most":"budget"}));
    assert_eq!(
        r["top"],
        json!([{"key":"build","sum":"9007199254740993",
            "thresholds":{"sum":"9007199254740993"}}])
    );
    let strict = Program::compile(&rule.replace("at_most", "below"))?;
    assert_eq!(report(&strict)?["top"][0]["key"], "format");
    let both = Program::compile(&format!("{rule}\njsonl.at_most(.sum,10)"))?;
    assert_eq!(report(&both)?["top"][0]["key"], "format");
    let changed = br#"{"k":"build","units":-2,"budget":9007199254740992}"#;
    // The fixed ceiling would hide a disagreement between segments.
    assert!(both
        .counts_parts([
            InputPart::new(a.as_slice()),
            InputPart::new(changed.as_slice())
        ])
        .is_err());
    Ok(())
}

#[test]
fn check_reference_direction_and_sample_sizes() -> Result<()> {
    let source = "jsonl.equals(.p,2)\njsonl.count_by(.k,1)\njsonl.below(.count,same_metric(.p == 1))\njsonl.at_least(.count,$n)";
    let strict = Template::compile(source)?;
    strict.bind(&["n=249999"])?;
    assert!(strict.bind(&["n=250000"]).is_err());
    let inclusive = source.replace("below", "at_most");
    let paired = |s: &str| format!("jsonl.require_pairs(.id:int)\n{s}");
    assert!(Template::compile(&paired(source)).is_err());
    Template::compile(&paired(&inclusive))?.bind(&["n=250000"])?;
    let t = Template::compile(&format!(
        "{}\njsonl.at_least(.prior_count,4)\njsonl.at_most(.count,$cap)",
        paired(&inclusive)
    ))?;
    assert!(t.bind(&["n=1", "cap=3"]).is_err());
    t.bind(&["n=1", "cap=4"])?;
    // Conditional counts need not be equal even with the same set of identities.
    let conditional =
        paired(&source.replace("count_by(.k,1)", "group_by(.k,.v,.sum,1,count_if(.v > 0))"));
    let rows = br#"{"p":1,"id":1,"k":"a","v":1}
{"p":2,"id":1,"k":"a","v":0}"#;
    assert_eq!(
        Template::compile(&conditional)?
            .bind(&["n=0"])?
            .counts(rows.as_slice())?
            .groups,
        1
    );
    for rank in ["excess(.sum)", "growth_rate(.sum)"] {
        let code = format!("jsonl.group_by(.k,.v,{rank},1)\njsonl.at_most(.sum,per_group(.cap))");
        assert!(Template::compile(&code).is_err());
    }

    let caps = Program::compile("jsonl.count_by(.k,1)\njsonl.below(.count,per_group(.cap))")?;
    let data = br#"{"k":"a","cap":0}
{"k":"b","cap":500001}"#;
    assert_eq!(caps.counts(data.as_slice())?.groups, 1);
    assert!(caps.run(br#"{"k":"a","cap":-1}"#.as_slice()).is_err());

    let ratio = Template::compile("jsonl.group_by(.k,indicator(.v>0),.count,1)\njsonl.at_most(.mean,per_group(ratio(.pct,$base)))")?;
    let data = br#"{"k":"a","v":0,"pct":0}
{"k":"b","v":1,"pct":100}"#;
    assert_eq!(
        ratio.bind(&["base=100"])?.counts(data.as_slice())?.groups,
        2
    );
    assert!(ratio.bind(&["base=99"])?.counts(data.as_slice()).is_err());
    Ok(())
}

#[test]
fn per_group_thresholds_precede_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let input = br#"{"tool":"build","units":6,"budget":7}
{"tool":"lint","units":9,"budget":9}
{"tool":"build","units":4,"budget":7}
{"tool":"build","units":-2,"budget":7}"#;
    let src = "jsonl.group_by(.tool,.units,.sum,$k)\njsonl.above(.sum,per_group(.budget))";
    let template = ReportTemplate::compile_for(src, |name| match name {
        "tool" => Some(FieldType::Text),
        "units" | "budget" => Some(FieldType::Int),
        _ => None,
    })?;
    let (p, _, id) = template.bind(&["k=1"], JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(
        spec.per_group,
        &[GroupThreshold {
            measure: GroupField::Sum,
            denominator: None,
            reference: None,
            prior: None,
            bound: ReferenceBound::Above("budget".into())
        }]
    );
    assert_eq!(
        p.counts(input.as_slice())?,
        ReportCounts {
            matched: 4,
            groups: 1
        }
    );
    let report: Value = serde_json::from_slice(&p.run(input.as_slice())?)?;
    assert_eq!(
        report["top"],
        json!([{"key":"build","count":3,"sum":8,"thresholds":{"sum":7}}])
    );
    let equal = src.replace("above", "at_least");
    let (inclusive, other) = Program::compile_with_digest(&equal, &["k=1"], JsonIntegers::Numbers)?;
    assert_ne!(id, other);
    let report: Value = serde_json::from_slice(&inclusive.run(input.as_slice())?)?;
    assert_eq!(report["groups"], 2);
    assert_eq!(report["top"][0]["key"], "lint");
    let shared = Program::compile("jsonl.group_by(.k,.v,merged(1),1)\njsonl.at_least(.count,per_group(.n))\njsonl.above(.mean,per_group(.n))\njsonl.above(.sum,per_group(.quota))")?;
    let data = br#"{"k":"a","v":1,"quota":4,"n":2}
{"quota":4,"n":2,"k":"a","v":4}"#;
    let report: Value = serde_json::from_slice(&shared.run(data.as_slice())?)?;
    assert_eq!(
        report["top"],
        json!([{"key":"a","count":2,"sum":5,"count_position":1,
            "sum_position":1,"thresholds":{"mean":2,"count":2,"sum":4}}])
    );
    Ok(())
}

#[test]
fn per_group_thresholds_span_parts_and_keep_precision() -> Result<()> {
    use serde_json::{json, Value};
    let script = r#"jsonl.read("quote_wide")
jsonl.group_by([.team,.id:int],.n,.mean,with_ties(1))
jsonl.above(.mean,per_group(.budget))
jsonl.report("quote_wide")"#;
    let program = Program::compile(script)?;
    let a = br#"{"team":"a","id":"9007199254740993","n":4000000000000001,"budget":4000000000000000}
{"team":"a","id":"9007199254740992","n":4000000000000000,"budget":4000000000000000}"#;
    let b = br#"{"team":"a","id":"9007199254740993","n":4000000000000000,"budget":4000000000000000}
{"team":"a","id":"9007199254740993","n":4000000000000000,"budget":4000000000000000}"#;
    let parts = || [InputPart::new(a.as_slice()), InputPart::new(b.as_slice())];
    let report: Value =
        serde_json::from_slice(&program.run_parts(parts(), JsonIntegers::Numbers)?)?;
    assert_eq!(
        report["top"],
        json!([{"key":["a","9007199254740993"],"count":3,
            "sum":"12000000000000001","thresholds":{"mean":4000000000000000i64}}])
    );
    assert_eq!(
        program.counts_parts(parts())?,
        ReportCounts {
            matched: 4,
            groups: 1
        }
    );

    // A disagreement is an error even if no group could pass the fixed minimum.
    let strict =
        Program::compile(&script.replace("jsonl.above", "jsonl.at_least(.count,10)\njsonl.above"))?;
    let conflict = br#"{"team":"a","id":"9007199254740993","n":0,"budget":4000000000000001}"#;
    let bad = || {
        [
            InputPart::new(a.as_slice()),
            InputPart::new(conflict.as_slice()),
        ]
    };
    let err = strict.run_parts(bad(), JsonIntegers::Numbers).unwrap_err();
    assert!(
        format!("{err:#}").contains("row 3: per_group(.budget)"),
        "{err:#}"
    );
    assert!(strict.counts_parts(bad()).is_err());
    let wide = Program::compile("jsonl.sum_by(.k,.v,all)\njsonl.at_least(.sum,per_group(.limit))\njsonl.report(\"quote_wide\")")?;
    let nums = br#"{"k":"a","v":-9223372036854775808,"limit":-9223372036854775808}"#;
    let report: Value = serde_json::from_slice(&wide.run(nums.as_slice())?)?;
    assert_eq!(
        report["top"][0]["thresholds"]["sum"],
        "-9223372036854775808"
    );
    Ok(())
}

#[test]
fn per_group_ratios_match_exact_baselines() -> Result<()> {
    use serde_json::{json, Value};
    let program = Program::compile(
        r#"jsonl.group_by(.k,.v,.mean,1)
jsonl.above(.mean,per_group(ratio(.old_sum,.old_count)))
jsonl.report("quote_wide")"#,
    )?;
    // Both comparisons look like equality in binary64. The exact
    // improvement is 1/12, and the larger group has not changed.
    for q in [1i64 << 50, 1i64 << 52] {
        let mut data = String::new();
        for (k, value, numerator, denominator) in [
            ("higher", q + 1, 2 * q + 2, 2),
            ("a", q, 4 * q + 1, 4),
            ("a", q, 4 * q + 1, 4),
            ("a", q + 1, 4 * q + 1, 4),
        ] {
            data.push_str(&format!(
                "{}\n",
                json!({"k":k,"v":value,"old_sum":numerator,"old_count":denominator})
            ));
        }
        let wire = |v: i64| {
            if v >= 1 << 53 {
                json!(v.to_string())
            } else {
                json!(v)
            }
        };
        let report: Value = serde_json::from_slice(&program.run(data.as_bytes())?)?;
        assert_eq!(
            report["top"],
            json!([{"key":"a","count":3,"sum":wire(3*q+1),
                "thresholds":{"mean":{"numerator":wire(4*q+1),"denominator":4}}}])
        );
    }
    let rows = br#"{"k":"a","v":1,"old_sum":1,"old_count":2}"#;
    for other in [
        r#"{"k":"a","v":1,"old_sum":1,"old_count":3}"#,
        r#"{"k":"a","v":1,"old_sum":2,"old_count":4}"#,
        r#"{"k":"b","v":1,"old_sum":0,"old_count":0}"#,
        r#"{"k":"b","v":1,"old_sum":0,"old_count":4294967296}"#,
    ] {
        let parts = [
            InputPart::new(rows.as_slice()),
            InputPart::new(other.as_bytes()),
        ];
        assert!(program.counts_parts(parts).is_err());
    }
    Ok(())
}

#[test]
fn per_group_ratio_domains_and_binding() -> Result<()> {
    use JsonIntegers::Numbers;
    let base = "jsonl.group_by(.s,indicator(.time >= 80),.mean,1)";
    let row = br#"{"s":"cart","time":90,"target":70}"#.as_slice();
    let wrong = Program::compile(&format!("{base}\njsonl.above(.mean,per_group(.target))"))?;
    let err = wrong.matched(row).unwrap_err();
    assert!(format!("{err:#}").contains("per_group(ratio(.target, 100))"));
    let script = format!(
        "{base}\njsonl.at_least(.count,1)\njsonl.above(.mean,per_group(ratio(.target,$scale)))"
    );
    let source = ReportTemplate::compile(&script)?;
    let (program, _, pin) = source.bind(&["scale=100"], Numbers)?;
    assert_eq!(program.counts(row)?.groups, 1);
    assert!(source.bind(&["scale=0"], Numbers).is_err());
    assert!(source.bind(&["scale=4294967296"], Numbers).is_err());
    let (other, _, changed) = source.bind(&["scale=50"], Numbers)?;
    assert_ne!(pin, changed);
    assert!(other.counts(row).is_err());
    assert_eq!(program.counts(row)?.groups, 1);
    let invalid = script
        .replace(".count,1", ".count,10")
        .replace("$scale", "50");
    assert!(Program::compile(&invalid)?.matched(row).is_err());
    for bad in ["0", ".target", ".s", "1,2", "-1", "$missing"] {
        assert!(Program::compile(&script.replace("$scale", bad)).is_err());
    }
    assert!(ReportTemplate::compile(&script.replace("above(.mean", "above(.sum")).is_err());
    let columns = "jsonl.select(.s:text,.time:int,.target:int,.base:int)";
    let selected = format!("jsonl.at_least(.time,1)\n{columns}");
    let rule = format!(
        "jsonl.at_least(.time,1)\n{}",
        script.replace("$scale", ".base")
    );
    let filtered = Program::compile(&selected)?;
    Program::compile_after(&rule, &filtered, Numbers)?;
    assert!(Program::compile_preserving_matches(&rule, &filtered, Numbers).is_err());
    let guarded = Program::compile(&format!(
        "jsonl.require_range(.base,1,4294967295)\n{selected}"
    ))?;
    let dest = Program::compile_preserving_matches(&rule, &guarded, Numbers)?;
    let invalid = br#"{"s":"cart","time":0,"target":70,"base":0}"#;
    assert!(guarded.run(invalid.as_slice()).is_err());
    assert!(dest.matched(invalid.as_slice()).is_err());
    Ok(())
}

#[test]
fn per_group_checks_inputs_and_handoffs() -> Result<()> {
    use JsonIntegers::Numbers;
    let src =
        "jsonl.equals(.kind,\"pay\")\njsonl.sum_by(.k,.v,1)\njsonl.above(.sum,per_group(.cap))";
    let p = Program::compile(src)?;
    let valid = br#"{"k":"x","kind":"pay","v":9,"cap":8}
{"k":"x","kind":"skip","v":3,"cap":7}"#;
    assert_eq!(p.matched(valid.as_slice())?, 1);
    for row in [
        r#"{"k":"x","kind":"skip","v":0}"#,
        r#"{"k":"x","kind":"skip","v":0,"cap":"8"}"#,
        r#"{"k":"x","kind":"skip","v":0,"cap":1,"c\u0061p":1}"#,
    ] {
        assert!(p.counts(row.as_bytes()).is_err());
    }
    for bad in [".k", ".kind", "$limit", "8", ".cap,.limit", ""] {
        assert!(Program::compile(&src.replace("(.cap)", &format!("({bad})"))).is_err());
    }
    let base = "jsonl.group_by(.k,.v,.sum,1)";
    for (measure, operand) in [("sum", ".cap"), ("mean", "ratio(.old_sum,.old_count)")] {
        let Err(err) = Program::compile(&format!("{base}\njsonl.above(.{measure},{operand})"))
        else {
            panic!("a row column must be explicitly scoped to the group")
        };
        assert!(err.to_string().contains("per_group("));
    }
    let per = "jsonl.above(.sum,per_group(.cap))";
    for tail in [
        "jsonl.at_least(.sum,per_group(.budget))",
        "jsonl.at_least(.sum,1)\njsonl.above(.sum,2)",
        per,
        "jsonl.require_range(.sum,0,9)",
    ] {
        assert!(Program::compile(&format!("{base}\n{per}\n{tail}")).is_err());
    }
    let shared = Template::compile(&format!(
        "jsonl.equals(.kind,\"pay\")\n{base}\njsonl.at_least(.sum,$min)\n{per}"
    ))?;
    assert_eq!(shared.bind(&["min=9"])?.counts(valid.as_slice())?.groups, 1);
    assert_eq!(
        shared.bind(&["min=10"])?.counts(valid.as_slice())?.groups,
        0
    );
    for bad in [
        r#"jsonl.group_by(.k,indicator(.cap == "ok"),.sum,1)"#,
        r#"jsonl.group_by(.k,.v,.sum,1,count_if(.cap == "ok"))"#,
    ] {
        assert!(Program::compile(&format!("{bad}\n{per}")).is_err());
    }
    let sender = "jsonl.select(.k:text,.kind:text,.v:int,.cap:int)";
    let ok = Program::compile(sender)?;
    Program::compile_preserving_matches(src, &ok, Numbers)?;
    for cols in ["", ",.cap:text"] {
        let bad = Program::compile(&sender.replace(",.cap:int", cols))?;
        let Err(err) = Program::compile_after(src, &bad, Numbers) else {
            panic!()
        };
        let field = err.downcast_ref::<FieldError>().unwrap();
        assert_eq!(
            (field.line, field.argument, field.name.as_str()),
            (3, 2, "cap")
        );
    }
    let partial = Program::compile(&format!(
        "jsonl.group_by(.k,.v,.sum,all)\n{per}\njsonl.report(\"quote_wide\")"
    ))?;
    let reader = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by(.key,totals(.sum,.count),.mean,all)";
    assert!(Program::compile_from_partials(reader, &partial).is_err());
    Ok(())
}

#[test]
fn validate_final_sums_before_group_filters_and_limits() -> Result<()> {
    use serde_json::{json, Value};
    let bounds = "jsonl.require_range(.sum, $lo, $hi)";
    let limit = "jsonl.at_least(.sum, 1)";
    let debit = br#"{"id":"A","n":4294967295}"#.as_slice();
    let extra = br#"{"id":"A","n":1}"#.as_slice();
    let refund = br#"{"id":"A","n":-1}"#.as_slice();
    let other = br#"{"id":"B","n":-1}"#.as_slice();
    for reduce in [
        "jsonl.sum_by(.id, .n, 1)",
        "jsonl.group_by(.id, .n, separate, 1, count_if(.n >= 1))",
    ] {
        let src = format!("{reduce}\n{bounds}\n{limit}");
        let template = Template::compile(&src)?;
        let args = ["lo=0", "hi=4294967295"];
        let p = template.bind(&args)?;
        assert_eq!(
            p.report_spec().unwrap().require_sum,
            Some(IntegerBounds {
                min: 0,
                max: 4294967295
            })
        );
        assert!(p.match_conditions().unwrap().require_ranges.is_empty());
        assert!(template.bind(&["lo=1", "hi=0"]).is_err());
        let run = |parts: &[&[u8]]| {
            p.run_parts(
                parts.iter().copied().map(InputPart::new),
                JsonIntegers::Numbers,
            )
        };
        // An intermediate total can exceed the bounds before a refund.
        let result: Value = serde_json::from_slice(&run(&[debit, extra, refund])?)?;
        assert_eq!(result["require_sum"], json!({"min":0,"max":4294967295u64}));
        assert_eq!(result["groups"], 1);
        let zero: Value = serde_json::from_slice(&run(&[extra, refund])?)?;
        assert_eq!(zero["groups"], 0);
        for parts in [[debit, extra], [debit, other]] {
            assert!(run(&parts).unwrap_err().to_string().contains("group .sum"));
            assert!(p.counts_parts(parts.map(InputPart::new)).is_err());
        }
        assert!(Template::compile(&format!("{reduce}\n{limit}\n{bounds}")).is_err());
        assert!(Template::compile(&format!("{src}\n{bounds}")).is_err());
    }
    let named =
        Program::compile("jsonl.sum_value(.id, .n, \"A\")\njsonl.require_range(.sum, 1, 1)")?;
    assert_eq!(
        named
            .counts_parts([extra, other].map(InputPart::new))?
            .groups,
        1
    );
    assert_eq!(named.matched(other)?, 0);
    for bad in [
        "jsonl.count_by(.id, 1)\njsonl.require_range(.sum, 0, 1)",
        "jsonl.sum_by(.id,.n,1)\njsonl.require_range(.n, 0, 1)",
        "jsonl.group_by(.id,.n,.mean,1)\njsonl.require_range(.mean, 0, 1)",
        "jsonl.sum_by(.id,.n,1)\njsonl.require_range(.sum, 1, 0)",
    ] {
        assert!(Program::compile(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn preserve_matches_for_each_binding() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let producer = Template::compile(
            "jsonl.equals(.team, $name)\njsonl.at_least(.build, $id)\njsonl.select(.team: text, .build: int, .units: int)"
        )?.bind(&["name=dev", "id=9007199254740993"])?;
    let source = r#"jsonl.read("quote_wide")
jsonl.equals(.build, $id: int)
jsonl.sum_value(.team, .units, $name)"#;
    assert!(Template::compile_preserving_matches(source, &producer, Numbers).is_err());
    let template = Template::compile_preserving_matches(source, &producer, QuoteWide)?;
    let args = ["name=dev", "id=9007199254740993"];
    let approved = template.bind(&args)?;
    for (bad, field) in [
        (["name=ops", args[1]], ".team"),
        ([args[0], "id=9007199254740992"], ".build"),
    ] {
        let err = template.bind(&bad).err().unwrap();
        assert!(err.to_string().contains(field), "{err}");
    }
    let later = template.bind(&[args[0], "id=9007199254740994"])?;
    assert_ne!(approved.match_conditions(), later.match_conditions());
    assert_eq!(approved.report_spec(), template.bind(&args)?.report_spec());

    let private = Program::compile("jsonl.equals(.team, \"dev\")\njsonl.select(.units: int)")?;
    assert!(
        Program::compile_preserving_matches("jsonl.select(.units: int)", &private, Numbers)
            .is_err()
    );
    // The endpoints of the i64 domain can imply a filter without a
    // syntactically identical predicate.
    let sender = |cond: &str| Program::compile(&format!("{cond}\njsonl.select(.n: int)"));
    let min = sender("jsonl.at_least(.n, -9223372036854775808)")?;
    Program::compile_preserving_matches("jsonl.select(.n: int)", &min, Numbers)?;
    let max = sender("jsonl.equals(.n, 9223372036854775807)")?;
    let range = Template::compile_preserving_matches(
        "jsonl.at_least(.n, $n)\njsonl.select(.n: int)",
        &max,
        Numbers,
    )?;
    range.bind(&["n=9223372036854775807"])?;
    assert!(range.bind(&["n=9223372036854775806"]).is_err());
    Ok(())
}

#[test]
fn preserve_required_rows_and_duplicate_checks() -> Result<()> {
    use JsonIntegers::Numbers;
    let src = r#"jsonl.equals(.stage, "check")
jsonl.select(.stage: text, .tool: text, .id: int)"#;
    let sender = Program::compile(src)?;
    let required = r#"jsonl.require_row(.stage == "check", .tool == "test")
jsonl.require_row(.stage == $s, .tool == "lint")
jsonl.equals(.stage, "check")
jsonl.count_by(.tool, 1)"#;
    let template = Template::compile_preserving_matches(required, &sender, Numbers)?;
    template.bind(&["s=check"])?;
    let err = template.bind(&["s=compile"]).err().unwrap();
    assert!(err.to_string().contains("jsonl.require_row #2"), "{err}");

    let receiver = r#"jsonl.require_unique(.id: int, .tool: text)
jsonl.equals(.stage, "check")
jsonl.count_by(.tool, 1)"#;
    let raw = br#"{"stage":"check","id":1,"tool":"test"}
{"stage":"compile","id":1,"tool":"test"}"#;
    let ordinary = Program::compile_after(receiver, &sender, Numbers)?;
    assert!(ordinary.counts(&raw[..]).is_err());
    assert_eq!(ordinary.matched(sender.run(&raw[..])?.as_slice())?, 1);
    let err = Program::compile_preserving_matches(receiver, &sender, Numbers)
        .err()
        .unwrap();
    assert!(err.to_string().contains("jsonl.require_unique"), "{err}");
    let wrong = Program::compile(&format!(
        "jsonl.require_unique(.stage: text, .id: int)\n{src}"
    ))?;
    assert!(Program::compile_preserving_matches(receiver, &wrong, Numbers).is_err());
    let checked = Program::compile(&format!(
        "jsonl.require_unique(.tool: text, .id: int)\n{src}"
    ))?;
    Program::compile_preserving_matches(receiver, &checked, Numbers)?;
    assert!(checked.run(&raw[..]).is_err());
    Ok(())
}

#[test]
fn compile_against_selected_columns() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};
    let source = r#"jsonl.equals(.stage, $stage)
jsonl.select(.tool: text, .units: int, .event_id: int)"#;
    let sender = Template::compile(source)?.bind(&["stage=check"])?;
    let columns = sender.selection_spec().unwrap();
    assert_eq!(
        columns.conditions.equals,
        BTreeMap::from([("stage", "check")])
    );
    assert_eq!(
        columns.fields,
        [
            ("tool", FieldType::Text),
            ("units", FieldType::Int),
            ("event_id", FieldType::Int)
        ]
    );
    let header = "jsonl.read(\"quote_wide\")\n";
    let query = "jsonl.group_by(.tool, .units, .sum, 1, count_if(.event_id >= $start))";
    let protected = format!("{header}{query}");
    assert!(Template::compile_after(&protected, &sender, Numbers).is_err());
    assert!(Template::compile_after(query, &sender, QuoteWide).is_err());
    let receiver = Template::compile_after(&protected, &sender, QuoteWide)?;
    let raw = br#"{"tool":"a","units":2,"event_id":9007199254740993,"stage":"check"}"#;
    let wire = sender.run_with_integers(raw.as_slice(), QuoteWide)?;
    let ready = receiver.bind(&["start=9007199254740993"])?;
    let result: serde_json::Value = serde_json::from_slice(&ready.run(wire.as_slice())?)?;
    assert_eq!(
        result["top"],
        serde_json::json!([{"key":"a","count":1,"sum":2}])
    );
    assert!(ready.selection_spec().is_none());
    assert!(Program::compile_after(query, &ready, Numbers).is_err());
    // An unused integer column does not constrain a text-only consumer.
    assert!(Program::compile_after("jsonl.count_by(.tool, 1)", &sender, QuoteWide).is_ok());
    assert!(Program::compile_after("jsonl.select(.tool: text)", &sender, QuoteWide).is_ok());
    assert!(Program::compile_after("jsonl.select(.units: int)", &sender, QuoteWide).is_err());
    assert!(Program::compile_after(
        "jsonl.at_least(.units, 1)\njsonl.count_by(.tool, 1)",
        &sender,
        QuoteWide
    )
    .is_err());
    for (script, column, declared) in [
        ("jsonl.count_by(.stage, 1)", "stage", None),
        (
            "jsonl.count_by(.event_id, 1)",
            "event_id",
            Some(FieldType::Int),
        ),
        ("jsonl.select(.tool: int)", "tool", Some(FieldType::Text)),
        (
            "jsonl.group_by(.tool, .units, .sum, 1, count_if(.other >= 1))",
            "other",
            None,
        ),
    ] {
        let err = Program::compile_after(script, &sender, QuoteWide)
            .err()
            .unwrap();
        let field = err.downcast_ref::<FieldError>().unwrap();
        assert_eq!((field.name.as_str(), field.declared), (column, declared));
    }
    Ok(())
}

#[test]
fn round_trip_integer_columns_through_text() -> Result<()> {
    let edge = 1_i64 << 53;
    let select = "jsonl.select(.k: text, .n: int)";
    let writer = Program::compile(select)?;
    let read = "jsonl.read(\"quote_wide\")\n";
    let reader = Program::compile(&format!("{read}{select}"))?;
    let mode = JsonIntegers::QuoteWide;
    assert_eq!(writer.input_integers(), Some(JsonIntegers::Numbers));
    assert_eq!(reader.input_integers(), Some(mode));
    assert_eq!(
        Program::compile(include_str!("../examples/summary.mica"))?.input_integers(),
        None
    );
    let mut input = String::new();
    for n in [
        i64::MIN,
        -edge - 1,
        -edge,
        -edge + 1,
        -1,
        0,
        1,
        edge - 1,
        edge,
        edge + 1,
        i64::MAX,
    ] {
        input.push_str(&format!("{{\"k\":\"9007199254740993\",\"n\":{n}}}\n"));
    }
    let wire = writer.run_with_integers(input.as_bytes(), mode)?;
    assert_eq!(reader.run(wire.as_slice())?, input.as_bytes());
    assert_eq!(reader.run_with_integers(wire.as_slice(), mode)?, wire);
    assert!(writer.run(wire.as_slice()).is_err());
    assert!(reader.run(input.as_bytes()).is_err());
    let query = "jsonl.group_by(.k, .n, .count, 1, count_if(.n >= $floor))";
    let values = ["floor=9007199254740993"];
    let old = Template::compile(query)?.bind(&values)?;
    let template = Template::compile(&format!("{read}{query}"))?;
    let program = template.bind(&values)?;
    assert_ne!(old.match_conditions(), program.match_conditions());
    assert_eq!(
        program.report_spec().unwrap().conditions.input_integers,
        mode
    );
    let report: serde_json::Value = serde_json::from_slice(&program.run(wire.as_slice())?)?;
    assert_eq!(
        report["top"],
        serde_json::json!([{"key":"9007199254740993","count":2,"sum":-1}])
    );
    assert_eq!(report["input_integers"], "quote_wide");
    assert_eq!(
        program.counts(wire.as_slice())?,
        ReportCounts {
            matched: 11,
            groups: 1
        }
    );
    Ok(())
}

#[test]
fn reject_damaged_integer_handoffs_even_in_skipped_rows() -> Result<()> {
    let prefix = "jsonl.read(\"quote_wide\")\njsonl.equals(.k, \"keep\")\n";
    let good = "{\"k\":\"keep\",\"n\":\"9007199254740993\"}\n";
    for op in [
        "jsonl.select(.n: int)",
        "jsonl.sum_by(.k, .n, 1)",
        "jsonl.at_least(.n, 1)\njsonl.count_by(.k, 1)",
    ] {
        let program = Program::compile(&format!("{prefix}{op}"))?;
        let expected = program.run(good.as_bytes())?;
        for raw in [
            "9007199254740992",
            "-9007199254740992",
            "18446744073709551615",
            "\"9007199254740991\"",
            "\"-9007199254740991\"",
            "\"1\"",
            "\"-0\"",
            "\"+9007199254740992\"",
            "\"09007199254740992\"",
            "\"-09007199254740992\"",
            "\"9007199254740992 \"",
            "\" 9007199254740992\"",
            "\"9007199254740992.0\"",
            "\"9223372036854775808\"",
            "\"-9223372036854775809\"",
            "1e3",
            "1.5",
            "true",
            "null",
        ] {
            let bad = format!("{good}{{\"k\":\"skip\",\"n\":{raw}}}");
            let error = program.run(bad.as_bytes()).unwrap_err();
            let message = format!("{error:#}");
            assert!(
                message.contains("row 2") && message.contains(".n"),
                "{raw}: {message}"
            );
        }
        assert_eq!(program.run(good.as_bytes())?, expected);
    }
    Ok(())
}

#[test]
fn reuse_on_independent_inputs() {
    let program = Program::compile(include_str!("../examples/paths.mica")).unwrap();
    let good = &b"{\"path\":\"a\",\"bytes\":1024}\n"[..];
    assert_eq!(program.run(good).unwrap(), good);
    let bad = [good, b"{\"bytes\":1}\n"].concat();
    let err = program.run(&bad[..]).unwrap_err();
    assert!(format!("{err:#}").contains("row 2"));
    assert!(program
        .run(&b"{\"bytes\":1,\"path\":\"b\"}"[..])
        .unwrap()
        .is_empty());
    assert_eq!(program.run(good).unwrap(), good);
}

#[test]
fn declared_fields_locate_the_script_error() -> Result<()> {
    use FieldType::{Int, Text};
    let files = |name: &str| match name {
        "path" | "extension" => Some(Text),
        "bytes" => Some(Int),
        _ => None,
    };
    let short = include_str!("../examples/size-short.mica");
    let full = include_str!("../examples/size.mica");
    let select = include_str!("../examples/paths.mica");
    for (src, line, argument, name, requested, declared) in [
        (
            short.replace(".bytes, 3", ".byte, 3"),
            2,
            2,
            "byte",
            Int,
            None,
        ),
        (
            full.replace(".bytes, 3", ".byte, 3"),
            3,
            3,
            "byte",
            Int,
            None,
        ),
        (
            select.replace(".path: text", ".path: int"),
            2,
            1,
            "path",
            Int,
            Some(Text),
        ),
        (
            "# report\n\njsonl.count_by(.bytes, 1)".into(),
            3,
            1,
            "bytes",
            Text,
            Some(Int),
        ),
        (
            r#"jsonl.equals(.bytes, "11")
jsonl.count_by(.path, 1)"#
                .into(),
            1,
            1,
            "bytes",
            Text,
            Some(Int),
        ),
    ] {
        assert!(Program::compile(&src).is_ok());
        let err = Program::compile_for(&src, files)
            .err()
            .unwrap()
            .downcast::<FieldError>()?;
        assert_eq!(
            err,
            FieldError {
                line,
                argument,
                name: name.into(),
                requested,
                declared
            }
        );
    }
    let data = include_bytes!("../examples/files.jsonl").as_slice();
    for src in [short, full, select] {
        let checked = Program::compile_for(src, files)?;
        assert_eq!(checked.run(data)?, Program::compile(src)?.run(data)?);
    }
    // A closed contract cannot silently fall back to a different input format.
    assert!(Program::compile_for(include_str!("../examples/summary.mica"), files).is_err());
    assert!(Program::compile_for(include_str!("../examples/review.mica"), files).is_err());
    assert!(Program::compile_for(short, |_| None).is_err());
    Ok(())
}

#[test]
fn named_key_agrees_with_text_filters() -> Result<()> {
    let usage = include_bytes!("../examples/usage.jsonl").as_slice();
    let fields = |name: &str| match name {
        "tool" | "stage" => Some(FieldType::Text),
        "units" => Some(FieldType::Int),
        _ => None,
    };
    let query = r#"jsonl.equals(.stage, "check")
jsonl.sum_value(.tool, .units, "test")"#;
    let valid = Program::compile_for(query, fields)?;
    assert_eq!(valid.matched(usage)?, 2);
    let absent = query.replace("\"test\"", "\"absent\"");
    assert_eq!(Program::compile(&absent)?.matched(usage)?, 0);

    let conflict = query.replace(".tool", ".stage");
    for result in [
        Program::compile(&conflict),
        Program::compile_for(&conflict, fields),
    ] {
        assert_eq!(
            result.err().unwrap().to_string(),
            "line 2, argument 1: conflicting values for .stage in jsonl.equals and jsonl.sum_value"
        );
    }

    let repeated = r#"jsonl.equals(.tool, "format, lint")
jsonl.equals(.stage, "check")
jsonl.count_value(.tool, "format,\u0020lint")"#;
    assert_eq!(Program::compile(repeated)?.matched(usage)?, 1);
    assert!(Program::compile(&repeated.replace("0020lint", "0020Lint")).is_err());
    let names = Program::compile("jsonl.count_by(.name,1)")?;
    for name in [
        "",
        " ",
        "~",
        " ! ",
        "\x1f",
        "\x7f",
        "中",
        "\u{a0}",
        "中\u{85}",
        "\x7f中",
    ] {
        let data = serde_json::to_vec(&serde_json::json!({"name":name}))?;
        let valid = !name.trim().is_empty() && !name.chars().any(char::is_control);
        assert_eq!(names.counts(data.as_slice()).is_ok(), valid, "{name:?}");
    }
    Ok(())
}

#[test]
fn conditions_describe_report_matches() -> Result<()> {
    let usage = include_bytes!("../examples/usage.jsonl").as_slice();
    let expected = MatchConditions {
        input_integers: JsonIntegers::Numbers,
        input_counted: false,
        require_selection: None,
        inventory_sha256: None,
        require_unique: BTreeMap::new(),
        require_rows: &[],
        require_ranges: &[],
        equals_int: BTreeMap::new(),
        equals: BTreeMap::from([("stage", "check"), ("tool", "test")]),
        at_least: BTreeMap::new(),
        above: BTreeMap::new(),
        compare_int: &[],
    };
    for source in [
        include_str!("../examples/test-units.mica"),
        r#"jsonl.equals(.stage, "check")
jsonl.count_value(.tool, "test")"#,
        r#"jsonl.equals(.tool, "t\u0065st")
jsonl.equals(.stage, "check")
jsonl.sum_value(.tool, .units, "test")"#,
        r#"jsonl.equals(.tool, "test")
jsonl.equals(.stage, "check")
jsonl.count_by(.stage, 1)"#,
    ] {
        let program = Program::compile(source)?;
        assert_eq!(program.match_conditions().unwrap(), expected);
        assert_eq!(program.matched(usage)?, 2);
    }
    let signed = Program::compile("jsonl.at_least(.units, -2)\njsonl.sum_by(.tool, .units, 1)")?;
    let conditions = signed.match_conditions().unwrap();
    assert_eq!(conditions.at_least, BTreeMap::from([("units", -2)]));
    assert!(conditions.equals.is_empty());
    let all = Program::compile("jsonl.count_by(.tool, 1)")?;
    let unfiltered = all.match_conditions().unwrap();
    assert!(unfiltered.at_least.is_empty() && unfiltered.equals.is_empty());
    for source in [
        include_str!("../examples/paths.mica"),
        include_str!("../examples/summary.mica"),
    ] {
        let program = Program::compile(source)?;
        assert!(program.match_conditions().is_none());
        assert!(program.report_spec().is_none());
    }
    Ok(())
}

#[test]
fn report_spec_distinguishes_rankings() -> Result<()> {
    let files = include_bytes!("../examples/files.jsonl").as_slice();
    let short = include_str!("../examples/size-short.mica");
    let sizes = Program::compile(short)?;
    let full = Program::compile(include_str!("../examples/size.mica"))?;
    let counts = Program::compile(include_str!("../examples/files.mica"))?;
    let four = Program::compile(&short.replace("3)", "4)"))?;
    let spec = sizes.report_spec().unwrap();
    assert_eq!(full.report_spec().unwrap(), spec);
    assert_eq!(spec.group_by, ["extension"]);
    assert_eq!(spec.metric, Metric::Sum("bytes"));
    assert_eq!(spec.limit, GroupLimit::Top(3));
    assert_eq!(counts.report_spec().unwrap().metric, Metric::Count);
    assert_eq!(sizes.run(files)?, four.run(files)?);
    assert_eq!(four.report_spec().unwrap().limit, GroupLimit::Top(4));

    let named = Program::compile(include_str!("../examples/test-units.mica"))?;
    let explicit = Program::compile(
        r#"jsonl.equals(.tool, "t\u0065st")
jsonl.equals(.stage, "check")
jsonl.sum_by(.tool, .units, 1)"#,
    )?;
    let spec = named.report_spec().unwrap();
    assert_eq!(spec, explicit.report_spec().unwrap());
    assert_eq!(spec.conditions.equals.get("tool"), Some(&"test"));
    assert_eq!(spec.metric, Metric::Sum("units"));
    assert_eq!(spec.limit, GroupLimit::Top(1));
    Ok(())
}

#[test]
fn allow_zero_counts_but_reject_impossible_minima() -> Result<()> {
    let src = r#"jsonl.equals(.stage, "check")
jsonl.group_by(.tool, .units, .sum, 1, count_if(.stage == "compile"))
jsonl.at_least(.count, 1)"#;
    let err = Program::compile(src).err().unwrap().to_string();
    assert!(err.contains("line 3") && err.contains(".stage"), "{err}");
    let data = include_bytes!("../examples/usage.jsonl").as_slice();
    let empty = Program::compile(&src.replace(".count, 1", ".count, 0"))?;
    assert_eq!(
        empty.counts(data)?,
        ReportCounts {
            matched: 4,
            groups: 3
        }
    );
    for (from, to, bad, valid) in [
        ("\"check\"", "$stage", "stage=check", "stage=compile"),
        ("\"compile\"", "$stage", "stage=compile", "stage=check"),
        (".count, 1", ".count, $n", "n=1", "n=0"),
    ] {
        let template = Template::compile(&src.replace(from, to))?;
        assert!(template.bind(&[bad]).is_err());
        assert!(template.bind(&[valid])?.counts(data)?.groups > 0);
    }
    let query = "jsonl.require_range(.duration_ms,0,130)
jsonl.group_by(.tool,.units,.sum,1,count_if(.duration_ms > 130))";
    // Nobody exceeds the ceiling. We still want the net amount.
    let summary: serde_json::Value = serde_json::from_slice(&Program::compile(query)?.run(data)?)?;
    assert_eq!(
        summary["top"],
        serde_json::json!([{"key":"lint","count":0,"sum":9}])
    );
    let positive = format!("{query}\njsonl.above(.count,0)");
    for test in ["> 130", ">= 131", "== -1", "== 131"] {
        let err = Template::compile(&positive.replace("> 130", test))
            .err()
            .unwrap();
        assert!(
            format!("{err:#}").contains("jsonl.require_range and count_if"),
            "{err:#}"
        );
    }
    for test in ["> 129", ">= 130", "== 0", "== 130"] {
        assert!(
            Program::compile(&positive.replace("> 130", test))?
                .counts(data)?
                .groups
                > 0
        );
    }
    let edge = "jsonl.require_range(.ns,$start,$end)
jsonl.group_by(.tool,.units,.sum,1,count_if(.ns == $refund:int))
jsonl.at_least(.count,$n)";
    let t = Template::compile(edge)?;
    let args = ["start=9007199254740993", "end=9007199254740994"];
    let bind = |at, n| t.bind(&[args[0], args[1], at, n]);
    assert!(bind("refund=9007199254740992", "n=1").is_err());
    bind("refund=9007199254740992", "n=0")?;
    bind("refund=9007199254740993", "n=1")?;
    Ok(())
}

#[test]
fn count_charges_without_losing_adjustments() -> Result<()> {
    let raw = include_str!("../examples/usage.jsonl");
    let once = raw
        .replace(":6,", ":9,")
        .replace(":4,", ":0,")
        .replace(":-2,", ":-1,");
    let refund = raw.replace(":-2,", ":-3,");
    let src = "jsonl.group_by(.tool, .units, .sum, 1, count_if(.units >= $price))\njsonl.at_least(.count, 2)\njsonl.at_least(.sum, 8)";
    let all = Program::compile(&src.replace(", count_if(.units >= $price)", ""))?;
    assert_eq!(all.run(raw.as_bytes())?, all.run(once.as_bytes())?);
    let template = Template::compile_for(src, |name| match name {
        "tool" => Some(FieldType::Text),
        "units" => Some(FieldType::Int),
        _ => None,
    })?;
    let paid = template.bind(&["price=1"])?;
    assert_eq!(paid.match_conditions(), all.match_conditions());
    let mut expected = all.report_spec().unwrap();
    let predicate = CountIf::AtLeast(Condition {
        field: "units".into(),
        value: 1,
    });
    let Metric::CountAndSum { count_if, .. } = &mut expected.metric else {
        panic!()
    };
    *count_if = Some(&predicate);
    assert_eq!(paid.report_spec().unwrap(), expected);
    assert_ne!(
        template.bind(&["price=0"])?.report_spec().unwrap(),
        expected
    );
    assert!(template.bind(&["price=1.0"]).is_err());
    assert_eq!(
        template.bind(&["price=0"])?.counts(once.as_bytes())?.groups,
        1
    );
    for (data, groups) in [(raw, 1), (&once, 0), (&refund, 0)] {
        assert_eq!(
            paid.counts(data.as_bytes())?,
            ReportCounts { matched: 8, groups }
        );
    }
    let result: serde_json::Value = serde_json::from_slice(&paid.run(raw.as_bytes())?)?;
    assert_eq!(
        result["top"],
        serde_json::json!([{"key":"build","count":2,"sum":8}])
    );
    let text = "jsonl.group_by(.tool, .units, .count, 1, count_if(.stage == $stage))";
    let t = Template::compile(text)?;
    let exact = t.bind(&["stage=check, >= \")"])?;
    let literal = Program::compile(&text.replace("$stage", r#""check, >= \")""#))?;
    assert_eq!(exact.report_spec(), literal.report_spec());
    assert!(t.bind(&[&format!("stage={}", "a".repeat(129))]).is_err());
    assert!(Template::compile(&text.replace(", 1,", ", $stage,")).is_err());
    Ok(())
}

#[test]
fn require_both_measures_on_the_same_key() -> Result<()> {
    let usage = include_str!("../examples/usage.jsonl");
    let changed = usage.replace(":-2,", ":-3,").replace(":2,", ":8,");
    let read = |name: &str| match name {
        "tool" => Some(FieldType::Text),
        "units" => Some(FieldType::Int),
        _ => None,
    };
    let src = "jsonl.group_by(.tool, .units, .sum, $k)\njsonl.at_least(.sum, $floor)\njsonl.at_least(.count, $n)";
    let template = Template::compile_for(src, read)?;
    let args = ["k=1", "n=2", "floor=8"];
    let program = template.bind(&args)?;
    let spec = program.report_spec().unwrap();
    assert_eq!(spec.group_by, ["tool"]);
    assert_eq!(spec.limit, GroupLimit::Top(1));
    assert_eq!(spec.min_total, None);
    assert_eq!(
        spec.metric,
        Metric::CountAndSum {
            value: "units",
            rank_by: GroupOrder::One(GroupField::Sum),
            count_if: None,
            min_count: Some(GroupBound::AtLeast(2)),
            min_sum: Some(GroupBound::AtLeast(8)),
            min_mean: None,
        }
    );
    let other = Template::compile_for(&src.replace(".sum, $k", ".count, $k"), read)?.bind(&args)?;
    assert_ne!(other.report_spec().unwrap(), spec);
    assert!(template.bind(&["k=1", "n=500001", "floor=8"]).is_err());
    assert!(template.bind(&["k=21", "n=2", "floor=8"]).is_err());
    for single in [
        "jsonl.count_by(.tool, 1)\njsonl.at_least(.count, 2)",
        "jsonl.sum_by(.tool, .units, 1)\njsonl.at_least(.sum, 8)",
    ] {
        let old = Program::compile(single)?;
        assert_eq!(old.run(usage.as_bytes())?, old.run(changed.as_bytes())?);
    }
    for (data, groups) in [(usage, 1), (changed.as_str(), 0)] {
        assert_eq!(
            program.counts(data.as_bytes())?,
            ReportCounts { matched: 8, groups }
        );
    }
    let relaxed = template.bind(&["floor=7", "n=2", "k=1"])?;
    assert_eq!(relaxed.counts(changed.as_bytes())?.groups, 1);
    assert_eq!(program.counts(changed.as_bytes())?.groups, 0);
    Ok(())
}

#[test]
fn filter_final_totals_before_ranking() -> Result<()> {
    let usage = include_bytes!("../examples/usage.jsonl").as_slice();
    let base = "jsonl.sum_by(.tool, .units, 1)";
    let regular = Program::compile(base)?;
    let rule = Program::compile_for(
        &format!("{base}\njsonl.at_least(.sum, 8)"),
        |name| match name {
            "tool" => Some(FieldType::Text),
            "units" => Some(FieldType::Int),
            _ => None,
        },
    )?;
    let mut expected = regular.report_spec().unwrap();
    assert_eq!(expected.min_total, None);
    expected.min_total = Some(GroupBound::AtLeast(8));
    assert_eq!(rule.report_spec(), Some(expected));
    assert_eq!(rule.match_conditions(), regular.match_conditions());
    let adjusted = std::str::from_utf8(usage)?.replace(":-2", ":-3");
    assert_eq!(regular.run(usage)?, regular.run(adjusted.as_bytes())?);
    for (data, groups) in [(usage, 2), (adjusted.as_bytes(), 1)] {
        let report: serde_json::Value = serde_json::from_slice(&rule.run(data)?)?;
        assert_eq!(rule.counts(data)?, ReportCounts { matched: 8, groups });
        assert_eq!(report["matched"], 8);
        assert_eq!(report["min_total"], 8);
        assert_eq!(report["groups"], groups);
        assert_eq!(report["top"], serde_json::json!([{"key":"lint","sum":9}]));
    }

    let count = Program::compile("jsonl.count_by(.tool, 1)\njsonl.at_least(.count, 3)")?;
    let report: serde_json::Value = serde_json::from_slice(&count.run(usage)?)?;
    assert_eq!(report["groups"], 2);
    assert_eq!(
        report["top"],
        serde_json::json!([{"key":"build","count":3}])
    );
    assert_eq!(
        count.report_spec().unwrap().min_total,
        Some(GroupBound::AtLeast(3))
    );
    let none = Program::compile("jsonl.count_value(.tool, \"test\")\njsonl.at_least(.count, 4)")?;
    let report: serde_json::Value = serde_json::from_slice(&none.run(usage)?)?;
    assert_eq!(none.matched(usage)?, 3);
    assert_eq!(
        none.counts(usage)?,
        ReportCounts {
            matched: 3,
            groups: 0
        }
    );
    assert_eq!(report["groups"], 0);
    assert_eq!(report["top"], serde_json::json!([]));
    Ok(())
}

#[test]
fn rank_ties_before_truncation() -> Result<()> {
    use serde_json::{json, Value};
    let rows = br#"{"t":"a","u":10}
{"t":"z","u":7}
{"t":"x","u":1}
{"t":"y","u":3}
{"t":"x","u":1}
{"t":"y","u":3}
{"t":"z","u":5}
{"t":"z","u":-2}
{"t":"y","u":3}
{"t":"x","u":1}"#;
    let query =
        |rank: &str, k: &str| format!("jsonl.group_by(.t, .u, {rank}, {k}, count_if(.u >= 1))");
    let mut rules = Vec::new();
    for (rank, expected, first) in [
        (".sum", json!("sum"), "a"),
        (".count", json!("count"), "x"),
        ("[.sum, .count]", json!(["sum", "count"]), "z"),
        ("[.count, .sum]", json!(["count", "sum"]), "y"),
    ] {
        let one = Template::compile(&query(rank, "$k"))?.bind(&["k=1"])?;
        let all = Program::compile(&query(rank, "all"))?;
        let result: Value = serde_json::from_slice(&one.run(&rows[..])?)?;
        let full: Value = serde_json::from_slice(&all.run(&rows[..])?)?;
        assert_eq!(result["rank_by"], expected);
        assert_eq!(result["top"][0]["key"], first);
        assert_eq!(result["top"][0], full["top"][0]);
        assert_eq!(result["groups"], 4);
        rules.push(one);
    }
    for (i, rule) in rules.iter().enumerate() {
        for previous in &rules[..i] {
            assert_eq!(previous.match_conditions(), rule.match_conditions());
            assert_ne!(previous.report_spec(), rule.report_spec());
        }
    }
    let spec = rules[2].report_spec().unwrap();
    let Metric::CountAndSum { rank_by, .. } = spec.metric else {
        panic!("expected both measures")
    };
    assert_eq!(
        rank_by,
        GroupOrder::Pair([GroupField::Sum, GroupField::Count])
    );
    // A difference of one in the second measure must survive the ranking,
    // even when both sums would round to the same binary64 number.
    let wide = br#"{"t":"a","u":9007199254740992}
{"t":"z","u":9007199254740993}"#;
    let out = rules[3].run_with_integers(&wide[..], JsonIntegers::QuoteWide)?;
    assert_eq!(
        serde_json::from_slice::<Value>(&out)?["top"],
        json!([
            {"key":"z","count":1,"sum":"9007199254740993"}
        ])
    );
    Ok(())
}

#[test]
fn group_upper_bounds_before_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let files = include_bytes!("../examples/files-grown.jsonl").as_slice();
    let src = "jsonl.sum_by(.extension,.bytes,1)\njsonl.at_most(.sum,$budget)";
    let template = Template::compile(src)?;
    let fits = template.bind(&["budget=8192"])?;
    let strict = Template::compile(&src.replace("at_most", "below"))?.bind(&["budget=8192"])?;
    assert_eq!(fits.match_conditions(), strict.match_conditions());
    assert_eq!(
        fits.report_spec().unwrap().max_sum,
        Some(GroupUpperBound::AtMost(8192))
    );
    assert_eq!(
        strict.report_spec().unwrap().max_sum,
        Some(GroupUpperBound::Below(8192))
    );
    let report: Value = serde_json::from_slice(&fits.run(files)?)?;
    assert_eq!(report["top"], json!([{"key":"map","sum":8192}]));
    assert_eq!(report["max_sum"], 8192);
    assert_eq!(report["matched"], 6);
    assert_eq!(report["groups"], 3);
    let smaller: Value = serde_json::from_slice(&strict.run(files)?)?;
    assert_eq!(smaller["top"], json!([{"key":"css","sum":1984}]));
    assert_eq!(smaller["max_sum"], json!({"below":8192}));
    assert_eq!(smaller["groups"], 2);
    assert_eq!(template.bind(&["budget=379"])?.counts(files)?.groups, 0);

    // Eligibility cannot hide a failed input contract or an invalid total.
    let checked = src.replace("\n", "\njsonl.require_range(.sum,0,8192)\n");
    assert!(Template::compile(&checked)?
        .bind(&["budget=8192"])?
        .run(files)
        .is_err());
    let wide = template.bind(&["budget=-9223372036854775808"])?;
    let negative = br#"{"extension":"a","bytes":-9223372036854775808}"#;
    let one: Value = serde_json::from_slice(&wide.run(negative.as_slice())?)?;
    assert_eq!(one["max_sum"], i64::MIN.to_string());
    assert_eq!(one["top"][0]["sum"], one["max_sum"]);
    let overflow = br#"{"extension":"a","bytes":9223372036854775807}
{"extension":"a","bytes":1}"#;
    assert!(wide.run(overflow.as_slice()).is_err());

    let usage = include_bytes!("../examples/usage.jsonl").as_slice();
    let zero = Program::compile(
        "jsonl.group_by(.tool,.units,.sum,1,count_if(.units>10))\njsonl.at_most(.count,0)",
    )?;
    assert_eq!(zero.counts(usage)?.groups, 4);
    Ok(())
}

#[test]
fn check_upper_bounds_when_binding() -> Result<()> {
    let count = Template::compile(
        "jsonl.count_by(.k,1)\njsonl.below(.count,$hi)\njsonl.above(.count,$lo)",
    )?;
    assert!(count.bind(&["hi=3", "lo=2"]).is_err());
    assert!(count.bind(&["hi=1", "lo=0"]).is_err());
    assert_eq!(
        count
            .bind(&["hi=4", "lo=2"])?
            .report_spec()
            .unwrap()
            .max_count,
        Some(GroupUpperBound::Below(4))
    );
    let rate = "jsonl.group_by(.k,indicator(.n > 0),.count,1)\njsonl.at_least(.mean,ratio(2,6))\njsonl.at_most(.mean,ratio($num,$den))";
    let template = Template::compile(rate)?;
    for args in [["num=0", "den=3"], ["num=1", "den=0"], ["num=4", "den=3"]] {
        assert!(template.bind(&args).is_err());
    }
    let limit = template.bind(&["num=1", "den=3"])?;
    assert_eq!(
        limit
            .report_spec()
            .unwrap()
            .max_mean
            .unwrap()
            .value()
            .parts(),
        (1, 3)
    );
    assert!(Template::compile(&rate.replace("at_most", "below"))?
        .bind(&["num=1", "den=3"])
        .is_err());
    for rule in [
            "jsonl.at_most(.count,1)\njsonl.count_by(.k,1)",
            "jsonl.count_by(.k,1)\njsonl.at_most(.sum,1)",
            "jsonl.count_by(.k,1)\njsonl.below(.count,3)\njsonl.at_most(.count,2)",
            "jsonl.sum_by(.k,.n,1)\njsonl.below(.sum,-9223372036854775808)",
            "jsonl.sum_by(.k,.n,1)\njsonl.below(.sum,4)\njsonl.above(.sum,3)",
            "jsonl.group_by(.k,.n,.sum,1,count_if(.n>0))\njsonl.at_most(.mean,1)",
            "jsonl.group_by(.k,.n,.sum,1)\njsonl.below(.mean,same_metric($prior))\njsonl.above(.mean,per_group(.other))",
        ] {
            assert!(Template::compile(rule).is_err(), "{rule}");
        }
    Ok(())
}

#[test]
fn ascending_rankings_keep_exact_scores_and_key_order() -> Result<()> {
    use serde_json::{json, Value};
    use GroupField::{Count, Mean, Sum};
    use SortField::{Asc, Desc};

    // Both quotients round to the same binary64 value. Their cross
    // products differ by one. A real tie would stop this program.
    let rates = br#"{"route":"a","failed":20000001,"calls":2000000101}
{"route":"z","failed":20000000,"calls":2000000001}"#;
    let route = "jsonl.require_range(.failed,0,.calls)\n\
                     jsonl.group_by(.route,totals(.failed,.calls),asc(.mean),reject_split_ties(1))";
    let p = Program::compile(route)?;
    let result: Value = serde_json::from_slice(&p.run(rates.as_slice())?)?;
    assert_eq!(
        result["top"],
        json!([{"key":"z","sum":20000000,"count":2000000001}])
    );
    assert_eq!(result["rank_by"], json!({"asc":"mean"}));
    assert_eq!(
        serde_json::from_value::<GroupOrder>(result["rank_by"].clone())?,
        GroupOrder::Asc(Mean)
    );
    let old = Program::compile(&route.replace("asc(.mean)", ".mean"))?;
    assert_eq!(old.match_conditions(), p.match_conditions());
    assert_ne!(old.report_spec(), p.report_spec());

    // Priority applies to each measure. A negative sum need not be
    // negated, and equal scores always break by the full typed key.
    let data = br#"{"k":9007199254740993,"n":-9223372036854775808}
{"k":2,"n":0}
{"k":9007199254740992,"n":-9223372036854775808}
{"k":1,"n":-4}
{"k":1,"n":-5}"#;
    let src = "jsonl.group_by(.k:int,.n,[asc(.sum),.count],with_ties(1))";
    let p = Program::compile(src)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    let Metric::CountAndSum { rank_by, .. } = spec.metric else {
        panic!()
    };
    assert_eq!(rank_by.sort_fields(), Some((Asc(Sum), Some(Desc(Count)))));
    let result: Value = serde_json::from_slice(&p.run(data.as_slice())?)?;
    assert_eq!(
        result["top"],
        json!([
            {"key":"9007199254740992","sum":"-9223372036854775808","count":1},
            {"key":"9007199254740993","sum":"-9223372036854775808","count":1}
        ])
    );
    assert_eq!(
        serde_json::from_value::<GroupOrder>(result["rank_by"].clone())?,
        rank_by
    );
    let check = Program::compile(&src.replace("with_ties", "reject_split_ties"))?;
    let error = check.counts(data.as_slice()).unwrap_err();
    let tie = error.downcast_ref::<SplitTie>().unwrap();
    assert_eq!((tie.primary, tie.secondary), (Sum, Some(Count)));
    Ok(())
}

#[test]
fn rank_indicator_shares_with_complete_denominators() -> Result<()> {
    use serde_json::{json, Value};
    let usage = include_str!("../examples/usage.jsonl");
    let files = include_str!("../examples/files.jsonl");
    let extra = |ext: &str| {
        format!("{files}{{\"extension\":\"{ext}\",\"bytes\":0}}\n{{\"extension\":\"{ext}\",\"bytes\":0}}\n")
    };
    for (key, field, threshold, before, after, winners) in [
        (
            "stage",
            "duration_ms",
            50,
            usage.replacen('\n', " \n", 1),
            usage.replacen("adjust", "compile", 1),
            [("compile", 2, 2), ("check", 3, 4)],
        ),
        (
            "extension",
            "bytes",
            4096,
            extra("css"),
            extra("map"),
            [("map", 1, 1), ("js", 1, 2)],
        ),
    ] {
        // Move zero-valued rows. Even the full previous summaries have
        // identical bytes, while the highest share changes hands.
        let old = Program::compile(&format!(
            "jsonl.group_by(.{key}, .{field}, .count, all, count_if(.{field} >= {threshold}))"
        ))?;
        assert_eq!(old.run(before.as_bytes())?, old.run(after.as_bytes())?);
        let source = format!("jsonl.group_by(.{key}, indicator(.{field} >= $n), .mean, 1)");
        let template = Template::compile_for(&source, |name| match name {
            n if n == key => Some(FieldType::Text),
            n if n == field => Some(FieldType::Int),
            _ => None,
        })?;
        let p = template.bind(&[&format!("n={threshold}")])?;
        assert_eq!(p.match_conditions(), old.match_conditions());
        assert_eq!(
            p.report_spec().unwrap().metric,
            Metric::Indicator {
                indicator: &CountIf::AtLeast(Condition {
                    field: field.into(),
                    value: threshold
                }),
                rank_by: GroupOrder::One(GroupField::Mean),
                min_count: None,
                min_sum: None,
                min_mean: None,
            }
        );
        for (raw, (name, hits, rows)) in [&before, &after].into_iter().zip(winners) {
            let result: Value = serde_json::from_slice(&p.run(raw.as_bytes())?)?;
            assert_eq!(result["matched"], raw.lines().count());
            assert_eq!(
                result["top"],
                json!([{"key":name, "sum":hits, "count":rows}])
            );
            assert_eq!(
                result["indicator"],
                json!({"at_least":{"field":field,"value":threshold}})
            );
            assert!(result.get("count_if").is_none() && result.get("value").is_none());
        }
    }
    Ok(())
}

#[test]
fn indicator_validation_and_binding() -> Result<()> {
    use serde_json::{json, Value};
    let base = "jsonl.group_by(.k, indicator(.v >= 3), .mean, 1)";
    // Touching closed ranges allow equality but not a strict overrun.
    let pair = "jsonl.require_range(.v,-10,7)
jsonl.require_range(.budget,$lo,20)
jsonl.group_by(.k,indicator(.v > .budget),.mean,1)
jsonl.above(.mean,0)";
    for (op, last) in [(">", 6), (">=", 7), ("==", 7)] {
        let template = Template::compile(&pair.replace(">", op))?;
        template.bind(&[&format!("lo={last}")])?;
        let err = template.bind(&[&format!("lo={}", last + 1)]).err().unwrap();
        assert!(err
            .to_string()
            .contains("jsonl.require_range and indicator"));
    }
    let mixed = format!("jsonl.require_range(.v,.lo,$hi)\n{base}\njsonl.above(.sum,0)");
    let t = Template::compile(&mixed)?;
    assert!(t.bind(&["hi=2"]).is_err());
    t.bind(&["hi=3"])?;
    // An unrelated placeholder must not hide a fixed contradiction.
    assert!(Template::compile(&mixed.replace(".lo,$hi", "$lo,2")).is_err());
    // A column upper bound supplies no constant ceiling.
    Template::compile(&mixed.replace(".lo,$hi", "0,.hi"))?;
    let percentage = Template::compile(&format!("{base}\njsonl.at_least(.mean, $pct)"))?;
    let err = percentage.bind(&["pct=67"]).err().unwrap();
    assert!(err.to_string().contains("ratio(67, 100) in the script"));
    for invalid in [
        "indicator(.v)",
        "indicator(.v > true)",
        "indicator(.v == true)",
        "indicator(.v >= 0, .k == 1)",
        "indicator(.k == 1)",
        "indicator(.v == $n: bool)",
        "indicator($test)",
        "count_if(.v >= 3)",
    ] {
        assert!(
            Program::compile(&base.replace("indicator(.v >= 3)", invalid)).is_err(),
            "{invalid}"
        );
    }
    for invalid in [
        base.replace(".mean, 1)", ".sum, 1, count_if(.v >= 2))"),
        format!("{base}\njsonl.at_least(.sum, 500001)"),
        format!("{base}\njsonl.at_least(.mean, 80)"),
        format!("{base}\njsonl.at_least(.mean, ratio(101,100))"),
        format!("{base}\njsonl.at_least(.mean, ratio(-1, 3))"),
        format!("jsonl.equals(.v, 1)\n{base}\njsonl.at_least(.mean, ratio(1, 3))"),
        format!("jsonl.equals(.v, 2)\n{base}\njsonl.at_least(.sum, 1)"),
    ] {
        assert!(Program::compile(&invalid).is_err(), "{invalid}");
    }
    let producer = Program::compile("jsonl.at_least(.v, 3)\njsonl.select(.k: text, .v: int)")?;
    Program::compile_after(base, &producer, JsonIntegers::Numbers)?;
    assert!(Program::compile_preserving_matches(base, &producer, JsonIntegers::Numbers).is_err());
    let rule = "jsonl.equals(.k, $select)\njsonl.group_by(.k, indicator(.k == $hit), .mean, 1)\njsonl.at_least(.mean, ratio($a, $b))";
    let t = Template::compile(rule)?;
    let data = br#"{"k":"a,b"}"#.as_slice();
    for (hit, n, d, required_hits) in [("a,b", 3, 4, 1), ("other", 0, 1, 0)] {
        let p = t.bind(&[
            "select=a,b",
            &format!("hit={hit}"),
            &format!("a={n}"),
            &format!("b={d}"),
        ])?;
        let v: Value = serde_json::from_slice(&p.run(data)?)?;
        assert_eq!(
            v["top"],
            json!([{"key":"a,b","count":1,"sum":required_hits}])
        );
    }
    assert!(t.bind(&["select=a", "hit=b", "a=1", "b=2"]).is_err());
    assert!(t.bind(&["select=a", "hit=a", "a=2", "b=1"]).is_err());
    let ratio = Template::compile(&format!("{base}\njsonl.at_least(.mean, ratio(3,$d))"))?;
    ratio.bind(&["d=4"])?;
    assert!(ratio.bind(&["d=2"]).is_err());
    Ok(())
}

#[test]
fn combine_partials_before_filtering_and_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.group_by(.key, totals(.sum, .n), .mean, all)
jsonl.at_least(.count, $min)
jsonl.above(.mean, ratio($s,$n))";
    let template = Template::compile_for(src, |f| match f {
        "key" => Some(FieldType::Text),
        "sum" | "n" => Some(FieldType::Int),
        _ => None,
    })?;
    let over = template.bind(&["min=2", "s=120", "n=2"])?;
    assert!(matches!(
        over.report_spec().unwrap().metric,
        Metric::Totals {
            sum: "sum",
            count: "n",
            rank_by: GroupOrder::One(GroupField::Mean),
            min_count: Some(GroupBound::AtLeast(2)),
            min_mean: Some(GroupBound::Above(_)),
            ..
        }
    ));
    let a = br#"{"key":"build","sum":200,"n":2}
{"key":"lint","sum":90,"n":1}
{"key":"auth","sum":90,"n":1}"#
        .as_slice();
    let b = br#"{"key":"build","sum":0,"n":1}
{"key":"auth","sum":90,"n":2}"#
        .as_slice();
    let parts = || [a, b].map(InputPart::new);
    let output: Value = serde_json::from_slice(&over.run_parts(parts(), JsonIntegers::Numbers)?)?;
    assert_eq!(output["totals"], json!({"sum":"sum","count":"n"}));
    assert_eq!(output["matched"], 5);
    assert_eq!(output["top"], json!([{"key":"build","sum":200,"count":3}]));
    assert_eq!(
        over.counts_parts(parts())?,
        ReportCounts {
            matched: 5,
            groups: 1
        }
    );
    let higher = template.bind(&["min=2", "s=200", "n=3"])?;
    assert_eq!(higher.counts_parts(parts())?.groups, 0);
    let keyed = Template::compile(
        "jsonl.group_by([.team, .id: int],totals(.units,.calls),merged($slots),1)
jsonl.at_least(.count,$minimum)",
    )?;
    let data = br#"{"team":"a","id":1,"units":-2,"calls":500001}
{"team":"a","id":2,"units":35,"calls":600000}
{"team":"a","id":1,"units":32,"calls":99999}"#
        .as_slice();
    let p = keyed.bind(&["slots=2", "minimum=500001"])?;
    let result: Value = serde_json::from_slice(&p.run(data)?)?;
    assert_eq!(
        result["top"],
        json!([
            {"key":["a",1],"sum":30,"count":600000,"count_position":1},
            {"key":["a",2],"sum":35,"count":600000,"sum_position":1}
        ])
    );
    assert!(keyed
        .bind(&["slots=1", "minimum=500001"])?
        .run(data)
        .is_err());
    Ok(())
}

#[test]
fn saved_partials_preserve_keys_and_net_amounts() -> Result<()> {
    use serde_json::{json, Value};
    let producer = Program::compile(
            "jsonl.group_by([.team,.id:int],.n,.sum,all)\njsonl.require_range(.groups,1,2)\njsonl.report(\"quote_wide\")",
        )?;
    let read = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by([.key1,.key2:int],totals(.sum,.count),.sum,1)\njsonl.above(.sum,0)\njsonl.require_range(.groups,1,1)\njsonl.report(\"quote_wide\")";
    let (consumer, binding, _) =
        ReportTemplate::compile_from_partials(read, &producer)?.bind(&[], JsonIntegers::Numbers)?;
    let data = [
        br#"{"team":"a,b","id":9007199254740993,"n":9007199254740991}
{"team":"a,b","id":9007199254740993,"n":2}"#
            .as_slice(),
        br#"{"team":"a,b","id":9007199254740992,"n":-5}
{"team":"a,b","id":9007199254740993,"n":-9007199254740992}"#
            .as_slice(),
    ];
    let refs = json!({"partials":[{"request":"a".repeat(64),"id":"a"},{"id":"b","request":"b".repeat(64)}]});
    let list = PartialList::from_json(&refs.to_string(), None)?;
    let mut seen = vec![];
    let out = consumer.run_partials(
        &list,
        |r| {
            let pos = seen.len();
            seen.push(r.id.clone());
            Ok(String::from_utf8(producer.run(data[pos])?)?)
        },
        JsonIntegers::Numbers,
    )?;
    assert_eq!(seen, ["a", "b"]);
    let result: Value = serde_json::from_slice(&out)?;
    assert_eq!(result["require_groups"], json!({"min":1,"max":1}));
    assert_eq!(
        result["top"],
        json!([{"key":["a,b","9007199254740993"],"count":3,"sum":1}])
    );
    let req = binding.for_partials("merged", &list, Some(120))?;
    let jobs =
        json!([{"id":"merged","input":refs,"input_sha256":list.sha256()?,"ttl_seconds":120}]);
    assert_eq!(binding.requests(&jobs.to_string())?[0].request, req);
    assert!(binding.for_partials("a", &list, None).is_err());
    let mut reversed = refs;
    reversed["partials"].as_array_mut().unwrap().reverse();
    assert!(PartialList::from_json(&reversed.to_string(), Some(&list.sha256()?)).is_err());
    let other = PartialList::from_json(&reversed.to_string(), None)?;
    assert_ne!(binding.for_partials("merged", &other, Some(120))?, req);
    assert!(RequestPlan::compile_with_digest(
        &read.replace(".sum,.count", ".count,.sum"),
        &[],
        JsonIntegers::Numbers
    )?
    .0
    .for_partials("merged", &list, None)
    .is_err());
    for invalid in [
        r#"{"partials":[]}"#,
        r#"{"partials":[["a","b"]]}"#,
        r#"{"partials":[{"id":"a","request":"x"}]}"#,
        r#"{"partials":[],"partials":[]}"#,
    ] {
        assert!(PartialList::from_json(invalid, None).is_err());
    }
    Ok(())
}

#[test]
fn saved_partials_cover_exact_source_intervals() -> Result<()> {
    use serde_json::{json, Value};
    let source = Template::compile("jsonl.require_range(.row,$lo,$hi,\"complete\")\njsonl.group_by(.k,.row,.sum,all)\njsonl.report(\"quote_wide\")")?;
    let bind = |lo, hi| source.bind(&[&format!("lo={lo}"), &format!("hi={hi}")]);
    let script = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by(.key,totals(.sum,.count),.sum,all)\njsonl.report(\"quote_wide\")";
    let receiver = Program::compile(script)?;
    for first in [i64::MIN, -1, i64::MAX - 1] {
        let last = first + 1;
        let refs = || {
            ["a", "b"]
                .map(|id| ExpectedRequest {
                    id: id.to_owned(),
                    request: id.repeat(64),
                })
                .into()
        };
        assert!(PartialList::new(refs())?
            .with_coverage("row", first, first)
            .is_err());
        let list = PartialList::new(refs())?.with_coverage("row", first, last)?;
        let json = serde_json::to_string(&list)?;
        let copy = PartialList::from_json(&json, Some(&list.sha256()?))?;
        let merge = |receiver: &Program, repeat: bool| {
            receiver.run_partials(
                &copy,
                |r| {
                    let n = if repeat || r.id == "a" { last } else { first };
                    let p = bind(n, n)?;
                    Ok(String::from_utf8(p.run(
                        json!({"row":n,"k":n.to_string()}).to_string().as_bytes(),
                    )?)?)
                },
                JsonIntegers::Numbers,
            )
        };
        let raw = merge(&receiver, false)?;
        let output: Value = serde_json::from_slice(&raw)?;
        assert_eq!(output["groups"], 2);
        assert!(merge(&receiver, true).is_err());
        for (lo, hi) in [(first, first), (last, last), (first, last)] {
            let paired = Program::compile_from_partials(script, &bind(lo, hi)?)?;
            assert_eq!(merge(&paired, false)?, raw);
            assert!(merge(&paired, true).is_err());
        }
        let other = if first < 0 { last + 1 } else { first - 1 };
        let unrelated = Program::compile_from_partials(script, &bind(other, other)?)?;
        assert!(merge(&unrelated, false)
            .unwrap_err()
            .to_string()
            .contains("checked producer interval"));
    }
    Ok(())
}

#[test]
fn saved_reports_match_the_bound_producer() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.equals(.cycle,$cycle:int)\njsonl.group_by(.tool,.units,.sum,all)\njsonl.report(\"quote_wide\")";
    let dst = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by(.key,totals(.sum,.count),.sum,1)\njsonl.above(.sum,$floor)";
    let old = "cycle=9007199254740992";
    let now = "cycle=9007199254740993";
    let writer = ReportTemplate::compile(src)?;
    let (approved, upstream, _) = writer.bind(&[now], JsonIntegers::Numbers)?;
    let reader = ReportTemplate::compile_from_partials(dst, &approved)?;
    let (p, targets, _) = reader.bind(&["floor=8"], JsonIntegers::Numbers)?;
    let a = br#"{"cycle":9007199254740993,"tool":"lint","units":9,"ms":30}"#.as_slice();
    let b = br#"{"cycle":9007199254740992,"tool":"build","units":1,"ms":0}"#.as_slice();
    let one = json!({"id":"first","input":"a.jsonl","input_sha256":InputSha256::of(a)});
    let two = json!({"id":"last","input":[{"input":"b.jsonl","input_sha256":InputSha256::of(b)}]});
    let list = upstream.partial_list(&json!([one, two]).to_string())?;
    let repeated = json!([one,{"id":"second","input":[{"input":"a.jsonl","input_sha256":InputSha256::of(a)}]}]);
    assert!(upstream.partial_list(&repeated.to_string()).is_err());
    let target = targets.for_partials("merge", &list, None)?;
    let jobs = json!([{"id":"merge","input":{"partials":list.receipts()}}]);
    assert_eq!(targets.requests(&jobs.to_string())?[0].request, target);
    let run = |sender: &Program| {
        p.run_partials(
            &list,
            |r| {
                Ok(String::from_utf8(sender.run(if r.id == "first" {
                    a
                } else {
                    b
                })?)?)
            },
            JsonIntegers::Numbers,
        )
    };
    // All supplied reports agree with each other, including empty
    // segments. Only a comparison with the original binding can fail.
    for (other, key) in [
        (writer.bind(&[old], JsonIntegers::Numbers)?.0, "equals_int"),
        (
            Template::compile(&src.replace(".units", ".ms"))?.bind(&[now])?,
            "value",
        ),
        (
            Template::compile(&src.replace(".sum,all", ".count,all"))?.bind(&[now])?,
            "rank_by",
        ),
    ] {
        let err = run(&other).unwrap_err();
        assert!(format!("{err:#}").contains(key), "{err:#}");
    }
    let actual: Value = serde_json::from_slice(&run(&approved)?)?;
    assert_eq!(actual["top"], json!([{"key":"lint","count":1,"sum":9}]));
    Ok(())
}

#[test]
fn compare_saved_groups_before_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let writer = r#"jsonl.equals(.zone,$zone)
jsonl.group_by([.team,.id:int],.units,.sum,all)
jsonl.report("quote_wide")"#;
    let reader = r#"jsonl.read("quote_wide","counted")
jsonl.group_by([.key1,.key2:int],totals(.sum,.count),excess(.sum),1)
jsonl.above(.sum,same_metric($prior))
jsonl.at_least(.prior_count,1)
jsonl.at_least(.count,2)"#;
    let numbers = JsonIntegers::Numbers;
    let t = ReportTemplate::compile(writer)?;
    let (up, source, _) = t.bind(&["zone=east"], numbers)?;
    let template = ReportTemplate::compile_from_partials(reader, &up)?;
    let rows = |x: i64, y: i64| {
        format!(
            r#"{{"team":"a,b","id":9007199254740992,"zone":"east","units":{x}}}
{{"team":"a,b","id":9007199254740993,"zone":"east","units":{y}}}"#
        )
    };
    let q = 1i64 << 53;
    let (a, b) = (rows(q + 1, q - 1), rows(8, 9));
    let prior = up.run(rows(q + 9, q + 7).as_bytes())?;
    let baseline = format!("prior={}", std::str::from_utf8(&prior)?.trim_end());
    let (p, requests, digest) = template.bind(&[&baseline], numbers)?;
    assert!(p.requires_partial_receipts());
    let report = p.report_spec().unwrap();
    assert!(report.per_group[0].reference.as_ref().unwrap().same_metric);
    let files = json!([{"input":"a.jsonl","input_sha256":InputSha256::of(a.as_bytes())}]);
    let list = source.partial_list(
        &json!([
            {"id":"first","input":files},
            {"id":"last","input":"b.jsonl","input_sha256":InputSha256::of(b.as_bytes())}
        ])
        .to_string(),
    )?;
    let merge = requests.for_partials("review", &list, None)?;
    let (other, hash) = RequestPlan::compile_from_partials(reader, &up, &[&baseline], numbers)?;
    assert_eq!(hash, digest);
    assert_eq!(other.for_partials("review", &list, None)?, merge);
    let run = |p: &Program| -> Result<Value> {
        Ok(serde_json::from_slice(&p.run_partials(
            &list,
            |r| {
                Ok(String::from_utf8(up.run(if r.id == "first" {
                    a.as_bytes()
                } else {
                    b.as_bytes()
                })?)?)
            },
            numbers,
        )?)?)
    };
    let result = run(&p)?;
    let named = reader.replace("[.key1,.key2:int]", "[.team,.id:int]");
    let named_template = ReportTemplate::compile_from_partials(&named, &up)?;
    let (named_program, _, named_digest) = named_template.bind(&[&baseline], numbers)?;
    assert_ne!(named_digest, digest);
    assert!(named_program.requires_partial_receipts());
    let named_result = run(&named_program)?;
    assert_eq!(
        named_result["group_by"],
        result["totals"]["from_partials"]["group_by"]
    );
    assert_eq!(named_result["top"], result["top"]);
    assert_eq!(named_result["totals"], result["totals"]);
    let original = &result["totals"]["from_partials"];
    assert_eq!(original["equals"], json!({"field":"zone","value":"east"}));
    assert_eq!(original["value"], "units");
    assert_eq!(
        result["top"],
        json!([{
            "key":["a,b","9007199254740993"],"count":2,"prior_count":1,"sum":"9007199254741000",
            "thresholds":{"sum":"9007199254740999"}
        }])
    );
    for invalid in [
        baseline.replace("east", "west"),
        baseline.replace("team", "account"),
        baseline.replace("units", "duration_ms"),
        baseline.replace("9007199254740993", "9007199254740992"),
    ] {
        assert!(template.bind(&[&invalid], numbers).is_err());
    }
    let wrong_key = baseline.replace("9007199254740993", "9007199254740994");
    let (different, _, _) = template.bind(&[&wrong_key], numbers)?;
    assert!(run(&different).is_err());
    let tied = baseline.replace("9007199254740999", "9007199254741000");
    let (equal, _, new_digest) = template.bind(&[&tied], numbers)?;
    assert_ne!(new_digest, digest);
    assert_eq!(run(&equal)?["top"], json!([]));
    assert_eq!(run(&p)?, result);
    let raw = b"[\"rows\",0]".as_slice();
    assert!(p
        .run(raw)
        .unwrap_err()
        .to_string()
        .contains("partial receipts"));
    assert!(p.counts(raw).is_err());
    let files = PartList::from_json(&files.to_string(), None)?;
    let open = |_: &str| -> Result<&[u8]> { panic!("opened a file before checking source") };
    assert!(p.run_part_list(&files, open, numbers).is_err());
    assert!(requests
        .for_input("bad", "a.jsonl", &InputSha256::of(raw), None)
        .is_err());
    assert!(requests.for_parts("bad", &files, None).is_err());
    assert!(ReportTemplate::compile(reader).is_err());
    Ok(())
}

#[test]
fn saved_partials_check_every_segment() -> Result<()> {
    use serde_json::{json, Value};
    let producer = Program::compile(
            "jsonl.at_least(.ms,1)\njsonl.group_by(.k,indicator(.ms >= 80),.mean,all)\njsonl.report(\"quote_wide\")",
        )?;
    let src = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by(.key,totals(.sum,.count),.mean,1)\njsonl.above(.mean,ratio(7,10))";
    let segment =
        |data: &[u8]| -> Result<Value> { Ok(serde_json::from_slice(&producer.run(data)?)?) };
    let first = segment(br#"{"k":"cart","ms":80}"#)?;
    let last = segment(
        br#"{"k":"cart","ms":95}
{"k":"cart","ms":20}"#,
    )?;
    assert!(segment(b"").is_err());
    let empty = segment(br#"{"k":"cart","ms":0}"#)?;
    let list = PartialList::new(
        ["a", "b"]
            .map(|id| ExpectedRequest {
                id: id.to_owned(),
                request: id.repeat(64),
            })
            .into(),
    )?;
    let merge = |code: &str, a: &Value, b: &Value| -> Result<Value> {
        let p = Program::compile(code)?;
        Ok(serde_json::from_slice(&p.run_partials(
            &list,
            |r| Ok(if r.id == "a" { a } else { b }.to_string()),
            JsonIntegers::Numbers,
        )?)?)
    };
    assert_eq!(merge(src, &first, &last)?["top"], json!([]));
    assert_eq!(merge(src, &first, &empty)?["groups"], 1);
    assert_eq!(merge(src, &empty, &empty)?["groups"], 0);
    let pin = InputSha256::of(b"{\"k\":\"cart\"}\n");
    let mut checked = first.clone();
    checked["group_keys_sha256"] = json!(pin);
    assert_eq!(merge(src, &checked, &checked)?["groups"], 1);
    let mut renamed = checked.clone();
    renamed["top"][0]["key"] = json!("cart2");
    let error = merge(src, &checked, &renamed).unwrap_err();
    assert!(format!("{error:#}").contains("qualifying group keys"));
    for bad in [
        src.replace(".key,", ".key:int,"),
        src.replace("ratio(7,10)", "70"),
        src.replace(".sum,.count", ".count,.sum"),
        src.replace(
            "jsonl.group_by",
            "jsonl.require_unique(.missing)\njsonl.group_by",
        ),
    ] {
        assert!(merge(&bad, &empty, &empty).is_err(), "{bad}");
    }
    for (name, value) in [
        ("matched", json!(1)),
        ("min_sum", json!(1)),
        ("change_keys_sha256", json!({"increases": pin})),
        ("limit", json!(2)),
        ("indicator", json!({"above":{"field":"ms","value":80}})),
        ("top", json!([{"key":"cart","count":2,"sum":3}])),
        ("top", json!([["cart", 2, 1]])),
        ("top", json!([{"key":"cart","count":2,"sum":1,"sum_old":0}])),
    ] {
        let mut damaged = last.clone();
        damaged[name] = value;
        assert!(merge(src, &first, &damaged).is_err(), "{name}");
    }
    Ok(())
}

#[test]
fn combine_by_original_keys() -> Result<()> {
    use serde_json::{json, Value};
    let writer = r#"jsonl.above(.units,0)
jsonl.group_by([.region,.queue],.units,.sum,all)
jsonl.report("quote_wide")"#;
    let reader = r#"jsonl.read("quote_wide","counted")
jsonl.group_by([.region,.queue],totals(.sum,.count),.sum,all)"#;
    let producer = Program::compile(writer)?;
    let list = PartialList::new(
        ["a", "b"]
            .map(|id| ExpectedRequest {
                id: id.into(),
                request: id.repeat(64),
            })
            .into(),
    )?;
    let rows = br#"{"region":"west","queue":"east","units":43}
{"region":"east","queue":"west","units":21}"#;
    let skipped = br#"{"region":"east","queue":"west","units":0}"#;
    let empty = String::from_utf8(producer.run(&skipped[..])?)?;
    let full = String::from_utf8(producer.run(&rows[..])?)?;
    let merge = |p: &Program, last: &str| -> Result<Value> {
        let bytes = p.run_partials(
            &list,
            |r| {
                Ok(if r.id == "a" {
                    empty.clone()
                } else {
                    last.to_owned()
                })
            },
            JsonIntegers::Numbers,
        )?;
        Ok(serde_json::from_slice(&bytes)?)
    };
    let named = Program::compile_from_partials(reader, &producer)?;
    assert_eq!(named.report_spec().unwrap().group_by, ["region", "queue"]);
    let report = merge(&named, &full)?;
    assert_eq!(report["group_by"], json!(["region", "queue"]));
    assert_eq!(
        report["top"][1],
        json!({"key":["east","west"],"sum":21,"count":1})
    );
    let standalone = Program::compile(reader)?;
    assert_eq!(merge(&standalone, &full)?, report);
    assert_eq!(merge(&standalone, &empty)?["top"], json!([]));
    let rewrite = |keys: &str| reader.replace(".region,.queue", keys);
    let alias = Program::compile_from_partials(&rewrite(".key1,.key2"), &producer)?;
    assert_eq!(merge(&alias, &full)?["top"], report["top"]);
    for fields in [
        ".queue,.region",
        ".region,.key2",
        ".other,.queue",
        ".region,.queue:int",
        ".region",
        ".region,.count:int",
    ] {
        let script = rewrite(fields);
        assert!(
            Program::compile_from_partials(&script, &producer).is_err(),
            "{fields}"
        );
        if let Ok(unpaired) = Program::compile(&script) {
            assert!(merge(&unpaired, &empty).is_err(), "{fields}");
        }
    }
    let swapped = empty.replace(r#"["region","queue"]"#, r#"["queue","region"]"#);
    assert_ne!(empty, swapped);
    assert!(merge(&standalone, &swapped).is_err());
    Ok(())
}

#[test]
fn check_partial_contracts() -> Result<()> {
    use serde_json::{json, Value};
    let writer = "jsonl.group_by(.build:int,.ms,.sum,all)\njsonl.report(\"quote_wide\")";
    let reader = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by(.key:int,totals(.sum,.count),.mean,1)\njsonl.report(\"quote_wide\")";
    let sender = Program::compile(writer)?;
    let consumer = Program::compile_from_partials(reader, &sender)?;
    let input = br#"{"key":"9007199254740992","sum":50,"count":1}
{"key":"10000000000000000","sum":20,"count":1}
{"key":"9007199254740992","sum":10,"count":1}
{"key":"10000000000000000","sum":40,"count":1}
["rows",4]"#
        .as_slice();
    let first = |p: Program| -> Result<Value> {
        let report: Value = serde_json::from_slice(&p.run(input)?)?;
        Ok(report["top"][0].clone())
    };
    assert_eq!(
        first(consumer)?,
        json!({"key":"9007199254740992","sum":60,"count":2})
    );
    let named = Program::compile_from_partials(&reader.replace(".key:int", ".build:int"), &sender)?;
    assert!(named.run(input).is_err());
    let rows = std::str::from_utf8(input)?.replace("\"key\":", "\"build\":");
    let result: Value = serde_json::from_slice(&named.run(rows.as_bytes())?)?;
    assert_eq!(result["group_by"], json!({"field":"build","kind":"int"}));
    assert_eq!(result["top"][0]["key"], "9007199254740992");
    let text = reader.replace(".key:int", ".key");
    // All IDs are quoted. Standalone parsing succeeds but reverses the tie.
    assert_eq!(first(Program::compile(&text)?)?["key"], "10000000000000000");
    let err = Program::compile_from_partials(&text, &sender)
        .err()
        .unwrap();
    assert_eq!(err.downcast_ref::<FieldError>().unwrap().name, "key");
    for bad in [
        reader.replace(".key:int", ".sum:int"),
        reader.replace(".key:int", ".other:int"),
        reader.replace(".sum,.count", ".count,.sum"),
        reader.replace("totals(.sum,.count)", ".sum"),
        reader.replace("jsonl.group_by", "jsonl.above(.count,1)\njsonl.group_by"),
        reader.replace(",\"counted\"", ""),
        reader.replace("\"quote_wide\",", ""),
        "jsonl.select(.key:int)".into(),
    ] {
        assert!(
            Template::compile_from_partials(&bad, &sender).is_err(),
            "{bad}"
        );
    }
    for bad in [
        writer.replace(",all)", ",1)"),
        writer.replace(",all)", ",all,count_if(.ms > 0))"),
        writer.replace(".ms,.sum", "totals(.ms,.n),.sum"),
        writer.replace(".sum,all", "separate,all"),
        writer.replace("jsonl.report", "jsonl.above(.sum,0)\njsonl.report"),
        writer.replace(
            "jsonl.report",
            "jsonl.above(share(.sum),ratio(1,2))\njsonl.report",
        ),
        writer.replace(
            "jsonl.report",
            "jsonl.at_most(share(.count),ratio(1,2))\njsonl.report",
        ),
        writer.lines().next().unwrap().into(),
        "jsonl.select(.build:int,.ms:int)".into(),
    ] {
        let p = Program::compile(&bad)?;
        assert!(Program::compile_from_partials(reader, &p).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn bind_indicator_partials() -> Result<()> {
    let writer = "jsonl.group_by([.sum,.count,.id:int],indicator(.ms > .budget),[.count,.sum],all)\njsonl.report(\"quote_wide\")";
    let reader = "jsonl.read(\"quote_wide\",\"counted\")\njsonl.group_by([.key1,.key2,.key3:int],totals(.sum,.count),.mean,1)\njsonl.above(.mean,ratio($n,$d))";
    let p = Program::compile(writer)?;
    let template = Template::compile_from_partials(reader, &p)?;
    for key in [".key2,.key1", ".key2", ".key01,.key2", ".key1,.key4"] {
        let bad = reader.replace(".key1,.key2", key);
        assert!(Template::compile_from_partials(&bad, &p).is_err(), "{bad}");
    }
    let data = br#"{"key1":"a","key2":"b,c","key3":1,"sum":1,"count":1}
{"key3":1,"key2":"b,c","key1":"a","sum":1,"count":2}
["rows",2]"#
        .as_slice();
    let review = template.bind(&["n=1", "d=2"])?;
    assert_eq!(template.bind(&["n=2", "d=3"])?.counts(data)?.groups, 0);
    for n in ["-1", "3", "4"] {
        assert!(template.bind(&[&format!("n={n}"), "d=3"]).is_err());
    }
    assert_eq!(review.counts(data)?.groups, 1);
    assert!(review.run(br#"["rows",1]"#.as_slice()).is_err());
    assert_eq!(review.counts(br#"["rows",0]"#.as_slice())?.groups, 0);
    let whole = reader.replace("ratio($n,$d)", "70");
    let e = Program::compile_from_partials(&whole, &p).err().unwrap();
    assert!(e.to_string().contains("ratio(70, 100)"));
    let min = reader.replace(".mean,ratio($n,$d)", ".sum,$hits");
    let limits = Template::compile_from_partials(&min, &p)?;
    limits.bind(&["hits=4294967294"])?;
    assert!(limits.bind(&["hits=4294967295"]).is_err());
    let ms = Program::compile(&writer.replace("indicator(.ms > .budget)", ".ms"))?;
    Program::compile_from_partials(&whole, &ms)?;
    Ok(())
}

#[test]
fn validate_partial_counts_and_columns() -> Result<()> {
    let src = "jsonl.group_by(.k, totals(.v, .n), .mean, 1)";
    for bad in [
        src.replace(".v, .n", ".v"),
        src.replace(".v, .n", ".v, .v"),
        src.replace(".v, .n", ".v, .n, .w"),
        src.replace(".v, .n", ".v, .k"),
        src.replace(".v, .n", ".v, $n"),
        src.replace("1)", "1, count_if(.v >= 1))"),
        format!("jsonl.equals(.n,0)\n{src}"),
        format!("jsonl.require_row(.n >= 4294967296)\n{src}"),
        format!("jsonl.require_range(.n,-5,0)\n{src}"),
        format!("{src}\njsonl.above(.count,4294967295)"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let t = Template::compile(&format!("jsonl.equals(.n,$size: int)\n{src}"))?;
    assert!(t.bind(&["size=0"]).is_err());
    t.bind(&["size=1"])?;
    let producer = |extra: &str| {
        Program::compile(&format!(
            "{extra}jsonl.equals(.k,\"a\")\njsonl.select(.k:text,.v:int,.n:int)"
        ))
    };
    let filtered = format!("jsonl.equals(.k,\"a\")\n{src}");
    let unchecked = producer("")?;
    Program::compile_after(&filtered, &unchecked, JsonIntegers::Numbers)?;
    assert!(
        Program::compile_preserving_matches(&filtered, &unchecked, JsonIntegers::Numbers).is_err()
    );
    let checked = producer("jsonl.require_range(.n,1,100)\n")?;
    let p = Program::compile_preserving_matches(&filtered, &checked, JsonIntegers::Numbers)?;
    // Even a filtered-out row must have a positive observation count.
    for bad in [
        r#"{"k":"b","v":9}"#,
        r#"{"k":"b","v":0,"n":1,"n":2}"#,
        r#"{"k":"b","v":0,"n":0}"#,
        r#"{"k":"b","v":1,"n":-1}"#,
        r#"{"k":"b","v":2,"n":4294967296}"#,
        r#"{"k":"b","v":2,"n":"1"}"#,
    ] {
        assert!(p.run(bad.as_bytes()).is_err(), "{bad}");
    }
    let last = br#"{"k":"a","v":-1,"n":4294967295}"#.as_slice();
    let count = Template::compile(&format!("{src}\njsonl.at_least(.count,$threshold)"))?;
    let edge = count.bind(&["threshold=4294967295"])?;
    assert_eq!(edge.counts(last)?.groups, 1);
    assert!(count.bind(&["threshold=4294967296"]).is_err());
    let extra = br#"{"k":"a","v":0,"n":1}"#.as_slice();
    let hidden = Program::compile(&format!("{src}\njsonl.at_least(.sum,1)"))?;
    let bad = hidden
        .counts_parts([last, extra].map(InputPart::new))
        .unwrap_err();
    assert!(bad.to_string().contains("combined .count"));
    Ok(())
}

#[test]
fn strict_bounds_precede_ranking_and_keep_the_reference() -> Result<()> {
    use serde_json::{json, Value};
    let source = "jsonl.group_by(.stage, .duration_ms, .count, 1)
jsonl.at_least(.count, 2)
jsonl.above(.mean, ratio($sum, $n))";
    let template = Template::compile(source)?;
    let data = include_bytes!("../examples/usage.jsonl").as_slice();
    let exact = template.bind(&["sum=282", "n=4"])?;
    let inclusive =
        Template::compile(&source.replace("above", "at_least"))?.bind(&["sum=282", "n=4"])?;
    assert_eq!(exact.match_conditions(), inclusive.match_conditions());
    assert_ne!(exact.report_spec(), inclusive.report_spec());
    let Metric::CountAndSum {
        min_count: Some(GroupBound::AtLeast(2)),
        min_mean: Some(GroupBound::Above(mean)),
        ..
    } = exact.report_spec().unwrap().metric
    else {
        panic!("wrong comparison in the approved rule")
    };
    assert_eq!(mean.parts(), (282, 4));
    let report: Value = serde_json::from_slice(&exact.run(data)?)?;
    assert_eq!(
        report["min_mean"],
        json!({"above":{"numerator":282,"denominator":4}})
    );
    assert_eq!(
        report["top"],
        json!([{"key":"compile","count":2,"sum":200}])
    );
    assert_eq!(inclusive.counts(data)?.groups, 2);
    assert_eq!(template.bind(&["sum=281", "n=4"])?.counts(data)?.groups, 2);
    assert_eq!(template.bind(&["sum=300", "n=3"])?.counts(data)?.groups, 0);
    assert_eq!(
        exact.counts(data)?,
        ReportCounts {
            matched: 8,
            groups: 1
        }
    );

    // The last file can lower a group to the exact limit. Compare once.
    let a = br#"{"k":"a","v":7}
{"k":"b","v":6}"#
        .as_slice();
    let b = br#"{"k":"a","v":-2}"#.as_slice();
    let rule = Template::compile("jsonl.sum_by(.k,.v,all)\njsonl.above(.sum,$quota)")?;
    let bound = rule.bind(&["quota=5"])?;
    assert_eq!(
        bound.report_spec().unwrap().min_total,
        Some(GroupBound::Above(5))
    );
    let report: Value = serde_json::from_slice(
        &bound.run_parts([a, b].map(InputPart::new), JsonIntegers::Numbers)?,
    )?;
    assert_eq!(report["top"], json!([{"key":"b","sum":6}]));
    assert_eq!(report["min_total"], json!({"above":5}));
    let data = br#"{"k":"a","v":-2}
{"k":"b","v":-1}"#
        .as_slice();
    let signed =
        Program::compile("jsonl.group_by(.k,.v,.count,all)\njsonl.above(.mean,ratio(-4,2))")?;
    assert_eq!(signed.counts(data)?.groups, 1);
    Ok(())
}

#[test]
fn strict_bounds_validate_literals_and_bindings() -> Result<()> {
    let hits = "jsonl.group_by(.k,indicator(.v >= 1),.count,1)";
    let counts = "jsonl.group_by(.k,.v,.sum,1,count_if(.v >= 1))";
    for (rule, value) in [
        (
            "jsonl.sum_by(.k,.v,1)\njsonl.above(.sum,$b)".to_owned(),
            i64::MAX,
        ),
        (
            "jsonl.group_by(.k,.v,.sum,1)\njsonl.above(.mean,ratio($b,1))".to_owned(),
            i64::MAX,
        ),
        (
            "jsonl.count_value(.k,\"a\")\njsonl.above(.count,$b)".to_owned(),
            500_000,
        ),
        (format!("{hits}\njsonl.above(.sum,$b)"), 500_000),
        (format!("{hits}\njsonl.above(.mean,ratio($b,3))"), 3),
        (format!("{hits}\njsonl.above(.mean,$b)"), 1),
        (
            format!("jsonl.equals(.v,0)\n{hits}\njsonl.above(.sum,$b)"),
            0,
        ),
        (
            format!("jsonl.equals(.v,0)\n{counts}\njsonl.above(.count,$b)"),
            0,
        ),
    ] {
        let literal = rule.replace("$b", &value.to_string());
        assert!(Program::compile(&literal).is_err(), "{literal}");
        Program::compile(&literal.replace("above", "at_least"))?;
        let template = Template::compile(&rule)?;
        assert!(template.bind(&[&format!("b={value}")]).is_err(), "{rule}");
        template.bind(&[&format!("b={}", value - 1)])?;
    }
    for bad in [
        format!("{hits}\njsonl.above(.sum,0)\njsonl.at_least(.sum,1)"),
        format!("{hits}\njsonl.at_least(.mean,0)\njsonl.above(.mean,0)"),
        format!("{counts}\njsonl.above(.mean,0)"),
        format!("{hits}\njsonl.above(.count,ratio(3,2))"),
        format!("jsonl.above(.v,9223372036854775807)\n{hits}"),
        format!("{hits}\njsonl.above(.sum,0)\njsonl.require_range(.sum,0,9)"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn compare_to_a_reference_mean_before_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let source =
        "jsonl.group_by(.stage,.duration_ms,.count,1)\njsonl.at_least(.mean, ratio($sum: int, $n))";
    let t = Template::compile(source)?;
    let data = include_bytes!("../examples/usage.jsonl").as_slice();
    let edge = t.bind(&["sum=282", "n=4"])?;
    let higher = t.bind(&["sum=283", "n=4"])?;
    let Metric::CountAndSum {
        min_mean: Some(GroupBound::AtLeast(bound)),
        ..
    } = edge.report_spec().unwrap().metric
    else {
        panic!("missing reference mean")
    };
    assert_eq!(bound.parts(), (282, 4));
    // Keep the original evidence even for equivalent thresholds.
    let reduced = t.bind(&["sum=141", "n=2"])?;
    assert_ne!(edge.report_spec(), reduced.report_spec());
    assert_eq!(edge.counts(data)?, reduced.counts(data)?);
    let bad = t.bind(&["sum=282", "n=0"]).err().unwrap();
    assert!(format!("{bad:#}").contains("ratio denominator"));
    for (p, groups, winner) in [(&higher, 1, "compile"), (&edge, 2, "check")] {
        let report: Value = serde_json::from_slice(&p.run(data)?)?;
        assert_eq!(report["groups"], groups);
        assert_eq!(report["top"][0]["key"], winner);
    }
    let report: Value = serde_json::from_slice(&edge.run(data)?)?;
    assert_eq!(report["min_mean"], json!({"numerator":282,"denominator":4}));
    let low = t.bind(&["sum=-1", "n=2"])?;
    assert_eq!(low.counts(data)?.groups, 3);
    Ok(())
}

#[test]
fn exact_mean_bounds_validate_each_operand() -> Result<()> {
    use serde_json::{json, Value};
    let source = |threshold: &str| {
        format!("jsonl.group_by(.k,.v,separate,1)\njsonl.at_least(.mean, {threshold})")
    };
    let err = Template::compile(&source("1.5")).err().unwrap();
    assert!(err.to_string().contains("ratio(numerator, denominator)"));
    for bad in [
        "ratio(1)",
        "ratio(1,2,3)",
        "ratio(,2)",
        "ratio(1,)",
        "ratio(1,0)",
        "ratio(1,-1)",
        "ratio(1,4294967296)",
        "ratio(1,1.5)",
        "ratio(9223372036854775808,1)",
        "ratio(1,$n: text)",
        "ratio($s: text,2)",
        "1/2",
        "1.5",
    ] {
        assert!(Template::compile(&source(bad)).is_err(), "{bad}");
    }
    for bad in [
        source("ratio(5,2)").replace(".mean,", ".sum,"),
        source("ratio(5,2)").replace(".mean,", ".count,"),
        source("ratio(5,2)").replace("separate,1", "separate,1,count_if(.v >= 1)"),
        format!("{}\njsonl.at_least(.mean, 2)", source("ratio(5,2)")),
        format!("{}\njsonl.at_least(.mean, ratio(5,2))", source("2")),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let t = Template::compile(&source("ratio(\n  $s,\n  $n)"))?;
    for bad in ["n=0", "n=-1", "n=4294967296", "n=2.0", "n=ratio(1,2)"] {
        let err = t.bind(&["s=0", bad]).err().unwrap();
        assert!(
            format!("{err:#}").contains("line 4, argument 2: ratio denominator"),
            "{err:#}"
        );
    }
    let integer = Template::compile(&source("$s"))?;
    assert!(integer.bind(&["s=ratio(5,2)"]).is_err());
    let data = br#"{"k":"a","v":-1}
{"k":"a","v":0}
{"k":"b","v":-2}
{"k":"b","v":0}"#
        .as_slice();
    let negative = t.bind(&["s=-3", "n=6"])?;
    let result: Value = serde_json::from_slice(&negative.run(data)?)?;
    assert_eq!(result["groups"], 1);
    assert_eq!(
        result["top"]["sum"],
        json!([{"key":"a","count":2,"sum":-1}])
    );
    let wide = t.bind(&["s=-9223372036854775808", "n=4294967295"])?;
    let result: Value =
        serde_json::from_slice(&wide.run_with_integers(data, JsonIntegers::QuoteWide)?)?;
    assert_eq!(
        result["min_mean"],
        json!({"numerator":"-9223372036854775808","denominator":4294967295u64})
    );
    assert_eq!(result["groups"], 2);
    let high = Program::compile(&source("ratio(9223372036854775807,4294967295)"))?;
    assert_eq!(high.counts(data)?.groups, 0);
    let equal = Template::compile(&source("ratio($n,$n)"))?.bind(&["n=2"])?;
    assert_eq!(equal.counts(br#"{"k":"c","v":1}"#.as_slice())?.groups, 1);
    Ok(())
}

#[test]
fn compare_group_means_before_cutoff() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.group_by(.t, .u, .mean, with_ties(1))\njsonl.at_least(.mean, $floor: int)";
    let template = Template::compile_for(src, |name| match name {
        "t" => Some(FieldType::Text),
        "u" => Some(FieldType::Int),
        _ => None,
    })?;
    let rule = template.bind(&["floor=-2"])?;
    assert_eq!(
        rule.report_spec().unwrap().metric,
        Metric::CountAndSum {
            value: "u",
            rank_by: GroupOrder::One(GroupField::Mean),
            count_if: None,
            min_count: None,
            min_sum: None,
            min_mean: Some(GroupBound::AtLeast(MeanBound::Integer(-2))),
        }
    );
    let rows = br#"{"t":"a","u":-2}
{"t":"b","u":-4}
{"t":"b","u":0}
{"t":"c","u":-5}
{"t":"c","u":0}
{"t":"d","u":-9223372036854775808}"#;
    let result: Value = serde_json::from_slice(&rule.run(&rows[..])?)?;
    assert_eq!(result["groups"], 2);
    assert_eq!(
        result["top"],
        json!([
            {"key":"a","count":1,"sum":-2}, {"key":"b","count":2,"sum":-4}
        ])
    );
    let pair = Template::compile(&src.replace(".mean, with", "[.mean,.count], with"))?
        .bind(&["floor=-9223372036854775808"])?;
    let result: Value = serde_json::from_slice(&pair.run(&rows[..])?)?;
    assert_eq!(result["groups"], 4);
    assert_eq!(result["top"], json!([{"key":"b","count":2,"sum":-4}]));
    let higher = template.bind(&["floor=-1"])?;
    assert_eq!(higher.counts(&rows[..])?.groups, 0);
    assert_eq!(rule.counts(&rows[..])?.groups, 2);
    assert!(template.bind(&["floor=1.5"]).is_err());

    // Even an excluded group's final sum must be representable.
    let overflow = br#"{"t":"x","u":-9223372036854775808}
{"t":"x","u":-1}"#;
    assert!(rule
        .counts(&overflow[..])
        .unwrap_err()
        .to_string()
        .contains("group sum"));
    Ok(())
}

#[test]
fn check_the_final_list_after_ties_and_merging() -> Result<()> {
    use serde_json::Value;
    let src = "jsonl.sum_by(.extension,.bytes,with_ties(2))
jsonl.at_most(.sum,$capacity)
jsonl.require_range(top(.sum),0,$capacity)";
    let p = Template::compile(src)?.bind(&["capacity=12288"])?;
    let fixture = include_str!("../examples/files-grown.jsonl");
    let input = |n| fixture.replace("\"map\",\"bytes\":8192", &format!("\"map\",\"bytes\":{n}"));
    let fits: Value = serde_json::from_slice(&p.run(input(1983).as_bytes())?)?;
    assert_eq!(
        (fits["groups"].as_u64(), fits["top_sum"].as_i64()),
        (Some(4), Some(12224))
    );
    assert!(fits.get("total_sum").is_none());
    let tied = input(1984);
    for err in [
        p.run(tied.as_bytes()).unwrap_err(),
        p.counts(tied.as_bytes()).unwrap_err(),
        p.matched(tied.as_bytes()).unwrap_err(),
    ] {
        assert!(err.to_string().contains("top(.sum)"));
    }
    let strict = Template::compile(&src.replace("with_ties", "reject_split_ties"))?
        .bind(&["capacity=12288"])?;
    assert!(strict
        .run(tied.as_bytes())
        .unwrap_err()
        .downcast_ref::<SplitTie>()
        .is_some());

    // The winner in one list also comes second in the other.
    let rule = "jsonl.group_by(.tool,.units,merged(3),2)
jsonl.require_range(top(.count),$c,7)
jsonl.require_range(share(top(.sum)),ratio($s,$d),1)
jsonl.require_range(top(.sum),17,$s)
jsonl.require_range(share(top(.count)),ratio($c,8),ratio(7,8))";
    let t = ReportTemplate::compile(rule)?;
    let (p, _, pin) = t.bind(&["s=17", "d=19", "c=7"], JsonIntegers::Numbers)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.output_integers, JsonIntegers::QuoteWide);
    assert!(matches!(
        spec.require_top,
        [
            TopRange::Count(IntegerBounds { min: 7, max: 7 }),
            TopRange::SumShare(_),
            TopRange::Sum(IntegerBounds { min: 17, max: 17 }),
            TopRange::CountShare(_)
        ]
    ));
    let rows = include_bytes!("../examples/usage.jsonl").as_slice();
    let out: Value = serde_json::from_slice(&p.run(rows)?)?;
    assert_eq!(out["top"].as_array().unwrap().len(), 3);
    assert_eq!(out["top_count"], 7);
    assert_eq!(out["total_count"], 8);
    assert_eq!(out["top_sum"], 17);
    assert_eq!(out["total_sum"], 19);
    let (other, _, changed) = t.bind(&["s=17", "d=18", "c=7"], JsonIntegers::Numbers)?;
    assert_ne!(pin, changed);
    assert!(other
        .run(rows)
        .unwrap_err()
        .to_string()
        .contains("share(top(.sum))"));
    assert_eq!(p.counts(rows)?.groups, 4);
    Ok(())
}

#[test]
fn top_totals_preserve_integer_domains() -> Result<()> {
    use serde_json::Value;
    // The sum can temporarily exceed i64. A refund in a different
    // selected group can bring it back into range.
    let base = "jsonl.group_by(.k,.v,.sum,all)";
    let high = "jsonl.require_range(top(.sum),-1,9223372036854775807)";
    let data = br#"{"k":"a","v":9223372036854775807}
{"k":"b","v":1}
{"k":"c","v":-1}"#
        .as_slice();
    let p = Program::compile(&format!("{base}\n{high}"))?;
    let r: Value = serde_json::from_slice(&p.run(data)?)?;
    assert_eq!(r["top_sum"], "9223372036854775807");
    assert!(r.get("top_count").is_none());
    let first_two = base.replace("all", "2");
    let too_large = Program::compile(&format!("{first_two}\n{high}"))?;
    assert!(too_large
        .run(data)
        .unwrap_err()
        .to_string()
        .contains("signed 64-bit"));
    let count = "jsonl.require_range(top(.count),2,2)";
    let by_count = Program::compile(&format!("{first_two}\n{count}"))?;
    let out: Value = serde_json::from_slice(&by_count.run(data)?)?;
    assert_eq!(out["top_count"], 2);
    assert!(out.get("top_sum").is_none());

    let share = "jsonl.require_range(share(top(.sum)),0,1)";
    let zero = "jsonl.require_range(top(.sum),0,0)";
    let no_matches = format!("jsonl.equals(.v,2)\n{base}");
    let no_winners = format!("{base}\njsonl.above(.sum,10)");
    let small = br#"{"k":"a","v":1}"#.as_slice();
    assert_eq!(
        Program::compile(&format!("{no_matches}\n{zero}"))?
            .counts(small)?
            .groups,
        0
    );
    assert!(Program::compile(&format!("{no_matches}\n{share}"))?
        .run(small)
        .is_err());
    let valid = Program::compile(&format!("{no_winners}\n{share}"))?;
    let empty: Value = serde_json::from_slice(&valid.run(small)?)?;
    assert_eq!(empty["top_sum"], 0);
    assert_eq!(empty["total_sum"], 1);
    assert!(valid.run(data).is_err());
    assert!(valid.run(br#"{"k":"a","v":0}"#.as_slice()).is_err());
    let parts = "jsonl.group_by(.k,totals(.v,.n),.sum,all)
jsonl.require_range(top(.count),8589934590,8589934590)";
    let wide = br#"{"k":"a","v":1,"n":4294967295}
{"k":"b","v":2,"n":4294967295}"#;
    let out: Value = serde_json::from_slice(&Program::compile(parts)?.run(wide.as_slice())?)?;
    assert_eq!(out["top_count"], 8589934590_i64);
    Ok(())
}

#[test]
fn pooled_mean_uses_original_observations() -> Result<()> {
    use serde_json::{json, Value};
    let base = "jsonl.group_by(.route,totals(.failed,.calls),.count,2)";
    let guard = "jsonl.require_range(top(.mean),0,ratio($bad,$calls))";
    let t = Template::compile(&format!("{base}\n{guard}"))?;
    let check = t.bind(&["bad=20000000", "calls=2000000001"])?;
    assert!(matches!(
        check.report_spec().unwrap().require_top,
        [TopRange::Mean(_)]
    ));
    let two = r#"{"route":"a","failed":10000000,"calls":1000000051}
{"route":"b","failed":10000001,"calls":1000000050}
{"route":"c","failed":0,"calls":1}"#;
    // The first two exceed the cap by one after cross multiplication.
    // The unselected third site would bring the rate back under it.
    assert!(check
        .run(two.as_bytes())
        .unwrap_err()
        .to_string()
        .contains("top(.mean)"));
    assert!(check.counts(two.as_bytes()).is_err());
    let more = two.replace("1000000051", "1000000052");
    let result: Value = serde_json::from_slice(&check.run(more.as_bytes())?)?;
    assert_eq!(result["top_count"], 2000000102);
    assert_eq!(result["top_sum"], 20000001);
    assert_eq!(
        result["require_top"],
        json!([{"mean":{"min":0,
            "max":{"numerator":20000000,"denominator":2000000001}}}])
    );
    let equal = t.bind(&["bad=20000001", "calls=2000000101"])?;
    assert_eq!(equal.counts(two.as_bytes())?.groups, 3);
    assert!(check.run(two.as_bytes()).is_err());

    let usage = include_bytes!("../examples/usage.jsonl").as_slice();
    let merged = "jsonl.group_by(.tool,.units,merged(3),2)\njsonl.require_range(top(.mean),ratio(17,7),ratio(17,7))";
    let result: Value = serde_json::from_slice(&Program::compile(merged)?.run(usage)?)?;
    assert_eq!(result["top_count"], 7);
    assert_eq!(result["top_sum"], 17);
    let ties = "jsonl.group_by(.tool,.units,.count,with_ties(1))\njsonl.require_range(top(.mean),ratio(8,6),ratio(8,6))";
    let result: Value = serde_json::from_slice(&Program::compile(ties)?.run(usage)?)?;
    assert_eq!(result["top_count"], 6);
    assert_eq!(result["top_sum"], 8);
    Ok(())
}

#[test]
fn pooled_mean_checks_bounds_and_widths() -> Result<()> {
    use serde_json::Value;
    let base = "jsonl.group_by(.k,totals(.n,.c),.sum,all)";
    let source = format!("{base}\njsonl.require_range(top(.mean),ratio($n,$d),ratio($n,$d))");
    let t = Template::compile(&source)?;
    for n in [i64::MAX, i64::MIN] {
        for d in [1, u32::MAX] {
            let text =
                format!("{{\"k\":\"a\",\"n\":{n},\"c\":{d}}}\n{{\"k\":\"b\",\"n\":{n},\"c\":{d}}}");
            let p = t.bind(&[&format!("n={n}"), &format!("d={d}")])?;
            let r: Value = serde_json::from_slice(&p.run(text.as_bytes())?)?;
            assert_eq!(r["top_sum"], (i128::from(n) * 2).to_string());
            assert_eq!(r["top_count"], u64::from(d) * 2);
            assert_eq!(p.counts(text.as_bytes())?.groups, 2);
        }
    }
    let script = format!("{base}\njsonl.require_range(top(.mean),-1,1)");
    let empty = format!("jsonl.equals(.n,0)\n{script}");
    assert!(Program::compile(&empty)?
        .run(br#"{"k":"x","n":1,"c":2}"#.as_slice())
        .unwrap_err()
        .to_string()
        .contains("positive combined count"));
    for invalid in [
            format!("{script}\njsonl.require_range(top(.count),0,0)"),
            format!("{base}\njsonl.require_range(share(top(.count)),0,0)\njsonl.require_range(top(.mean),0,1)"),
            format!("{base}\njsonl.require_range(top(.mean),ratio(-1,3),ratio(-1,2))"),
            "jsonl.group_by(.k,indicator(.n > 0),.sum,2)\njsonl.require_range(top(.mean),0,2)".into(),
        ] {
            assert!(Template::compile(&invalid).is_err(),"{invalid}");
        }
    let bound = Template::compile("jsonl.group_by(.k,indicator(.n > 0),.sum,2)\njsonl.require_range(top(.mean),$a,ratio($b,$c))\njsonl.require_range(top(.count),0,$m)")?;
    for bad in [
        ["a=-1", "b=1", "c=1", "m=2"],
        ["a=0", "b=2", "c=1", "m=2"],
        ["a=1", "b=1", "c=2", "m=2"],
        ["a=0", "b=1", "c=2", "m=0"],
        ["a=0", "b=1", "c=0", "m=2"],
    ] {
        assert!(bound.bind(&bad).is_err(), "{bad:?}");
    }
    bound.bind(&["a=0", "b=1", "c=2", "m=2"])?;
    let incompatible = "jsonl.equals(.n,0)\njsonl.group_by(.k,indicator(.n > 0),.count,2)";
    let rule = "jsonl.require_range(top(.mean),ratio(1,2),1)";
    assert!(Template::compile(&format!("{incompatible}\n{rule}")).is_err());
    let selected = format!(
            "{incompatible}\njsonl.require_range(selected(.mean),ratio($min,2),1)\nawait llm.analyze(\"positions\")"
        );
    let bind = |arg| RequestPlan::compile_with_digest(&selected, &[arg], JsonIntegers::Numbers);
    assert!(bind("min=1").is_err());
    bind("min=0")?;
    Ok(())
}

#[test]
fn validate_top_ranges_before_reading() -> Result<()> {
    let base = "jsonl.group_by(.k,.n,.sum,2)";
    let guard = "jsonl.require_range(top(.sum),0,8)";
    let err = Template::compile(&format!("{base}\n{}", guard.replace("0,8", "9,8")))
        .err()
        .unwrap();
    assert!(err
        .to_string()
        .contains("top(.sum): minimum exceeds maximum"));
    let share = "jsonl.require_range(share(top(.count)),ratio($lo,2),ratio($hi,$d))";
    let t = Template::compile(&format!(
        "{base}\n{share}\njsonl.require_range(top(.count),1,$n)"
    ))?;
    for args in [
        ["lo=1", "hi=1", "d=3", "n=2"],
        ["lo=0", "hi=2", "d=1", "n=2"],
        ["lo=0", "hi=1", "d=0", "n=2"],
        ["lo=1", "hi=2", "d=4", "n=0"],
    ] {
        assert!(t.bind(&args).is_err());
    }
    t.bind(&["lo=1", "hi=2", "d=4", "n=2"])?;
    let mean = guard.replace(".sum", ".mean");
    Template::compile(&format!("{base}\n{mean}"))?;
    for bad in [
            format!("{base}\n{guard}\n{guard}"),
            format!("{base}\n{guard}\njsonl.above(.sum,1)"),
            format!("{}\n{guard}", base.replace(".sum","separate")),
            format!("jsonl.count_by(.k,1)\n{guard}"),
            format!("jsonl.sum_by(.k,.n,2)\n{mean}"),
            format!("jsonl.count_by(.k,2)\n{mean}"),
            format!("jsonl.group_by(.k,.n,.sum,2,count_if(.n > 0))\n{mean}"),
            format!("{base}\njsonl.require_range(share(top(.mean)),0,1)"),
            format!("{base}\n{mean}\n{mean}"),
            format!("{base}\n{}", guard.replace(".sum),0",".count),-1")),
            format!("{base}\njsonl.require_range(share(top(.sum)),0,2)"),
            "jsonl.sum_value(.k,.n,\"x\")\njsonl.require_range(share(top(.sum)),0,1)".into(),
            "jsonl.equals(.n,0)\njsonl.group_by(.k,.n,.sum,1,count_if(.n > 0))\njsonl.require_range(share(top(.count)),0,1)".into(),
        ] {
            assert!(Template::compile(&bad).is_err(),"{bad}");
        }
    Ok(())
}

#[test]
fn shared_capacity_counts_each_selected_key_once() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.group_by([.team,.tool], .n, merged(\n  $slots), $k, count_if(.n >= 1))";
    let t = Template::compile(src)?;
    let data = br#"{"team":"a,b","tool":"c","n":4}
{"team":"a","tool":"b,c","n":2}
{"team":"a","tool":"b,c","n":2}
{"team":"a,b","tool":"c","n":4}
{"team":"x","tool":"c","n":10}
{"team":"a","tool":"b,c","n":-1}
{"team":"z","tool":"c","n":0}"#
        .as_slice();
    let p = t.bind(&["slots=3", "k=2"])?;
    let spec = p.report_spec().unwrap();
    assert!(matches!(
        spec.metric,
        Metric::CountAndSum {
            rank_by: GroupOrder::Merged { max_groups: 3 },
            count_if: Some(_),
            ..
        }
    ));
    assert_eq!(spec.limit, GroupLimit::Top(2));
    let report: Value = serde_json::from_slice(&p.run(data)?)?;
    assert_eq!(report["groups"], 4);
    assert_eq!(report["rank_by"], json!({"merged":{"max_groups":3}}));
    assert_eq!(report["limit"], 2);
    assert_eq!(
        report["top"],
        json!([
            {"key":["a","b,c"],"count":2,"sum":3,"count_position":1},
            {"key":["a,b","c"],"count":2,"sum":8,"count_position":2,"sum_position":2},
            {"key":["x","c"],"count":1,"sum":10,"sum_position":1}
        ])
    );
    let small = t.bind(&["slots=2", "k=2"])?;
    let expected = MergedLimitExceeded {
        max_groups: 2,
        selected: 3,
    };
    for err in [
        small.run(data).unwrap_err(),
        small.counts(data).unwrap_err(),
        small.matched(data).unwrap_err(),
    ] {
        assert_eq!(err.downcast_ref::<MergedLimitExceeded>(), Some(&expected));
    }
    let policy =
        |limit: &str, slots: &str| Template::compile(&src.replace("$k", limit))?.bind(&[slots]);
    let tied = policy("with_ties(1)", "slots=2")?.run(data).unwrap_err();
    assert_eq!(tied.downcast_ref::<MergedLimitExceeded>(), Some(&expected));
    let split = policy("reject_split_ties(1)", "slots=0")?
        .run(data)
        .unwrap_err();
    assert_eq!(
        split.downcast_ref::<SplitTie>().unwrap().primary,
        GroupField::Count
    );
    let all = policy("all", "slots=2048")?;
    let report: Value = serde_json::from_slice(&all.run(data)?)?;
    assert_eq!(report["top"][0]["sum_position"], 3);
    assert_eq!(report["top"][2]["sum_position"], 1);
    assert_eq!(report["top"][3]["count_position"], 4);
    let empty = Template::compile(&format!("{src}\njsonl.at_least(.sum, 11)"))?
        .bind(&["slots=0", "k=1"])?;
    let report: Value = serde_json::from_slice(&empty.run(data)?)?;
    assert_eq!(report["top"], json!([]));
    assert_eq!(report["matched"], 7);
    for bad in ["2049", "-1", "1.2", "all", "1,2", "merged(1)", ""] {
        let err = t.bind(&[&format!("slots={bad}"), "k=1"]).err().unwrap();
        assert!(format!("{err:#}").contains("line 2, argument 3"));
        assert!(Template::compile(&src.replace("$slots", bad)).is_err());
    }
    assert!(Template::compile(&src.replace("$slots", "$slots: text")).is_err());
    let hits = Template::compile("jsonl.group_by(.team, indicator(.n >= 3), merged($s), 1)")?;
    let both = hits.bind(&["s=2"])?;
    assert!(matches!(
        both.report_spec().unwrap().metric,
        Metric::Indicator {
            rank_by: GroupOrder::Merged { max_groups: 2 },
            ..
        }
    ));
    let report: Value = serde_json::from_slice(&both.run(data)?)?;
    assert_eq!(
        report["top"],
        json!([
            {"key":"a","count":3,"sum":0,"count_position":1},
            {"key":"a,b","count":2,"sum":2,"sum_position":1}
        ])
    );
    assert!(hits.bind(&["s=1"])?.run(data).is_err());
    Ok(())
}

#[test]
fn separate_rankings_share_checked_groups() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.group_by([.project, .tool], .units, separate, $k, count_if(.units >= 1))\njsonl.at_least(.sum, $min)";
    let template = Template::compile_for(src, |field| match field {
        "project" | "tool" => Some(FieldType::Text),
        "units" => Some(FieldType::Int),
        _ => None,
    })?;
    let args = ["k=1", "min=0"];
    let program = template.bind(&args)?;
    let spec = program.report_spec().unwrap();
    assert!(matches!(
        spec.metric,
        Metric::CountAndSum {
            rank_by: GroupOrder::Separate,
            count_if: Some(_),
            min_sum: Some(GroupBound::AtLeast(0)),
            ..
        }
    ));
    let priority = Template::compile(&src.replace("separate", "[.count, .sum]"))?.bind(&args)?;
    assert_ne!(priority.report_spec(), Some(spec));
    for bad in ["$mode", ".separate", "\"separate\"", "[separate, .sum]"] {
        assert!(Template::compile(&src.replace("separate", bad)).is_err());
    }
    assert!(template.bind(&["k=21", "min=0"]).is_err());
    let a = br#"{"project":"b","tool":"t","units":1}
{"project":"a","tool":"t","units":1}
{"project":"a","tool":"t","units":1}
{"project":"b","tool":"t","units":1}
{"project":"c","tool":"t","units":9007199254740993}"#;
    let b = br#"{"project":"b","tool":"t","units":9007199254740991}
{"project":"a","tool":"t","units":2}
{"project":"a","tool":"t","units":-4}
{"project":"d","tool":"t","units":-2}"#;
    let parts = [a.as_slice(), b.as_slice()];
    let run = |p: &Program| -> Result<Value> {
        let bytes = p.run_parts(parts.map(InputPart::new), JsonIntegers::QuoteWide)?;
        Ok(serde_json::from_slice(&bytes)?)
    };
    // Count tie: choose a despite b's higher sum. Sum tie: choose b by key.
    let report = run(&program)?;
    assert_eq!(report["input_bytes"], a.len() + b.len());
    assert_eq!(report["groups"], 3);
    assert_eq!(report["matched"], 9);
    assert_eq!(
        report["top"],
        json!({
            "count":[{"key":["a","t"],"count":3,"sum":0}],
            "sum":[{"key":["b","t"],"count":3,"sum":"9007199254740993"}]
        })
    );
    assert_eq!(run(&priority)?["top"][0]["key"], json!(["b", "t"]));
    let full = Template::compile(&src.replace("$k", "all"))?.bind(&["min=-2"])?;
    let report = run(&full)?;
    for field in ["count", "sum"] {
        let one = Template::compile(&src.replace("separate", &format!(".{field}")))?
            .bind(&["k=20", "min=-2"])?;
        assert_eq!(report["top"][field], run(&one)?["top"]);
    }
    assert_eq!(report["top"]["count"][3]["count"], 0);
    let none = template.bind(&["k=1", "min=9007199254740994"])?;
    assert_eq!(run(&none)?["top"], json!({"count":[],"sum":[]}));
    // A filtered group with a final sum outside i64 invalidates both lists.
    let invalid = br#"{"project":"d","tool":"t","units":-9223372036854775808}"#;
    let err = program
        .counts_parts([a.as_slice(), b.as_slice(), invalid.as_slice()].map(InputPart::new))
        .unwrap_err();
    assert!(err.to_string().contains("group sum outside"), "{err}");
    Ok(())
}

#[test]
fn exact_integer_filters_bind_without_treating_text_as_numbers() -> Result<()> {
    use serde_json::{json, Value};
    let prefix = r#"jsonl.read("quote_wide")
jsonl.require_row(.n >= $start, .account == $label)
jsonl.require_row(.n == $wanted: int, .account == $label: text)
jsonl.equals(.n, $wanted: int)
jsonl.equals(.account, $label)"#;
    let sender = Program::compile("jsonl.select(.account: text, .n: int)")?;
    let prepare = |end: &str| {
        Template::compile_after(
            &format!("{prefix}\n{end}"),
            &sender,
            JsonIntegers::QuoteWide,
        )
    };
    let rule = prepare("jsonl.group_by(.account, .n, .sum, 1, count_if(.n == $wanted: int))")?;
    let selector = prepare("jsonl.select(.n: int)")?;
    let values = [
        "start=0",
        "wanted=9007199254740993",
        "label=9007199254740993",
    ];
    let p = rule.bind(&values)?;
    let selected = selector.bind(&values)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(
        spec.conditions,
        selected.selection_spec().unwrap().conditions
    );
    assert_eq!(
        spec.conditions.equals_int,
        BTreeMap::from([("n", 9007199254740993)])
    );
    assert_eq!(
        spec.conditions.equals,
        BTreeMap::from([("account", "9007199254740993")])
    );
    assert_eq!(
        spec.conditions.require_rows[1].equals_int[0].value,
        9007199254740993
    );
    let Metric::CountAndSum {
        count_if: Some(CountIf::EqualsInt(c)),
        ..
    } = spec.metric
    else {
        unreachable!()
    };
    assert_eq!(c.value, 9007199254740993);
    let data = br#"{"n":"9007199254740992","account":"9007199254740993"}
{"n":"9007199254740993","account":"9007199254740993"}
{"n":0,"account":"9007199254740993"}"#;
    let run = |p: &Program| p.run_with_integers(data.as_slice(), JsonIntegers::QuoteWide);
    let out: Value = serde_json::from_slice(&run(&p)?)?;
    assert_eq!(
        out["equals_int"],
        json!({"field":"n","value":"9007199254740993"})
    );
    assert_eq!(
        out["top"],
        json!([{"key":"9007199254740993","sum":"9007199254740993","count":1}])
    );
    assert_eq!(run(&selected)?, b"{\"n\":\"9007199254740993\"}\n");
    for bad in [
        "wanted=1.0",
        "wanted=9223372036854775808",
        "wanted=\"2\"",
        "wanted=1, .n > 0",
    ] {
        assert!(rule.bind(&[values[0], bad, values[2]]).is_err());
    }
    let zero = rule.bind(&[values[0], "wanted=0", values[2]])?;
    let result: Value = serde_json::from_slice(&run(&zero)?)?;
    assert_eq!(result["top"][0]["sum"], 0);
    assert_eq!(out, serde_json::from_slice::<Value>(&run(&p)?)?);
    Ok(())
}

#[test]
fn integer_comparisons_preserve_the_scope_of_counts() -> Result<()> {
    use serde_json::{json, Value};
    let input = br#"{"k":"a","units":3}
{"k":"a","units":-3}
{"k":"a","units":0}"#;
    let rank = "jsonl.group_by(.k,.units,.count,1,count_if(.units == 0))";
    let report: Value = serde_json::from_slice(&Program::compile(rank)?.run(input.as_slice())?)?;
    assert_eq!(report["matched"], 3);
    assert_eq!(report["top"], json!([{"key":"a","count":1,"sum":0}]));
    for (filter, comparison, op) in [
        ("jsonl.at_least(.units, 1)", "== 0", "jsonl.at_least"),
        ("jsonl.equals(.units, 3)", "== 0", "jsonl.equals"),
        ("jsonl.equals(.units, 3)", ">= 4", "jsonl.equals"),
    ] {
        let source = format!(
            "{filter}\n{}\njsonl.at_least(.count, 1)",
            rank.replace("== 0", comparison)
        );
        let error = Program::compile(&source).err().unwrap().to_string();
        assert!(
            error.contains(&format!("{op} and count_if disagree on .units")),
            "{error}"
        );
        let allowed = Program::compile(&source.replace(".count, 1)", ".count, 0)"))?;
        let report: Value = serde_json::from_slice(&allowed.run(input.as_slice())?)?;
        assert_eq!(report["top"], json!([{"key":"a","count":0,"sum":3}]));
    }
    let t=Template::compile("jsonl.at_least(.units,$floor)\njsonl.group_by(.k,.units,.sum,1,count_if(.units == $n: int))\njsonl.at_least(.count,1)")?;
    assert!(t.bind(&["floor=1", "n=0"]).is_err());
    assert_eq!(t.bind(&["floor=1", "n=3"])?.matched(input.as_slice())?, 1);

    // A conditional count can still be zero when the ordinary sum is
    // required. Tighten a different column and then rebind the same rule.
    let src = "jsonl.require_range(.cap,0,$ceiling)
jsonl.at_least(.cap,.units)
jsonl.group_by(.k,.units,.sum,1,count_if(.units > $cut))";
    let rows = br#"{"k":"a","cap":4,"units":4}"#.as_slice();
    let rule = Template::compile(&format!("{src}\njsonl.require_range(top(.count),$min,5)"))?;
    let admitted = rule.bind(&["ceiling=4", "cut=3", "min=1"])?;
    let err = rule.bind(&["ceiling=3", "cut=3", "min=1"]).err().unwrap();
    assert!(
        err.to_string().contains(".count cannot be positive"),
        "{err}"
    );
    let zero = rule.bind(&["ceiling=4", "cut=4", "min=0"])?;
    let output = |p: &Program| -> Result<Value> {
        Ok(serde_json::from_slice::<Value>(&p.run(rows)?)?["top"][0].clone())
    };
    assert_eq!(output(&zero)?, json!({"key":"a","sum":4,"count":0}));
    assert_eq!(output(&admitted)?, json!({"key":"a","sum":4,"count":1}));
    let sum = Template::compile(&format!("{src}\njsonl.require_range(top(.sum),1,5)"))?;
    assert_eq!(output(&sum.bind(&["ceiling=4", "cut=4"])?)?, output(&zero)?);

    // An equality and a strict step still apply at the integer limit.
    let share = "jsonl.equals(.paid,.due)
jsonl.above(.due,.floor)
jsonl.at_least(.floor,79)
jsonl.group_by(.k,indicator(.paid == $hit:int),.mean,1)
jsonl.above(.mean,0)";
    let template = Template::compile(share)?;
    assert!(template.bind(&["hit=79"]).is_err());
    template.bind(&["hit=80"])?;
    let edge = share.replace("79", "9223372036854775806");
    let template = Template::compile(&edge)?;
    assert!(template.bind(&["hit=9223372036854775806"]).is_err());
    template.bind(&["hit=9223372036854775807"])?;
    Ok(())
}

#[test]
fn required_rows_precede_filters_and_span_parts() -> Result<()> {
    use serde_json::{json, Value};
    let prefix = r#"jsonl.read("quote_wide")
jsonl.require_row(.stage == "check", .tool == $name, .id >= $start)
jsonl.require_unique(.id: int)
jsonl.require_row(.stage == "adjust", .tool == $name)
jsonl.equals(.tool, $name)
jsonl.at_least(.units, 1)"#;
    let args = ["name=test", "start=9007199254740993"];
    let selected = Template::compile(&format!("{prefix}\njsonl.select(.id: int, .units: int)"))?
        .bind(&args)?;
    let template = Template::compile(&format!(
        "{prefix}\njsonl.group_by(.tool,.units,.sum,1,count_if(.id >= $start))"
    ))?;
    let p = template.bind(&args)?;
    let spec = p.report_spec().unwrap();
    assert_eq!(
        spec.conditions,
        selected.selection_spec().unwrap().conditions
    );
    assert_eq!(spec.conditions.require_rows.len(), 2);
    assert_eq!(
        spec.conditions.require_rows[0].at_least[0].value,
        9007199254740993
    );
    assert_eq!(spec.conditions.require_rows[0].equals[1].value, "test");
    assert_eq!(spec.conditions.equals, BTreeMap::from([("tool", "test")]));
    assert_eq!(spec.conditions.at_least, BTreeMap::from([("units", 1)]));
    let check =
        br#"{"stage":"check","tool":"te\u0073t","units":0,"id":"9007199254740993"}"#.as_slice();
    let adjust = br#"{"stage":"adjust","tool":"test","units":-2,"id":1}"#.as_slice();
    let other = br#"{"stage":"check","tool":"build","units":4,"id":"9007199254740994"}"#.as_slice();
    let paid = br#"{"stage":"other","tool":"test","units":3,"id":2}"#.as_slice();
    let run = |program: &Program, parts: &[&[u8]]| {
        program.run_parts(
            parts.iter().copied().map(InputPart::new),
            JsonIntegers::QuoteWide,
        )
    };
    // Different files may satisfy different requirements. Neither
    // witness has to contribute to the total or the selection.
    let ok = [other, adjust, check];
    let empty: Value = serde_json::from_slice(&run(&p, &ok)?)?;
    assert_eq!(
        empty["require_rows"][0]["at_least"]["value"],
        "9007199254740993"
    );
    assert_eq!(empty["top"], json!([]));
    assert!(run(&selected, &ok)?.is_empty());
    assert_eq!(
        p.counts_parts(ok.map(InputPart::new))?,
        ReportCounts {
            matched: 0,
            groups: 0
        }
    );
    let rows = [other, paid, check, adjust];
    let result: Value = serde_json::from_slice(&run(&p, &rows)?)?;
    assert_eq!(result["top"], json!([{"key":"test","count":0,"sum":3}]));
    assert_eq!(run(&selected, &rows)?, b"{\"id\":2,\"units\":3}\n");
    for program in [&p, &selected] {
        let err = run(program, &[paid, other, adjust]).unwrap_err();
        assert!(err.to_string().contains("require_row 1"), "{err:#}");
        let err = run(program, &[check, paid]).unwrap_err();
        assert!(err.to_string().contains("require_row 2"), "{err:#}");
        assert!(run(program, &[check, adjust, check]).is_err());
        assert!(run(
            program,
            &[
                check,
                adjust,
                br#"{"stage":"check","tool":"other","units":0,"id":9007199254740993}"#
            ]
        )
        .is_err());
    }
    let higher = template.bind(&["name=test", "start=9007199254740994"])?;
    assert!(higher.counts_parts(rows.map(InputPart::new)).is_err());
    assert!(p.counts_parts(rows.map(InputPart::new)).is_ok());
    Ok(())
}

#[test]
fn required_fields_are_checked_even_after_a_match() -> Result<()> {
    let guard = "jsonl.require_row(.label == $x, .amount >= $n)\n";
    let first = r#"{"tool":"test","label":"ok, >= #","amount":0}"#;
    let upstream = Program::compile("jsonl.select(.tool: text, .label: text, .amount: int)")?;
    for end in ["jsonl.count_by(.tool, 1)", "jsonl.select(.tool: text)"] {
        let source = format!("{guard}jsonl.equals(.tool, \"test\")\n{end}");
        let template = Template::compile_after(&source, &upstream, JsonIntegers::Numbers)?;
        assert!(Template::compile_after(&source, &upstream, JsonIntegers::QuoteWide).is_err());
        let p = template.bind(&["n=0", "x=ok, >= #"])?;
        assert!(p.run(first.as_bytes()).is_ok());
        for bad in [
            r#"{"tool":"other","label":"ok"}"#,
            r#"{"tool":"other","amount":1}"#,
            r#"{"tool":"other","label":"x","lab\u0065l":"y","amount":0}"#,
            r#"{"tool":"other","label":"x","amount":"1"}"#,
        ] {
            let err = p.run(format!("{first}\n{bad}").as_bytes()).unwrap_err();
            assert!(format!("{err:#}").contains("row 2"), "{err:#}");
        }
    }
    // Short and long field lists must detect the same decoded name,
    // including on a row that will not contribute to the result.
    for n in [8, 9] {
        let mut rule = String::new();
        let mut fields = String::new();
        for i in (0..n).rev() {
            rule.push_str(&format!("jsonl.at_least(.n{i},0)\n"));
            fields.push_str(&format!(r#","n{i}":0"#));
        }
        let p = Program::compile(&format!("{rule}jsonl.count_by(.tool,1)"))?;
        let row = format!(r#"{{"tool":"a"{fields}}}"#);
        assert_eq!(p.counts(row.as_bytes())?.groups, 1);
        let bad = format!(
            r#"{{"tool":"a"{},"n\u0030":0}}"#,
            fields.replacen(":0", ":-1", 1)
        );
        let err = p.run(format!("{row}\n{bad}").as_bytes()).unwrap_err();
        assert!(
            format!("{err:#}").contains("duplicate integer field .n0"),
            "{err:#}"
        );
    }
    for guard in [
        "jsonl.require_row()",
        "jsonl.require_row(.a == 1.5)",
        "jsonl.require_row(.a > 9223372036854775807)",
        "jsonl.require_row(.a >= 1,.a >= 2)",
        "jsonl.require_row(.a == $x, .b >= $x)",
        "jsonl.require_row(.a >= 1)\njsonl.require_row(.a == \"1\")",
        "jsonl.require_row(.a >= 1)\njsonl.require_unique(.a: text)",
        "jsonl.require_unique(.a: int)\njsonl.require_row(.a == $x)",
        "jsonl.require_row(.tool >= 1)",
        "jsonl.at_least(.b, 1)\njsonl.require_row(.a == $x)",
    ] {
        assert!(
            Template::compile(&format!("{guard}\njsonl.count_by(.tool,1)")).is_err(),
            "{guard}"
        );
    }
    Ok(())
}

#[test]
fn require_unique_before_filtering_or_forwarding() -> Result<()> {
    use FieldType::{Int, Text};
    use JsonIntegers::QuoteWide;
    let prefix = r#"jsonl.read("quote_wide")
jsonl.require_unique(.project: text, .event_id: int)
jsonl.equals(.project, $project)"#;
    let fields = "jsonl.select(.event_id: int, .units: int)";
    let rank = "jsonl.group_by(.project, .units, .sum, all, count_if(.event_id >= 1))";
    let select = Template::compile(&format!("{prefix}\n{fields}"))?.bind(&["project=web"])?;
    let template = Template::compile(&format!("{prefix}\n{rank}"))?;
    let web = template.bind(&["project=web"])?;
    let ios = template.bind(&["project=ios"])?;
    let spec = select.selection_spec().unwrap();
    assert_eq!(spec.fields, [("event_id", Int), ("units", Int)]);
    assert_eq!(
        spec.conditions.require_unique,
        BTreeMap::from([("project", Text), ("event_id", Int)])
    );
    assert_eq!(web.report_spec().unwrap().conditions, spec.conditions);
    let reversed = prefix.replace(
        ".project: text, .event_id: int",
        ".event_id: int, .project: text",
    );
    let same = Template::compile(&format!("{reversed}\n{rank}"))?.bind(&["project=web"])?;
    assert_eq!(web.report_spec(), same.report_spec());
    let rows = br#"{"project":"web","event_id":"9007199254740992","units":6}
{"event_id":"9007199254740993","project":"web","units":4}
{"project":"ios","units":-2,"event_id":"9007199254740992"}"#;
    let expected = b"{\"event_id\":\"9007199254740992\",\"units\":6}\n{\"event_id\":\"9007199254740993\",\"units\":4}\n";
    assert_eq!(select.run_with_integers(&rows[..], QuoteWide)?, expected);
    assert_eq!(web.matched(&rows[..])?, 2);
    assert_eq!(web.run(&rows[..])?, same.run(&rows[..])?);
    assert_eq!(ios.matched(&rows[..])?, 1);
    let mut duplicate = rows.to_vec();
    // The first and second copies disagree, and both would be skipped.
    duplicate.extend_from_slice(
        br#"
{"event_id":"9007199254740992","units":12,"project":"i\u006fs"}"#,
    );
    for program in [&web, &ios, &select] {
        let digest = InputSha256::of(&duplicate);
        let err = program
            .run_verified(&duplicate[..], &digest, QuoteWide)
            .unwrap_err();
        assert!(format!("{err:#}").contains("duplicate identity at rows 3 and 4"));
    }
    assert!(web.counts(&duplicate[..]).is_err());
    // No earlier success or failure may leave identifiers in a later scan.
    assert_eq!(web.matched(&rows[..])?, 2);
    assert_eq!(select.run_with_integers(&rows[..], QuoteWide)?, expected);
    Ok(())
}

#[test]
fn maximum_of_observed_values() -> Result<()> {
    use serde_json::{json, Value};
    assert_eq!(
        serde_json::from_value::<GroupField>(json!("max"))?,
        GroupField::Max
    );
    let source = "jsonl.equals(.state,\"ok\")\njsonl.max_by(.id:int,.n,all)";
    let a = br#"{"state":"ok","id":9,"n":-9}
{"state":"ok","id":12,"n":-9223372036854775808}
{"state":"ok","id":10,"n":-3}
{"state":"ok","id":2,"n":9223372036854775807}"#;
    let b = br#"{"state":"ok","id":2,"n":9223372036854775807}
{"state":"ok","id":9,"n":-3}
{"state":"no","id":10,"n":8}"#;
    let run = |p: &Program, parts: [&[u8]; 2]| -> Result<Value> {
        Ok(serde_json::from_slice(&p.run_parts(
            parts.map(InputPart::new),
            JsonIntegers::Numbers,
        )?)?)
    };
    let p = Program::compile(source)?;
    let out = run(&p, [a, b])?;
    assert_eq!(out, run(&p, [b, a])?);
    assert_eq!(out["matched"], 6);
    assert_eq!(
        out["top"],
        json!([
            {"key":2,"max":i64::MAX},{"key":9,"max":-3},{"key":10,"max":-3},{"key":12,"max":i64::MIN}
        ])
    );
    let skipped = br#"{"state":"no","id":9,"n":100}"#;
    assert_eq!(run(&p, [skipped, skipped])?["top"], json!([]));
    assert!(p.run(br#"{"state":"no","id":9}"#.as_slice()).is_err());
    let range = format!("{source}\njsonl.above(.max,$min)\njsonl.at_most(.max,$cap)");
    let t = Template::compile(&range.replace("all)", "with_ties(1))"))?;
    assert!(t.bind(&["min=-3", "cap=-3"]).is_err());
    let bound = t.bind(&["min=-4", "cap=-3"])?;
    assert_eq!(
        bound.report_spec().unwrap().metric,
        Metric::Max {
            value: "n",
            min_peak: Some(GroupBound::Above(-4)),
            max_peak: Some(GroupUpperBound::AtMost(-3)),
        }
    );
    assert_eq!(
        run(&bound, [a, b])?["top"],
        json!([{"key":9,"max":-3},{"key":10,"max":-3}])
    );
    let reject = Program::compile(&source.replace("all)", "reject_split_ties(2))"))?;
    let err = run(&reject, [a, b]).unwrap_err();
    assert_eq!(
        err.downcast_ref::<SplitTie>().unwrap().primary,
        GroupField::Max
    );
    Ok(())
}

#[test]
fn compare_group_maxima_before_cutoff() -> Result<()> {
    use serde_json::{json, Value};
    let data = br#"{"k":"a","p":1,"n":9,"cap":10}
{"k":"a","p":1,"n":-9,"cap":10}
{"k":"a","p":2,"n":9,"cap":10}
{"k":"b","p":1,"n":-3,"cap":-2}
{"k":"b","p":2,"n":-2,"cap":-2}
{"k":"b","p":2,"n":-8,"cap":-2}"#;
    let source = "jsonl.equals(.p,2)\njsonl.max_by(.k,.n,1)";
    let prior = "jsonl.above(.max,same_metric(.p==1))";
    let compare = Program::compile(&format!("{source}\n{prior}"))?;
    let result: Value = serde_json::from_slice(&compare.run(data.as_slice())?)?;
    assert_eq!(
        result["top"],
        json!([{"key":"b","max":-2,"thresholds":{"max":-3}}])
    );
    assert_eq!(result["prior_matched"], 3);
    let missing = format!(
        "{}\n{}",
        std::str::from_utf8(data)?,
        r#"{"k":"c","p":2,"n":-100}"#
    );
    assert!(compare.run(missing.as_bytes()).is_err());
    let limited = Program::compile(&format!("{source}\njsonl.below(.max,per_group(.cap))"))?;
    let out: Value = serde_json::from_slice(&limited.run(data.as_slice())?)?;
    assert_eq!(
        out["top"],
        json!([{"key":"a","max":9,"thresholds":{"max":10}}])
    );
    for step in [
        "jsonl.at_least(.sum,1)",
        "jsonl.require_range(.sum,0,10)",
        "jsonl.at_least(share(.max),1)",
        "jsonl.require_range(top(.max),0,10)",
        "jsonl.above(.max,9223372036854775807)",
        "jsonl.below(.max,-9223372036854775808)",
        "jsonl.above(.max,same_metric(.p==1))\njsonl.at_least(.prior_count,1)",
    ] {
        assert!(
            Program::compile(&format!("{source}\n{step}")).is_err(),
            "{step}"
        );
    }
    assert!(Program::compile("jsonl.sum_by(.k,.n,1)\njsonl.at_least(.max,0)").is_err());
    assert!(Program::compile("jsonl.group_by(.k,.n,.max,1)").is_err());
    Ok(())
}

#[test]
fn inventory_of_typed_identities() -> Result<()> {
    // Fixed independently of both the measurement and the input order.
    let canonical = r#"{"id":-9,"name":"雪\n\""}
{"id":9007199254740993,"name":"ok"}
"#;
    let pin = InputSha256::of(canonical.as_bytes());
    let arg = format!("keys={}", pin.as_str().to_ascii_uppercase());
    let src = r#"jsonl.read("quote_wide","counted")
jsonl.require_unique(.name:text,.id:int,inventory($keys:text))
jsonl.at_least(.ms,10)
jsonl.sum_by(.team,.ms,all)"#;
    let template = Template::compile(src)?;
    assert!(template.bind(&["keys=abc"]).is_err());
    let p = template.bind(&[&arg])?;
    assert_eq!(p.match_conditions().unwrap().inventory_sha256, Some(&pin));
    let literal = src
        .replace(".name:text,.id:int", ".id:int,.name:text")
        .replace("$keys:text", &format!("\"{pin}\""));
    assert_eq!(p.report_spec(), Program::compile(&literal)?.report_spec());
    let first = r#"{"ms":11,"name":"ok","id":"9007199254740993","team":"a"}
["rows",1]"#;
    let last = r#"{"id":-9,"ms":1,"name":"\u96ea\n\"","team":"b"}
["rows",1]"#;
    let empty = r#"["rows",0]"#;
    fn parts<'a>(a: &'a str, b: &'a str) -> [InputPart<&'a [u8]>; 2] {
        [a.as_bytes(), b.as_bytes()].map(InputPart::new)
    }
    let run = |a: &str, b: &str| p.run_parts(parts(a, b), JsonIntegers::Numbers);
    assert_eq!(run(first, last)?, run(last, first)?);
    assert_eq!(p.counts_parts(parts(last, first))?.matched, 1);
    let select = Template::compile(&src.replace("sum_by(.team,.ms,all)", "select(.ms:int)"))?
        .bind(&[&arg])?;
    assert_eq!(
        select.run_parts(parts(first, last), JsonIntegers::Numbers)?,
        b"{\"ms\":11}\n"
    );
    for bad in [
        empty,
        first,
        &last.replace("-9", "-8"),
        &last.replace(r"\u96ea", "x"),
    ] {
        assert!(p.counts_parts(parts(first, bad)).is_err());
        assert!(select
            .run_parts(parts(first, bad), JsonIntegers::Numbers)
            .is_err());
    }
    assert!(format!("{:#}", run(first, first).unwrap_err()).contains("duplicate identity"));
    let text = Template::compile(&src.replace(".id:int", ".id:text"))?.bind(&[&arg])?;
    let as_text = last.replace("-9", r#""-9""#);
    assert!(text
        .counts_parts(parts(first, &as_text))
        .unwrap_err()
        .to_string()
        .contains("inventory"));
    let zero = template.bind(&[&format!("keys={}", InputSha256::of(&[]))])?;
    assert_eq!(zero.matched(empty.as_bytes())?, 0);
    assert!(zero.run(last.as_bytes()).is_err());
    Ok(())
}

#[test]
fn check_inventory_contract() -> Result<()> {
    let src = "jsonl.require_unique(.id:int,inventory($keys))\njsonl.count_by(.tool,1)";
    for bad in [
        src.replace(".id:int,", ""),
        src.replace("$keys", "\"x\""),
        src.replace("$keys", "$keys:int"),
        src.replace("$keys", "$a,$b"),
        src.replace("inventory($keys)", "inventory($keys),.tool:text"),
        src.replace("require_unique", "require_pairs"),
    ] {
        assert!(Template::compile(&bad).is_err(), "{bad}");
    }
    let sender = "jsonl.select(.id:int,.tool:text)";
    let early = Program::compile(&format!(
        "jsonl.require_unique(.id:int)\njsonl.at_least(.id,1)\n{sender}"
    ))?;
    let numbers = JsonIntegers::Numbers;
    Template::compile_after(src, &early, numbers)?;
    assert!(Template::compile_preserving_matches(src, &early, numbers).is_err());
    Template::compile_preserving_matches(src, &Program::compile(sender)?, numbers)?;
    Ok(())
}

#[test]
fn identities_limit_repeated_hits_per_group() -> Result<()> {
    let unique = "jsonl.require_unique(.id:int,.project:text)";
    let cases = [
            format!("{unique}\njsonl.count_by([.project,.id:int],all)\njsonl.at_least(.count,2)"),
            format!("{unique}\njsonl.equals(.id,7)\njsonl.count_by(.project,1)\njsonl.above(.count,1)"),
            format!("{unique}\njsonl.group_by(.project,.v,.sum,1,count_if(.id == 7))\njsonl.at_least(.count,2)"),
            format!("{unique}\njsonl.group_by(.id:int,indicator(.project == \"x\"),.sum,1)\njsonl.above(.sum,1)"),
        ];
    for source in cases {
        let error = Program::compile(&source).err().unwrap().to_string();
        assert!(
            error.contains("cannot exceed 1 per group") && error.contains("require_unique"),
            "{error}"
        );
    }
    let seq = "jsonl.require_range(.id,7,8,\"complete\")\njsonl.count_by(.id:int,1)\njsonl.above(.count,$n)";
    let prepared = Template::compile(seq)?;
    assert!(prepared.bind(&["n=1"]).is_err());
    prepared.bind(&["n=0"])?;
    let paired = "jsonl.require_pairs(.id:int)\njsonl.equals(.p,2)\njsonl.group_by(.id:int,.v,.sum,1)\njsonl.above(.sum,same_metric(.p == 1))\njsonl.at_least(.prior_count,2)";
    assert!(Program::compile(paired)
        .err()
        .unwrap()
        .to_string()
        .contains(".prior_count cannot exceed 1"));
    Program::compile(&paired.replace("group_by(.id:int", "group_by(.project"))?;

    // Two receipts can have the same order, but at most one can have
    // the order number as its own receipt number.
    let hits = "jsonl.require_unique(.receipt:int)\njsonl.group_by(.order:int,.units,.sum,1,count_if(.receipt == .order))\njsonl.at_least(.count,2)";
    let indicator = hits
        .replace(
            ".units,.sum,1,count_if(.receipt == .order)",
            "indicator(.order == .receipt),.sum,1",
        )
        .replace("(.count,2)", "(.sum,2)");
    for query in [hits, &indicator] {
        let err = Program::compile(query).err().unwrap();
        assert!(err.to_string().contains("cannot exceed 1 per group"));
    }
    let records = br#"{"order":7,"receipt":7,"units":5}
{"order":7,"receipt":8,"units":6}"#;
    for query in [
        hits.replace(" == ", " >= "),
        indicator.replace("(.sum,2)", "(.count,2)"),
    ] {
        let result = Program::compile(&query)?.counts(records.as_slice())?;
        assert_eq!(result.groups, 1);
    }

    // The upper bound is the product of the remaining key domains.
    let grid = "jsonl.require_unique(.job:text,.lane:int,.attempt:int)
jsonl.require_range(.lane,1,2)
jsonl.require_range(.attempt,1,$end)
jsonl.count_by(.job,1)
jsonl.at_least(.count,4)";
    let input = br#"{"job":"x","lane":1,"attempt":1}
{"job":"x","lane":1,"attempt":2}
{"job":"x","lane":2,"attempt":1}
{"job":"x","lane":2,"attempt":2}"#;
    let attempts = Template::compile(grid)?;
    attempts.bind(&["end=2"])?;
    let err = attempts.bind(&["end=1"]).err().unwrap();
    assert!(err.to_string().contains("cannot exceed 2 per group"));
    let valid = attempts.bind(&["end=2"])?;
    assert_eq!(valid.counts(input.as_slice())?.groups, 1);
    // Two names for the same attempt cannot create four identities.
    let linked = grid.replace(
        "jsonl.count_by",
        "jsonl.equals(.lane,.attempt)\njsonl.count_by",
    );
    let err = Template::compile(&linked).err().unwrap();
    assert!(err.to_string().contains("cannot exceed 2 per group"));
    let full = grid.replace("1,$end", "-9223372036854775808,9223372036854775807");
    assert_eq!(Program::compile(&full)?.counts(input.as_slice())?.groups, 1);

    let alias = "jsonl.require_unique(.id:int)
jsonl.require_range(.id,1,3)
jsonl.require_range(.receipt,3,5)
jsonl.equals(.receipt,.id)
jsonl.count_by(.job,1)
jsonl.at_least(.count,2)";
    let err = Program::compile(alias).err().unwrap();
    assert!(err.to_string().contains("cannot exceed 1 per group"));
    Program::compile(&alias.replace(",3,5", ",2,5"))?;

    // Only the hit is unique. Both observations still contribute to
    // the row count, and a single partial can describe many originals.
    let input = br#"{"id":7,"project":"x","v":8,"n":3}
{"id":8,"project":"x","v":5,"n":2}"#
        .as_slice();
    let hits = format!(
        "{unique}\njsonl.group_by(.project,indicator(.id == 7),.sum,1)\njsonl.at_least(.count,2)"
    );
    assert_eq!(Program::compile(&hits)?.counts(input)?.groups, 1);
    let totals = format!("{unique}\njsonl.group_by([.project,.id:int],totals(.v,.n),.sum,all)\njsonl.at_least(.count,2)");
    assert_eq!(Program::compile(&totals)?.counts(input)?.groups, 2);
    // A per-key minimum can legitimately exclude a particular key.
    let by_key = format!(
        "{unique}\njsonl.count_by([.project,.id:int],all)\njsonl.at_least(.count,per_group(.n))"
    );
    assert_eq!(Program::compile(&by_key)?.counts(input)?.groups, 0);
    Ok(())
}

#[test]
fn validate_typed_identity_fields() -> Result<()> {
    let header = "jsonl.require_unique(.id: int, .name: text)";
    let source = |last: &str| format!("{header}\n{last}");
    let output = "jsonl.select(.k: text)";
    let report = "jsonl.count_by(.k, 1)";
    let raw = br#"{"id":1,"name":"x","k":"one"}"#;
    for bad in [
        "jsonl.require_unique(.id)",
        "jsonl.require_unique(.id: int, .id: int)",
        "jsonl.require_unique(.id: int)\njsonl.require_unique(.name: text)",
        "jsonl.at_least(.id, 2)\njsonl.require_unique(.id: int)",
        "jsonl.equals(.k, \"x\")\njsonl.require_unique(.id: int)",
    ] {
        assert!(
            Program::compile(&format!("{bad}\n{report}")).is_err(),
            "{bad}"
        );
    }
    for bad in [
        "jsonl.count_by(.id, all)",
        "jsonl.sum_by(.k, .name, 1)",
        "jsonl.select(.name: int)",
        "jsonl.equals(.id, \"a\")\njsonl.count_by(.k, 1)",
        "jsonl.group_by(.k, .n, .sum, all, count_if(.name >= 0))",
    ] {
        assert!(Program::compile(&source(bad)).is_err(), "{bad}");
    }
    let upstream = Program::compile("jsonl.select(.id: int, .k: text)")?;
    assert!(Program::compile_after(&source(report), &upstream, JsonIntegers::Numbers).is_err());
    for last in [output, report] {
        let program = Program::compile(&source(last))?;
        assert!(program.run(&raw[..]).is_ok());
        for bad in [
            r#"{"k":"a","name":"x"}"#,
            r#"{"k":"a","id":"1","name":"x"}"#,
            r#"{"k":"a","id":1,"name":" "}"#,
            r#"{"k":"a","id":1,"name":2}"#,
            r#"{"k":"a","id":1,"\u0069d":2,"name":"x"}"#,
            r#"{"k":"a","id":1,"name":"x","name":"y"}"#,
        ] {
            assert!(program.run(bad.as_bytes()).is_err(), "{bad}");
        }
    }
    Ok(())
}

#[test]
fn rank_integer_keys_by_value_across_parts() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::{Numbers, QuoteWide};
    let ids = [
        i64::MIN,
        -0x0123_4567_89ab_cdef,
        -9007199254740993,
        -10,
        -2,
        -1,
        0,
        2,
        10,
        9007199254740992,
        9007199254740993,
        0x0123_4567_89ab_cdef,
        i64::MAX,
    ];
    let data = ids
        .iter()
        .rev()
        .map(|n| format!("{{\"id\":{n}}}\n"))
        .collect::<Vec<_>>();
    let source = "jsonl.count_by(.id: int, with_ties(1))";
    let p = Program::compile_for(source, |name| (name == "id").then_some(FieldType::Int))?;
    let spec = p.report_spec().unwrap();
    assert_eq!(spec.group_by, ["id"]);
    assert_eq!(spec.group_types, [FieldType::Int]);
    let text = Program::compile("jsonl.count_by(.id, with_ties(1))")?;
    assert_eq!(text.match_conditions(), p.match_conditions());
    assert_ne!(text.report_spec(), p.report_spec());
    let run = |mode| -> Result<Value> {
        let parts = data.iter().map(|line| InputPart::new(line.as_bytes()));
        Ok(serde_json::from_slice(&p.run_parts(parts, mode)?)?)
    };
    let report = run(Numbers)?;
    assert_eq!(report["groups"], ids.len());
    assert_eq!(report["count_by"], json!({"field":"id","kind":"int"}));
    let quoted = run(QuoteWide)?;
    for (i, n) in ids.iter().enumerate() {
        assert_eq!(report["top"][i], json!({"key":n,"count":1}));
        let expected = if n.unsigned_abs() >= 1 << 53 {
            json!(n.to_string())
        } else {
            json!(n)
        };
        assert_eq!(quoted["top"][i]["key"], expected);
    }
    let first = Program::compile("jsonl.count_by(.id: int, 1)")?;
    let choices = br#"{"id":10}
{"id":2}"#;
    let selected: Value = serde_json::from_slice(&first.run(&choices[..])?)?;
    assert_eq!(selected["top"][0]["key"], 2);
    Ok(())
}

#[test]
fn preserve_mixed_keys_through_typed_selection() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::{Numbers, QuoteWide};
    let sender =
        Program::compile(r#"jsonl.select(.account: int, .tool: text, .units: int, "counted")"#)?;
    let source = r#"jsonl.read("quote_wide", "counted")
jsonl.require_range(.account, 0, 9223372036854775807)
jsonl.at_least(.account, $id)
jsonl.group_by([.account: int, .tool],.units,separate,all,count_if(.account == $id: int))"#;
    assert!(Template::compile_after(source, &sender, Numbers).is_err());
    let t = Template::compile_preserving_matches(source, &sender, QuoteWide)?;
    let first = t.bind(&["id=9007199254740992"])?;
    let second = t.bind(&["id=9007199254740993"])?;
    let spec = first.report_spec().unwrap();
    assert_eq!(spec.group_by, ["account", "tool"]);
    assert_eq!(spec.group_types, [FieldType::Int, FieldType::Text]);
    let raw = br#"{"units":4,"tool":"a","account":9007199254740993}
{"account":9007199254740992,"tool":"a","units":6}
{"account":9007199254740992,"tool":"a,b","units":7}
{"account":9007199254740992,"tool":"\u0061","units":-1}"#;
    let wire = sender.run_with_integers(&raw[..], QuoteWide)?;
    let report: Value = serde_json::from_slice(&first.run_with_integers(&wire[..], QuoteWide)?)?;
    assert_eq!(
        report["group_by"],
        json!([{"field":"account","kind":"int"},{"field":"tool","kind":"text"}])
    );
    assert_eq!(
        report["top"]["count"],
        json!([
            {"key":["9007199254740992","a"],"count":2,"sum":5},
            {"key":["9007199254740992","a,b"],"count":1,"sum":7},
            {"key":["9007199254740993","a"],"count":0,"sum":4},
        ])
    );
    assert_eq!(
        report["top"]["sum"][0]["key"],
        json!(["9007199254740992", "a,b"])
    );
    assert_eq!(second.counts(&wire[..])?.groups, 1);
    let gate =
        Program::compile("jsonl.sum_by([.account: int,.tool],.units,all)\njsonl.at_least(.sum,9)")?;
    assert_eq!(gate.counts(&raw[..])?.groups, 0);
    let shared =
        Program::compile("jsonl.group_by(.units: int,.units,.sum,all,count_if(.units >= 1))")?;
    let data = br#"{"units":-1}
{"units":-1}
{"units":4}"#;
    let totals: Value = serde_json::from_slice(&shared.run(&data[..])?)?;
    assert_eq!(
        totals["top"],
        json!([{"key":4,"count":1,"sum":4},{"key":-1,"count":0,"sum":-2}])
    );
    Ok(())
}

#[test]
fn check_numeric_keys_including_skipped_rows() -> Result<()> {
    let source = "jsonl.equals(.stage, \"run\")\njsonl.count_by([.team,.id: int],1)";
    let error = Program::compile_for(source, |_| Some(FieldType::Text))
        .err()
        .unwrap();
    let field = error.downcast_ref::<FieldError>().unwrap();
    assert_eq!(
        (field.line, field.argument, field.name.as_str()),
        (2, 1, "id")
    );
    assert_eq!(field.requested, FieldType::Int);
    for bad in [
        "jsonl.count_by(.id: number,1)",
        "jsonl.count_value(.id: int,1)",
        "jsonl.count_by([.id: int,.id],1)",
        "jsonl.equals(.id,\"3\")\njsonl.count_by(.id: int,1)",
        "jsonl.require_unique(.id: text)\njsonl.count_by(.id: int,1)",
        "jsonl.require_row(.id == \"3\")\njsonl.count_by(.id: int,1)",
        "jsonl.group_by(.id: int,.n,.sum,all,count_if(.id == \"3\"))",
        "jsonl.group_by([.team,.id: int],.team,.sum,all)",
    ] {
        assert!(Template::compile(bad).is_err(), "{bad}");
    }
    let p = Program::compile(&format!("jsonl.read(\"quote_wide\")\n{source}"))?;
    let first = r#"{"stage":"run","team":"A","id":0}"#;
    for bad in [
        r#"{"stage":"skip","team":"A"}"#,
        r#"{"stage":"skip","team":"A","id":1,"i\u0064":2}"#,
        r#"{"stage":"skip","team":"A","id":"1"}"#,
        r#"{"stage":"skip","team":"A","id":1.0}"#,
        r#"{"stage":"skip","team":"A","id":9007199254740993}"#,
        r#"{"stage":"skip","team":"A","id":"9223372036854775808"}"#,
        r#"{"stage":"skip","team":"\u00018000000000000000","id":0}"#,
    ] {
        let data = format!("{first}\n{bad}");
        let err = p.run(data.as_bytes()).unwrap_err();
        assert!(format!("{err:#}").contains("row 2"), "{err}");
        assert!(p.counts(data.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn group_on_ordered_text_columns() -> Result<()> {
    use serde_json::{json, Value};
    use JsonIntegers::QuoteWide;
    let sender = Program::compile("jsonl.select(.tool: text, .units: int, .stage: text)")?;
    let script = r#"jsonl.read("quote_wide")
jsonl.group_by([.tool, .stage], .units, .sum, all, count_if(.stage == $which))
jsonl.at_least(.count, $n)"#;
    let template = Template::compile_after(script, &sender, QuoteWide)?;
    let both = template.bind(&["which=b, c", "n=0"])?;
    let one = template.bind(&["which=b, c", "n=1"])?;
    assert_eq!(both.report_spec().unwrap().group_by, ["tool", "stage"]);
    let reversed = script.replace(".tool, .stage", ".stage, .tool");
    let other =
        Template::compile_after(&reversed, &sender, QuoteWide)?.bind(&["which=b, c", "n=0"])?;
    assert_ne!(both.report_spec(), other.report_spec());
    // Joining the two components with ", " would merge these groups.
    let raw = br#"{"tool":"a, b","stage":"c","units":9007199254740993}
{"stage":"b, c","tool":"a","units":9007199254740995}
{"tool":"a","units":-2,"stage":"b\u002c c"}"#;
    let data = sender.run_with_integers(&raw[..], QuoteWide)?;
    let run = |p: &Program| -> Result<Value> {
        Ok(serde_json::from_slice(
            &p.run_with_integers(&data[..], QuoteWide)?,
        )?)
    };
    let all = run(&both)?;
    assert_eq!(all["group_by"], json!(["tool", "stage"]));
    assert_eq!(
        all["top"],
        json!([
            {"key":["a","b, c"],"count":2,"sum":"9007199254740993"},
            {"key":["a, b","c"],"count":0,"sum":"9007199254740993"}
        ])
    );
    assert_eq!(run(&one)?["top"], json!([all["top"][0]]));
    assert_eq!(run(&other)?["top"][0]["key"], json!(["b, c", "a"]));
    let four = Program::compile("jsonl.count_by([.d,.a,.c,.b], 1)")?;
    let input = br#"{"a":"X","b":"Y","c":"Z","d":"W"}"#;
    let report: Value = serde_json::from_slice(&four.run(&input[..])?)?;
    assert_eq!(report["top"], json!([{"key":["W","X","Z","Y"],"count":1}]));
    Ok(())
}

#[test]
fn validate_every_group_component() -> Result<()> {
    use serde_json::{json, Value};
    let sender = Program::compile("jsonl.select(.tool: text, .units: int, .stage: text)")?;
    for bad in [
        "jsonl.count_by([.tool], 1)",
        "jsonl.sum_by([.stage,.tool,.stage], .units, 1)",
        "jsonl.count_by([.stage,.tool,], 1)",
        "jsonl.count_by([.stage,.tool, 1)",
        "jsonl.count_value([.stage,.tool], \"build\")",
        "jsonl.sum_by([.stage,.tool], .tool, all)",
        "jsonl.at_least(.tool, 1)\njsonl.count_by([.stage,.tool], 1)",
        "jsonl.group_by([.stage,.tool], .units, .sum, 1, count_if(.tool >= 1))",
    ] {
        assert!(Program::compile(bad).is_err(), "{bad}");
    }
    for field in ["units", "typo"] {
        let script = format!("jsonl.count_by([.stage, .{field}], 1)");
        assert!(Program::compile_after(&script, &sender, JsonIntegers::Numbers).is_err());
    }
    // Both lookup paths must keep declaration order and distinguish
    // adjacent wide IDs, even when the previous field has escaped text.
    let input = br#"{"a":-1,"b":"x","c":9007199254740993,"d":"a","e":"z"}
{"d":"\u0061","c":9007199254740992,"a":-1,"e":"z","b":"x"}"#;
    for (fields, first) in [
        (
            "[.d,.c:int,.b,.a:int]",
            json!(["a", "9007199254740992", "x", -1]),
        ),
        (
            "[.d,.c:int,.b,.a:int,.e]",
            json!(["a", "9007199254740992", "x", -1, "z"]),
        ),
    ] {
        let rule = Program::compile(&format!("jsonl.count_by({fields},1)"))?;
        let bytes = rule.run_with_integers(&input[..], JsonIntegers::QuoteWide)?;
        let report: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(report["groups"], 2);
        assert_eq!(report["top"], json!([{"key":first,"count":1}]));
    }
    let p = Program::compile(
        r#"jsonl.equals(.stage, "check")
jsonl.count_by([.stage, .tool], all)"#,
    )?;
    for bad in [
        r#"{"stage":"other"}"#,
        r#"{"stage":"other","tool":0}"#,
        r#"{"stage":"other","tool":" "}"#,
        r#"{"stage":"other","tool":"a\u0000b"}"#,
        r#"{"stage":"other","tool":"a","to\u006fl":"b"}"#,
    ] {
        let input = format!("{{\"stage\":\"check\",\"tool\":\"x\"}}\n{bad}");
        assert!(p.run(input.as_bytes()).is_err(), "{bad}");
        assert!(p.matched(input.as_bytes()).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn reject_only_ties_crossing_the_approved_limit() -> Result<()> {
    use serde_json::{json, Value};
    let source = "jsonl.count_by(.extension, reject_split_ties(\n  $k))";
    let data = include_bytes!("../examples/files.jsonl").as_slice();
    let t = Template::compile(source)?;
    let two = t.bind(&["k=2"])?;
    assert_eq!(
        two.report_spec().unwrap().limit,
        GroupLimit::RejectSplitTies(2)
    );
    let report: Value = serde_json::from_slice(&two.run(data)?)?;
    assert_eq!(report["limit"], json!({"reject_split_ties":2}));
    assert_eq!(report["groups"], 4);
    assert_eq!(
        report["top"],
        json!([{"key":"css","count":2},{"key":"js","count":2}])
    );
    for k in [1, 3] {
        let p = t.bind(&[&format!("k={k}")])?;
        let expected = SplitTie {
            limit: k,
            primary: GroupField::Count,
            secondary: None,
            by_excess: false,
            by_headroom: false,
            by_growth_rate: false,
        };
        for err in [
            p.run(data).unwrap_err(),
            p.counts(data).unwrap_err(),
            p.matched(data).unwrap_err(),
        ] {
            assert_eq!(err.downcast_ref::<SplitTie>(), Some(&expected));
        }
    }
    for k in [4, 20] {
        let p = t.bind(&[&format!("k={k}")])?;
        let out: Value = serde_json::from_slice(&p.run(data)?)?;
        assert_eq!(out["top"].as_array().unwrap().len(), 4);
    }
    let filtered = Template::compile(&format!("{source}\njsonl.at_least(.count, 3)"))?;
    assert_eq!(filtered.bind(&["k=1"])?.counts(data)?.groups, 0);
    for bad in ["0", "21", "with_ties(1)", "all", "1.5"] {
        let error = t.bind(&[&format!("k={bad}")]).err().unwrap();
        assert!(format!("{error:#}").contains("line 2, argument 2"));
    }
    let ordinary = Template::compile("jsonl.count_by(.extension, $k)")?;
    assert!(ordinary.bind(&["k=reject_split_ties(1)"]).is_err());
    for bad in [
        "jsonl.count_by(.k, reject_split_ties())",
        "jsonl.sum_by(.k, .v, reject_split_ties(2,3))",
        "jsonl.count_value(.k, reject_split_ties(1))",
        "jsonl.count_by(.k, reject_split_ties(with_ties(1)))",
        "jsonl.count_by(.k, reject_split_ties($k: text))",
        "r = ci.read(run)\ng = ci.top(r, reject_split_ties(1))\nreturn report(run, g)",
    ] {
        assert!(Program::compile(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn split_ties_use_final_scores_in_each_ranking() -> Result<()> {
    use serde_json::{json, Value};
    let program = |order: &str| {
        Program::compile(&format!(
            "jsonl.group_by(.tool, .n, {order}, reject_split_ties(1))"
        ))
    };
    let data = br#"{"tool":"a","n":2}
{"tool":"b","n":1}
{"tool":"b","n":4}
{"tool":"a","n":2}
{"tool":"b","n":1}"#
        .as_slice();
    // 4/2 equals 6/3, but the second score can break the tie.
    let err = program(".mean")?.counts(data).unwrap_err();
    assert_eq!(
        err.downcast_ref::<SplitTie>().unwrap().primary,
        GroupField::Mean
    );
    let out: Value = serde_json::from_slice(&program("[.mean, .count]")?.run(data)?)?;
    assert_eq!(out["top"], json!([{"key":"b","sum":6,"count":3}]));
    let refund = br#"{"tool":"b","n":-2}"#.as_slice();
    let parts = || [InputPart::new(data), InputPart::new(refund)];
    let independent = program("separate")?;
    independent.run(data)?;
    // Only the sum ranking now splits a tie. Deliver neither ranking.
    let err = independent
        .run_parts(parts(), JsonIntegers::Numbers)
        .unwrap_err();
    let split = SplitTie {
        limit: 1,
        primary: GroupField::Sum,
        secondary: None,
        by_excess: false,
        by_headroom: false,
        by_growth_rate: false,
    };
    assert_eq!(err.downcast_ref::<SplitTie>(), Some(&split));
    assert_eq!(
        independent
            .counts_parts(parts())
            .unwrap_err()
            .downcast_ref::<SplitTie>(),
        Some(&split)
    );
    let first = br#"{"tool":"a","n":4}
{"tool":"b","n":6}"#
        .as_slice();
    let err = independent.run(first).unwrap_err();
    assert_eq!(
        err.downcast_ref::<SplitTie>().unwrap().primary,
        GroupField::Count
    );
    let same = br#"{"tool":"a","n":4}
{"tool":"b","n":4}"#
        .as_slice();
    let err = program("[.sum, .count]")?.run(same).unwrap_err();
    assert_eq!(
        err.downcast_ref::<SplitTie>().unwrap().secondary,
        Some(GroupField::Count)
    );
    // Validation still covers every final total, including excluded groups.
    let bounded = Program::compile(
        "jsonl.sum_by(.tool,.n,reject_split_ties(1))\njsonl.require_range(.sum, 1, 4)",
    )?;
    let bad = br#"{"tool":"c","n":0}"#.as_slice();
    let err = bounded
        .counts_parts([InputPart::new(same), InputPart::new(bad)])
        .unwrap_err();
    assert!(err.to_string().contains("outside required range"));
    Ok(())
}

#[test]
fn tied_cutoff_is_a_checked_policy() -> Result<()> {
    let source =
        "jsonl.group_by(.tool, .units, .sum,\n    with_ties(\n        $k), count_if(.units >= 1))";
    let select = Program::compile("jsonl.select(.tool: text, .units: int)")?;
    let template = Template::compile_after(source, &select, JsonIntegers::Numbers)?;
    let tied = template.bind(&["k=1"])?;
    let fixed = Template::compile(&source.replace("with_ties(\n        $k)", "$k"))?;
    assert_eq!(tied.report_spec().unwrap().limit, GroupLimit::WithTies(1));
    let first = fixed.bind(&["k=1"])?;
    assert_eq!(first.match_conditions(), tied.match_conditions());
    assert_ne!(first.report_spec(), tied.report_spec());
    assert!(fixed.bind(&["k=with_ties(1)"]).is_err());
    for value in ["0", "21", "-1", "1.5", "all", "with_ties(1)"] {
        let err = template.bind(&[&format!("k={value}")]).err().unwrap();
        assert!(format!("{err:#}").contains("line 3, argument 4"), "{err:#}");
    }
    let twenty = template.bind(&["k=20"])?;
    assert_eq!(
        twenty.report_spec().unwrap().limit,
        GroupLimit::WithTies(20)
    );
    assert_eq!(tied.report_spec().unwrap().limit, GroupLimit::WithTies(1));
    for invalid in [
        "jsonl.count_by(.tool, with_ties())",
        "jsonl.count_by(.tool, with_ties(1, 2))",
        "jsonl.sum_by(.tool, .units, with_ties(all))",
        "jsonl.count_by(.tool, with_ties(with_ties(1)))",
        "jsonl.count_value(.tool, with_ties(1))",
        "jsonl.sum_value(.tool, .units, with_ties(1))",
        "jsonl.equals(.tool, $k)\njsonl.count_by(.tool, with_ties($k))",
        "r = ci.read(run)\ns = ci.top(r, with_ties(1))\nreturn report(run, s)",
    ] {
        assert!(Template::compile(invalid).is_err(), "{invalid}");
    }
    Ok(())
}

#[test]
fn include_only_ties_on_the_declared_measures() -> Result<()> {
    use serde_json::{json, Value};
    // The refund moves b into a three-way sum tie. Only b and c also
    // have the same number of charges. The remaining lower sums stay out.
    let a = br#"{"p":"p","t":"a","u":10}
{"p":"p","t":"b","u":7}
{"p":"p","t":"c","u":4}
{"p":"q","t":"d","u":11}"#;
    let b = br#"{"p":"p","t":"c","u":6}
{"p":"p","t":"b","u":5}
{"p":"p","t":"b","u":-2}
{"p":"p","t":"e","u":-1}
{"p":"p","t":"f","u":9}"#;
    let run = |order: &str, k: usize, min: i64| -> Result<Value> {
        let src = format!("jsonl.group_by([.p,.t], .u, {order}, with_ties({k}), count_if(.u >= 1))\njsonl.at_least(.sum, {min})");
        let p = Program::compile(&src)?;
        let parts = [a.as_slice(), b.as_slice()];
        let forward = p.run_parts(parts.map(InputPart::new), JsonIntegers::Numbers)?;
        let reverse = p.run_parts(
            parts.into_iter().rev().map(InputPart::new),
            JsonIntegers::Numbers,
        )?;
        assert_eq!(forward, reverse);
        let result: Value = serde_json::from_slice(&forward)?;
        assert_eq!(result["limit"], json!({"with_ties":k}));
        assert_eq!(result["matched"], 9);
        Ok(result)
    };
    let d = json!({"key":["q","d"],"count":1,"sum":11});
    let a = json!({"key":["p","a"],"count":1,"sum":10});
    let b = json!({"key":["p","b"],"count":2,"sum":10});
    let c = json!({"key":["p","c"],"count":2,"sum":10});
    let result = run(".sum", 2, 0)?;
    assert_eq!(result["groups"], 5);
    assert_eq!(result["top"], json!([d, a, b, c]));
    assert_eq!(run("[.sum,.count]", 2, 0)?["top"], json!([d, b, c]));
    assert_eq!(run("[.count,.sum]", 1, 0)?["top"], json!([b, c]));
    assert_eq!(
        run("separate", 1, 0)?["top"],
        json!({"count":[b,c],"sum":[d]})
    );
    assert_eq!(
        run("separate", 2, 0)?["top"],
        json!({"count":[b,c],"sum":[d,a,b,c]})
    );
    assert_eq!(run(".sum", 20, 10)?["top"], json!([d, a, b, c]));
    assert_eq!(run(".count", 1, 12)?["top"], json!([]));
    assert_eq!(run("separate", 1, 12)?["top"], json!({"count":[],"sum":[]}));
    Ok(())
}

#[test]
fn require_groups_before_the_cutoff() -> Result<()> {
    use serde_json::{json, Value};
    let src = "jsonl.at_least(.units,1)\njsonl.sum_by(.tool,.units,$slots)\njsonl.require_range(.groups,$least,$slots)";
    let t = Template::compile(src)?;
    for bad in [["least=4", "slots=3"], ["least=-1", "slots=2"]] {
        assert!(t.bind(&bad).is_err());
    }
    let rule = t.bind(&["least=1", "slots=3"])?;
    let data = include_bytes!("../examples/usage.jsonl").as_slice();
    let split = data
        .split_inclusive(|&c| c == b'\n')
        .take(7)
        .map(<[u8]>::len)
        .sum::<usize>();
    let (first, last) = data.split_at(split);
    let report: Value = serde_json::from_slice(&rule.run(first)?)?;
    assert_eq!(report["groups"], 3);
    assert_eq!(report["require_groups"], json!({"min":1,"max":3}));
    assert_eq!(
        rule.report_spec().unwrap().require_groups,
        Some(IntegerBounds { min: 1, max: 3 })
    );
    for err in [
        rule.run(data).unwrap_err(),
        rule.counts(data).unwrap_err(),
        rule.matched(data).unwrap_err(),
        rule.run_parts([last, first].map(InputPart::new), JsonIntegers::Numbers)
            .unwrap_err(),
    ] {
        assert!(format!("{err:#}").contains("4 qualifying groups"));
    }
    let small = t.bind(&["least=0", "slots=4"])?;
    assert_eq!(small.counts(data)?.groups, 4);
    assert_eq!(rule.counts(first)?.groups, 3);
    let one = b"{\"tool\":\"x\",\"units\":0}";
    assert_eq!(small.counts(one.as_slice())?.groups, 0);
    assert!(rule.run(one.as_slice()).is_err());
    // Bound the candidate population independently of the visible list.
    let top = Program::compile(
        "jsonl.max_by(.tool,.units,1)\njsonl.above(.max,2)\njsonl.require_range(.groups,3,3)",
    )?;
    let result: Value = serde_json::from_slice(&top.run(data)?)?;
    assert_eq!(result["groups"], 3);
    assert_eq!(result["top"], json!([{"key":"lint","max":9}]));
    Ok(())
}

#[test]
fn group_count_range_contracts() -> Result<()> {
    let src = "jsonl.count_by(.k,with_ties(1))";
    let data = b"{\"k\":\"a\"}\n{\"k\":\"b\"}".as_slice();
    for tail in [
        ".groups,-1,0",
        ".groups,1,2049",
        ".groups,5,4",
        ".groups,1,.cap",
        ".groups,.min,1",
        ".groups,0,1,\"complete\"",
    ] {
        assert!(
            Template::compile(&format!("{src}\njsonl.require_range({tail})")).is_err(),
            "{tail}"
        );
    }
    let guard = "jsonl.require_range(.groups,1,2)";
    for tail in [guard, "jsonl.at_least(.count,2)"] {
        assert!(Program::compile(&format!("{src}\n{guard}\n{tail}")).is_err());
    }
    assert!(
        Program::compile("jsonl.count_value(.k,\"a\")\njsonl.require_range(.groups,2,2)").is_err()
    );
    let bound = Template::compile(&format!(
        "{src}\njsonl.require_range(.groups,2,$cap)\njsonl.require_range(top(.count),2,2)"
    ))?;
    assert!(bound.bind(&["cap=2049"]).is_err());
    assert!(bound.bind(&["cap=1"]).is_err());
    assert_eq!(bound.bind(&["cap=2"])?.counts(data)?.groups, 2);
    // Before grouping, .groups is still an ordinary input column.
    let raw = Program::compile("jsonl.require_range(.groups,3000,3000)\njsonl.count_by(.k,1)")?;
    assert!(raw.report_spec().unwrap().require_groups.is_none());
    assert_eq!(
        raw.counts(br#"{"k":"x","groups":3000}"#.as_slice())?.groups,
        1
    );
    Ok(())
}

#[test]
fn approved_group_keys_before_cutoff() -> Result<()> {
    use serde_json::{json, Value};
    let unguarded = "jsonl.at_least(.units,1)\njsonl.sum_by(.tool,.units,2)\njsonl.at_least(.sum,4)\njsonl.require_range(.groups,3,3)";
    let src = format!("{unguarded}\njsonl.require_group_keys($expected:text)");
    let plan = Template::compile(&src)?;
    let approved =
        InputSha256::of(b"{\"tool\":\"build\"}\n{\"tool\":\"lint\"}\n{\"tool\":\"test\"}\n");
    let alternate = InputSha256::of(
        b"{\"tool\":\"build\"}\n{\"tool\":\"format, lint\"}\n{\"tool\":\"lint\"}\n",
    );
    let data = include_str!("../examples/usage.jsonl");
    let swapped = data.replace(r#""units":2,"#, r#""units":5,"#).replace(
        r#""units":5,"duration_ms":40"#,
        r#""units":2,"duration_ms":40"#,
    );
    let base = Program::compile(unguarded)?;
    assert_eq!(base.run(data.as_bytes())?, base.run(swapped.as_bytes())?);
    assert!(base.report_spec().unwrap().group_keys_sha256.is_none());
    let rule = plan.bind(&[&format!("expected={approved}")])?;
    assert_eq!(
        rule.report_spec().unwrap().group_keys_sha256,
        Some(&approved)
    );
    let result: Value = serde_json::from_slice(&rule.run(data.as_bytes())?)?;
    assert_eq!(result["group_keys_sha256"], json!(approved));
    assert_eq!(result["groups"], 3);
    assert_eq!(
        result["top"],
        json!([{"key":"build","sum":10},{"key":"lint","sum":9}])
    );
    for error in [
        rule.run(swapped.as_bytes()).unwrap_err(),
        rule.counts(swapped.as_bytes()).unwrap_err(),
        rule.matched(swapped.as_bytes()).unwrap_err(),
    ] {
        assert!(format!("{error:#}").contains("qualifying group keys"));
    }
    let other = plan.bind(&[&format!("expected={alternate}")])?;
    assert_eq!(other.counts(swapped.as_bytes())?.groups, 3);
    assert!(other.run(data.as_bytes()).is_err());
    // A group may span files. Only its finished total determines membership.
    let (first, rest) = data.split_once('\n').unwrap();
    let merged = rule.run_parts(
        [rest.as_bytes(), first.as_bytes()].map(InputPart::new),
        JsonIntegers::Numbers,
    )?;
    assert_eq!(
        serde_json::from_slice::<Value>(&merged)?["top"],
        result["top"]
    );
    let mut changed = swapped.splitn(2, '\n');
    assert!(rule
        .run_parts(
            changed.by_ref().map(|s| InputPart::new(s.as_bytes())),
            JsonIntegers::Numbers
        )
        .is_err());
    assert!(plan.bind(&["expected=bad"]).is_err());
    for invalid in [
        "jsonl.require_group_keys($keys)\njsonl.count_by(.k,1)",
        "jsonl.count_by(.k,1)\njsonl.require_group_keys()",
        "jsonl.count_by(.k,1)\njsonl.require_group_keys(.k)",
        "jsonl.count_by(.k,1)\njsonl.require_group_keys($keys:int)",
        "jsonl.count_by(.k,1)\njsonl.require_group_keys($keys)\njsonl.require_group_keys($keys)",
        "jsonl.count_by(.k,1)\njsonl.require_group_keys($keys)\njsonl.above(.count,1)",
    ] {
        assert!(Template::compile(invalid).is_err(), "{invalid}");
    }
    Ok(())
}

#[test]
fn group_inventory_uses_typed_names() -> Result<()> {
    let data = br#"{"z":"9","account":9007199254740993,"v":3}
{"z":"a,b","account":-2,"v":4}
{"z":"9","account":9007199254740993,"v":1}"#;
    let expected = InputSha256::of(
        b"{\"account\":-2,\"z\":\"a,b\"}\n{\"account\":9007199254740993,\"z\":\"9\"}\n",
    );
    for key in ["[.z,.account:int]", "[.account:int,.z]"] {
        let src = format!("r = jsonl.read(run)\ng = jsonl.group_by(r,{key},.v,separate,1)\nh = jsonl.require_group_keys(g,\"{expected}\")\nreturn report(run,h)");
        let rule = Program::compile(&src)?;
        assert_eq!(rule.counts(data.as_slice())?.groups, 2);
        let quoted = String::from_utf8(rule.run(data.as_slice())?)?;
        assert!(quoted.contains("\"9007199254740993\""));
        let renamed = Program::compile(&src.replace(".z,", ".label,").replace(".z]", ".label]"))?;
        let input = std::str::from_utf8(data)?.replace("\"z\"", "\"label\"");
        assert!(renamed.run(input.as_bytes()).is_err());
    }
    let empty = InputSha256::of(b"");
    let rule = Program::compile(&format!(
        "jsonl.count_by(.z,1)\njsonl.above(.count,3)\njsonl.require_group_keys(\"{empty}\")"
    ))?;
    assert_eq!(rule.counts(data.as_slice())?.groups, 0);
    // An input inventory checks raw keys, even those omitted by the filter.
    let raw = b"{\"z\":\"c\"}\n{\"z\":\"a\"}\n";
    let inputs = InputSha256::of(b"{\"z\":\"a\"}\n{\"z\":\"c\"}\n");
    let one = InputSha256::of(b"{\"z\":\"a\"}\n");
    let template = Template::compile("jsonl.require_unique(.z:text,inventory($raw))\njsonl.equals(.z,\"a\")\njsonl.count_by(.z,1)\njsonl.require_group_keys($eligible)")?;
    let bind =
        |all, eligible| template.bind(&[&format!("raw={all}"), &format!("eligible={eligible}")]);
    let original = bind(&inputs, &one)?;
    assert_eq!(original.counts(raw.as_slice())?.groups, 1);
    assert!(bind(&inputs, &inputs)?.run(raw.as_slice()).is_err());
    assert!(bind(&one, &one)?.run(raw.as_slice()).is_err());
    assert!(template
        .bind(&["raw=short", &format!("eligible={one}")])
        .is_err());
    assert_eq!(original.counts(raw.as_slice())?.groups, 1);
    Ok(())
}

#[test]
fn complete_rankings_keep_the_last_qualifying_group() -> Result<()> {
    let sender = Program::compile("jsonl.select(.tool: text, .units: int)")?;
    let script = "jsonl.group_by(.tool, .units, .sum, all, count_if(.units >= 1))\njsonl.at_least(.sum, $floor)";
    let template = Template::compile_after(script, &sender, JsonIntegers::Numbers)?;
    let rule = template.bind(&["floor=9"])?;
    assert_eq!(rule.report_spec().unwrap().limit, GroupLimit::All);
    let ranked = Template::compile(&script.replace(", all,", ", $k,"))?;
    // A caller allowed to bind a number cannot change the list policy.
    assert!(ranked.bind(&["floor=9", "k=all"]).is_err());
    let prefix = ranked.bind(&["floor=9", "k=20"])?;
    assert_eq!(prefix.report_spec().unwrap().limit, GroupLimit::Top(20));
    let data = (0..21)
        .rev()
        .map(|i| format!("{{\"tool\":\"t{i:02}\",\"units\":9}}\n"))
        .collect::<String>()
        + "{\"tool\":\"build\",\"units\":10}\n{\"tool\":\"build\",\"units\":-2}\n";
    let report = |p: &Program| -> Result<serde_json::Value> {
        Ok(serde_json::from_slice(&p.run(data.as_bytes())?)?)
    };
    let all = report(&rule)?;
    let first = report(&prefix)?;
    let top = all["top"].as_array().unwrap();
    assert_eq!(all["limit"], "all");
    assert!(first.get("limit").is_none());
    assert_eq!(all["matched"], 23);
    assert_eq!(all["groups"], 21);
    assert_eq!(top.len(), 21);
    assert_eq!(&top[..20], first["top"].as_array().unwrap().as_slice());
    assert_eq!(top[20], serde_json::json!({"key":"t20","count":1,"sum":9}));
    let none = report(&template.bind(&["floor=10"])?)?;
    assert_eq!(none["top"], serde_json::json!([]));
    assert!(Program::compile(r#"jsonl.sum_by(.tool, .units, "all")"#).is_err());
    assert!(Program::compile("jsonl.count_value(.tool, all)").is_err());
    let named = Program::compile(r#"jsonl.count_value(.tool, "all")"#)?;
    assert_eq!(named.report_spec().unwrap().limit, GroupLimit::Top(1));
    Ok(())
}

#[test]
fn complete_lists_respect_the_encoded_byte_budget() -> Result<()> {
    let rule = "jsonl.sum_by(.k, .v, all)";
    let program = Program::compile(rule)?;
    // Both versions have a four-digit input size. Each extra ASCII byte
    // appears exactly once in the summary. The CLI newline is separate.
    let input = |extra: usize| {
        (0..64)
            .map(|i| {
                let suffix = "x".repeat(extra / 64 + usize::from(i < extra % 64));
                format!("{{\"k\":\"{i:02}{suffix}\",\"v\":9007199254740993}}\n")
            })
            .collect::<String>()
    };
    let space = MAX_SUMMARY + 1 - program.run(input(0).as_bytes())?.len();
    let template = ReportTemplate::compile(rule)?;
    let list = PartList::from_json(r#"[{"input":"a.jsonl"},{"input":"b.jsonl"}]"#, None)?;
    for (format, extra) in [
        (JsonIntegers::Numbers, space),
        (JsonIntegers::QuoteWide, space - 2 * 64),
    ] {
        let (pinned, _, _) = template.bind(&[], format)?;
        let data = input(extra);
        let output = program.run_with_integers(data.as_bytes(), format)?;
        assert_eq!(output.len(), MAX_SUMMARY + 1);
        assert_eq!(pinned.run(data.as_bytes())?, output);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output)?["groups"],
            64
        );
        // One full-size report must not spend the next report's budget.
        // Repeating it also tests the saved byte offsets after reallocation.
        let same = serde_json::json!([{"id":"a","jsonl":data},{"id":"b","jsonl":data}]);
        let raw = std::str::from_utf8(output.strip_suffix(b"\n").unwrap())?;
        let items =
            format!("[{{\"id\":\"a\",\"summary\":{raw}}},{{\"id\":\"b\",\"summary\":{raw}}}]");
        let both = |mut jobs: serde_json::Value| {
            let fixed = pinned.run_inputs(jobs.to_string().as_bytes(), None, format);
            for job in jobs.as_array_mut().unwrap() {
                job["script"] = rule.into();
            }
            let separate = run_scripts(jobs.to_string().as_bytes(), None, format);
            (fixed, separate)
        };
        let (fixed, separate) = both(same.clone());
        assert_eq!(
            fixed?,
            format!("{{\"input_scans\":1,\"items\":{items}}}\n").as_bytes()
        );
        assert_eq!(
            separate?,
            format!("{{\"scripts_compiled\":1,\"input_scans\":2,\"items\":{items}}}\n").as_bytes()
        );
        let mut oversized = same;
        oversized[1]["jsonl"] = input(extra + 1).into();
        let (fixed, separate) = both(oversized);
        for result in [fixed, separate] {
            assert!(format!("{:#}", result.unwrap_err()).contains("summary over 8 KiB"));
        }

        let counts = pinned.counts(data.as_bytes())?;
        assert_eq!(counts.groups, 64);
        for (data, fits) in [(data, true), (input(extra + 1), false)] {
            let (a, b) = data.as_bytes().split_at(data.find('\n').unwrap() + 1);
            let open = |name: &str| Ok(if name == "a.jsonl" { a } else { b });
            let parts = pinned.counts_part_list(&list, open);
            let report = pinned.run_part_list(&list, open, format);
            if fits {
                assert_eq!(parts?, counts);
                assert_eq!(report?, output);
            } else {
                assert!(parts.is_err() && report.is_err());
            }
        }
        let over = input(extra + 1);
        let error = pinned.run(over.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("summary over 8 KiB"));
        assert!(pinned.counts(over.as_bytes()).is_err());
    }
    assert!(program.counts(input(space + 1).as_bytes()).is_err());
    let data = input(space - 2 * 64 + 1);
    assert_eq!(program.counts(data.as_bytes())?.groups, 64);
    let (pinned, _, _) = template.bind(&[], JsonIntegers::QuoteWide)?;
    assert!(pinned.matched(data.as_bytes()).is_err());
    assert!(pinned
        .counts_verified(data.as_bytes(), &InputSha256::of(data.as_bytes()))
        .is_err());
    assert!(pinned
        .counts_parts([InputPart::new(data.as_bytes())])
        .is_err());
    Ok(())
}

#[test]
fn matched_is_the_validated_report_count() -> Result<()> {
    let files = include_bytes!("../examples/files.jsonl");
    let query =
        Program::compile("jsonl.at_least(.bytes, 2048)\njsonl.count_value(.extension, \"js\")")?;
    assert_eq!(query.matched(files.as_slice())?, 2);
    let one = Program::compile("jsonl.count_by(.extension, 1)")?;
    assert_eq!(one.matched(files.as_slice())?, 6);
    assert_eq!(
        one.counts(files.as_slice())?,
        ReportCounts {
            matched: 6,
            groups: 4
        }
    );
    let sum = Program::compile("jsonl.sum_by(.k, .v, 1)")?;
    let balanced = b"{\"k\":\"x\",\"v\":2}\n{\"k\":\"x\",\"v\":-2}\n";
    assert_eq!(sum.matched(balanced.as_slice())?, 2);
    let overflow = b"{\"k\":\"x\",\"v\":9223372036854775807}\n{\"k\":\"x\",\"v\":1}\n";
    let incomplete = b"{\"k\":\"x\",\"v\":2}\n{\"k\":\"x\"}\n";
    for data in [overflow.as_slice(), incomplete.as_slice(), b""] {
        let err = sum.matched(data).unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            format!("{:#}", sum.run(data).unwrap_err())
        );
    }
    let selection = Program::compile(include_str!("../examples/paths.mica"))?;
    let mut input = files.as_slice();
    assert!(selection
        .matched(&mut input)
        .unwrap_err()
        .to_string()
        .contains("jsonl.select"));
    assert_eq!(input, files.as_slice());
    Ok(())
}

#[test]
fn charge_and_duration_must_match_on_one_row() -> Result<()> {
    let usage = include_str!("../examples/usage.jsonl");
    let rule = Program::compile(include_str!("../examples/paid-check.mica"))?;
    assert_eq!(rule.matched(usage.as_bytes())?, 0);
    let row = r#"{"stage":"check","tool":"test","duration_ms":50,"units":1}"#;
    let paid = format!("{usage}{row}\n");
    assert_eq!(rule.matched(paid.as_bytes())?, 1);
    let report: serde_json::Value = serde_json::from_slice(&rule.run(paid.as_bytes())?)?;
    assert_eq!(report["matched"], 1);
    // Even a non-check row following a hit must validate every field.
    for tail in [
        r#"{"stage":"other","tool":"test","duration_ms":3}"#,
        r#"{"stage":"other","tool":"test","duration_ms":3,"units":null}"#,
        r#"{"stage":"other","tool":"test","duration_ms":3,"units":1,"un\u0069ts":1}"#,
    ] {
        let bad = format!("{paid}{tail}");
        let err = rule.matched(bad.as_bytes()).unwrap_err();
        assert!(err.to_string().contains("row 10"));
        assert_eq!(
            format!("{err:#}"),
            format!("{:#}", rule.run(bad.as_bytes()).unwrap_err())
        );
    }
    assert_eq!(rule.matched(usage.as_bytes())?, 0);
    Ok(())
}

#[test]
fn trace_billed_calls_in_one_stage() -> Result<()> {
    let usage = include_bytes!("../examples/usage.jsonl");
    let filters = r#"jsonl.equals(.tool, "test")
jsonl.equals(.stage, "check")
jsonl.at_least(.units, 1)
jsonl.at_least(.duration_ms, 40)"#;
    let trace = Program::compile(&format!(
        "{filters}\njsonl.select(.tool: text, .duration_ms: int)"
    ))?;
    assert_eq!(
        trace.run(usage.as_slice())?,
        b"{\"tool\":\"test\",\"duration_ms\":40}\n"
    );
    let bill = Program::compile(&format!("{filters}\njsonl.sum_by(.tool, .units, 1)"))?;
    let report: serde_json::Value = serde_json::from_slice(&bill.run(usage.as_slice())?)?;
    assert_eq!(report["top"], serde_json::json!([{"key":"test","sum":5}]));
    let bad = br#"{"stage":"other","duration_ms":1,"units":0}"#;
    assert!(bill.run(bad.as_slice()).is_err());
    assert!(trace.run(bad.as_slice()).is_err());
    Ok(())
}

#[test]
fn a_later_pass_changes_the_decision() -> Result<()> {
    let program = Program::compile(
        "rows = ci.read(run)\nopen = ci.failure_streaks(rows, 1)\nreturn report(run, open)",
    )?;
    let mut data = include_bytes!("../examples/auth-passed.jsonl").to_vec();
    // A skip leaves the two cart failures open. Recheck the complete log.
    assert_eq!(program.matched(data.as_slice())?, 2);
    data.extend_from_slice(b"{\"signature\":\"cart\",\"status\":\"passed\",\"duration_ms\":1}\n");
    assert_eq!(program.matched(data.as_slice())?, 0);
    assert_eq!(
        Program::compile(include_str!("../examples/summary.mica"))?.matched(data.as_slice())?,
        4
    );
    Ok(())
}

#[test]
fn short_review_waits_for_the_checked_report() -> Result<()> {
    let base = "jsonl.equals(.stage,\"check\")\njsonl.sum_by(.tool,.units,1)\njsonl.above(.sum,3)";
    let src = format!("{base}\nawait llm.analyze(\n# review the grouped summary\n)");
    let full = r#"r = jsonl.read(run)
only = jsonl.equals(r,.stage,"check")
g = jsonl.sum_by(only,.tool,.units,1)
u = jsonl.above(g,.sum,3)
a = await llm.analyze(u)
return report(run,u,a,"quote_wide")"#;
    let p = plan::compile(&src)?;
    assert!(p.wait);
    assert_eq!(p.output_integers, JsonIntegers::QuoteWide);
    assert_eq!(p, plan::compile(full)?);
    assert!(!plan::compile(base)?.wait);
    assert!(Program::compile(&src).is_err());
    assert!(Template::compile(&src).is_err());
    // The same plan is still a different source for program and request
    // approvals. A synchronous run or another spelling needs its own pin.
    let (a, pin) = RequestPlan::compile_with_digest(&src, &[], JsonIntegers::Numbers)?;
    let digest = InputSha256::of(b"data");
    let id = a.for_input("test", "usage.jsonl", &digest, None)?;
    for other in [base, full] {
        let (b, key) = RequestPlan::compile_with_digest(other, &[], JsonIntegers::Numbers)?;
        assert_ne!(pin, key);
        assert_ne!(id, b.for_input("test", "usage.jsonl", &digest, None)?);
    }
    Ok(())
}

#[test]
fn short_review_rejects_live_rows_and_extra_steps() {
    let g = "jsonl.count_by(.k,1)";
    let review = "await llm.analyze()";
    for bad in [
        format!("jsonl.equals(.k,\"x\")\n{review}"),
        format!("jsonl.select(.k:text)\n{review}"),
        format!("{g}\njsonl.report(\"quote_wide\")\n{review}"),
        format!("{g}\n{review}\njsonl.above(.count,1)"),
        format!("{g}\n{review}\n{review}"),
        format!("{g}\n{review}\nreturn report(run,g)"),
        format!("{g}\nawait llm.analyze(.k)"),
        format!("{g}\nawait llm.analyze(,)"),
        format!("{g}\nanswer = {review}"),
        format!(
            "r = jsonl.read(run)\ng = jsonl.count_by(r,.k,1)\na = {review}\nreturn report(run,g,a)"
        ),
        format!("jsonl.require_row()\n{g}"),
        format!("{g}\njsonl.report()"),
    ] {
        assert!(plan::compile(&bad).is_err(), "{bad}");
    }
}

#[test]
fn reports_and_waits() {
    assert!(Program::compile(plan::DEFAULT).is_err());
    assert!(Program::compile("jsonl.count_by(.key, 0)").is_err());
    let script = include_str!("../examples/size-short.mica");
    let program = Program::compile(script).unwrap();
    for (input, key) in [
        (include_bytes!("../examples/files.jsonl").as_slice(), "map"),
        (
            include_bytes!("../examples/files-grown.jsonl").as_slice(),
            "js",
        ),
    ] {
        let raw = program.run(input).unwrap();
        assert!(raw.ends_with(b"\n"));
        let summary: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(summary["top"][0]["key"], key);
    }
}
