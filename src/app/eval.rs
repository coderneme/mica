//! Only value transformations run here. The CLI grants a single request.
use super::*;
use serde::de::{self, Deserialize, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

// A call never outlives the checked program that owns its binding names.
type Env<'a, 'v> = BTreeMap<&'a str, Cow<'v, Value>>;

// Do not let a JSON map silently discard an earlier ID, parameter or operation.
struct Object<'a>(BTreeMap<String, &'a RawValue>);
impl<'de> Deserialize<'de> for Object<'de> {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = Object<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a record")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some((name, v)) = map.next_entry::<String, &RawValue>()? {
                    if out.insert(name, v).is_some() {
                        return Err(de::Error::custom("duplicate field"));
                    }
                }
                Ok(Object(out))
            }
        }
        d.deserialize_map(Fields)
    }
}

// Only a failed test comparison needs this walk. The checked operands share
// one type, so records have identical, fully populated fields. Retain no values.
#[cold]
fn difference_path(left: &Value, right: &Value) -> Vec<Value> {
    fn visit(left: &Value, right: &Value, path: &mut Vec<Value>) -> bool {
        match (left, right) {
            (Value::Object(a), Value::Object(b)) => {
                for (key, value) in a {
                    if visit(value, &b[key], path) {
                        path.push(key.as_str().into());
                        return true;
                    }
                }
            }
            (Value::Array(a), Value::Array(b)) => {
                for (i, (x, y)) in a.iter().zip(b).enumerate() {
                    if visit(x, y, path) {
                        path.push(i.into());
                        return true;
                    }
                }
                if a.len() != b.len() {
                    path.push(a.len().min(b.len()).into());
                    return true;
                }
            }
            _ => return left != right,
        }
        false
    }

    let mut path = Vec::new();
    visit(left, right, &mut path);
    path.reverse();
    path
}

pub(super) struct Machine<'a> {
    pub project: &'a Project,
    pub limits: &'a Args,
    pub steps: usize,
    pub depth: usize,
    pub false_at: Option<(&'a Pos, Vec<Value>)>,
    calls: usize,
    frames: usize,
    work: usize,
}

impl<'a> Machine<'a> {
    pub fn new(project: &'a Project, limits: &'a Args) -> Self {
        Self {
            project,
            limits,
            steps: 0,
            depth: 0,
            false_at: None,
            calls: 0,
            frames: 0,
            work: 0,
        }
    }
    fn tick(&mut self, p: &Pos) -> Result<()> {
        self.steps += 1;
        if self.steps > self.limits.steps {
            return Err(p.error("E_LIMIT", "step budget exceeded"));
        }
        Ok(())
    }
    fn charge(&mut self, p: &Pos, size: usize) -> Result<()> {
        self.work += size;
        if self.work > 64 * 1024 * 1024 {
            return Err(p.error("E_LIMIT", "value or scan work exceeds 64 MiB"));
        }
        Ok(())
    }
    fn account(&mut self, p: &Pos, v: &Value, level: usize) -> Result<()> {
        if level > 32 {
            return Err(p.error("E_LIMIT", "value nesting exceeds 32"));
        }
        self.charge(p, 32)?;
        match v {
            Value::String(s) => self.charge(p, s.len())?,
            Value::Array(xs) => {
                for x in xs {
                    self.account(p, x, level + 1)?;
                }
            }
            Value::Object(o) => {
                for (k, x) in o {
                    self.charge(p, k.len())?;
                    self.account(p, x, level + 1)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    pub fn input(&mut self, p: &Pos, raw: &str, t: &str, level: usize) -> Result<Value> {
        if level > 32 {
            return Err(p.error("E_LIMIT", "input nesting exceeds 32"));
        }
        let bad = |e: serde_json::Error| p.error("E_INPUT", format!("expected {t}: {e}"));
        let val = match t {
            "int" => Value::from(serde_json::from_str::<i64>(raw).map_err(bad)?),
            "text" => Value::from(serde_json::from_str::<String>(raw).map_err(bad)?),
            "bool" => Value::from(serde_json::from_str::<bool>(raw).map_err(bad)?),
            _ if check::item(t).is_some() => {
                let elem = check::item(t).unwrap();
                let xs: Vec<&RawValue> = serde_json::from_str(raw).map_err(bad)?;
                let mut values = Vec::new();
                for x in xs {
                    let value = self
                        .input(p, x.get(), elem, level + 1)
                        .map_err(|e| e.at_input(values.len()))?;
                    values.push(value);
                }
                Value::Array(values)
            }
            _ => {
                let Object(mut fields) = serde_json::from_str(raw).map_err(bad)?;
                let def = &self.project.defs[t];
                let mut result = serde_json::Map::new();
                for f in &def.fields {
                    let v = if let Some(x) = fields.remove(&f.name) {
                        self.input(&def.pos, x.get(), &f.ty, level + 1)
                            .map_err(|e| e.at_input(f.name.as_str()))?
                    } else if let Some(default) = &f.default {
                        self.account(&def.pos, default, 0)?;
                        default.clone()
                    } else {
                        return Err(def
                            .pos
                            .error("E_INPUT", format!("missing {t}.{}", f.name))
                            .at_input(f.name.as_str()));
                    };
                    self.charge(&def.pos, 32 + f.name.len())?;
                    result.insert(f.name.clone(), v);
                }
                if !fields.is_empty() {
                    return Err(def.pos.error("E_INPUT", format!("unknown field on {t}")));
                }
                Value::Object(result)
            }
        };
        self.charge(p, 32)?;
        Ok(val)
    }
    pub fn call(&mut self, p: &Pos, name: &str, args: Vec<Cow<'_, Value>>) -> Result<Value> {
        if self.calls >= self.limits.depth {
            return Err(p.error("E_LIMIT", "call depth exceeded"));
        }
        self.calls += 1;
        self.depth = self.depth.max(self.calls);
        let def = &self.project.defs[name];
        let mut env = def
            .fields
            .iter()
            .zip(args)
            .map(|(f, v)| (f.name.as_str(), v))
            .collect();
        let result = self.block(&mut env, &def.body);
        self.calls -= 1;
        result?.ok_or_else(|| p.error("E_TYPE", "no return value"))
    }
    fn block(&mut self, env: &mut Env<'a, '_>, body: &'a [Stmt]) -> Result<Option<Value>> {
        if let Some(Stmt(p, _)) = body.first() {
            if self.frames >= 80 {
                return Err(p.error("E_LIMIT", "block stack exhausted"));
            }
        }
        self.frames += 1;
        let result = self.statements(env, body);
        self.frames -= 1;
        result
    }
    fn statements(&mut self, env: &mut Env<'a, '_>, body: &'a [Stmt]) -> Result<Option<Value>> {
        for Stmt(p, s) in body {
            self.tick(p)?;
            match s {
                Action::Bind(name, _, x) => {
                    let v = self.expr(env, x)?;
                    env.insert(name, Cow::Owned(v));
                }
                Action::Return(x) => return self.expr(env, x).map(Some),
                Action::Fail(x, details) => {
                    let message = self.expr(env, x)?;
                    let s = message.as_str().unwrap();
                    let mut error = p.error("E_REJECT", if s.is_empty() { "rejected" } else { s });
                    if let Some(expr) = details {
                        error.details = Some(self.expr(env, expr)?);
                    }
                    return Err(error);
                }
                Action::If(c, a, b) => {
                    let branch = if self.expr(env, c)? == true { a } else { b };
                    if let Some(v) = self.block(env, branch)? {
                        return Ok(Some(v));
                    }
                }
                Action::For(name, x, body) => {
                    let Value::Array(xs) = self.expr(env, x)? else {
                        unreachable!()
                    };
                    for v in xs {
                        self.tick(p)?;
                        env.insert(name, Cow::Owned(v));
                        if let Some(v) = self.block(env, body)? {
                            return Ok(Some(v));
                        }
                    }
                    env.remove(name.as_str());
                }
            }
        }
        for stmt in body {
            if let Action::Bind(n, Some(_), _) = &stmt.1 {
                env.remove(n.as_str());
            }
        }
        Ok(None)
    }
    fn check_expr(&mut self, p: &Pos) -> Result<()> {
        self.tick(p)?;
        if self.frames >= 80 {
            return Err(p.error("E_LIMIT", "expression stack exhausted"));
        }
        Ok(())
    }
    // The caller cannot mutate its locals during a call. Rebinding a parameter
    // replaces only the callee's slot. Charge the same read even when borrowing.
    fn argument<'v>(&mut self, env: &'v Env<'_, '_>, x: &'a Expr) -> Result<Cow<'v, Value>> {
        if let Kind::Var(name) = &x.1 {
            self.check_expr(&x.0)?;
            let value = env[name.as_str()].as_ref();
            self.account(&x.0, value, 0)?;
            Ok(Cow::Borrowed(value))
        } else {
            self.expr(env, x).map(Cow::Owned)
        }
    }
    fn expr(&mut self, env: &Env<'_, '_>, x: &'a Expr) -> Result<Value> {
        self.check_expr(&x.0)?;
        self.frames += 1;
        let result = self.eval(env, x);
        self.frames -= 1;
        if self.limits.action == Mode::Test && matches!(result, Ok(Value::Bool(false))) {
            // Equality records its own location while both operands are available.
            // Conjunction and direct calls forward the deciding expression.
            match &x.1 {
                Kind::Binary(op, ..) if op == "&&" || op == "==" => {}
                Kind::Call(n, _) if n == "recover" || self.project.defs.contains_key(n) => {}
                _ => self.false_at = Some((&x.0, Vec::new())),
            }
        }
        result
    }
    fn eval(&mut self, env: &Env<'_, '_>, Expr(p, k): &'a Expr) -> Result<Value> {
        Ok(match k {
            Kind::Lit(v) => {
                self.account(p, v, 0)?;
                v.clone()
            }
            Kind::Var(n) => {
                let value = env[n.as_str()].as_ref();
                self.account(p, value, 0)?;
                value.clone()
            }
            Kind::Get(x, f) => match self.argument(env, x)? {
                Cow::Borrowed(record) => record[f].clone(),
                Cow::Owned(mut record) => record[f].take(),
            },
            Kind::Not(x) => Value::Bool(self.expr(env, x)? == false),
            Kind::List(xs) => Value::Array(
                xs.iter()
                    .map(|x| self.expr(env, x))
                    .collect::<Result<_>>()?,
            ),
            Kind::Make(name, fields) => {
                let mut out = serde_json::Map::new();
                for (f, x) in fields {
                    out.insert(f.clone(), self.expr(env, x)?);
                }
                for f in &self.project.defs[name].fields {
                    if !out.contains_key(&f.name) {
                        let v = f.default.as_ref().unwrap();
                        self.account(p, v, 0)?;
                        out.insert(f.name.clone(), v.clone());
                    }
                }
                let v = Value::Object(out);
                self.account(p, &v, 0)?;
                v
            }
            Kind::Binary(op, a, b) => {
                let lhs = self.expr(env, a)?;
                if (op == "&&" && lhs == false) || (op == "||" && lhs == true) {
                    return Ok(lhs);
                }
                let rhs = self.expr(env, b)?;
                match op.as_str() {
                    "==" => {
                        let equal = lhs == rhs;
                        if !equal && self.limits.action == Mode::Test {
                            self.false_at = Some((p, difference_path(&lhs, &rhs)));
                        }
                        Value::Bool(equal)
                    }
                    "!=" => Value::Bool(lhs != rhs),
                    "&&" | "||" => rhs,
                    _ => {
                        let (x, y) = (lhs.as_i64().unwrap(), rhs.as_i64().unwrap());
                        let n = match op.as_str() {
                            "<" => return Ok(Value::Bool(x < y)),
                            ">" => return Ok(Value::Bool(x > y)),
                            "<=" => return Ok(Value::Bool(x <= y)),
                            ">=" => return Ok(Value::Bool(x >= y)),
                            "+" => x.checked_add(y),
                            "-" => x.checked_sub(y),
                            "*" => x.checked_mul(y),
                            _ => unreachable!(),
                        };
                        Value::from(n.ok_or_else(|| p.error("E_ARITH", "integer overflow"))?)
                    }
                }
            }
            Kind::Matched(xs, prepared) => {
                let rows = self.expr(env, &xs[0])?;
                let query = self.expr(env, &xs[1])?;
                let params = self.expr(env, &xs[2])?;
                // Charge the optional literal just like other arguments.
                if let Some(unit) = xs.get(3) {
                    self.expr(env, unit)?;
                }
                let data = rows.as_str().unwrap();
                let values = params
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| match v {
                        Value::String(text) => format!("{k}={text}"),
                        _ => format!("{k}={v}"),
                    })
                    .collect::<Vec<_>>();
                let pairs = values.iter().map(String::as_str).collect::<Vec<_>>();
                self.charge(p, data.len() + query.as_str().unwrap().len())?;
                let counts = prepared
                    .get()
                    .expect("checked matched call")
                    .bind(&pairs)
                    .and_then(|q| q.counts(data.as_bytes()))
                    .map_err(|e| p.error("E_SCAN", format!("{e:#}")))?;
                if xs.len() == 4 {
                    Value::from(counts.groups)
                } else {
                    Value::from(counts.matched)
                }
            }
            Kind::Call(n, xs) if n == "recover" => match self.expr(env, &xs[0]) {
                Err(e) if e.code == "E_REJECT" => self.expr(env, &xs[1])?,
                other => other?,
            },
            Kind::Call(n, xs) => {
                let mut args = xs
                    .iter()
                    .map(|x| self.argument(env, x))
                    .collect::<Result<Vec<_>>>()?;
                match n.as_str() {
                    "append" => {
                        let v = args.pop().unwrap().into_owned();
                        let mut list = args.pop().unwrap().into_owned();
                        list.as_array_mut().unwrap().push(v);
                        self.account(p, &list, 0)?;
                        list
                    }
                    "ascii" => Value::Bool(args[0].as_str().unwrap().is_ascii()),
                    "sorted" => {
                        let mut list = args.pop().unwrap().into_owned();
                        list.as_array_mut()
                            .unwrap()
                            .sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                        list
                    }
                    _ => self.call(p, n, args)?,
                }
            }
        })
    }
}
