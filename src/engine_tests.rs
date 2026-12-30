use super::*;

#[test]
fn check_exact_arguments_before_binding() -> Result<()> {
    let text = "运行@A=B\n";
    let key = format!("tool@{}={text}", InputSha256::of(text.as_bytes()));
    let number = "9007199254740993";
    let sha = InputSha256::of(number.as_bytes())
        .to_string()
        .to_uppercase();
    let build = format!("id@{sha}={number}");
    let source = "jsonl.equals(.id,$id: int)\njsonl.equals(.tool,$tool)\njsonl.select(.id:int)";
    let template = Template::compile(source)?;
    let records = format!(r#"{{"id":{number},"tool":"运行@A=B\n"}}"#);
    let good = template.bind(&[&build, &key])?;
    let tool = format!("tool={text}");
    let id = format!("id={number}");
    let original = [tool.as_str(), id.as_str()];
    let mode = JsonIntegers::QuoteWide;
    let (_, first) = Program::compile_with_digest(source, &original, mode)?;
    let (approved, checked) = Program::compile_with_digest(source, &[&build, &key], mode)?;
    assert_eq!(checked, first);
    assert_eq!(
        approved.run(records.as_bytes())?,
        b"{\"id\":\"9007199254740993\"}\n"
    );
    for invalid in [
        format!("id@{sha}=9007199254740992"),
        format!("id@{sha}=0{number}"),
        format!("id@{sha}={number} "),
        format!("id@{sha}=bad"),
    ] {
        let err = template.bind(&[&invalid, &key]).err().unwrap();
        assert_eq!(err.to_string(), "argument $id SHA-256 mismatch");
    }
    for invalid in [
        "id@=7".to_owned(),
        format!("id@{sha}@{sha}=7"),
        format!("id@{sha}0=7"),
        format!("id@{}=7", &sha[1..]),
        format!("id@X{}=7", &sha[1..]),
        format!("@{sha}={number}"),
        format!("id@{}=bad", InputSha256::of(b"bad")),
    ] {
        assert!(template.bind(&[&key, &invalid]).is_err());
    }
    assert!(template.bind(&[&key, &build, original[1]]).is_err());
    assert!(template.bind(&[&build, key.trim_end()]).is_err());
    assert_eq!(
        good.run(records.as_bytes())?,
        template.bind(&original)?.run(records.as_bytes())?
    );
    let empty = format!("text@{}=", InputSha256::of(b""));
    let value = "a".repeat(plan::LIMIT - "x@=".len() - 64);
    let limit = format!("x@{}={value}", InputSha256::of(value.as_bytes()));
    assert_eq!(limit.len(), plan::LIMIT);
    plan::arguments(&[&limit])?;
    assert!(plan::arguments(&[&limit, &empty]).is_err());
    assert_eq!(plan::arguments(&[empty])?["text"].text(), "");
    Ok(())
}

#[test]
fn program_digest_keeps_exact_wide_bounds() -> Result<()> {
    use JsonIntegers::{Numbers, QuoteWide};

    // Pins from the original compact JSON writer, including a source longer
    // than the digest writer's buffer. Quoting affects delivery, not the bounds.
    let rule = "jsonl.require_range(.n,-9007199254740993,9007199254740993)\njsonl.sum_by(.k,.n,2)";
    let quoted = format!("{rule}\njsonl.report(\"quote_wide\")");
    let padded = format!("{}{quoted}", " ".repeat(640));
    for (source, pin) in [
        (
            rule,
            "674735f6fb071ffee5e479de58a0e8ca6476277ac8f58ebee45cf9ad0e6e94a2",
        ),
        (
            quoted.as_str(),
            "0b3d40fc9c498187526f735161dc1ae36acf1ecb326b370c72098077e5cfe553",
        ),
        (
            padded.as_str(),
            "10c63b1d82a2631c6853d3c6565e4fbbd9383abf4405ae898624d8259b877d6b",
        ),
    ] {
        let (program, digest) = Program::compile_with_digest(source, &[], Numbers)?;
        assert_eq!(digest, pin);
        let plan = &program.local;
        assert_eq!(Numbers.encode(plan)?, serde_json::to_string(plan)?);
        let wire: serde_json::Value = serde_json::from_str(&QuoteWide.encode(plan)?)?;
        assert_eq!(wire["require_ranges"][0]["min"], "-9007199254740993");
        assert_eq!(wire["require_ranges"][0]["max"], "9007199254740993");
    }
    // Compare with direct serialization before applying either output
    // mode. The CLI must sort the same keys without rounding a bound.
    for source in [
        rule,
        quoted.as_str(),
        "jsonl.require_range(.n,-9223372036854775808,9223372036854775807)\njsonl.select(.n:int)",
        r#"jsonl.equals(.team,"甲\"组")
jsonl.group_by(.k,.n,.count,all,count_if(.n > .budget))"#,
    ] {
        let local = Program::compile(source)?.local;
        let expected = serde_json::to_value(&local)?;
        let ordered = plan::ordered_plan(&local)?;
        assert_eq!(ordered, expected);
        for mode in [Numbers, QuoteWide] {
            // A batch may quote wide bounds before sorting the keys.
            // Compare every byte to formatting the sorted numeric plan.
            let display = plan::display_plan(&local, mode)?;
            assert_eq!(serde_json::to_string(&display)?, mode.encode(&expected)?);
        }
    }
    Ok(())
}
