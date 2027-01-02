#![cfg(feature = "app-check")]

use mica_runtime::app_check::Checker;
use std::{collections::BTreeMap, fs, path::Path};

type Files = BTreeMap<String, String>;

fn snapshot(entry: &str, support: &str) -> Files {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut files = Files::new();
    for path in [
        format!("{entry}/main.mica"),
        "apps/booking/rules.mica".to_owned(),
        support.to_owned(),
        format!("{entry}/tests.mica"),
    ] {
        if entry.ends_with("/number") && path.ends_with("/tests.mica") {
            continue;
        }
        let name = path.rsplit('/').next().unwrap();
        files.insert(
            name.into(),
            fs::read_to_string(examples.join(&path)).unwrap(),
        );
    }
    files
}

fn compare(checker: &mut Checker, files: &Files, expected: Option<usize>) {
    compare_with(checker, files, expected, &[]);
}

fn compare_with(
    checker: &mut Checker,
    files: &Files,
    expected: Option<usize>,
    shared: &[(&str, &Checker)],
) {
    let mut fresh = Checker::default();
    let reference = fresh.check(files.clone());
    let got = checker.check_with(files.clone(), shared);
    assert_eq!(got.as_ref().ok().copied(), expected);
    assert_eq!(got.err(), reference.err());
    assert_eq!(
        checker.impact("rules.mica", "conflicts"),
        fresh.impact("rules.mica", "conflicts")
    );
    assert!(checker.impact("main.mica", "conflicts").is_none());
}

#[test]
fn shared_symbol_across_explicit_entries() {
    let state = "apps/booking/state.mica";
    let calendar = "transactions/tickets/calendar.mica";
    let entries: &[(&str, &str, &[&str])] = &[
        (
            "apps/booking",
            state,
            &[
                "adjacent",
                "empty",
                "exact_gap_both_orders",
                "invalid_gap",
                "isolation",
                "rejected",
                "release_gap",
                "released",
                "too_close_both_orders",
            ],
        ),
        ("transactions", state, &["release_and_retry"]),
        (
            "transactions/checked",
            state,
            &["reject_until_cancelled", "review_and_admit_at_the_boundary"],
        ),
        (
            "transactions/tickets",
            calendar,
            &[
                "empty_calendar_keeps_last_ticket",
                "last_exact_ticket",
                "only_successful_bookings_issue_tickets",
            ],
        ),
        (
            "transactions/tickets/checked",
            calendar,
            &[
                "keep_gap_and_ticket_checks",
                "move_keeps_the_original_on_conflict",
                "require_review_after_restore",
                "review_gap_after_cancellation",
            ],
        ),
        ("transactions/tickets/number", calendar, &[]),
    ];
    for &(entry, support, tests) in entries {
        let files = snapshot(entry, support);
        let mut checker = Checker::default();
        compare(&mut checker, &files, Some(0));
        compare(&mut checker, &files, Some(files.len()));
        let impact = checker.impact("rules.mica", "conflicts").unwrap();
        assert_eq!(impact["tests"], serde_json::json!(tests), "{entry}");
        let paths = impact["affected"].as_array().unwrap();
        assert_eq!(
            paths.iter().any(|n| n == "main"),
            !entry.ends_with("/number")
        );
        assert_eq!(impact["incomplete"], false);
        assert_eq!(impact["truncated"], false);

        let kept = Some(files.len() - 1);
        if entry == "apps/booking" {
            let mut local = files.clone();
            let text = local.get_mut("tests.mica").unwrap();
            *text = text.replace("test adjacent ", "test neighbor ");
            compare(&mut checker, &local, kept);
            let changed = checker.impact("rules.mica", "conflicts").unwrap();
            assert_ne!(changed["tests"], impact["tests"]);
            compare(&mut checker, &files, kept);
        }

        let mut edit = files.clone();
        let text = edit.get_mut("rules.mica").unwrap();
        *text = text.replace("a.start - b.end < gap", "gap > a.start - b.end");
        compare(&mut checker, &edit, kept);
        let mut invalid = files.clone();
        let text = invalid.get_mut("rules.mica").unwrap();
        *text = text.replacen("gap: int", "gap: text", 1);
        compare(&mut checker, &invalid, None);
        assert!(checker.impact("rules.mica", "conflicts").is_none());
        compare(&mut checker, &edit, Some(0));
        compare(&mut checker, &files, kept);
        assert_eq!(checker.impact("rules.mica", "conflicts"), Some(impact));
    }

    // Hosts supply each binding. The first entry parses rules and state;
    // the fourth is the first to parse calendar. No folder scanning.
    let mut sessions: Vec<_> = entries.iter().map(|_| Checker::default()).collect();
    for (revision, changed) in [false, true, false].into_iter().enumerate() {
        for (i, &(entry, support, tests)) in entries.iter().enumerate() {
            let mut files = snapshot(entry, support);
            if changed {
                let text = files.get_mut("rules.mica").unwrap();
                *text = text.replace("a.start - b.end < gap", "gap > a.start - b.end");
            }
            let (prior, current) = sessions.split_at_mut(i);
            let mut shared = Vec::new();
            if i > 0 {
                shared.push(("rules.mica", &prior[0]));
                if i < 3 {
                    shared.push(("state.mica", &prior[0]));
                } else if i > 3 {
                    shared.push(("calendar.mica", &prior[3]));
                }
            }
            let reused = if revision == 0 {
                shared.len()
            } else {
                files.len() - usize::from(i == 0)
            };
            compare_with(&mut current[0], &files, Some(reused), &shared);
            let report = current[0].impact("rules.mica", "conflicts").unwrap();
            assert_eq!(report["tests"], serde_json::json!(tests), "{entry}");
        }
    }
}

#[test]
fn shared_modules_keep_entry_local_diagnostics() {
    let state = "apps/booking/state.mica";
    let mut donor = Checker::default();
    donor.check(snapshot("apps/booking", state)).unwrap();
    let mut receiver = Checker::default();
    let files = snapshot("transactions", state);
    let shared = [("state.mica", &donor), ("rules.mica", &donor)];

    // Same basename, different bytes. The shared state still needs a type
    // check against the receiving entry's version of rules.
    let mut wrong = files.clone();
    let rules = wrong.get_mut("rules.mica").unwrap();
    *rules = rules
        .replace(
            "fn present(active: [Op], id: text)",
            "fn present(active: [Op], key: text)",
        )
        .replace("saved.id == id", "saved.id == key");
    compare_with(&mut receiver, &wrong, Some(1), &shared);
    // A caller in state.mica depends on the public name, not its parameter spelling.
    let rules = wrong.get_mut("rules.mica").unwrap();
    *rules = rules.replace("present(", "is_present(");
    compare_with(&mut receiver, &wrong, None, &shared);
    let mut missing = files.clone();
    missing.remove("rules.mica");
    compare_with(&mut receiver, &missing, None, &shared);
    let mut duplicate = files.clone();
    duplicate
        .get_mut("main.mica")
        .unwrap()
        .push_str("\nrecord Op { id: int }");
    compare_with(&mut receiver, &duplicate, None, &shared);
    compare_with(&mut receiver, &files, Some(2), &shared);
    drop(donor);
    compare(&mut receiver, &files, Some(files.len()));

    // The donor updated all callers. The receiver only updated rules.
    // Even a successful check of that module cannot validate old callers.
    let mut updated = snapshot("apps/booking", state);
    for text in updated.values_mut() {
        *text = text.replace("present(", "is_present(");
    }
    updated.insert("rules.mica".into(), wrong["rules.mica"].clone());
    let mut revised = Checker::default();
    revised.check(updated).unwrap();
    let binding = [("rules.mica", &revised)];
    compare_with(&mut receiver, &wrong, None, &binding);
    compare_with(&mut receiver, &files, Some(0), &binding);
}
