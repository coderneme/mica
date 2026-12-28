use anyhow::Result;
use serde::{
    de::{DeserializeSeed, Error, MapAccess, Visitor},
    Deserializer, Serialize,
};
use serde_json::ser::{CompactFormatter, Formatter, Serializer};
use std::{
    fmt,
    io::{self, Write},
};

/// JSON representation of integers. Input and output are independent.
/// Either the script or the caller can require quoted wide output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JsonIntegers {
    /// JSON numbers throughout.
    #[default]
    Numbers,
    /// Quote integers outside the range -(2^53 - 1)..=2^53 - 1 as decimal strings.
    QuoteWide,
}

const WIDE: u64 = 1 << 53;

impl JsonIntegers {
    pub(crate) fn with_request(self, requested: Self) -> Self {
        match self {
            Self::QuoteWide => Self::QuoteWide,
            Self::Numbers => requested,
        }
    }

    pub(crate) fn is_numbers(&self) -> bool {
        *self == Self::Numbers
    }

    pub(crate) fn quote(self, magnitude: u64) -> bool {
        self == Self::QuoteWide && magnitude >= WIDE
    }

    pub(crate) fn read<'de, M: MapAccess<'de>>(
        self,
        map: &mut M,
        field: &str,
    ) -> Result<i64, M::Error> {
        match self {
            Self::Numbers => map.next_value(),
            Self::QuoteWide => map.next_value_seed(WideField(field)),
        }
    }

    #[doc(hidden)]
    pub fn encode(self, value: &impl Serialize) -> Result<String> {
        let mut bytes = Vec::with_capacity(128);
        self.write(&mut bytes, value)?;
        Ok(String::from_utf8(bytes)?)
    }

    // Share one serializer for the same plan type across output modes and
    // destinations. Only the writer needs dynamic dispatch.
    pub(crate) fn write(self, out: &mut dyn Write, value: &impl Serialize) -> Result<()> {
        value.serialize(&mut Serializer::with_formatter(out, self))?;
        Ok(())
    }
}

// Parse the two forms emitted by QuoteWide directly from the JSON reader.
// A bare wide number might already have been rounded by a forwarding host.
pub(crate) struct WideField<'a>(pub(crate) &'a str);

impl<'de> DeserializeSeed<'de> for WideField<'_> {
    type Value = i64;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<i64, D::Error> {
        de.deserialize_any(self)
    }
}

impl Visitor<'_> for WideField<'_> {
    type Value = i64;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "a safe integer or quoted wide integer for .{}", self.0)
    }

    fn visit_u64<E: Error>(self, n: u64) -> Result<i64, E> {
        let value = i64::try_from(n).map_err(|_| {
            E::custom(format_args!(
                "field .{} outside signed 64-bit range",
                self.0
            ))
        })?;
        self.visit_i64(value)
    }

    fn visit_i64<E: Error>(self, n: i64) -> Result<i64, E> {
        if n.unsigned_abs() >= WIDE {
            return Err(E::custom(format_args!(
                "field .{} requires quotes around wide integers",
                self.0
            )));
        }
        Ok(n)
    }

    fn visit_str<E: Error>(self, s: &str) -> Result<i64, E> {
        let digits = s.strip_prefix('-').unwrap_or(s);
        if matches!(digits.as_bytes().first(), Some(b'1'..=b'9')) {
            if let Some(n) = s.parse::<i64>().ok().filter(|n| n.unsigned_abs() >= WIDE) {
                return Ok(n);
            }
        }
        Err(E::custom(format_args!(
            "field .{} requires a canonical signed 64-bit decimal outside the safe range when quoted", self.0
        )))
    }
}

impl Formatter for JsonIntegers {
    // A pooled mean may have a wider numerator than any individual sum.
    fn write_i128<W: Write + ?Sized>(&mut self, writer: &mut W, value: i128) -> io::Result<()> {
        if *self == Self::QuoteWide && value.unsigned_abs() >= u128::from(WIDE) {
            write!(writer, "\"{value}\"")
        } else {
            CompactFormatter.write_i128(writer, value)
        }
    }

    fn write_i64<W: Write + ?Sized>(&mut self, writer: &mut W, value: i64) -> io::Result<()> {
        if self.quote(value.unsigned_abs()) {
            write!(writer, "\"{value}\"")
        } else {
            CompactFormatter.write_i64(writer, value)
        }
    }

    fn write_u64<W: Write + ?Sized>(&mut self, writer: &mut W, value: u64) -> io::Result<()> {
        if self.quote(value) {
            write!(writer, "\"{value}\"")
        } else {
            CompactFormatter.write_u64(writer, value)
        }
    }
}
