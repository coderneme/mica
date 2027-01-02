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
    pub queries: Queries,
    pub defs: Map<String, Def>,
    pub imports: Map<String, Set<String>>,
    pub needs: Map<String, Pos>,
    pub bytes: usize,
}

pub(super) struct Declaration {
    pub pos: Pos,
    // Only the start moves when an earlier line changes width. Both
    // lengths fit in u32 under the application source byte limit.
    pub start: usize,
    signature_len: u32,
    len: u32,
    pub deps: Set<String>,
    pub fields: Vec<Field>,
    pub result: String,
    pub body: Vec<Stmt>,
    pub test: bool,
}

impl Declaration {
    pub fn signature<'a>(&self, files: &'a Sources) -> &'a str {
        &files[self.pos.file.as_str()][self.start..self.start + self.signature_len as usize]
    }

    pub fn source<'a>(&self, files: &'a Sources) -> &'a str {
        &files[self.pos.file.as_str()][self.span()]
    }

    pub fn span(&self) -> std::ops::Range<usize> {
        self.start..self.start + self.len as usize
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
    Matched(Vec<Expr>, std::cell::OnceCell<Query>),
    List(Vec<Expr>),
    Make(String, Vec<(String, Expr)>),
    Binary(String, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
}

// The parser only needs the current raw span and its source position.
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

// One token of lookahead. A lexical error stops the cursor at an empty
// span and is returned even if the parser can finish without that token.
struct Lexer<'a, 'p> {
    tail: &'a str,
    pos: &'p mut Pos,
    text: String,
    error: Option<Box<Fault>>,
}

impl<'a> Lexer<'a, '_> {
    fn next(&mut self) -> Token<'a> {
        let pos = &mut *self.pos;
        let mut tail = self.tail;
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
                    self.error = Some(pos.error("E_PARSE", "expected a closed JSON string"));
                    break;
                };
                self.text = text;
                input.byte_offset()
            } else if ["->", "==", "!=", "<=", ">=", "&&", "||"]
                .iter()
                .any(|s| tail.starts_with(s))
            {
                2
            } else if b"{}()[],;.:+-*=<>!".contains(&c) {
                1
            } else {
                self.error = Some(pos.error("E_PARSE", "unexpected source character"));
                break;
            };
            let word = &tail[..n];
            let token = Token::new(pos, word);
            self.tail = &tail[n..];
            // Outside strings the grammar admits only ASCII tokens.
            pos.column += if c == b'"' { word.chars().count() } else { n } as u32;
            return token;
        }
        self.tail = &tail[..0];
        Token::new(pos, self.tail)
    }
}

struct Parser<'a, 'p> {
    src: &'a str,
    lexer: Lexer<'a, 'p>,
    now: Token<'a>,
    consumed: usize,
    // Byte just past the last consumed token, before any following comments.
    end: usize,
    deps: Set<String>,
}
impl<'a> Parser<'a, '_> {
    fn at(&self) -> Pos {
        Pos {
            file: self.lexer.pos.file.clone(),
            line: self.now.line,
            column: self.now.column,
        }
    }
    fn peek(&self) -> &str {
        self.now.word
    }
    fn take(&mut self) -> &'a str {
        self.consumed += 1;
        let next = self.lexer.next();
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
        if !minus && self.peek().starts_with('"') {
            // Advancing can decode another string. Move this one out first.
            let text = std::mem::take(&mut self.lexer.text);
            self.take();
            return Ok(Value::String(text));
        }
        let word = self.take();
        if !minus {
            match word {
                "true" => return Ok(Value::Bool(true)),
                "false" => return Ok(Value::Bool(false)),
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
        let before = self.consumed;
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
        if self.consumed - before > 256 {
            return Err(lhs.0.error("E_LIMIT", "split expressions over 256 tokens"));
        }
        Ok(lhs)
    }
}

impl Project {
    pub fn parse(&mut self, file: &str, src: &str) -> Result<Map<String, Pos>> {
        let mut imports = Map::new();
        self.parse_part(&mut Pos::start(file), src, 0..src.len(), &mut imports)?;
        let names = self.imports.entry(file.into()).or_default();
        for name in imports.keys() {
            names.insert(name.clone());
        }
        Ok(imports)
    }

    // The parser reads tokens from this part only. Keep offsets relative
    // to the entire file and check duplicate imports across all parts.
    pub fn parse_part(
        &mut self,
        pos: &mut Pos,
        src: &str,
        part: std::ops::Range<usize>,
        imports: &mut Map<String, Pos>,
    ) -> Result<()> {
        let mut lexer = Lexer {
            tail: &src[part],
            pos,
            text: String::new(),
            error: None,
        };
        let now = lexer.next();
        let mut p = Parser {
            src,
            lexer,
            now,
            consumed: 0,
            end: 0,
            deps: Set::new(),
        };
        let result = self.declarations(&mut p, imports);
        // Lexical errors take precedence over earlier syntax errors. On a
        // failed parse, scan the remaining input without building more nodes.
        while !p.peek().is_empty() {
            p.take();
        }
        if let Some(error) = p.lexer.error {
            return Err(error);
        }
        result
    }

    fn declarations(
        &mut self,
        p: &mut Parser<'_, '_>,
        imports: &mut Map<String, Pos>,
    ) -> Result<()> {
        while !p.peek().is_empty() {
            let start = p.now.offset(p.src);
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
                if pos.file.as_str() != "main.mica"
                    || self.needs.insert(name, pos.clone()).is_some()
                {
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
                signature_len: (sig_end - start) as u32,
                len: (p.end - start) as u32,
                pos,
                fields,
                result,
                test,
                body,
                deps: std::mem::take(&mut p.deps),
            };
            self.defs.insert(name, Def::from(def));
        }
        Ok(())
    }
}
