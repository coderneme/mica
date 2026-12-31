# Application mode, development record

Start at f57a14c668ac51e825480ddacd7264ba86f6a7c8 (0.23.0), a clean local tree on macOS 26.5 arm64, rustc and Cargo 1.92.0, Python 3.14.4. The supplied goal used an older snapshot. No change to the Rust engine, embedding crate, dependency graph, job database, MCP interface or short-script parser is necessary. The CLI owns an explicit application frontend. Removing this frontend and its CLI dispatch restores the old language without migrating data.

The original `cargo run --offline --locked --release --example decision` returned `["clear","review","split"]`. The daily source checks passed (266 Rust tests plus the daily host checks). The supplied reference passed 23/23. Before implementation, `mica app check main.mica --allow stdin` exited 2 with "unrecognized subcommand 'app'". Legacy `mica check main.mica` exited 1 with "line 1: expected a tool call". The seven decision base cases all failed against the original CLI.

```text
record Input { n: int }
fn main(x: Input) -> int { return x.n; }
```

A host selects a trusted source directory and grants access to one bounded request. Modules are local. Application functions transform values. Mutations affect local variables only. No job, clock, network, subprocess, model or ambient file API is available to expressions. The engine's synchronous template binding and single scan supply the matched count. Only the application chooses thresholds and outcomes. No business input survives an invocation. A complete, bounded result is serialized before stdout is touched. For an external write the host must validate the result and own its transaction, deduplication and replay policy.

A second application must be able to use the same typed records, lists, local updates and functions without invoking a scanner. Keep diagnostics and symbol analysis on the same syntax tree as execution. Validate the two changes against frozen binaries and pre-change sources. Retain expensive or failing comparisons as well as successes.

The initial decision implementation passed 6/7 base cases. The existing scanner rejects an empty stream. The application now handles the empty string as zero hits after checking its arguments. It delegates every nonempty stream to the existing engine, including a malformed final row. The original scanner and decision.rs are unchanged. The first booking test run, before its modules existed, passed 0/7. The second used the same release binary as the completed decision example and passed 7/7.

The black-box test runner, public fixtures and final Python reference in tests/apps are from the supplied Mica Goal Kit. The fixed-policy Python reference removes the two configuration knobs. The executable adapter selects one of two local entries and forwards stdin, stdout and stderr unchanged. Its subprocess overhead is excluded from the direct CLI measurements.
