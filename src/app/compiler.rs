//! Incremental, static checking of application sources supplied by a Rust host.
//! No filesystem access, execution or capability grants. A session owns at most
//! one successful source tree. Use a fresh session for an independent full check.
mod check;
mod syntax;
// The CLI also uses this module to describe entry types.
#[allow(dead_code)]
mod tools;

use mica_engine as mica_runtime;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::rc::Rc;
use syntax::*;

type Def = Rc<Declaration>;
type Query = Rc<CompiledQuery>;

struct CompiledQuery {
    text: Box<str>,
    template: mica_runtime::Template,
}

impl std::ops::Deref for CompiledQuery {
    type Target = mica_runtime::Template;

    fn deref(&self) -> &Self::Target {
        &self.template
    }
}

// Remember at most one unbound plan for the current entry. A different
// literal evicts the old one before compilation. Each call checks its own
// fields and reports errors at its own position, even on a hit.
#[derive(Default)]
struct Queries(std::cell::Cell<Option<Query>>);

impl Queries {
    fn prepare(&self, query: &str) -> anyhow::Result<Query> {
        let hit = self.0.take().filter(|plan| plan.text.as_ref() == query);
        let plan = match hit {
            Some(plan) => plan,
            None => Rc::new(CompiledQuery {
                template: mica_runtime::Template::compile(query)?,
                text: query.into(),
            }),
        };
        self.0.set(Some(plan.clone()));
        Ok(plan)
    }

    fn discard_unused(&mut self) {
        self.0.get_mut().take_if(|plan| Rc::strong_count(plan) == 1);
    }
}

type Shared<'a> = &'a [(&'a str, &'a Checker)];

include!("diagnostic.rs");

type Result<T> = std::result::Result<T, Box<Fault>>;

/// Checks consecutive revisions of a single application in memory.
/// Keep separate checkers per entry and per set of physical module bindings.
#[derive(Default)]
pub struct Checker {
    last: Option<Project>,
}

impl Checker {
    /// Supply the complete source tree by logical filename, including main.mica
    /// and optionally tests.mica. All other files must be reachable by imports.
    /// Returns the number of modules that did not need parsing, or the first
    /// static diagnostic as JSON. An error clears the session.
    pub fn check(&mut self, files: BTreeMap<String, String>) -> std::result::Result<usize, Value> {
        self.check_with(files, &[])
    }

    /// Like [Self::check], with optional syntax from other successful entries.
    /// For each common module supply its logical filename and a source checker.
    /// The first binding wins. Lists longer than 32 disable cross-entry reuse.
    /// Always supply the complete files. Only identical source can be shared.
    /// A shared module can reuse its successful type check when every
    /// direct and transitive import has the same name and source.
    /// Other checks, diagnostics and impact are local to this entry.
    /// The count includes modules that used another entry's syntax.
    pub fn check_with(
        &mut self,
        files: BTreeMap<String, String>,
        shared: &[(&str, &Checker)],
    ) -> std::result::Result<usize, Value> {
        let (mut project, reused) = compile(&files, self.last.take(), shared)
            .map_err(|fault| serde_json::to_value(fault).expect("serializable diagnostic"))?;
        project.queries.discard_unused();
        project.sources = files;
        self.last = Some(project);
        Ok(reused)
    }

    /// Static impact within the last successful revision, using the same
    /// dependency graph as `app impact`. The host chooses which entries
    /// bind this file. A missing symbol, different origin or failed check
    /// returns `None`, never a claim that no tests are affected.
    pub fn impact(&self, file: &str, symbol: &str) -> Option<Value> {
        let project = self.last.as_ref()?;
        let def = project.defs.get(symbol)?;
        if def.pos.file.as_str() != file {
            return None;
        }
        project.inspect(symbol, false, None).ok()
    }
}

// Only immutable syntax may cross entries. In particular, a matched()
// has a cell for a template checked against this project's parameter types.
fn donor<'a>(files: &Sources, name: &str, shared: Shared<'a>) -> Option<&'a Project> {
    if shared.is_empty() || shared.len() > 32 || matches!(name, "main.mica" | "tests.mica") {
        return None;
    }
    let (_, checker) = shared.iter().find(|(file, _)| *file == name)?;
    let other = checker.last.as_ref()?;
    (other.sources.get(name) == Some(&files[name])).then_some(other)
}

// A field type can come from an indirect import. Follow the successful
// project's bindings, checking the complete source at each logical name.
// Mark non-leaves before descending, including in cycles. At most 32 files.
fn same_dependencies<'a>(
    files: &Sources,
    other: &'a Project,
    name: &str,
    seen: &mut Vec<&'a str>,
) -> bool {
    other.imports[name].iter().all(|dep| {
        if seen.contains(&dep.as_str()) {
            return true;
        }
        if files.get(dep) != other.sources.get(dep) {
            return false;
        }
        if other.imports[dep].is_empty() {
            return true;
        }
        seen.push(dep);
        same_dependencies(files, other, dep, seen)
    })
}

// None requires a local parse. When sharing syntax, report whether the
// receiver can also reuse the donor's type check.
fn share(project: &mut Project, files: &Sources, name: &str, other: &Project) -> Option<bool> {
    let imports = &other.imports[name];
    let defs = other
        .defs
        .iter()
        .filter(|(_, d)| d.pos.file.as_str() == name);
    // Reparse missing imports or collisions for their original error positions.
    if imports.iter().any(|dep| !files.contains_key(dep))
        || defs
            .clone()
            .any(|(id, d)| d.deps.contains("matched") || project.defs.contains_key(id))
    {
        return None;
    }
    project
        .defs
        .extend(defs.map(|(k, d)| (k.clone(), d.clone())));
    Some(same_dependencies(files, other, name, &mut Vec::new()))
}

fn compile(files: &Sources, last: Option<Project>, shared: Shared<'_>) -> Result<(Project, usize)> {
    let start = Pos::start("main.mica");
    if files.len() > 32 {
        return Err(start.error("E_LIMIT", "at most 32 modules"));
    }
    let bytes = files.values().map(String::len).sum::<usize>();
    if bytes > 65536 {
        return Err(start.error("E_LIMIT", "source byte limit exceeded"));
    }
    let mut queries = Queries::default();
    if let Some(mut project) = last {
        let prev = &project.sources;
        if prev == files {
            return Ok((project, files.len()));
        }
        if prev.keys().eq(files.keys()) {
            let mut dirty: Vec<_> = files
                .iter()
                .filter(|(name, text)| prev[*name] != **text)
                .map(|(name, _)| Edit {
                    file: name,
                    other: donor(files, name, shared),
                    checked: false,
                    stable: Vec::new(),
                })
                .collect();
            if let Some(result) = refresh(&mut project, files, &mut dirty) {
                let reused = result?;
                project.bytes = bytes;
                return Ok((project, reused));
            }
        }
        queries = project.queries;
    }

    let mut project = Project {
        bytes,
        queries,
        ..Project::default()
    };
    let mut reused = 0;
    let mut checked = Vec::new();
    // The host and donors outlive this walk. Borrow logical names until
    // the project needs its own import table or a missing-file diagnostic.
    let resolve = |name: &str, at: Pos| {
        files
            .get_key_value(name)
            .map(|(key, _)| key.as_str())
            .ok_or_else(|| at.error("E_MODULE", format!("cannot find module {name}")))
    };
    let mut todo = Vec::new();
    if files.contains_key("tests.mica") {
        todo.push(Ok("tests.mica"));
    }
    todo.push(resolve("main.mica", start.clone()));
    while let Some(item) = todo.pop() {
        let name = item?;
        if project.imports.contains_key(name) {
            continue;
        }
        if let Some(other) = donor(files, name, shared) {
            if let Some(valid) = share(&mut project, files, name, other) {
                let imports = &other.imports[name];
                todo.extend(imports.iter().map(|dep| Ok(dep.as_str())));
                project.imports.insert(name.to_owned(), imports.clone());
                reused += 1;
                if valid {
                    checked.push(name);
                }
                continue;
            }
        }
        let imports = project.parse(name, &files[name])?;
        todo.extend(imports.into_iter().map(|(n, at)| resolve(&n, at)));
    }
    if let Some(name) = files.keys().find(|n| !project.imports.contains_key(*n)) {
        return Err(start.error("E_MODULE", format!("selected file {name} is not imported")));
    }
    if checked.is_empty() {
        project.check()?;
    } else {
        project.check_definitions(
            project
                .defs
                .values()
                .filter(|def| !checked.contains(&def.pos.file.as_str())),
        )?;
    }
    Ok((project, reused))
}

// Prefer a whole module from a matching entry. Only collect individual
// declarations for files that need local parsing.
struct Edit<'a> {
    file: &'a str,
    other: Option<&'a Project>,
    checked: bool,
    stable: Vec<(String, Def)>,
}

// Reuse only complete lines. A newline ends a comment and cannot appear
// inside a string. Each intervening part must parse as complete top-level
// items. Any failure goes through the ordinary whole-file diagnostic path.
fn reparse(
    project: &mut Project,
    file: &str,
    src: &str,
    stable: &mut Vec<(String, Def)>,
    previous: &Sources,
) -> Option<()> {
    stable.sort_unstable_by_key(|(_, d)| d.start);
    let resized = previous[file].len() != src.len();
    let mut starts = std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1));
    let mut line = 0;
    let mut pos = Pos::start(file);
    let mut imports = BTreeMap::new();
    let mut from = 0;
    for (name, mut def) in stable.drain(..) {
        if resized {
            // Walk line starts once. Width changes can differ between
            // declarations, so the file size delta is not an offset.
            let delta = def.pos.line - line;
            line = def.pos.line;
            let Some(start) = starts.nth(delta as usize - 1) else {
                break;
            };
            if !src[start..].starts_with(def.source(previous)) {
                continue;
            }
            if start != def.start {
                // Never move a node another entry still uses.
                let Some(local) = Rc::get_mut(&mut def) else {
                    continue;
                };
                local.start = start;
            }
        }
        let range = def.span();
        if (range.start != 0 && src.as_bytes()[range.start - 1] != b'\n')
            || src.as_bytes().get(range.end) != Some(&b'\n')
        {
            continue;
        }
        let gap = from..range.start;
        if src[gap.clone()].bytes().all(|b| b == b'\n') {
            pos.line += gap.len() as u32;
        } else {
            project.parse_part(&mut pos, src, gap, &mut imports).ok()?;
        }
        from = range.start;
        if pos.line != def.pos.line {
            continue;
        }
        from = range.end + 1;
        pos.line += src[range].bytes().filter(|&b| b == b'\n').count() as u32 + 1;
        if project.defs.insert(name, def).is_some() {
            return None;
        }
    }
    if from < src.len() {
        project
            .parse_part(&mut pos, src, from..src.len(), &mut imports)
            .ok()?;
    }
    imports
        .keys()
        .eq(project.imports[file].iter())
        .then_some(())
}

// None requests a full parse in import order. In particular, a duplicate
// discovered while reparsing one file may belong to a later file.
fn refresh(
    project: &mut Project,
    files: &Sources,
    dirty: &mut [Edit<'_>],
) -> Option<Result<usize>> {
    let mut reused = files.len() - dirty.len();
    if dirty.len() == files.len() {
        return None;
    }
    // Both traversals use declaration name order. Signatures include names,
    // parameter and result types, and the complete fields of a record.
    // Keep the previous source alive just for this comparison. Spans
    // in the replacement tree always resolve against the new files.
    let previous = std::mem::take(&mut project.sources);
    let mut prior = Vec::new();
    let mut tests = BTreeMap::new();
    project.defs.retain(|id, def| {
        let Some(edit) = dirty.iter_mut().find(|e| e.file == def.pos.file.as_str()) else {
            return true;
        };
        let source = def.source(&previous);
        // For equal sizes try only exact offsets, before cloning any names.
        let text = &files[edit.file];
        if edit.other.is_none()
            && def.pos.column == 1
            && (text.len() != previous[edit.file].len() || text.get(def.span()) == Some(source))
        {
            edit.stable.push((id.clone(), def.clone()));
        }
        if def.test {
            tests.insert(source, def.pos.file.clone());
        } else {
            prior.push((def.pos.file.clone(), def.signature(&previous), source));
        }
        false
    });
    for edit in dirty.iter_mut() {
        let name = edit.file;
        if name == "main.mica" {
            project.needs.clear();
        }
        // Reuse the receiver's import table only after comparing it.
        if let Some(valid) = edit
            .other
            .filter(|other| project.imports[name] == other.imports[name])
            .and_then(|other| share(project, files, name, other))
        {
            reused += 1;
            edit.checked = valid;
        } else {
            reparse(project, name, &files[name], &mut edit.stable, &previous)?;
        }
    }

    let mut prior = prior.into_iter();
    let mut pending = Vec::new();
    for def in project.defs.values() {
        let Some(edit) = dirty.iter().find(|e| e.file == def.pos.file.as_str()) else {
            continue;
        };
        // Tests cannot be referenced. Their source includes the unique
        // test name, so a rename does not invalidate other tests.
        let unchanged = if def.test {
            tests.get(def.source(files)) == Some(&def.pos.file)
        } else {
            let (file, signature, source) = prior.next()?;
            if file != def.pos.file || signature != def.signature(files) {
                return None;
            }
            source == def.source(files)
        };
        // Compare signatures before skipping a shared body. Its callers
        // may need a full check. Local queries still check their fields.
        if !edit.checked && (!unchanged || def.deps.contains("matched")) {
            pending.push(def);
        }
    }
    if prior.next().is_some() {
        return None;
    }
    Some(
        project
            .check_definitions(pending.iter().copied())
            .map(|()| reused),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: &str = include_str!("../../examples/apps/decision/main.mica");
    const TESTS: &str = include_str!("../../examples/apps/decision/tests.mica");

    fn sources(main: &str, tests: &str) -> Sources {
        BTreeMap::from([
            ("main.mica".into(), main.into()),
            ("tests.mica".into(), tests.into()),
        ])
    }

    #[test]
    fn revisions_match_a_fresh_check() {
        let mut checker = Checker::default();
        let changed = TESTS.replacen("return main", "return   main", 1);
        let mut verify = |files: Sources, reused: Option<usize>| {
            let fresh = Checker::default().check(files.clone());
            let result = checker.check(files);
            assert_eq!(result.as_ref().ok().copied(), reused);
            assert_eq!(result.err(), fresh.err());
        };
        verify(sources(MAIN, TESTS), Some(0));
        verify(sources(MAIN, TESTS), Some(2));
        verify(sources(MAIN, &changed), Some(1));
        verify(
            sources(&MAIN.replace("hits == 0", "hits==0"), &changed),
            Some(1),
        );
        verify(
            sources(&MAIN.replace("hits == 0", "hits =="), &changed),
            None,
        );
        verify(sources(MAIN, TESTS), Some(0));
        // A body-only change can still invalidate an otherwise stable interface.
        verify(
            sources(&MAIN.replace("return \"split\";", "return 1;"), TESTS),
            None,
        );
        verify(sources(MAIN, TESTS), Some(0));
        verify(
            sources(MAIN, &TESTS.replace("return classify(2, 1)", "return 2")),
            None,
        );
        verify(sources(MAIN, TESTS), Some(0));
        // Duplicate detection must still blame the later file.
        verify(
            sources(&format!("{MAIN}\ntest empty {{ return true; }}"), TESTS),
            None,
        );
        verify(sources(MAIN, TESTS), Some(0));
        verify(sources(MAIN, &TESTS.replace("import main;", "")), None);
    }

    #[test]
    fn declaration_ranges_follow_the_current_source() {
        let mut checker = Checker::default();
        let moved = MAIN.replace("fn classify", "// 审核\n\nfn classify");
        let edited = moved
            .replace("hits: int", "hits:  int")
            .replace("if hits == 0", "// 分支\n    if hits == 0");
        for (main, skipped) in [
            (MAIN, 0),
            (moved.as_str(), 1),
            (edited.as_str(), 0),
            (MAIN, 0),
        ] {
            assert_eq!(checker.check(sources(main, TESTS)), Ok(skipped));
            let project = checker.last.as_ref().unwrap();
            let report = project.inspect("classify", true, None).unwrap();
            let start = main.find("fn classify").unwrap();
            let end = main.find("\n}\n\nfn main").unwrap() + 2;
            assert_eq!(report["source"], &main[start..end]);
            assert_eq!(
                report["signature"],
                main[start..].split_once(" {").unwrap().0
            );
            let mut fresh = Checker::default();
            fresh.check(sources(main, TESTS)).unwrap();
            assert_eq!(
                checker.impact("main.mica", "classify"),
                fresh.impact("main.mica", "classify")
            );
        }
    }

    #[test]
    fn wider_lines_move_only_local_declarations() {
        let mut checker = Checker::default();
        let mut previous = None;
        for prefix in ["// x", "// 审核", "// x"] {
            let main = MAIN.replace("fn classify", &format!("{prefix}\nfn classify"));
            let files = sources(&main, TESTS);
            checker.check(files.clone()).unwrap();
            let project = checker.last.as_ref().unwrap();
            let mut fresh = Checker::default();
            fresh.check(files).unwrap();
            for name in ["classify", "main"] {
                assert_eq!(
                    project.inspect(name, true, None).unwrap(),
                    fresh
                        .last
                        .as_ref()
                        .unwrap()
                        .inspect(name, true, None)
                        .unwrap()
                );
            }
            let current = Def::as_ptr(&project.defs["main"]);
            if let Some(old) = previous.replace(current) {
                assert_eq!(old, current);
            }
        }

        let record = "record Filter { minimum: int }";
        let make = |prefix: &str| {
            let mut files = sources(&MAIN.replace(record, "import filters;"), TESTS);
            files.insert("filters.mica".into(), format!("// {prefix}\n{record}\n"));
            files
        };
        let mut donor = Checker::default();
        donor.check(make("x")).unwrap();
        let shared = [("filters.mica", &donor)];
        checker.check_with(make("x"), &shared).unwrap();
        let original = donor.last.as_ref().unwrap();
        let filter = &original.defs["Filter"];
        assert!(Def::ptr_eq(
            filter,
            &checker.last.as_ref().unwrap().defs["Filter"]
        ));
        checker.check_with(make("审核"), &shared).unwrap();
        let updated = checker.last.as_ref().unwrap();
        assert!(!Def::ptr_eq(filter, &updated.defs["Filter"]));
        assert_eq!(filter.source(&original.sources), record);
        assert_eq!(updated.defs["Filter"].source(&updated.sources), record);
    }

    #[test]
    fn reuse_keeps_positions_and_decoded_strings_in_sync() {
        let mut checker = Checker::default();
        checker.check(sources(MAIN, TESTS)).unwrap();
        let definition = |c: &Checker, name: &str| c.last.as_ref().unwrap().defs[name].clone();
        let first = definition(&checker, "empty");
        let mut second = definition(&checker, "inclusive");
        let last = definition(&checker, "invalid_limit");

        // Resume at an absolute offset after declarations containing JSON strings.
        let edited = TESTS.replace("rejected", "declined");
        assert_eq!(checker.check(sources(MAIN, &edited)), Ok(1));
        assert!(Def::ptr_eq(&first, &definition(&checker, "empty")));
        let changed = definition(&checker, "invalid_limit");
        assert!(!Def::ptr_eq(&last, &changed));
        assert_eq!(
            changed.source(&checker.last.as_ref().unwrap().sources),
            edited[edited.find("test invalid_limit").unwrap()..].trim_end()
        );
        let Action::Return(Expr(_, Kind::Binary(_, _, rhs))) = &changed.body.last().unwrap().1
        else {
            panic!("expected a comparison");
        };
        assert!(matches!(&rhs.1, Kind::Lit(value) if value == "declined"));

        // Same offset and bytes, different line or column. Neither can use
        // the old node, even though its body is still known to type check.
        for prefix in [" \n", "\n "] {
            let moved = edited.replace("\n\ntest inclusive", &format!("{prefix}test inclusive"));
            let files = sources(MAIN, &moved);
            checker.check(files.clone()).unwrap();
            let mut fresh = Checker::default();
            fresh.check(files).unwrap();
            let current = definition(&checker, "inclusive");
            assert!(!Def::ptr_eq(&second, &current));
            let expected = definition(&fresh, "inclusive");
            assert_eq!(
                (current.pos.line, current.pos.column),
                (expected.pos.line, expected.pos.column)
            );
            second = current;
        }
    }

    #[test]
    fn changed_parts_preserve_whole_file_diagnostics() {
        let mut checker = Checker::default();
        for (edited, code, message) in [
            // A syntax error before the first unchanged test must not hide
            // the later lexical error that a whole-file check reports first.
            (
                TESTS
                    .replace("import main;", "import main!")
                    .replace("test inclusive", "test ?nclusive"),
                "E_PARSE",
                "unexpected source character",
            ),
            (
                format!("{TESTS}import main;\n"),
                "E_MODULE",
                "duplicate import",
            ),
            (
                format!("{TESTS}test empty {{ return true; }}\n"),
                "E_NAME",
                "duplicate or reserved name empty",
            ),
        ] {
            assert_eq!(checker.check(sources(MAIN, TESTS)), Ok(0));
            let files = sources(MAIN, &edited);
            let fresh = Checker::default().check(files.clone()).unwrap_err();
            assert_eq!(fresh["code"], code);
            assert_eq!(fresh["message"], message);
            assert_eq!(checker.check(files), Err(fresh));
        }
    }

    #[test]
    fn moving_a_function_invalidates_unchanged_callers() {
        let policy = &MAIN[MAIN.find("fn classify(").unwrap()..MAIN.find("fn main(").unwrap()];
        let main = MAIN.replace(policy, "import policy;\nimport other;\n");
        let mut files = sources(&main, &format!("import policy;\n{TESTS}"));
        files.insert("policy.mica".into(), policy.into());
        files.insert("other.mica".into(), String::new());
        let mut checker = Checker::default();
        assert_eq!(checker.check(files.clone()), Ok(0));

        // main imports both modules. The unchanged test only imports policy and main.
        files.insert("policy.mica".into(), String::new());
        files.insert("other.mica".into(), policy.into());
        let fault = checker.check(files.clone()).unwrap_err();
        assert_eq!(fault["code"], "E_MODULE");
        assert_eq!(fault["file"], "tests.mica");
        assert_eq!(fault, Checker::default().check(files).unwrap_err());
    }

    #[test]
    fn lexer_keeps_error_priority_and_character_columns() {
        // The second test duplicates a name before the unclosed string.
        // The first case reaches an apparent EOF between declarations.
        for prefix in ["", "test empty { return \"审核\" == \"ok\"; } "] {
            let edited = format!("{TESTS}\n{prefix}\"unfinished");
            let mut checker = Checker::default();
            checker.check(sources(MAIN, TESTS)).unwrap();
            let files = sources(MAIN, &edited);
            let err = checker.check(files.clone()).unwrap_err();
            assert_eq!(err, Checker::default().check(files).unwrap_err());
            assert_eq!(err["code"], "E_PARSE");
            assert_eq!(err["message"], "expected a closed JSON string");
            assert_eq!(err["line"], edited.lines().count());
            assert_eq!(err["column"], prefix.chars().count() + 1);
        }
    }

    #[test]
    fn expression_limit_counts_consumed_tokens() {
        let mut checker = Checker::default();
        // Two brackets and 127 pairs of an integer and a comma.
        let items = "1,".repeat(127);
        let make = |last: &str| {
            sources(
                MAIN,
                &format!(
                    "{TESTS}\ntest bounds {{ let xs: [int] = [{items}{last}]; return true; }}"
                ),
            )
        };
        checker.check(make("")).unwrap();
        let err = checker.check(make("1")).unwrap_err();
        assert_eq!(err, Checker::default().check(make("1")).unwrap_err());
        assert_eq!(err["code"], "E_LIMIT");
        assert_eq!(err["message"], "split expressions over 256 tokens");
    }

    #[test]
    fn shared_checks_follow_transitive_field_types() {
        let mut files = Sources::from([
            (
                "main.mica".into(),
                "needs stdin; import policy; fn main(n: int) -> int { return n; }".into(),
            ),
            (
                "policy.mica".into(),
                "import request; fn limit(r: Request) -> int { return r.filter.minimum; }".into(),
            ),
            (
                "request.mica".into(),
                "import filters; record Request { filter: Filter }".into(),
            ),
            (
                "filters.mica".into(),
                "record Filter { minimum: int }".into(),
            ),
        ]);
        let mut donor = Checker::default();
        donor.check(files.clone()).unwrap();
        let shared = [("policy.mica", &donor), ("request.mica", &donor)];
        let mut receiver = Checker::default();
        assert_eq!(receiver.check_with(files.clone(), &shared), Ok(2));

        // Only the indirect dependency differs from the donor. The direct
        // import and the signature of limit are byte-identical.
        let mut wrong = files.clone();
        wrong.insert(
            "filters.mica".into(),
            "record Filter { minimum: text }".into(),
        );
        let expected = Checker::default().check(wrong.clone()).unwrap_err();
        assert_eq!(expected["code"], "E_TYPE");
        assert_eq!(expected["file"], "policy.mica");
        // Retry with an empty receiver after the first error cleared it.
        for _ in 0..2 {
            assert_eq!(
                receiver.check_with(wrong.clone(), &shared),
                Err(expected.clone())
            );
        }

        // Refresh just the shared body while the receiver's leaf differs.
        files.insert("filters.mica".into(), wrong["filters.mica"].clone());
        files.insert(
            "policy.mica".into(),
            "import request; fn limit(r: Request) -> int { return 1; }".into(),
        );
        assert_eq!(receiver.check_with(files, &shared), Ok(1));
        assert_eq!(receiver.check_with(wrong, &shared), Err(expected));

        // A back edge must terminate the dependency walk.
        let mut cyclic = donor.last.as_ref().unwrap().sources.clone();
        cyclic
            .get_mut("filters.mica")
            .unwrap()
            .push_str(" import request;");
        let mut origin = Checker::default();
        origin.check(cyclic.clone()).unwrap();
        assert_eq!(
            receiver.check_with(cyclic, &[("policy.mica", &origin)]),
            Ok(1)
        );
    }

    #[test]
    fn a_shared_query_must_check_the_receiving_parameter_record() {
        let filter = "record Filter { minimum: int }";
        let audit = MAIN
            .replace("needs stdin;", "import filters;")
            .replace(filter, "")
            .replace("fn main(", "fn review(");
        let mut files = Sources::from([
            (
                "main.mica".into(),
                "needs stdin; import audit; fn main(r: Request) -> Review { return review(r); }"
                    .into(),
            ),
            ("audit.mica".into(), audit),
            ("filters.mica".into(), filter.into()),
        ]);
        let mut donor = Checker::default();
        donor.check(files.clone()).unwrap();
        let shared = [("audit.mica", &donor)];
        let mut receiver = Checker::default();
        files.insert(
            "filters.mica".into(),
            "record Filter { minimum: int, extra: int = 0 }".into(),
        );
        let error = receiver.check_with(files.clone(), &shared).unwrap_err();
        assert_eq!(error["code"], "E_SCAN");
        assert_eq!(error, Checker::default().check(files.clone()).unwrap_err());
        files.insert("filters.mica".into(), filter.into());
        assert_eq!(receiver.check_with(files, &shared), Ok(0));
    }

    fn decision_query(checker: &Checker) -> &Query {
        let body = &checker.last.as_ref().unwrap().defs["main"].body;
        body.iter()
            .find_map(|stmt| match &stmt.1 {
                Action::Bind(_, _, Expr(_, Kind::Matched(_, cell))) => cell.get(),
                _ => None,
            })
            .expect("query in decision/main.mica")
    }

    #[test]
    fn only_the_same_literal_reuses_a_live_plan() {
        let mut checker = Checker::default();
        checker.check(sources(MAIN, TESTS)).unwrap();
        let first = Rc::downgrade(decision_query(&checker));
        // A full reparse may move the call without changing the literal.
        let moved = format!("\n{MAIN}");
        assert_eq!(checker.check(sources(&moved, &format!("\n{TESTS}"))), Ok(0));
        assert!(Rc::ptr_eq(
            &first.upgrade().unwrap(),
            decision_query(&checker)
        ));

        let changed = moved.replace(".bytes,0,", ".bytes,1,");
        checker.check(sources(&changed, TESTS)).unwrap();
        assert!(first.upgrade().is_none());
        let mut fresh = Checker::default();
        fresh.check(sources(&changed, TESTS)).unwrap();
        for minimum in ["minimum=1", "minimum=8192"] {
            let expected = decision_query(&fresh).bind(&[minimum]).unwrap();
            decision_query(&checker)
                .bind(&[minimum])
                .unwrap()
                .require_same_plan(&expected)
                .unwrap();
        }
        let second = Rc::downgrade(decision_query(&checker));
        let start = changed.find("matched(").unwrap();
        let end = changed[start..].find(';').unwrap() + start;
        let mut removed = changed;
        removed.replace_range(start..end, "0");
        checker.check(sources(&removed, TESTS)).unwrap();
        assert!(second.upgrade().is_none());
    }

    #[test]
    fn reused_query_checks_each_call_and_clears_on_error() {
        let mut checker = Checker::default();
        let start = MAIN.find("let hits:").unwrap();
        let end = MAIN[start..].find(';').unwrap() + start + 1;
        let extra = MAIN[start..end]
            .replace("let hits:", "let again:")
            .replace("Filter {", "Other {");
        let mut twice = MAIN.to_owned();
        twice.insert_str(end, &format!("\n    {extra}"));
        twice.push_str("\nrecord Other { minimum: int, extra: int = 0 }\n");
        for (source, message) in [
            (twice, "unused argument $extra"),
            (
                MAIN.replace("jsonl.require_range", "jsonl.no_such_operation"),
                "unknown aggregation or wrong argument count",
            ),
        ] {
            assert_eq!(checker.check(sources(MAIN, TESTS)), Ok(0));
            let weak = Rc::downgrade(decision_query(&checker));
            let files = sources(&source, TESTS);
            let fault = checker.check(files.clone()).unwrap_err();
            assert_eq!(fault["code"], "E_SCAN");
            assert!(
                fault["message"].as_str().unwrap().contains(message),
                "{fault}"
            );
            assert_eq!(fault, Checker::default().check(files).unwrap_err());
            assert!(checker.last.is_none() && weak.upgrade().is_none());
        }
    }

    #[test]
    fn changed_parameter_types_invalidate_retained_query_checks() {
        let record = "record Filter { minimum: int }";
        let main = MAIN.replace(record, "import filters;");
        let make = |fields: &str| {
            let mut files = sources(&main, TESTS);
            files.insert("filters.mica".into(), fields.to_owned());
            files
        };
        let mut checker = Checker::default();
        assert_eq!(checker.check(make(record)), Ok(0));
        assert_eq!(checker.check(make(&format!("{record}\n"))), Ok(2));
        fn plan(checker: &Checker) -> mica_engine::Program {
            decision_query(checker).bind(&["minimum=8192"]).unwrap()
        }
        let mut clean = Checker::default();
        clean.check(make(record)).unwrap();
        plan(&checker).require_same_plan(&plan(&clean)).unwrap();
        // Reparse the query's own module without changing its body.
        let mut edited = make(&format!("{record}\n"));
        edited.get_mut("main.mica").unwrap().push('\n');
        assert_eq!(checker.check(edited), Ok(2));
        plan(&checker).require_same_plan(&plan(&clean)).unwrap();
        assert_eq!(checker.check(make(&format!("{record}\n"))), Ok(2));
        assert_eq!(
            checker.check(make("record Filter { minimum:  int }")),
            Ok(0)
        );
        let changed = make("record Filter { minimum: int, extra: int = 0 }");
        let fault = checker.check(changed.clone()).unwrap_err();
        assert_eq!(fault["code"], "E_SCAN");
        assert_eq!(fault, Checker::default().check(changed).unwrap_err());
        assert_eq!(checker.check(make(record)), Ok(0));
    }
}
