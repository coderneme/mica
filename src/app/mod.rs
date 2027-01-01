//! Opt-in application entry point. No access to the job store or MCP capabilities.
mod check;
mod eval;
mod syntax;
mod tools;

use mica_runtime::JsonIntegers;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
};
use syntax::*;

type Result<T> = std::result::Result<T, Box<Fault>>;
// Outside the import grammar, so application code cannot depend on an external test.
const SUITE: &str = "@suite.mica";
const BUILTINS: &[&str] = &["matched", "append", "sorted", "ascii", "recover"];

#[derive(Debug, Serialize)]
struct Fault {
    #[serde(flatten)]
    at: Pos,
    code: &'static str,
    phase: &'static str,
    message: String,
    hint: &'static str,
    // Match a missing definition without relying on the diagnostic wording.
    #[serde(skip)]
    unresolved: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    impact: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    condition: Option<Pos>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    difference_path: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_path: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_path: Option<Vec<Value>>,
}

impl Fault {
    // Only failed input conversions build a path. Nesting is bounded at 32.
    #[cold]
    fn at_input(mut self: Box<Self>, part: impl Into<Value>) -> Box<Self> {
        if let Some(path) = &mut self.input_path {
            path.insert(0, part.into());
        }
        self
    }
}

#[derive(clap::ValueEnum, Clone, Debug, PartialEq)]
enum Mode {
    Check,
    Run,
    Profile,
    Test,
    Context,
    Impact,
}

#[derive(clap::Args, Debug, PartialEq)]
pub(crate) struct Args {
    action: Mode,
    /// Trusted main.mica. Imports are adjacent by default.
    entry: PathBuf,
    /// Required for context and impact.
    symbol: Option<String>,
    /// Select an imported file by basename. Repeat for all imports except main and tests.
    #[arg(long, value_name = "FILE")]
    module: Vec<PathBuf>,
    /// Add an independent test file for check, context, impact or test.
    #[arg(long, value_name = "FILE")]
    suite: Option<PathBuf>,
    /// The only grant available in this development build is stdin.
    #[arg(long)]
    allow: Option<String>,
    /// Check that this output field can be read as the same field of the next input.
    #[arg(long, value_name = "FIELD")]
    reuse_field: Option<String>,
    /// Include entry types in check or the selected symbol body in context.
    #[arg(long)]
    expand: bool,
    #[arg(long, default_value_t = 65536)]
    source_bytes: usize,
    #[arg(long, default_value_t = 1048576)]
    input_bytes: usize,
    #[arg(long, default_value_t = 65536)]
    output_bytes: usize,
    #[arg(long, default_value_t = 200000)]
    steps: usize,
    #[arg(long, default_value_t = 24)]
    depth: usize,
}

impl Args {
    fn selected_modules(&self, start: &Pos) -> Result<Vec<(&str, &PathBuf)>> {
        if self.module.len() >= 32 {
            return Err(start.error("E_LIMIT", "at most 32 modules including main.mica"));
        }
        let mut selected = Vec::with_capacity(self.module.len());
        for path in &self.module {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let stem = name.strip_suffix(".mica").unwrap_or_default();
            if stem.len() > 80
                || !stem.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || matches!(stem, "main" | "tests")
            {
                return Err(start.error("E_MODULE", "expected an import name such as rules.mica"));
            }
            if selected.iter().any(|(n, _)| *n == name) {
                return Err(start.error("E_MODULE", format!("duplicate selection for {name}")));
            }
            selected.push((name, path));
        }
        Ok(selected)
    }

    fn load(&self) -> Result<Project> {
        let start = Pos::start("main.mica");
        if self.entry.file_name().is_none_or(|f| f != "main.mica") {
            return Err(start.error("E_MODULE", "entry must be main.mica"));
        }
        if self.source_bytes > 131072
            || self.input_bytes > 4194304
            || self.output_bytes > 1048576
            || self.depth > 32
            || self.steps > 1_000_000
        {
            return Err(start.error("E_LIMIT", "host limit exceeds the development maximum"));
        }
        if self.allow.as_deref().is_some_and(|s| s != "stdin") {
            return Err(start.error("E_CAP", "only stdin may be granted"));
        }
        if self.reuse_field.is_some()
            && !matches!(self.action, Mode::Check | Mode::Run | Mode::Profile)
        {
            return Err(start.error("E_NAME", "--reuse-field requires check, run or profile"));
        }
        let inspect = matches!(self.action, Mode::Impact | Mode::Context);
        if inspect != self.symbol.is_some() {
            return Err(start.error("E_NAME", "specify a symbol only for context or impact"));
        }
        if self.expand && !inspect && self.action != Mode::Check {
            return Err(start.error("E_NAME", "--expand requires check, context or impact"));
        }
        // An explicit list replaces sibling lookup. A transitive import must
        // never silently pick up another copy from either source directory.
        let mut selected = self.selected_modules(&start)?;
        let mut project = Project::default();
        let mut todo = vec![];
        if self.suite.is_some() {
            if matches!(self.action, Mode::Run | Mode::Profile) {
                return Err(start.error("E_MODULE", "--suite is not a runtime module"));
            }
            // Load this last, after the entry and its own tests have resolved their imports.
            todo.push((SUITE.to_owned(), Pos::start(SUITE)));
        }
        let tests = self.entry.with_file_name("tests.mica");
        if (inspect || matches!(self.action, Mode::Check | Mode::Test))
            && tests
                .try_exists()
                .map_err(|_| start.error("E_MODULE", "cannot inspect tests.mica"))?
        {
            todo.push(("tests.mica".to_string(), Pos::start("tests.mica")));
        }
        todo.push(("main.mica".into(), start.clone()));
        while let Some((file, origin)) = todo.pop() {
            if project.imports.contains_key(&file) {
                continue;
            }
            let p = Pos::start(&file);
            if project.imports.len() >= 32 {
                return Err(p.error("E_LIMIT", "at most 32 modules"));
            }
            let path = if file == SUITE {
                self.suite.clone().expect("explicit test suite")
            } else if self.module.is_empty() || matches!(file.as_str(), "main.mica" | "tests.mica")
            {
                self.entry.with_file_name(&file)
            } else {
                let i = selected
                    .iter()
                    .position(|(name, _)| *name == file)
                    .ok_or_else(|| {
                        origin.error("E_MODULE", format!("no file selected for {file}"))
                    })?;
                selected.swap_remove(i).1.clone()
            };
            let bad = |err: io::Error| {
                let reason = if err.kind() == io::ErrorKind::NotFound {
                    "cannot find"
                } else {
                    "cannot read"
                };
                origin.error("E_MODULE", format!("{reason} module {file}"))
            };
            if !fs::symlink_metadata(&path).map_err(bad)?.is_file() {
                return Err(p.error("E_MODULE", "imports must be regular files, not links"));
            }
            let remaining = self.source_bytes - project.bytes;
            let mut buf = vec![];
            fs::File::open(path)
                .map_err(bad)?
                .take(remaining as u64 + 1)
                .read_to_end(&mut buf)
                .map_err(bad)?;
            if buf.len() > remaining {
                return Err(p.error("E_LIMIT", "source byte limit exceeded"));
            }
            project.bytes += buf.len();
            let src =
                std::str::from_utf8(&buf).map_err(|_| p.error("E_MODULE", "expected UTF-8"))?;
            let imports = project.parse(&file, src)?;
            if file == SUITE {
                if !project
                    .defs
                    .values()
                    .any(|d| d.test && d.pos.file.as_ref() == SUITE)
                {
                    return Err(
                        p.error("E_TEST", "declare at least one test in the supplied suite")
                    );
                }
                // A separate suite cannot discover new files from either directory.
                if self.module.is_empty() {
                    for (name, at) in &imports {
                        if !project.imports.contains_key(name) {
                            return Err(
                                at.error("E_MODULE", format!("select {name} with --module"))
                            );
                        }
                    }
                }
            }
            if !self.module.is_empty() {
                if let Some(at) = imports.get("tests.mica") {
                    return Err(at.error(
                        "E_MODULE",
                        "tests.mica is reserved for test discovery with --module",
                    ));
                }
            }
            todo.extend(imports);
        }
        if let Some((name, _)) = selected.first() {
            return Err(start.error("E_MODULE", format!("selected file {name} is not imported")));
        }
        Ok(project)
    }

    // Identical declared types already prove the round trip with numeric JSON.
    // Otherwise test the actual value. Even different element types can share [].
    fn reuse_check<'p>(
        &self,
        project: &'p Project,
        integers: JsonIntegers,
    ) -> Result<Option<&'p Field>> {
        let Some(name) = &self.reuse_field else {
            return Ok(None);
        };
        let main = &project.defs["main"];
        let field = |ty: &str| {
            project
                .defs
                .get(ty)
                .and_then(|d| d.fields.iter().find(|f| f.name == *name))
                .ok_or_else(|| {
                    main.pos
                        .error("E_TYPE", "reuse requires the field on both entry records")
                })
        };
        let input = field(&main.fields[0].ty)?;
        let output = field(&main.result)?;
        Ok((input.ty != output.ty || integers != JsonIntegers::Numbers).then_some(input))
    }

    fn execute(
        &self,
        project: &Project,
        reuse: Option<&Field>,
        integers: JsonIntegers,
    ) -> Result<Value> {
        let pos = &project.defs["main"].pos;
        let mut vm = eval::Machine::new(project, self);
        if self.action == Mode::Test {
            let mut passed = vec![];
            let mut suite_passed = 0;
            for (name, def) in &project.defs {
                if def.test {
                    if vm.call(&def.pos, name, vec![])? != true {
                        let mut error = def
                            .pos
                            .error("E_TEST", format!("test {name} returned false"));
                        if let Some((at, path)) = vm.false_at {
                            error.condition = Some(at.clone());
                            error.difference_path = path;
                        }
                        return Err(error);
                    }
                    if def.pos.file.as_ref() == SUITE {
                        suite_passed += 1;
                    }
                    passed.push(name);
                }
            }
            if passed.is_empty() {
                return Err(pos.error("E_TEST", "no tests found"));
            }
            let mut report = json!({"passed":passed,"steps":vm.steps});
            if self.suite.is_some() {
                report["suite_passed"] = suite_passed.into();
            }
            return Ok(report);
        }
        let mut buf = vec![];
        io::stdin()
            .lock()
            .take(self.input_bytes as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| pos.error("E_INPUT", "cannot read input"))?;
        if buf.len() > self.input_bytes {
            return Err(pos.error("E_LIMIT", "input byte limit exceeded"));
        }
        let raw = std::str::from_utf8(&buf).map_err(|_| pos.error("E_INPUT", "invalid UTF-8"))?;
        let arg = vm.input(pos, raw, &project.defs["main"].fields[0].ty, 0)?;
        let result = vm.call(pos, "main", vec![std::borrow::Cow::Owned(arg)])?;
        if let Some(field) = reuse {
            let encoded = integers
                .encode(&result[&field.name])
                .map_err(|e| pos.error("E_TYPE", e.to_string()))?;
            if encoded.len() >= self.output_bytes {
                return Err(pos.error("E_LIMIT", "output byte limit exceeded"));
            }
            if let Err(e) = vm.input(pos, &encoded, &field.ty, 1) {
                if e.code != "E_INPUT" {
                    return Err(e);
                }
                let mut fault =
                    e.at.error("E_OUTPUT", format!("cannot reuse output as {}", field.ty));
                fault.output_path = e.at_input(field.name.as_str()).input_path;
                return Err(fault);
            }
        }
        if self.action == Mode::Profile {
            Ok(
                json!({"result":result,"steps":vm.steps,"depth":vm.depth,"source_bytes":project.bytes,"input_bytes":buf.len()}),
            )
        } else {
            Ok(result)
        }
    }
    fn value(&self, integers: JsonIntegers) -> Result<Value> {
        let project = self.load()?;
        let checked = project.check();
        if let Some(name) = &self.symbol {
            if let Err(mut e) = checked {
                e.impact = Some(project.inspect(name, self.expand, Some(&e))?);
                return Err(e);
            }
            return project.inspect(name, self.expand, None);
        }
        checked?;
        if matches!(self.action, Mode::Run | Mode::Profile | Mode::Check)
            && self.allow.as_deref() != Some("stdin")
        {
            return Err(
                project.needs["stdin"].error("E_CAP", "stdin has not been granted by the host")
            );
        }
        let reuse = self.reuse_check(&project, integers)?;
        if self.action == Mode::Check {
            let main = &project.defs["main"];
            let mut report = json!({
                "checked": true,
                "source_bytes": project.bytes,
                "entry": main.signature,
                "needs": project.needs.keys().collect::<Vec<_>>(),
                "modules": project.imports.keys().collect::<Vec<_>>(),
            });
            if self.expand {
                report["input"] = project.entry_type(&main.fields[0].ty);
                report["output"] = project.entry_type(&main.result);
            }
            return Ok(report);
        }
        self.execute(&project, reuse, integers).map_err(|mut e| {
            e.phase = "runtime";
            e
        })
    }

    fn process(&self, integers: JsonIntegers) -> Result<Vec<u8>> {
        let p = Pos::start("main.mica");
        let value = self.value(integers).map_err(|mut e| {
            if matches!(self.action, Mode::Impact | Mode::Context) && e.impact.is_none() {
                e.impact = Some(json!({"incomplete":true,"check_all":true}));
            }
            e
        })?;
        let bytes = integers
            .encode(&value)
            .map_err(|e| p.error("E_TYPE", e.to_string()))?
            .into_bytes();
        if bytes.len() + 1 > self.output_bytes {
            let mut e = p.error("E_LIMIT", "output byte limit exceeded");
            e.phase = "runtime";
            if matches!(self.action, Mode::Impact | Mode::Context) {
                e.impact = Some(json!({"incomplete":true,"truncated":true,"check_all":true}));
            }
            return Err(e);
        }
        Ok(bytes)
    }
}

pub(crate) fn dispatch(args: Args, integers: JsonIntegers) -> io::Result<()> {
    match args.process(integers) {
        Ok(mut bytes) => {
            bytes.push(b'\n');
            io::stdout().lock().write_all(&bytes)
        }
        Err(e) => {
            let diagnostic = integers.encode(&e).map_err(io::Error::other)?;
            eprintln!("{diagnostic}");
            std::process::exit(1)
        }
    }
}
