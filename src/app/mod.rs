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
const BUILTINS: &[&str] = &["matched", "append", "sorted", "ascii", "recover"];

#[derive(Debug, Serialize)]
struct Fault {
    #[serde(flatten)]
    at: Pos,
    code: &'static str,
    phase: &'static str,
    message: String,
    hint: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    impact: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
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
    /// Trusted main.mica. Imports are adjacent .mica files.
    entry: PathBuf,
    /// Required for context and impact.
    symbol: Option<String>,
    /// The only grant available in this development build is stdin.
    #[arg(long)]
    allow: Option<String>,
    /// Include the selected symbol body in context.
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
        let inspect = matches!(self.action, Mode::Impact | Mode::Context);
        if inspect != self.symbol.is_some() || (self.expand && !inspect) {
            return Err(start.error("E_NAME", "specify a symbol only for context or impact"));
        }
        let mut project = Project::default();
        let mut todo = vec![];
        let tests = self.entry.with_file_name("tests.mica");
        if (inspect || matches!(self.action, Mode::Check | Mode::Test))
            && tests
                .try_exists()
                .map_err(|_| start.error("E_MODULE", "cannot inspect tests.mica"))?
        {
            todo.push("tests.mica".to_string());
        }
        todo.push("main.mica".into());
        while let Some(file) = todo.pop() {
            if project.imports.contains_key(&file) {
                continue;
            }
            let p = Pos::start(&file);
            if project.imports.len() >= 32 {
                return Err(p.error("E_LIMIT", "at most 32 modules"));
            }
            let path = self.entry.with_file_name(&file);
            let bad = |_: io::Error| p.error("E_MODULE", "cannot read module as UTF-8");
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
            todo.extend(project.parse(&file, src)?);
        }
        Ok(project)
    }

    fn execute(&self, project: &Project) -> Result<Value> {
        let pos = &project.defs["main"].pos;
        let mut vm = eval::Machine::new(project, self);
        if self.action == Mode::Test {
            let mut passed = vec![];
            for (name, def) in &project.defs {
                if def.test {
                    if vm.call(&def.pos, name, vec![])? != true {
                        return Err(def
                            .pos
                            .error("E_TEST", format!("test {name} returned false")));
                    }
                    passed.push(name);
                }
            }
            if passed.is_empty() {
                return Err(pos.error("E_TEST", "no tests found"));
            }
            return Ok(json!({"passed":passed,"steps":vm.steps}));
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
        let result = vm.call(pos, "main", vec![arg])?;
        if self.action == Mode::Profile {
            Ok(
                json!({"result":result,"steps":vm.steps,"depth":vm.depth,"source_bytes":project.bytes,"input_bytes":buf.len()}),
            )
        } else {
            Ok(result)
        }
    }
    fn value(&self) -> Result<Value> {
        let project = self.load()?;
        let checked = project.check();
        if let Some(name) = &self.symbol {
            let report = project.inspect(name, self.expand, checked.is_err())?;
            if let Err(mut e) = checked {
                e.impact = Some(report);
                return Err(e);
            }
            return Ok(report);
        }
        checked?;
        if matches!(self.action, Mode::Run | Mode::Profile | Mode::Check)
            && self.allow.as_deref() != Some("stdin")
        {
            return Err(
                project.needs["stdin"].error("E_CAP", "stdin has not been granted by the host")
            );
        }
        if self.action == Mode::Check {
            return Ok(json!({
                "checked": true,
                "source_bytes": project.bytes,
                "entry": project.defs["main"].signature,
                "needs": project.needs.keys().collect::<Vec<_>>(),
                "modules": project.imports.keys().collect::<Vec<_>>(),
            }));
        }
        self.execute(&project).map_err(|mut e| {
            e.phase = "runtime";
            e
        })
    }

    fn process(&self, integers: JsonIntegers) -> Result<Vec<u8>> {
        let p = Pos::start("main.mica");
        let value = self.value().map_err(|mut e| {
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
