//! Check every body, including branches that the current input would skip.
use super::*;
use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Clone)]
struct Scope<'a> {
    params: &'a [Field],
    locals: BTreeMap<&'a str, &'a str>,
}

impl<'a> Scope<'a> {
    fn new(fields: &'a [Field]) -> Self {
        // Parameter names are unique. Reuse a bounded prefix of the declaration
        // directly, keeping longer signatures and local bindings indexed.
        let (params, rest) = fields.split_at(fields.len().min(4));
        let mut locals = BTreeMap::new();
        for f in rest {
            locals.insert(f.name.as_str(), f.ty.as_str());
        }
        Self { params, locals }
    }

    fn get(&self, name: &str) -> Option<&'a str> {
        self.params
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.ty.as_str())
            .or_else(|| self.locals.get(name).copied())
    }
}

fn literal_type(v: &Value) -> &'static str {
    if v.is_string() {
        "text"
    } else if v.is_boolean() {
        "bool"
    } else {
        "int"
    }
}

pub(super) fn item(ty: &str) -> Option<&str> {
    ty.strip_prefix('[')?.strip_suffix(']')
}

impl Project {
    pub fn check(&self) -> Result<()> {
        self.check_definitions(self.defs.values())
    }

    // Keep the usual order: entry, then all selected declarations, then bodies.
    pub(super) fn check_definitions<'a>(
        &'a self,
        defs: impl Iterator<Item = &'a Def> + Clone,
    ) -> Result<()> {
        for (cap, pos) in &self.needs {
            if cap != "stdin" {
                return Err(pos.error("E_CAP", format!("unsupported capability {cap}")));
            }
        }
        let main = self
            .defs
            .get("main")
            .ok_or_else(|| Pos::start("main.mica").error("E_NAME", "define main in main.mica"))?;
        if main.pos.file.as_ref() != "main.mica"
            || main.record()
            || main.test
            || main.fields.len() != 1
        {
            return Err(main
                .pos
                .error("E_TYPE", "main takes exactly one typed input"));
        }
        if !self.needs.contains_key("stdin") {
            return Err(main.pos.error("E_CAP", "missing needs stdin declaration"));
        }
        for def in defs.clone() {
            for f in &def.fields {
                self.ty(&def.pos, &f.ty)?;
                if let Some(v) = &f.default {
                    expect(&def.pos, literal_type(v), &f.ty)?;
                }
            }
            if !def.record() {
                self.ty(&def.pos, &def.result)?;
            }
        }
        for def in defs.filter(|d| !d.record()) {
            let scope = Scope::new(&def.fields);
            if !self.block(Cow::Owned(scope), &def.body, &def.result)? {
                return Err(def
                    .pos
                    .error("E_TYPE", "not all paths return a value or fail"));
            }
        }
        Ok(())
    }
    fn resolve(&self, p: &Pos, name: &str, record: bool) -> Result<&Def> {
        let def = self
            .defs
            .get(name)
            .filter(|d| d.record() == record && !d.test)
            .ok_or_else(|| {
                let kind = if record { "type" } else { "function" };
                let mut error = p.error("E_NAME", format!("unknown {kind} {name}"));
                error.unresolved = Some(name.to_owned());
                error
            })?;
        if p.file != def.pos.file && !self.imports[p.file.as_ref()].contains(def.pos.file.as_ref())
        {
            let module = def.pos.file.trim_end_matches(".mica");
            return Err(p.error("E_MODULE", format!("add `import {module};` to use {name}")));
        }
        Ok(def)
    }
    fn ty(&self, p: &Pos, ty: &str) -> Result<()> {
        let t = item(ty).unwrap_or(ty);
        if !matches!(t, "int" | "bool" | "text") {
            self.resolve(p, t, true)?;
        }
        Ok(())
    }
    fn block<'a>(
        &self,
        mut env: Cow<'_, Scope<'a>>,
        body: &'a [Stmt],
        result: &str,
    ) -> Result<bool> {
        let mut ends = false;
        for Stmt(p, action) in body {
            if ends {
                return Err(p.error("E_TYPE", "unreachable statement"));
            }
            match action {
                Action::Bind(name, ann, x) => {
                    let ty = if let Some(ty) = ann {
                        if env.get(name).is_some() {
                            return Err(p.error("E_NAME", format!("already bound {name}")));
                        }
                        self.ty(p, ty)?;
                        ty
                    } else {
                        lookup(&env, p, name)?
                    };
                    self.want(&env, x, ty)?;
                    if let Some(t) = ann {
                        env.to_mut().locals.insert(name, t);
                    }
                }
                Action::If(cond, a, b) => {
                    self.want(&env, cond, "bool")?;
                    let left = self.block(Cow::Borrowed(&env), a, result)?;
                    let right = self.block(Cow::Borrowed(&env), b, result)?;
                    ends = left && right;
                }
                Action::For(name, x, block) => {
                    let ty = self.infer(&env, x, None)?;
                    let elem =
                        item(&ty).ok_or_else(|| x.0.error("E_TYPE", "for requires a list"))?;
                    if env.get(name).is_some() {
                        return Err(p.error("E_NAME", "loop variable shadows an existing name"));
                    }
                    let mut inner = (*env).clone();
                    inner.locals.insert(name, elem);
                    self.block(Cow::Owned(inner), block, result)?;
                }
                Action::Return(x) => {
                    self.want(&env, x, result)?;
                    ends = true;
                }
                Action::Fail(x, details) => {
                    self.want(&env, x, "text")?;
                    if let Some(expr) = details {
                        // Never export a whole input record or pick up new fields by default.
                        let ty = self.infer(&env, expr, None)?;
                        let valid = match &expr.1 {
                            Kind::Make(_, fields) if !fields.is_empty() => {
                                let def = &self.defs[ty.as_ref()];
                                fields.len() == def.fields.len()
                                    && def.fields.iter().all(|f| f.ty == "int")
                            }
                            _ => false,
                        };
                        if !valid {
                            return Err(expr.0.error(
                                "E_TYPE",
                                "specify rejection details as a nonempty record literal with every integer field explicit",
                            ));
                        }
                    }
                    ends = true;
                }
            }
        }
        Ok(ends)
    }
    fn want(&self, env: &Scope, x: &Expr, ty: &str) -> Result<()> {
        expect(&x.0, &self.infer(env, x, Some(ty))?, ty)
    }
    // Borrow declared and built-in types. A list literal can synthesize a new type.
    fn infer<'a>(
        &'a self,
        env: &'a Scope,
        Expr(p, k): &'a Expr,
        hint: Option<&str>,
    ) -> Result<Cow<'a, str>> {
        Ok(match k {
            Kind::Lit(v) => literal_type(v).into(),
            Kind::Var(n) => lookup(env, p, n)?.into(),
            Kind::Not(x) => {
                self.want(env, x, "bool")?;
                "bool".into()
            }
            Kind::Get(x, f) => {
                let t = self.infer(env, x, None)?;
                self.defs
                    .get(t.as_ref())
                    .and_then(|d| d.fields.iter().find(|field| &field.name == f))
                    .ok_or_else(|| p.error("E_NAME", format!("no field {f} on {t}")))?
                    .ty
                    .as_str()
                    .into()
            }
            Kind::Binary(op, x, y) => {
                let arg = match op.as_str() {
                    "==" | "!=" => {
                        let t = self.infer(env, x, None)?;
                        self.want(env, y, &t)?;
                        return Ok("bool".into());
                    }
                    "&&" | "||" => "bool",
                    _ => "int",
                };
                self.want(env, x, arg)?;
                self.want(env, y, arg)?;
                if matches!(op.as_str(), "+" | "-" | "*") {
                    "int"
                } else {
                    "bool"
                }
                .into()
            }
            Kind::Make(ty, fields) => {
                let def = self.resolve(p, ty, true)?;
                // The lookup below already identifies a unique field slot.
                let mut local = [false; 16];
                let mut spill;
                let seen = if def.fields.len() <= local.len() {
                    &mut local[..def.fields.len()]
                } else {
                    spill = vec![false; def.fields.len()];
                    &mut spill[..]
                };
                for (n, x) in fields {
                    let (index, f) = def
                        .fields
                        .iter()
                        .enumerate()
                        .find(|(_, f)| f.name == *n)
                        .ok_or_else(|| x.0.error("E_NAME", format!("no field {n} on {ty}")))?;
                    if std::mem::replace(&mut seen[index], true) {
                        return Err(x.0.error("E_NAME", format!("duplicate field {n}")));
                    }
                    self.want(env, x, &f.ty)?;
                }
                for (f, given) in def.fields.iter().zip(seen) {
                    if !*given && f.default.is_none() {
                        return Err(p.error("E_TYPE", format!("missing {ty}.{}", f.name)));
                    }
                }
                ty.as_str().into()
            }
            Kind::List(xs) => {
                let t = if let Some(t) = hint.and_then(item) {
                    Cow::Borrowed(t)
                } else if let Some(x) = xs.first() {
                    self.infer(env, x, None)?
                } else {
                    return Err(p.error("E_TYPE", "empty list needs a declared list type"));
                };
                if item(&t).is_some() {
                    return Err(p.error("E_TYPE", "wrap nested lists in a record"));
                }
                for x in xs {
                    self.want(env, x, &t)?;
                }
                Cow::Owned(format!("[{t}]"))
            }
            Kind::Matched(args, prepared) => {
                let (data, src, params) = match args.as_slice() {
                    [data, src, params] => (data, src, params),
                    [data, src, params, unit] => {
                        if !matches!(&unit.1, Kind::Lit(Value::String(s)) if s == "groups") {
                            return Err(unit.0.error(
                                "E_TYPE",
                                "use the literal \"groups\" or omit it to count matching rows",
                            ));
                        }
                        (data, src, params)
                    }
                    _ => return Err(p.error("E_TYPE", "wrong argument count for matched")),
                };
                self.want(env, data, "text")?;
                let Kind::Lit(Value::String(query)) = &src.1 else {
                    return Err(src.0.error("E_TYPE", "use a literal JSONL query"));
                };
                let t = self.infer(env, params, None)?;
                let spec = self.resolve(p, &t, true)?;
                // A retained declaration saves preparation, not the check
                // against the parameter record in this revision.
                let validate = |template: &mica_runtime::Template| {
                    let fields: &[_] = match spec.fields.as_slice() {
                        [f] => &[(f.name.as_str(), f.ty.as_str())],
                        fields => &fields
                            .iter()
                            .map(|f| (f.name.as_str(), f.ty.as_str()))
                            .collect::<Vec<_>>(),
                    };
                    mica_runtime::cli::check_matched(template, fields)
                        .map_err(|e| params.0.error("E_SCAN", e.to_string()))
                };
                if let Some(template) = prepared.get() {
                    validate(template)?;
                } else {
                    let template = self
                        .queries
                        .prepare(query)
                        .map_err(|e| src.0.error("E_SCAN", e.to_string()))?;
                    validate(&template)?;
                    prepared.get_or_init(|| template);
                }
                "int".into()
            }
            Kind::Call(name, args) => match (name.as_str(), args.as_slice()) {
                ("append", [xs, x]) => {
                    let t = self.infer(env, xs, hint)?;
                    self.want(
                        env,
                        x,
                        item(&t).ok_or_else(|| p.error("E_TYPE", "append expects a list"))?,
                    )?;
                    t
                }
                ("sorted", [x]) => {
                    self.want(env, x, "[text]")?;
                    "[text]".into()
                }
                ("ascii", [x]) => {
                    self.want(env, x, "text")?;
                    "bool".into()
                }
                ("recover", [a, b]) => {
                    let t = self.infer(env, a, hint)?;
                    self.want(env, b, &t)?;
                    t
                }
                (n, _) if BUILTINS.contains(&n) => {
                    return Err(p.error("E_TYPE", format!("wrong argument count for {name}")))
                }
                _ => {
                    let def = self.resolve(p, name, false)?;
                    if def.fields.len() != args.len() {
                        return Err(p.error(
                            "E_TYPE",
                            format!(
                                "{} expects {} arguments, got {}",
                                name,
                                def.fields.len(),
                                args.len()
                            ),
                        ));
                    }
                    for (arg, f) in args.iter().zip(&def.fields) {
                        self.want(env, arg, &f.ty)?;
                    }
                    def.result.as_str().into()
                }
            },
        })
    }
}
fn lookup<'a>(env: &'a Scope, p: &Pos, n: &str) -> Result<&'a str> {
    env.get(n)
        .ok_or_else(|| p.error("E_NAME", format!("unknown local {n}")))
}
fn expect(p: &Pos, actual: &str, expected: &str) -> Result<()> {
    if actual != expected {
        return Err(p.error("E_TYPE", format!("expected {expected}, found {actual}")));
    }
    Ok(())
}
