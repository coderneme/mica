use super::*;
use std::os::unix::ffi::OsStringExt;

#[test]
fn script_session_switches_match_clap() {
    let flags = [
        "--allow-select",
        "--summary-text",
        "--rankings",
        "--receipts",
    ];
    let argv = |options: &[&str]| {
        ["mica", "run", "--scripts", "--session"]
            .iter()
            .chain(options)
            .map(OsString::from)
            .collect::<Vec<_>>()
    };
    for mask in 0..1 << flags.len() {
        let mut options = Vec::new();
        for (i, flag) in flags.iter().enumerate() {
            if mask & (1 << i) != 0 {
                options.push(*flag);
            }
        }
        for wide in [false, true] {
            let mut args = argv(&options);
            if wide {
                args.insert(1, "--quote-wide-ints".into());
            }
            let expected = Cli::try_parse_from(&args).ok();
            assert_eq!(Cli::plain(&args), expected, "{args:?}");
            options.reverse();
        }
    }
    for flag in flags {
        let args = argv(&[flag, flag]);
        assert!(Cli::plain(&args).is_none());
        assert!(Cli::try_parse_from(&args).is_err());
    }
    for flag in ["--top-only", "--inputs", "--session", "--help", "--extra"] {
        assert!(Cli::plain(&argv(&[flag])).is_none());
    }
    for format in ["--allow-select", "--summary-text", "--rankings"] {
        for mode in ["--inputs", "--top-only"] {
            assert!(Cli::try_parse_from(["mica", "run", "file", mode, format]).is_err());
        }
    }
}

#[test]
fn plain_invocations_match_clap() {
    use clap::{CommandFactory, FromArgMatches};

    // Reuse only the command definition. Each case still gets fresh
    // matches, and the serial run uses the normal one-shot parser.
    let serial = std::env::var_os("MICA_TEST_SERIAL").as_deref() == Some(OsStr::new("1"));
    let mut command = Cli::command();
    let mut parse = |argv: &[OsString]| {
        if serial {
            return Cli::try_parse_from(argv);
        }
        let mut matches = command.try_get_matches_from_mut(argv)?;
        Cli::from_arg_matches_mut(&mut matches)
    };

    let path = OsString::from_vec(vec![b'x', 0xff]);
    let digest = "AB".repeat(32);
    let batch = |tail: &[&str]| {
        ["mica", "run", "--scripts", "--input-sha256"]
            .iter()
            .chain(tail)
            .map(OsString::from)
            .collect::<Vec<_>>()
    };
    for mut argv in [batch(&[&digest]), batch(&[&digest, "--receipts"])] {
        assert_eq!(Cli::plain(&argv).unwrap(), parse(&argv).unwrap());
        argv.push("--quote-wide-ints".into());
        assert_eq!(Cli::plain(&argv).unwrap(), parse(&argv).unwrap());
    }
    for argv in [
        batch(&[]),
        batch(&["abc"]),
        batch(&[&digest, "--session"]),
        batch(&[&digest, "--summary-text"]),
        batch(&[&digest, "--allow-select"]),
        batch(&[&digest, "--rankings"]),
        batch(&[&digest, "--receipts", "--receipts"]),
        batch(&[&digest, "--input-sha256", &digest]),
    ] {
        assert!(Cli::plain(&argv).is_none());
        assert!(parse(&argv).is_err());
    }
    // The exercise checker pins both the fixed rule and its input
    // array. Sessions approve each frame separately, never the stream.
    let run = |tail: &[&str]| {
        ["mica", "--home", "work", "--quote-wide-ints", "run"]
            .iter()
            .chain(tail)
            .map(OsString::from)
            .collect::<Vec<_>>()
    };
    for args in [
        run(&["file", "--program-sha256", &digest]),
        run(&[
            "--program-sha256",
            &digest,
            "--top-only",
            "--arg",
            "min=2",
            "-e",
            "source",
            "--input-sha256",
            &digest,
        ]),
        run(&[
            "--arg",
            "lo=1",
            "--parts",
            "list",
            "-e",
            "query",
            "--input-sha256",
            &digest,
            "--top-only",
            "--arg",
            "hi=2",
        ]),
        run(&["--manifest", "jobs", "--program-sha256", &digest, "file"]),
        run(&[
            "--inputs",
            "--input-sha256",
            &digest,
            "-e",
            "query",
            "--program-sha256",
            &digest,
            "--receipts",
        ]),
        run(&["--rankings", "--session", "--scripts", "--receipts"]),
        run(&["file", "--input-sha256", &digest]),
        run(&[
            "file",
            "--inputs",
            "--program-sha256",
            &digest,
            "--input-sha256",
            &digest,
            "--receipts",
        ]),
        run(&["--inputs", "-e", "code", "--input-sha256", &digest]),
        run(&[
            "--session",
            "--code",
            "code",
            "--program-sha256",
            &digest,
            "--receipts",
        ]),
        run(&[
            "file",
            "--program-sha256",
            &digest,
            "--session",
            "--rankings",
        ]),
        run(&["--session", "--scripts", "--allow-select", "--summary-text"]),
    ] {
        assert_eq!(Cli::plain(&args).unwrap(), parse(&args).unwrap());
    }
    for args in [
        run(&[
            "file",
            "--program-sha256",
            &digest,
            "--program-sha256",
            &digest,
        ]),
        run(&["file", "--input-sha256", &digest, "--input-sha256", &digest]),
        run(&["--scripts", "--program-sha256", &digest]),
        run(&["--session", "file", "--input-sha256", &digest]),
        run(&["--session", "file", "--session"]),
        run(&["file", "--inputs", "--session"]),
        run(&["--inputs", "file", "--top-only"]),
        run(&["--inputs", "file", "--receipts"]),
        run(&["--inputs", "--scripts"]),
        run(&["--top-only", "--session", "file"]),
        run(&["--parts", "a", "file", "--parts", "b"]),
        run(&["--manifest", "a", "file", "--manifest", "b"]),
        run(&["--parts", "a", "--manifest", "b", "file"]),
        run(&["--manifest", "a", "--input-sha256", &digest, "file"]),
        run(&["--manifest", "a", "--top-only", "file"]),
        run(&["--parts", "a", "--session", "file"]),
        run(&["--parts", "a", "--inputs", "file"]),
        run(&["--parts", "a", "--scripts"]),
        run(&["--manifest", "a", "--scripts"]),
        run(&["--manifest", "a", "--session", "file"]),
        run(&["--parts", "--top-only", "file"]),
        run(&["--arg", "n=2", "--scripts"]),
        run(&["--rankings", "file"]),
        run(&["file", "--summary-text", "--inputs"]),
        run(&["--allow-select", "--session", "--rankings", "file"]),
        run(&["file", "--program-sha256"]),
        run(&["file", "--input-sha256", "xyz"]),
    ] {
        assert!(Cli::plain(&args).is_none(), "{args:?}");
        assert!(parse(&args).is_err(), "{args:?}");
    }
    // A mutually exclusive input must not cancel an explicit requirement.
    for tail in [
        "serve extra",
        "show",
        "show one two",
        "check file --fields a --fields b",
        "check --scripts --fields a",
        "check --scripts --arg x=1",
        "check file --arg --pin",
        "run --scripts --arg x=1",
        "run file --arg x=1 --fields a",
        "run file --arg x=1 --session --inputs",
        "run file --arg x=1 --arg",
        "check --scripts --same-arg n=1",
        "check --scripts --same-plan trusted",
        "check file --same-arg n=1",
        "check file --same-plan first --same-plan second",
        "check file --same-plan --pin",
        "check file --same-plan trusted --same-arg",
        "check file --same-plan trusted --from-same-arg n=1",
        "check file --same-plan trusted --from-same-plan producer",
        "check file --from-select rows --from-same-plan producer",
        "check file --from-select rows --same-plan trusted --from-same-plan a --from-same-plan b",
        "check --scripts --preserve-matches",
        "check --scripts --from-quote-wide-ints",
        "check --scripts --pin --from-requests jobs",
        "check file --pin --from-select first --from-requests jobs",
        "check file --pin --requests jobs --merge-id merged",
        "run --scripts --from-partials producer",
        "run file --inputs --from-partials producer",
        "submit job events.jsonl --from-partials producer",
    ] {
        let args = std::iter::once("mica")
            .chain(tail.split_ascii_whitespace())
            .map(OsString::from)
            .collect::<Vec<_>>();
        assert!(Cli::plain(&args).is_none(), "{tail}");
        assert!(parse(&args).is_err(), "{tail}");
    }
    for tail in [
        "serve",
        "--home home serve --quote-wide-ints",
        "show one",
        "--home home --quote-wide-ints show one",
        "check file --fields .x:int --arg x=-1 --pin",
        "check --pin -e code --arg x=1 --fields .x:int",
        "run --session file --arg x=1 --receipts",
        "run file --arg x=1 --inputs",
    ] {
        let args = std::iter::once("mica")
            .chain(tail.split_ascii_whitespace())
            .map(OsString::from)
            .collect::<Vec<_>>();
        assert_eq!(Cli::plain(&args).unwrap(), parse(&args).unwrap(), "{tail}");
    }
    // Independently supplied bindings must remain attached to their stage.
    // Compare full parsed values, including both choices of integer format.
    let pair = |tail: &[&str]| {
        ["mica", "--home", "home", "check"]
            .iter()
            .chain(tail)
            .map(OsString::from)
            .collect::<Vec<_>>()
    };
    for mut args in [
        pair(&["--from-select", "pick", "--preserve-matches", "-e", "top"]),
        pair(&[
            "--pin",
            "top",
            "--from-select",
            "pick",
            "--from-quote-wide-ints",
            "--fields",
            ".x:int",
            "--arg",
            "lo=2",
            "--from-arg",
            "lo=1",
            "--arg",
            "hi=9007199254740993",
            "--from-arg",
            "hi=12",
        ]),
        pair(&[
            "--from-partials",
            "sum",
            "--from-arg",
            "min=0",
            "--pin",
            "--code",
            "merge",
            "--requests",
            "jobs",
        ]),
        pair(&["source", "--requests", "jobs", "--arg", "x=1", "--pin"]),
        pair(&["--fields", ".x:int", "--arg", "x=1", "-e", "sum"]),
        pair(&[
            "--same-arg",
            "limit=1",
            "file",
            "--same-plan",
            "trusted",
            "--arg",
            "limit=2",
        ]),
        pair(&[
            "--pin",
            "-e",
            "query",
            "--same-plan",
            "trusted",
            "--arg",
            "a=中 文",
            "--same-arg",
            "a=中 文",
            "--arg",
            "b=-1",
            "--same-arg",
            "b=-1",
            "--requests",
            "jobs",
        ]),
        pair(&[
            "--from-partials",
            "parts",
            "--from-same-plan",
            "writer",
            "sum",
            "--same-plan",
            "reader",
        ]),
        pair(&[
            "--pin",
            "--from-select",
            "rows",
            "--from-same-arg",
            "id=1",
            "--arg",
            "id=2",
            "--same-plan",
            "consumer",
            "--from-arg",
            "id=3",
            "--from-same-plan",
            "producer",
            "--same-arg",
            "id=4",
            "--preserve-matches",
            "--from-quote-wide-ints",
            "-e",
            "query",
        ]),
    ] {
        for _ in 0..2 {
            assert_eq!(Cli::plain(&args).unwrap(), parse(&args).unwrap());
            args.push("--quote-wide-ints".into());
        }
    }
    for args in [
        pair(&["--from-select", "pick", "--from-partials", "sum", "top"]),
        pair(&["--from-partials", "sum", "--preserve-matches", "top"]),
        pair(&["--from-partials", "sum", "--from-quote-wide-ints", "top"]),
        pair(&["--from-arg", "x=1", "top"]),
        pair(&["--from-select", "pick", "--from-select", "other", "top"]),
        pair(&[
            "--from-select",
            "pick",
            "--preserve-matches",
            "--preserve-matches",
            "top",
        ]),
        pair(&["--requests", "jobs", "top"]),
        pair(&["--pin", "--requests", "jobs", "--requests", "more", "top"]),
        pair(&["--pin", "--scripts", "--requests", "jobs"]),
        pair(&["--from-select", "--pin", "top"]),
        pair(&["--pin", "top", "--pin"]),
        pair(&["--pin", "--from-partials", "sum", "--arg", "x=1"]),
    ] {
        assert!(Cli::plain(&args).is_none(), "{args:?}");
        assert!(parse(&args).is_err(), "{args:?}");
    }
    // The full checker explains a missing upstream policy. A complete
    // merge with a policy must still take the request and TTL options.
    for argv in [
        pair(&["--from-select", "input", "query", "--same-plan", "trusted"]),
        pair(&[
            "--pin",
            "--from-partials",
            "input",
            "query",
            "--same-plan",
            "trusted",
            "--from-same-plan",
            "sender",
            "--from-requests",
            "jobs",
            "--merge-id",
            "merged",
            "--ttl-seconds",
            "600",
        ]),
    ] {
        assert!(Cli::plain(&argv).is_none());
        assert!(parse(&argv).is_ok());
    }
    // File paths stay as OS strings even between global flags and inline code.
    for mode in ["--parts", "--manifest"] {
        let mut argv = ["mica", "run", mode].map(OsString::from).to_vec();
        argv.push(path.clone());
        argv.extend(["--quote-wide-ints", "-e", "query"].map(OsString::from));
        assert_eq!(Cli::plain(&argv).unwrap(), parse(&argv).unwrap());
    }
    let guarded = ["mica", "show", "one", "--request", "pinned"].map(OsString::from);
    assert!(Cli::plain(&guarded).is_none());
    assert!(parse(&guarded).is_ok());
    for name in ["check", "run"] {
        for prefix in [vec!["mica", name], vec!["mica", "--home", "私有", name]] {
            let args = |tail: &[&str]| {
                prefix
                    .iter()
                    .chain(tail)
                    .map(OsString::from)
                    .collect::<Vec<_>>()
            };
            let mut non_utf8 = args(&[]);
            non_utf8.push(path.clone());
            let (flag, wrong) = if name == "check" {
                ("--pin", "--top-only")
            } else {
                ("--top-only", "--pin")
            };
            for argv in [
                non_utf8,
                args(&["size.mica"]),
                args(&["--scripts"]),
                args(&[flag, "size.mica"]),
                args(&["size.mica", flag]),
                args(&[flag, "-e", "jsonl.count_by(.k, 1)"]),
                args(&["--code", "按字节", flag]),
                args(&["-e", "jsonl.count_by(.k, 1)"]),
                args(&["--code", "按字节"]),
                args(&["-e", "one", "--arg", "x=1"]),
                args(&[
                    flag,
                    "one",
                    "--arg",
                    "x=9007199254740993",
                    "--arg",
                    "y=中 = 文",
                ]),
                args(&["one", "--arg", "x=1", "--arg", "x=2"]),
            ] {
                let plain = Cli::plain(&argv).unwrap();
                assert_eq!(plain, parse(&argv).unwrap());
                // Global flags before and after the command must agree,
                // including when a projection or a pin is requested.
                for at in [prefix.len() - 1, prefix.len(), argv.len()] {
                    let mut wide = argv.clone();
                    wide.insert(at, "--quote-wide-ints".into());
                    let parsed = Cli::plain(&wide).unwrap();
                    assert!(parsed.quote_wide_ints);
                    assert_eq!(parsed, parse(&wide).unwrap());
                }
            }

            for argv in [args(&[flag, "--scripts"]), args(&["--scripts", flag])] {
                if name == "check" {
                    assert_eq!(Cli::plain(&argv).unwrap(), parse(&argv).unwrap());
                } else {
                    assert!(Cli::plain(&argv).is_none());
                    assert!(parse(&argv).is_err());
                }
            }
            let mut bad_code = args(&["-e"]);
            bad_code.push(path.clone());
            let mut bad_arg = args(&["one", "--arg"]);
            bad_arg.push(path.clone());
            for argv in [
                bad_code,
                bad_arg,
                args(&[]),
                args(&["--help"]),
                args(&[flag]),
                args(&[flag, "one", flag]),
                args(&["-e", flag]),
                args(&[wrong, "one"]),
                args(&["--scripts", "one"]),
                args(&["-e", "--scripts"]),
                args(&["--", "-file"]),
                args(&["one", "two"]),
                args(&["-e", "--quote-wide-ints"]),
                args(&["--quote-wide-ints", "one", "--quote-wide-ints"]),
                args(&["--quote-wide-ints", "--scripts", "one"]),
                args(&["--quote-wide-ints", wrong, "one"]),
                args(&["one", "--program-sha256", "abc"]),
                args(&["-e", "one", "--arg", "--help"]),
            ] {
                assert!(Cli::plain(&argv).is_none());
            }
        }
    }
}

// Check both embedding examples as consumers of the public crate in the
// existing test process. Clippy still checks their standalone entry points.
#[path = "../examples/decision.rs"]
#[expect(dead_code, reason = "the standalone driver is not a test")]
mod decision;
#[path = "../examples/field_check.rs"]
#[expect(dead_code, reason = "the standalone driver is not a test")]
mod field_check;
