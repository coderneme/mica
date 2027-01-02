use super::*;
use std::collections::{BTreeMap as Map, BTreeSet as Set};
use std::rc::Rc;

#[derive(Clone, Debug, Serialize)]
pub(super) struct Pos {
    #[serde(serialize_with = "str::serialize")]
    pub file: Rc<String>,
    // Line and column fit in u32 even at the 131072-byte source limit.
    pub line: u32,
    pub column: u32,
}

impl Pos {
    pub fn start(file: &str) -> Self {
        Self {
            file: Rc::new(file.into()),
            line: 1,
            column: 1,
        }
    }
    pub fn error(&self, code: &'static str, message: impl Into<String>) -> Box<Fault> {
        let hint = match code {
            "E_TYPE" => "Match the declared parameter, field or return type.",
            "E_NAME" => "Check spelling, direct imports and local bindings.",
            "E_CAP" => "Check the entry declaration and the host's grant. External effects are unavailable.",
            "E_LIMIT" => "Reduce the workload or ask the host to review the budget.",
            "E_INPUT" => "Supply one JSON value matching the entry record.",
            "E_OUTPUT" => "Return a value readable by the input field under the selected encoding.",
            "E_SCAN" => "Check every JSONL row and the bound query parameters.",
            "E_REJECT" => "Correct the rejected value or handle this rejection with recover.",
            "E_TEST" => "Inspect this test and the functions it calls.",
            "E_ARITH" => "Keep integer calculations inside the signed 64-bit range.",
            "E_MODULE" => "Import the module directly. Keep files beside main.mica or select each import with --module FILE.",
            _ => "Check this declaration and nearby delimiters."
        };
        Box::new(Fault {
            at: self.clone(),
            code,
            message: message.into(),
            hint,
            unresolved: None,
            phase: "static",
            impact: None,
            condition: None,
            difference_path: Vec::new(),
            details: None,
            input_path: (code == "E_INPUT").then(Vec::new),
            output_path: None,
        })
    }
}

pub(super) type Sources = Map<String, String>;

#[derive(Default)]
pub(super) struct Project {
    pub sources: Sources,
    pub defs: Map<String, Def>,
    pub imports: Map<String, Set<String>>,
    pub needs: Map<String, Pos>,
    pub bytes: usize,
}

pub(super) struct Declaration {
    pub pos: Pos,
    // Token boundaries in this declaration's own module.
    start: usize,
    signature_end: usize,
    end: usize,
    pub deps: Set<String>,
    pub fields: Vec<Field>,
    pub result: String,
    pub body: Vec<Stmt>,
    pub test: bool,
}

impl Declaration {
    pub fn signature<'a>(&self, files: &'a Sources) -> &'a str {
        &files[self.pos.file.as_str()][self.start..self.signature_end]
    }

    pub fn source<'a>(&self, files: &'a Sources) -> &'a str {
        &files[self.pos.file.as_str()][self.span()]
    }

    pub fn span(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }

    pub fn record(&self) -> bool {
        self.result.is_empty()
    }
}

pub(super) struct Field {
    pub name: String,
    pub ty: String,
    pub default: Option<Value>,
}

pub(super) struct Stmt(pub Pos, pub Action);
pub(super) enum Action {
    Bind(String, Option<String>, Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    For(String, Expr, Vec<Stmt>),
    Return(Expr),
    Fail(Expr, Option<Box<Expr>>),
}

pub(super) struct Expr(pub Pos, pub Kind);
pub(super) enum Kind {
    Lit(Value),
    Var(String),
    Get(Box<Expr>, String),
    Call(String, Vec<Expr>),
    // Keep only the checked, unbound query. Each evaluation supplies fresh data and arguments.
    Matched(Vec<Expr>, std::cell::OnceCell<Box<mica_runtime::Template>>),
    List(Vec<Expr>),
    Make(String, Vec<(String, Expr)>),
    Binary(String, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
}

// Keep raw spans for diagnostics. Decoded strings are stored separately so other tokens stay small.
struct Token<'a> {
    word: &'a str,
    line: u32,
    column: u32,
}

impl<'a> Token<'a> {
    fn new(pos: &Pos, word: &'a str) -> Self {
        Self {
            word,
            line: pos.line,
            column: pos.column,
        }
    }

    // Every word, including EOF, is a slice of the same input.
    fn offset(&self, src: &str) -> usize {
        self.word.as_ptr().addr() - src.as_ptr().addr()
    }
}

fn lex<'a>(pos: &mut Pos, src: &'a str) -> Result<(Vec<Token<'a>>, Vec<String>)> {
    let mut strings = Vec::new();
    // Start with roughly one token per four bytes. Cap the initial allocation
    // so a long comment or string doesn't reserve space for a large token list.
    let mut tokens = Vec::with_capacity((src.len() / 4).min(256));
    let mut tail = src;
    while !tail.is_empty() {
        let c = tail.as_bytes()[0];
        if c.is_ascii_whitespace() {
            if c == b'\n' {
                pos.line += 1;
                pos.column = 1;
            } else {
                pos.column += 1;
            }
            tail = &tail[1..];
            continue;
        }
        if tail.starts_with("//") {
            tail = &tail[tail.find('\n').unwrap_or(tail.len())..];
            continue;
        }
        let n = if c.is_ascii_alphabetic() || c == b'_' {
            tail.bytes()
                .take_while(|x| x.is_ascii_alphanumeric() || *x == b'_')
                .count()
        } else if c.is_ascii_digit() {
            tail.bytes().take_while(u8::is_ascii_digit).count()
        } else if c == b'"' {
            let mut input = serde_json::Deserializer::from_str(tail).into_iter::<String>();
            let Some(Ok(text)) = input.next() else {
                return Err(pos.error("E_PARSE", "expected a closed JSON string"));
            };
            strings.push(text);
            input.byte_offset()
        } else if ["->", "==", "!=", "<=", ">=", "&&", "||"]
            .iter()
            .any(|s| tail.starts_with(s))
        {
            2
        } else if b"{}()[],;.:+-*=<>!".contains(&c) {
            1
        } else {
            return Err(pos.error("E_PARSE", "unexpected source character"));
        };
        let word = &tail[..n];
        tokens.push(Token::new(pos, word));
        tail = &tail[n..];
        // Outside strings the grammar admits only ASCII tokens.
        pos.column += if c == b'"' { word.chars().count() } else { n } as u32;
    }
    tokens.push(Token::new(pos, tail));
    // The parser keeps the entire token buffer while building the syntax tree.
    tokens.shrink_to_fit();
    Ok((tokens, strings))
}

struct Parser<'a> {
    src: &'a str,
    file: Rc<String>,
    tokens: std::vec::IntoIter<Token<'a>>,
    now: Token<'a>,
    // Consume in source order, including when skipping a reused declaration.
    strings: std::vec::IntoIter<String>,
    // Byte just past the last consumed token, before any following comments.
    end: usize,
    deps: Set<String>,
}
impl<'a> Parser<'a> {
    fn at(&self) -> Pos {
        Pos {
            file: self.file.clone(),
            line: self.now.line,
            column: self.now.column,
        }
    }
    fn peek(&self) -> &str {
        self.now.word
    }
    fn take(&mut self) -> &'a str {
        let next = self.tokens.next().expect("non-EOF token");
        let token = std::mem::replace(&mut self.now, next);
        self.end = token.offset(self.src) + token.word.len();
        token.word
    }
    fn eat(&mut self, w: &str) -> bool {
        if self.peek() == w {
            self.take();
            true
        } else {
            false
        }
    }
    fn need(&mut self, w: &str) -> Result<()> {
        if self.eat(w) {
            Ok(())
        } else {
            Err(self
                .at()
                .error("E_PARSE", format!("expected {w}, found {:?}", self.peek())))
        }
    }
    fn name(&mut self) -> Result<String> {
        self.identifier().map(str::to_owned)
    }
    fn identifier(&mut self) -> Result<&'a str> {
        if !self
            .peek()
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || matches!(
                self.peek(),
                "true"
                    | "false"
                    | "let"
                    | "return"
                    | "for"
                    | "in"
                    | "if"
                    | "else"
                    | "fail"
                    | "fn"
                    | "test"
                    | "record"
                    | "needs"
                    | "import"
            )
        {
            return Err(self.at().error("E_PARSE", "expected an identifier"));
        }
        if self.peek().len() > 80 {
            return Err(self.at().error("E_LIMIT", "name exceeds 80 bytes"));
        }
        Ok(self.take())
    }
    fn ty(&mut self) -> Result<String> {
        let list = self.eat("[");
        let t = self.name()?;
        if !matches!(t.as_str(), "int" | "text" | "bool") {
            self.deps.insert(t.clone());
        }
        if list {
            self.need("]")?;
            Ok(format!("[{t}]"))
        } else {
            Ok(t)
        }
    }
    fn literal(&mut self) -> Result<Value> {
        let pos = self.at();
        let minus = self.eat("-");
        if self.peek().is_empty() {
            return Err(pos.error("E_PARSE", "expected literal"));
        }
        let word = self.take();
        if !minus {
            match word {
                "true" => return Ok(Value::Bool(true)),
                "false" => return Ok(Value::Bool(false)),
                _ if word.starts_with('"') => {
                    return Ok(Value::String(self.strings.next().expect("lexed string")));
                }
                _ => {}
            }
        }
        let invalid = || pos.error("E_PARSE", "expected text, bool or signed 64-bit integer");
        // The lexer separates the sign from decimal digits. As in JSON,
        // reject leading zeroes and keep -0 outside the integer domain.
        if word.starts_with('0') && (minus || word.len() != 1) {
            return Err(invalid());
        }
        let signed = minus.then(|| format!("-{word}"));
        signed
            .as_deref()
            .unwrap_or(word)
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| invalid())
    }
    fn fields(&mut self, record: bool) -> Result<Vec<Field>> {
        let end = if record { "}" } else { ")" };
        self.need(if record { "{" } else { "(" })?;
        // Check a bounded prefix in the field list itself. Only longer lists
        // need a separate index, which holds names after that prefix.
        const DIRECT: usize = 4;
        let mut fields = Vec::<Field>::new();
        let mut rest = Set::new();
        while !self.eat(end) {
            let pos = self.at();
            let name = self.identifier()?;
            if fields.iter().take(DIRECT).any(|f| f.name == name)
                || (fields.len() >= DIRECT && !rest.insert(name))
            {
                return Err(pos.error("E_NAME", "duplicate field or parameter"));
            }
            self.need(":")?;
            let ty = self.ty()?;
            let default = if record && self.eat("=") {
                Some(self.literal()?)
            } else {
                None
            };
            fields.push(Field {
                name: name.into(),
                ty,
                default,
            });
            if !self.eat(",") {
                self.need(end)?;
                break;
            }
        }
        Ok(fields)
    }
    fn block(&mut self, d: usize) -> Result<Vec<Stmt>> {
        if d > 24 {
            return Err(self.at().error("E_LIMIT", "block nesting exceeds 24"));
        }
        self.need("{")?;
        let mut body = Vec::new();
        while !self.eat("}") {
            let pos = self.at();
            let action = if self.eat("if") {
                let cond = self.expr(0, 0)?;
                let yes = self.block(d + 1)?;
                let no = if self.eat("else") {
                    self.block(d + 1)?
                } else {
                    vec![]
                };
                Action::If(cond, yes, no)
            } else if self.eat("for") {
                let var = self.name()?;
                self.need("in")?;
                Action::For(var, self.expr(0, 0)?, self.block(d + 1)?)
            } else {
                let a = if self.eat("return") {
                    Action::Return(self.expr(0, 0)?)
                } else if self.eat("fail") {
                    let message = self.expr(0, 0)?;
                    let details = if self.eat(",") {
                        Some(Box::new(self.expr(0, 0)?))
                    } else {
                        None
                    };
                    Action::Fail(message, details)
                } else {
                    let declare = self.eat("let");
                    let var = self.name()?;
                    let ty = if declare {
                        self.need(":")?;
                        Some(self.ty()?)
                    } else {
                        None
                    };
                    self.need("=")?;
                    Action::Bind(var, ty, self.expr(0, 0)?)
                };
                self.need(";")?;
                a
            };
            body.push(Stmt(pos, action));
        }
        Ok(body)
    }
    fn args(&mut self, end: &str, d: usize) -> Result<Vec<Expr>> {
        let mut xs = vec![];
        while !self.eat(end) {
            xs.push(self.expr(0, d + 1)?);
            if !self.eat(",") {
                self.need(end)?;
                break;
            }
        }
        Ok(xs)
    }
    fn expr(&mut self, min: u8, d: usize) -> Result<Expr> {
        let pos = self.at();
        let before = self.tokens.len();
        if d > 32 {
            return Err(pos.error("E_LIMIT", "expression nesting exceeds 32"));
        }
        let kind = if self.eat("(") {
            let inner = self.expr(0, d + 1)?;
            self.need(")")?;
            inner.1
        } else if self.eat("[") {
            Kind::List(self.args("]", d)?)
        } else if self.eat("!") {
            Kind::Not(Box::new(self.expr(7, d + 1)?))
        } else if self
            .peek()
            .starts_with(|c: char| c.is_ascii_digit() || c == '"')
            || matches!(self.peek(), "-" | "false" | "true")
        {
            Kind::Lit(self.literal()?)
        } else {
            let name = self.name()?;
            if self.eat("(") {
                self.deps.insert(name.clone());
                let args = self.args(")", d)?;
                if name == "matched" {
                    Kind::Matched(args, Default::default())
                } else {
                    Kind::Call(name, args)
                }
            } else if name.as_bytes()[0].is_ascii_uppercase() && self.eat("{") {
                self.deps.insert(name.clone());
                let mut fields = vec![];
                while !self.eat("}") {
                    let key = self.name()?;
                    self.need(":")?;
                    fields.push((key, self.expr(0, d + 1)?));
                    if !self.eat(",") {
                        self.need("}")?;
                        break;
                    }
                }
                Kind::Make(name, fields)
            } else {
                Kind::Var(name)
            }
        };
        let mut lhs = Expr(pos, kind);
        let mut count = d;
        loop {
            let prec = match self.peek() {
                "." => 8,
                "*" => 6,
                "+" | "-" => 5,
                "<" | ">" | "<=" | ">=" => 4,
                "==" | "!=" => 3,
                "&&" => 2,
                "||" => 1,
                _ => break,
            };
            if prec < min {
                break;
            }
            let at = self.at();
            count += 1;
            if count > 32 {
                return Err(at.error("E_LIMIT", "expression too long"));
            }
            let op = self.take();
            lhs = if op == "." {
                Expr(at, Kind::Get(Box::new(lhs), self.name()?))
            } else {
                Expr(
                    at,
                    Kind::Binary(
                        op.into(),
                        Box::new(lhs),
                        Box::new(self.expr(prec + 1, count)?),
                    ),
                )
            };
        }
        // Parentheses can make several short chains into one deep tree.
        if before - self.tokens.len() > 256 {
            return Err(lhs.0.error("E_LIMIT", "split expressions over 256 tokens"));
        }
        Ok(lhs)
    }
}

impl Project {
    pub fn parse(&mut self, file: &str, src: &str) -> Result<Map<String, Pos>> {
        self.parse_with(file, src, |_| None)
    }

    pub fn parse_with(
        &mut self,
        file: &str,
        src: &str,
        mut reuse: impl FnMut(&Pos) -> Option<Def>,
    ) -> Result<Map<String, Pos>> {
        let mut pos = Pos::start(file);
        let (tokens, strings) = lex(&mut pos, src)?;
        let mut tokens = tokens.into_iter();
        let now = tokens.next().unwrap();
        let mut p = Parser {
            src,
            file: pos.file,
            tokens,
            strings: strings.into_iter(),
            now,
            end: 0,
            deps: Set::new(),
        };
        let mut imports = Map::new();
        while !p.peek().is_empty() {
            let start = p.now.offset(src);
            let pos = p.at();
            if p.eat("import") {
                let id = p.name()?;
                if imports.insert(format!("{id}.mica"), pos.clone()).is_some() {
                    return Err(pos.error("E_MODULE", "duplicate import"));
                }
                p.need(";")?;
                continue;
            }
            if p.eat("needs") {
                let name = p.name()?;
                if file != "main.mica" || self.needs.insert(name, pos.clone()).is_some() {
                    return Err(pos.error("E_CAP", "declare each capability once in main.mica"));
                }
                p.need(";")?;
                continue;
            }
            let record = p.eat("record");
            let test = !record && p.eat("test");
            if !test && !record {
                p.need("fn")?;
            }
            let name = p.name()?;
            if self.defs.contains_key(&name)
                || BUILTINS.contains(&name.as_str())
                || matches!(name.as_str(), "int" | "bool" | "text")
            {
                return Err(pos.error("E_NAME", format!("duplicate or reserved name {name}")));
            }
            if let Some(def) = reuse(&pos).filter(|d| d.start == start) {
                // The caller matched the whole declaration at these offsets.
                // It ends with a brace. Advance both lexer streams together.
                while p.end < def.end {
                    if p.take().starts_with('"') {
                        p.strings.next().expect("lexed string");
                    }
                }
                self.defs.insert(name, def);
                continue;
            }
            if record && !name.as_bytes()[0].is_ascii_uppercase() {
                return Err(pos.error("E_NAME", "record names start with a capital"));
            }
            let fields = if test { vec![] } else { p.fields(record)? };
            let result = if test {
                "bool".into()
            } else if record {
                String::new()
            } else {
                p.need("->")?;
                p.ty()?
            };
            let sig_end = p.end;
            let body = if record { vec![] } else { p.block(0)? };
            let def = Declaration {
                start,
                signature_end: sig_end,
                end: p.end,
                pos,
                fields,
                result,
                test,
                body,
                deps: std::mem::take(&mut p.deps),
            };
            self.defs.insert(name, Def::from(def));
        }
        let names = self.imports.entry(file.into()).or_default();
        for name in imports.keys() {
            names.insert(name.clone());
        }
        Ok(imports)
    }
}
