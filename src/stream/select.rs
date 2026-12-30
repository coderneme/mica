//! A local selection produces JSONL. No selected rows enter the job store.
use super::required::{RequiredRows, Value};
use super::{visit, IntTest, Source, Text, COUNT_TAG, MAX_INPUT, ROW_LIMIT};
use crate::plan::{Kind, Selected, Selection};
use crate::JsonIntegers;
use anyhow::{ensure, Context, Result};
use serde::{
    de::{Error, IgnoredAny, MapAccess, Visitor},
    Deserializer, Serialize, Serializer,
};
use smallvec::SmallVec;
use std::{borrow::Cow, collections::HashMap, fmt};

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum Cell<'a> {
    Text(Cow<'a, str>),
    Int(i64),
}

type Cells<'a> = SmallVec<[Option<Cell<'a>>; 4]>;

enum ReadAs<'a> {
    Text(Option<&'a str>),
    Int(Option<IntTest>),
}

struct Column<'a> {
    name: &'a str,
    read: ReadAs<'a>,
    required: Option<usize>,
    seen: bool,
}

// Output fields come first. A filter either tightens an existing slot or
// adds a private one after the output. Check presence in this reusable
// layout so validation-only fields never widen the per-row output buffer.
struct Layout<'a> {
    integers: JsonIntegers,
    required: RequiredRows<'a>,
    index: HashMap<&'a str, usize>,
    fields: Vec<Column<'a>>,
    output_width: usize,
}

impl<'a> Layout<'a> {
    // For short projections a handful of string comparisons avoid a table
    // allocation and a hash for every input key. Count filter-only fields too.
    const LINEAR: usize = 8;

    fn position(
        fields: &[Column<'a>],
        index: &HashMap<&'a str, usize>,
        name: &str,
    ) -> Option<usize> {
        if fields.len() <= Self::LINEAR {
            fields.iter().position(|c| c.name == name)
        } else {
            index.get(name).copied()
        }
    }

    fn new(plan: &'a Selection) -> Self {
        let mut fields = Vec::<Column<'a>>::new();
        let mut index = HashMap::<_, usize>::new();
        let mut add = |name: &'a str, kind: ReadAs<'a>, required: Option<usize>| {
            if let Some(i) = Self::position(&fields, &index, name) {
                fields[i].read = kind;
                if required.is_some() {
                    fields[i].required = required;
                }
            } else {
                if fields.len() == Self::LINEAR {
                    index.extend(fields.iter().enumerate().map(|(i, c)| (c.name, i)));
                }
                if fields.len() >= Self::LINEAR {
                    index.insert(name, fields.len());
                }
                fields.push(Column {
                    name,
                    read: kind,
                    required,
                    seen: false,
                });
            }
        };
        let read = |kind| match kind {
            Kind::Text => ReadAs::Text(None),
            Kind::Int => ReadAs::Int(None),
        };
        for col in &plan.select {
            add(&col.field, read(col.kind), None);
        }
        let required = RequiredRows::new(&plan.filters, |field, slot| {
            add(&field.name, read(field.kind), Some(slot));
        });
        for (field, test) in IntTest::filters(&plan.filters.row) {
            add(field, ReadAs::Int(Some(test)), None);
        }
        for f in &plan.filters.row.equals {
            add(&f.field, ReadAs::Text(Some(&f.value)), None);
        }
        Self {
            integers: plan.filters.input_integers,
            required,
            index,
            fields,
            output_width: plan.select.len(),
        }
    }
}

impl<'de> Visitor<'de> for &mut Layout<'_> {
    type Value = Option<Cells<'de>>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object with the fields selected by the script")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut cells = Cells::from_elem(None, self.output_width);
        let mut keep = true;
        // On wide projections try the column following the last match.
        // Input order can change mid-row. Always verify the decoded name
        // and keep the full index for out-of-order and extra fields.
        let mut next = 0;
        while let Some(Text(name)) = map.next_key()? {
            let i = if self.fields.len() > Layout::LINEAR
                && self.fields.get(next).is_some_and(|c| c.name == name)
            {
                next
            } else if let Some(i) = Layout::position(&self.fields, &self.index, &name) {
                i
            } else {
                map.next_value::<IgnoredAny>()?;
                continue;
            };
            next = i + 1;
            let column = &mut self.fields[i];
            if std::mem::replace(&mut column.seen, true) {
                return Err(M::Error::custom(format_args!("duplicate field .{name}")));
            }
            let cell = match column.read {
                ReadAs::Int(filter) => {
                    let n = self.integers.read(&mut map, &name).map_err(|err| {
                        if self.integers == JsonIntegers::QuoteWide {
                            return err;
                        }
                        M::Error::custom(format_args!(
                            "field .{name} must be a signed 64-bit integer"
                        ))
                    })?;
                    if let Some(slot) = column.required {
                        self.required.observe::<M::Error>(slot, Value::Int(n))?;
                    }
                    keep &= filter.is_none_or(|test| test.matches(n));
                    Cell::Int(n)
                }
                ReadAs::Text(target) => {
                    let Text(s) = map.next_value().map_err(|_| {
                        M::Error::custom(format_args!("field .{name} must be text"))
                    })?;
                    if let Some(slot) = column.required {
                        self.required.observe::<M::Error>(slot, Value::Text(&s))?;
                    }
                    keep &= target.is_none_or(|wanted| s == wanted);
                    Cell::Text(s)
                }
            };
            if let Some(output) = cells.get_mut(i) {
                *output = Some(cell);
            }
        }
        for column in &mut self.fields {
            if !std::mem::take(&mut column.seen) {
                return Err(M::Error::custom(format_args!(
                    "missing field .{}",
                    column.name
                )));
            }
        }
        Ok(keep.then_some(cells))
    }
}

// Sending a selection and checking its decoded values use the same wire
// format, including field order, escaped text and quoted wide integers.
pub(super) fn write_row(
    out: &mut impl std::io::Write,
    fields: &[Selected],
    cells: impl IntoIterator<Item = impl Serialize>,
    integers: JsonIntegers,
) -> Result<()> {
    let names = fields.iter().map(|col| &col.field);
    serde_json::Serializer::with_formatter(&mut *out, integers).collect_map(names.zip(cells))?;
    out.write_all(b"\n")?;
    Ok(())
}

pub(super) fn write_count(out: &mut impl std::io::Write, rows: u64) -> Result<()> {
    serde_json::to_writer(&mut *out, &(COUNT_TAG, rows))?;
    out.write_all(b"\n")?;
    Ok(())
}

pub(super) fn select(
    input: &mut dyn Source,
    plan: &Selection,
    integers: JsonIntegers,
) -> Result<Vec<u8>> {
    let mut layout = Layout::new(plan);
    let integers = plan.output_integers.with_request(integers);
    // Stage only encoded output. A bad last row must not publish a valid prefix.
    let mut output = Vec::new();
    let mut selected = 0u64;
    let scanned = visit(input, plan.filters.input_counted, |line, n| {
        let mut de = serde_json::Deserializer::from_str(line);
        let row = (&mut de)
            .deserialize_map(&mut layout)
            .with_context(|| format!("invalid record at row {n}"))?;
        de.end().with_context(|| format!("extra data at row {n}"))?;
        let compared = layout.required.end_row(n)?;
        if let Some(cells) = row.filter(|_| compared.keep) {
            let start = output.len();
            write_row(&mut output, &plan.select, &cells, integers)?;
            if plan.output_counted {
                ensure!(
                    output.len() - start <= ROW_LIMIT,
                    "selected record too large on row {n}"
                );
                selected += 1;
            }
            ensure!(
                output.len() as u64 <= MAX_INPUT,
                "output budget exceeded on row {n}"
            );
        }
        Ok(())
    })?;
    layout.required.finish(scanned.rows)?;
    if plan.output_counted {
        write_count(&mut output, selected)?;
        ensure!(
            output.len() as u64 <= MAX_INPUT,
            "output budget exceeded at final row count"
        );
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{compile_local, Local};

    fn rows(script: &str, input: &str) -> Result<Vec<u8>> {
        let Local::Rows(plan) = compile_local(script)? else {
            panic!("expected a local selection");
        };
        select(&mut input.as_bytes(), &plan, JsonIntegers::Numbers)
    }

    #[test]
    fn inline_and_wider_selections() {
        let input = br#"{"event_id":9007199254740993,"units":2,"stage":"check","tool":"te\u0073t","duration_ms":50}"#;
        let filters = "jsonl.equals(.stage, \"check\")\njsonl.at_least(.duration_ms, 50)";
        for (columns, spilled, expected) in [
            (
                ".tool: text, .units: int",
                false,
                r#"{"tool":"test","units":2}"#,
            ),
            (
                ".tool: text, .units: int, .event_id: int",
                false,
                r#"{"tool":"test","units":2,"event_id":"9007199254740993"}"#,
            ),
            (
                ".tool: text, .units: int, .event_id: int, .duration_ms: int",
                false,
                r#"{"tool":"test","units":2,"event_id":"9007199254740993","duration_ms":50}"#,
            ),
            (
                ".tool: text, .units: int, .event_id: int, .duration_ms: int, .stage: text",
                true,
                r#"{"tool":"test","units":2,"event_id":"9007199254740993","duration_ms":50,"stage":"check"}"#,
            ),
        ] {
            let source = format!("{filters}\njsonl.select({columns})");
            let Local::Rows(plan) = compile_local(&source).unwrap() else {
                panic!("expected selection");
            };
            let cells = serde_json::Deserializer::from_slice(input)
                .deserialize_map(&mut Layout::new(&plan))
                .unwrap()
                .unwrap();
            assert_eq!(cells.len(), plan.select.len());
            assert_eq!(cells.spilled(), spilled);
            let output = select(&mut &input[..], &plan, JsonIntegers::QuoteWide).unwrap();
            assert_eq!(output, format!("{expected}\n").as_bytes());
            let invalid = [&input[..], b"\n{\"stage\":\"other\",\"duration_ms\":0}"].concat();
            assert!(select(&mut &invalid[..], &plan, JsonIntegers::QuoteWide).is_err());
        }

        // Output order may coincide with the input only for part of a row.
        // A skipped value, an escaped name and a filter-only column can all
        // occur between two selected fields, including on a rejected row.
        let script = "jsonl.at_least(.paid, .due)\njsonl.select(.id:int, .team:text, .paid:int, .n:int, .item:text, .a:int, .b:int, .c:int, \"quote_wide\", \"counted\")";
        let first = r#"{"id":9007199254740993,"extra":[1,{}],"te\u0061m":"X","paid":7,"n":1,"item":"s","a":4,"b":5,"c":6,"due":7}"#;
        let next = r#"{"due":8,"n":2,"item":"t","a":1,"b":2,"c":3,"paid":9,"team":"Y","id":0}"#;
        let skip = next.replace("\"due\":8", "\"due\":10");
        let input = format!("{first}\n{skip}\n{next}");
        let expected = concat!(
            "{\"id\":\"9007199254740993\",\"team\":\"X\",\"paid\":7,\"n\":1,\"item\":\"s\",\"a\":4,\"b\":5,\"c\":6}\n",
            "{\"id\":0,\"team\":\"Y\",\"paid\":9,\"n\":2,\"item\":\"t\",\"a\":1,\"b\":2,\"c\":3}\n",
            "[\"rows\",2]\n"
        );
        assert_eq!(rows(script, &input).unwrap(), expected.as_bytes());
        for (invalid, why) in [
            (
                skip.replace("\"id\":0", r#""id":0,"te\u0061m":"Z""#),
                "duplicate field .team",
            ),
            (skip.replace("\"n\":2,", ""), "missing field .n"),
            (
                skip.replace("\"c\":3", "\"c\":1.5"),
                "field .c must be a signed 64-bit integer",
            ),
        ] {
            let err = rows(script, &format!("{first}\n{invalid}")).unwrap_err();
            let message = format!("{err:#}");
            assert!(
                message.contains("row 2") && message.contains(why),
                "{message}"
            );
        }
    }

    #[test]
    fn ordered_output() {
        let text = format!("{}中文, \"a\"\n", "x".repeat(140));
        let a = serde_json::json!({"name":text, "n":i64::MAX, "extra":[true]});
        let b = serde_json::json!({"name":"", "n":i64::MIN});
        let input = format!("{a}\n{b}\n{a}");
        let out = rows("jsonl.select(.name: text, .n: int)", &input).unwrap();
        let first = format!("{{\"name\":{},\"n\":{}}}\n", a["name"], i64::MAX);
        let second = format!("{{\"name\":\"\",\"n\":{}}}\n", i64::MIN);
        assert_eq!(out, format!("{first}{second}{first}").as_bytes());
    }

    #[test]
    fn check_every_row() {
        let row = "{\"stage\":\"check\",\"n\":1,\"tool\":\"a\"}\n";
        let other = row.replace("check", "other");
        let low = row.replace(":1", ":0");
        for (i, j) in [
            ("jsonl.equals(.stage, \"check\")", "jsonl.at_least(.n, 1)"),
            ("jsonl.at_least(.n, 1)", "jsonl.equals(.stage, \"check\")"),
        ] {
            let script = format!("{i}\n{j}\njsonl.select(.tool: text)");
            assert_eq!(
                rows(&script, &format!("{other}{row}{low}")).unwrap(),
                b"{\"tool\":\"a\"}\n"
            );
            assert!(rows(&script, &low).unwrap().is_empty());
            for bad in [
                r#"{"stage":"other","n":0}"#,
                r#"{"stage":"other","tool":"x"}"#,
                r#"{"stage":"other","n":1.0,"tool":"x"}"#,
                r#"{"stage":"other","n":0,"tool":null}"#,
                r#"{"stage":"other","n":0,"tool":"x","to\u006fl":"y"}"#,
                r#"{"stage":"other","n":0,"n":1,"tool":"x"}"#,
                r#"{"stage":"check","n":1,"tool":"a"} {}"#,
            ] {
                let err = rows(&script, &format!("{row}{bad}")).unwrap_err();
                assert!(err.to_string().contains("row 2"), "{err}");
            }
            assert!(rows(&script, "").is_err());
        }
        let both = "jsonl.equals(.stage, \"check\")\njsonl.at_least(.n, 1)\njsonl.select(.n: int, .stage: text)";
        assert_eq!(
            rows(both, &format!("{row}{other}{low}")).unwrap(),
            b"{\"n\":1,\"stage\":\"check\"}\n"
        );
    }
}
