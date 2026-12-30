//! Bind a call to the exact bytes approved by the host. Hash below the
//! scanner's buffer so the data being checked is the data being processed.
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    io::{self, Read},
    str::FromStr,
};

/// One nonempty JSONL source in an ordered scan. The optional digest covers
/// this source alone, including its own line endings.
pub struct InputPart<R> {
    pub reader: R,
    pub expected: Option<InputSha256>,
}

impl<R> InputPart<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            expected: None,
        }
    }
}

// A complete slice can lend its bytes directly to the normal row checks.
pub(crate) struct Inline<'a>(pub(crate) &'a [u8]);
pub(crate) enum Block<'a> {
    Stream(&'a mut dyn Read),
    Bytes(&'a [u8]),
}

impl Source for Inline<'_> {
    fn each(&mut self, scan: &mut dyn FnMut(Block<'_>) -> Result<()>) -> Result<()> {
        scan(Block::Bytes(self.0))
    }
}

// Dispatch at the input boundary so all sources share the same row loop.
pub(crate) trait Source {
    // Only a lookup by stored receipt can verify the original measure
    // behind a set of positional totals. Ordinary JSONL cannot do this.
    fn approved_partials(&self) -> bool {
        false
    }

    fn each(&mut self, scan: &mut dyn FnMut(Block<'_>) -> Result<()>) -> Result<()>;
}

impl<R: Read> Source for R {
    fn each(&mut self, scan: &mut dyn FnMut(Block<'_>) -> Result<()>) -> Result<()> {
        scan(Block::Stream(self))
    }
}

pub const MAX_PARTS: usize = 100;

// Open at most one file at a time. Finish and verify a part before asking
// the host for the next reader. Never let a JSON value span two inputs.
pub(crate) struct Parts<'a, I> {
    pub inputs: I,
    pub receipts: Option<&'a mut Vec<InputSha256>>,
}

impl<R: Read, I: Iterator<Item = Result<InputPart<R>>>> Source for Parts<'_, I> {
    fn each(&mut self, scan: &mut dyn FnMut(Block<'_>) -> Result<()>) -> Result<()> {
        let mut count = 0;
        for input in &mut self.inputs {
            count += 1;
            ensure!(count <= MAX_PARTS, "expected 1..{MAX_PARTS} inputs");
            let consume = || {
                let InputPart {
                    mut reader,
                    expected,
                } = input?;
                if self.receipts.is_none() && expected.is_none() {
                    return scan(Block::Stream(&mut reader));
                }
                let ((), digest) = hashed(&mut reader, |r| scan(Block::Stream(r)))?;
                if let Some(expected) = expected {
                    expected.check(&digest)?;
                }
                if let Some(list) = &mut self.receipts {
                    list.push(digest);
                }
                Ok(())
            };
            consume().with_context(|| format!("input part {count}"))?;
        }
        ensure!(count > 0, "expected 1..{MAX_PARTS} inputs");
        Ok(())
    }
}

/// SHA-256 of an input or selection, including whitespace and line endings.
/// Obtain the expected value independently of the copy about to be scanned.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct InputSha256(String);

impl InputSha256 {
    /// Record the exact bytes before handing them to another process.
    pub fn of(bytes: &[u8]) -> Self {
        Self(format!("{:x}", Sha256::digest(bytes)))
    }

    // Feed the canonical list directly to the hasher. Local runs do not
    // need to keep a second, serialized copy of the whole input list.
    pub(crate) fn of_json(value: &impl serde::Serialize) -> Result<Self> {
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, value)?;
        Ok(Self(format!("{:x}", hash.finalize())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[doc(hidden)]
    pub fn check(&self, actual: &Self) -> Result<()> {
        ensure!(self == actual, "input SHA-256 mismatch");
        Ok(())
    }
}

impl fmt::Display for InputSha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for InputSha256 {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(Self(s.to_ascii_lowercase()))
        } else {
            Err("expected 64 hexadecimal digits for input SHA-256")
        }
    }
}

struct Hashing<'a> {
    input: &'a mut dyn Read,
    hash: Sha256,
}

impl Read for Hashing<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

// These internal scanners drain the input on success. They only return staged
// results, so a mismatch can never release a valid prefix.
pub(crate) fn hashed<T>(
    input: &mut dyn Read,
    scan: impl FnOnce(&mut dyn Read) -> Result<T>,
) -> Result<(T, InputSha256)> {
    let mut reader = Hashing {
        input,
        hash: Sha256::new(),
    };
    let output = scan(&mut reader)?;
    Ok((output, InputSha256(format!("{:x}", reader.hash.finalize()))))
}

pub(crate) fn verified<T>(
    input: &mut dyn Read,
    expected: &InputSha256,
    scan: impl FnOnce(&mut dyn Read) -> Result<T>,
) -> Result<T> {
    let (output, actual) = hashed(input, scan)?;
    expected.check(&actual)?;
    Ok(output)
}
