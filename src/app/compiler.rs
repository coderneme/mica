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
use syntax::*;

include!("diagnostic.rs");

type Sources = BTreeMap<String, String>;
type Result<T> = std::result::Result<T, Box<Fault>>;

/// Checks consecutive revisions of a single application in memory.
/// Keep separate checkers per entry and per set of physical module bindings.
#[derive(Default)]
pub struct Checker {
    last: Option<(Sources, Project)>,
}

impl Checker {
    /// Supply the complete source tree by logical filename, including main.mica
    /// and optionally tests.mica. All other files must be reachable by imports.
    /// Returns the number of modules that did not need parsing, or the first
    /// static diagnostic as JSON. An error clears the session.
    pub fn check(&mut self, files: BTreeMap<String, String>) -> std::result::Result<usize, Value> {
        let (project, reused) = compile(&files, self.last.take())
            .map_err(|fault| serde_json::to_value(fault).expect("serializable diagnostic"))?;
        self.last = Some((files, project));
        Ok(reused)
    }

    /// Static impact within the last successful revision, using the same
    /// dependency graph as `app impact`. The host chooses which entries
    /// bind this file. A missing symbol, different origin or failed check
    /// returns `None`, never a claim that no tests are affected.
    pub fn impact(&self, file: &str, symbol: &str) -> Option<Value> {
        let (_, project) = self.last.as_ref()?;
        let def = project.defs.get(symbol)?;
        if def.pos.file.as_str() != file {
            return None;
        }
        project.inspect(symbol, false, None).ok()
    }
}

fn compile(files: &Sources, last: Option<(Sources, Project)>) -> Result<(Project, usize)> {
    let start = Pos::start("main.mica");
    if files.len() > 32 {
        return Err(start.error("E_LIMIT", "at most 32 modules"));
    }
    let bytes = files.values().map(String::len).sum::<usize>();
    if bytes > 65536 {
        return Err(start.error("E_LIMIT", "source byte limit exceeded"));
    }
    if let Some((prev, mut project)) = last {
        if prev == *files {
            return Ok((project, files.len()));
        }
        if prev.keys().eq(files.keys()) {
            let dirty: Vec<_> = files
                .iter()
                .filter(|(name, text)| prev[*name] != **text)
                .map(|(name, _)| name.as_str())
                .collect();
            drop(prev);
            if dirty.len() < files.len() && refresh(&mut project, files, &dirty) {
                project.bytes = bytes;
                // Recheck all signatures and bodies against the current definitions.
                project.check()?;
                return Ok((project, files.len() - dirty.len()));
            }
        }
    }

    let mut project = Project {
        bytes,
        ..Project::default()
    };
    let mut todo = Vec::new();
    if files.contains_key("tests.mica") {
        todo.push(("tests.mica".to_owned(), Pos::start("tests.mica")));
    }
    todo.push(("main.mica".to_owned(), start.clone()));
    while let Some((name, at)) = todo.pop() {
        if project.imports.contains_key(&name) {
            continue;
        }
        let text = files
            .get(&name)
            .ok_or_else(|| at.error("E_MODULE", format!("cannot find module {name}")))?;
        todo.extend(project.parse(&name, text)?);
    }
    if let Some(name) = files.keys().find(|n| !project.imports.contains_key(*n)) {
        return Err(start.error("E_MODULE", format!("selected file {name} is not imported")));
    }
    project.check()?;
    Ok((project, 0))
}

// Keep unchanged modules in place. If the graph changes or parsing fails,
// rebuild in normal import order, including the location of any duplicate.
fn refresh(project: &mut Project, files: &Sources, dirty: &[&str]) -> bool {
    // A cached matched() has already been checked against its parameter
    // record. If an exported signature changes, discard the old templates.
    // Signatures include all record fields. Tests cannot be referenced.
    let mut signatures = Vec::new();
    project.defs.retain(|name, def| {
        if !dirty.contains(&def.pos.file.as_str()) {
            return true;
        }
        if !def.test {
            signatures.push((name.clone(), std::mem::take(&mut def.signature)));
        }
        false
    });
    if dirty.contains(&"main.mica") {
        project.needs.clear();
    }
    for &name in dirty {
        let imports = project.imports.remove(name).unwrap();
        if project.parse(name, &files[name]).is_err() || project.imports[name] != imports {
            return false;
        }
    }
    signatures.into_iter().all(|(name, signature)| {
        project
            .defs
            .get(&name)
            .is_some_and(|def| def.signature == signature)
    })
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
        // Duplicate detection must still blame the later file.
        verify(
            sources(&format!("{MAIN}\ntest empty {{ return true; }}"), TESTS),
            None,
        );
        verify(sources(MAIN, TESTS), Some(0));
        verify(sources(MAIN, &TESTS.replace("import main;", "")), None);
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
            let body = &checker.last.as_ref().unwrap().1.defs["main"].body;
            body.iter()
                .find_map(|stmt| match &stmt.1 {
                    Action::Bind(_, _, Expr(_, Kind::Matched(_, cell))) => {
                        Some(cell.get().unwrap().bind(&["minimum=8192"]).unwrap())
                    }
                    _ => None,
                })
                .expect("query in decision/main.mica")
        }
        let mut clean = Checker::default();
        clean.check(make(record)).unwrap();
        plan(&checker).require_same_plan(&plan(&clean)).unwrap();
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
