//! Read calls directly from the script. A newline ends a statement only
//! outside the call. Preserve physical line numbers for every operand.
use anyhow::{bail, ensure, Context, Result};
use smallvec::SmallVec;
use std::borrow::Cow;

// Keep one newline for every whole-line comment, including inside calls.
// The original source still determines the byte budget and job identity.
pub(super) fn without_comments(source: &str) -> Cow<'_, str> {
    if !source.contains('#') || !source.lines().any(|s| s.trim_start().starts_with('#')) {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        if line.trim_start().starts_with('#') {
            if line.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    Cow::Owned(out)
}

// Count physical lines as we consume leading whitespace. LF advances
// the line once in both LF and CRLF input.
fn skip_space<'a>(s: &'a str, line: &mut usize) -> &'a str {
    s.trim_start_matches(|ch: char| {
        if ch == '\n' {
            *line += 1;
        }
        ch.is_whitespace()
    })
}

fn breaks(s: &str) -> usize {
    s.bytes().filter(|&b| b == b'\n').count()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Arg<'a> {
    pub text: &'a str,
    pub line: usize,
}

impl<'a> Arg<'a> {
    pub fn new(s: &'a str, mut line: usize) -> Self {
        let text = skip_space(s, &mut line);
        Self {
            text: text.trim_end(),
            line,
        }
    }

    pub fn inside(self, prefix: &str, suffix: char) -> Option<Self> {
        let rest = self.text.strip_prefix(prefix)?.strip_suffix(suffix)?;
        Some(Self::new(rest, self.line))
    }

    pub fn split(self, separator: &str) -> Option<(Self, Self)> {
        let (left, right) = self.text.split_once(separator)?;
        Some((
            Self::new(left, self.line),
            Self::new(right, self.line + breaks(left)),
        ))
    }

    // Parse nested arguments with the same quote, delimiter and physical
    // line rules as the outer call. A single operand cannot hold two calls.
    pub fn call(self) -> Result<Call<'a>> {
        let mut calls = Calls::new(self.text, self.line);
        let call = calls
            .next()?
            .with_context(|| format!("line {}: expected a call", self.line))?;
        ensure!(
            calls.rest.is_empty(),
            "line {}: expected one call",
            self.line
        );
        Ok(call)
    }

    // Only used for plain selector lists and host field declarations.
    pub fn fields(self) -> impl Iterator<Item = Self> {
        let mut line = self.line;
        self.text.split(',').map(move |part| {
            let field = Self::new(part, line);
            line += breaks(part);
            field
        })
    }
}

pub(super) struct Call<'a> {
    pub line: usize,
    pub head: &'a str,
    pub args: SmallVec<[Arg<'a>; 6]>,
}

pub(super) struct Calls<'a> {
    // Always positioned at the next statement or the end of the script.
    rest: &'a str,
    line: usize,
}

impl<'a> Calls<'a> {
    pub fn new(source: &'a str, mut line: usize) -> Self {
        Self {
            rest: skip_space(source, &mut line),
            line,
        }
    }

    pub fn starts_with(&self, prefix: &str) -> bool {
        self.rest.starts_with(prefix)
    }

    pub fn next(&mut self) -> Result<Option<Call<'a>>> {
        let text = self.rest;
        if text.is_empty() {
            return Ok(None);
        }
        let line = self.line;
        let open = text
            .find(['(', '\n'])
            .filter(|&i| text.as_bytes()[i] == b'(')
            .with_context(|| format!("line {line}: expected a tool call"))?;
        let head = text[..open].trim_end();
        let mut args = SmallVec::new();
        let mut nested = SmallVec::<[(u8, usize); 2]>::new();
        let mut start = open + 1;
        let mut arg_line = line;
        let (mut quoted, mut escaped) = (false, false);
        for (i, b) in text.bytes().enumerate().skip(start) {
            if quoted {
                ensure!(
                    b != b'\n',
                    "line {}: a JSON string cannot cross a newline",
                    self.line
                );
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    quoted = false;
                }
                continue;
            }
            match b {
                b'\n' => self.line += 1,
                b'"' => quoted = true,
                b'[' => nested.push((b']', self.line)),
                b'(' => nested.push((b')', self.line)),
                b',' | b')' if nested.is_empty() => {
                    let arg = Arg::new(&text[start..i], arg_line);
                    // An empty list has zero operands. A comma always
                    // requires a nonempty operand on each side.
                    if arg.text.is_empty() {
                        ensure!(
                            b == b')' && args.is_empty(),
                            "line {}, argument {}: empty argument",
                            arg.line,
                            args.len() + 1
                        );
                    } else {
                        args.push(arg);
                    }
                    if b == b')' {
                        // Skip whitespace once. Another call must start on a later line.
                        let next = Self::new(&text[i + 1..], self.line);
                        ensure!(
                            next.rest.is_empty() || next.line > self.line,
                            "line {}: unexpected text after call",
                            self.line
                        );
                        *self = next;
                        return Ok(Some(Call { line, head, args }));
                    }
                    start = i + 1;
                    arg_line = self.line;
                }
                b']' | b')' => {
                    let Some((expected, _)) = nested.pop() else {
                        bail!("line {}: unexpected ]", self.line);
                    };
                    ensure!(
                        b == expected,
                        "line {}: expected {}",
                        self.line,
                        char::from(expected)
                    );
                }
                _ => {}
            }
        }
        ensure!(!quoted, "line {}: unterminated JSON string", self.line);
        let (end, opened) = nested.pop().unwrap_or((b')', line));
        bail!("line {opened}: missing {}", char::from(end))
    }
}
