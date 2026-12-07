//! Translation exchange: the translatable text of a collection as units
//! (item, field, source text, target text), written to and read from
//! XLIFF 1.2 or CSV, so translators can work in their own tools.
//!
//! XLIFF is read with a tokenizer that never expands entities: a document
//! with a DTD is refused, and only the five predefined entities and numeric
//! character references are decoded. Units carry plain text only; inline
//! markup inside a target is refused rather than guessed at.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::schema::{Collection, Field, FieldType};

/// The most units one export or import handles.
pub const MAX_UNITS: usize = 20_000;
/// The longest text one unit may carry, in characters.
pub const MAX_TEXT: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Unit {
    pub id: i64,
    pub field: String,
    pub source: String,
    pub target: Option<String>,
}

fn bad(m: impl Into<String>) -> CoreError {
    CoreError::InvalidValue {
        field: "file".into(),
        reason: m.into(),
    }
}

/// Fields whose text can be exchanged: translatable string and text fields.
pub fn fields(c: &Collection) -> Vec<&Field> {
    c.fields
        .iter()
        .filter(|f| {
            f.translations.is_some() && matches!(f.kind, FieldType::String | FieldType::Text) && f.relation.is_none()
        })
        .collect()
}

fn text_of(row: &Value, field: &str, locale: &str) -> Option<String> {
    row.get(field)?
        .get(locale)?
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// The units of `rows` (items read with every locale). Fields without
/// source text are left out; with `missing_only`, so are translated ones.
pub fn units(c: &Collection, rows: &[Value], source: &str, target: &str, missing_only: bool) -> Vec<Unit> {
    let fields = fields(c);
    let mut out = Vec::new();
    for row in rows {
        let Some(id) = row.get("id").and_then(Value::as_i64) else {
            continue;
        };
        for f in &fields {
            let name = f.name.as_str();
            let Some(text) = text_of(row, name, source) else {
                continue;
            };
            let done = text_of(row, name, target);
            if missing_only && done.is_some() {
                continue;
            }
            out.push(Unit {
                id,
                field: name.to_owned(),
                source: text,
                target: done,
            });
        }
    }
    out
}

/// Counts of untranslated (item, field) pairs per locale, among values that
/// have text in some locale.
pub fn missing_counts(c: &Collection, rows: &[Value], locales: &[String]) -> Vec<(String, usize)> {
    let fields = fields(c);
    locales
        .iter()
        .map(|l| {
            let n = rows
                .iter()
                .flat_map(|row| fields.iter().map(move |f| row.get(f.name.as_str())))
                .flatten()
                .filter(|v| {
                    v.as_object()
                        .is_some_and(|o| o.values().any(|x| x.as_str().is_some_and(|s| !s.trim().is_empty())))
                })
                .filter(|v| !crate::i18n::missing(v, std::slice::from_ref(l)).is_empty())
                .count();
            (l.clone(), n)
        })
        .collect()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Characters XML 1.0 cannot carry are dropped.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// An XLIFF 1.2 document of `units`. Unit ids are `{item}.{field}`.
pub fn to_xliff(collection: &str, source: &str, target: &str, units: &[Unit]) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<xliff version=\"1.2\" xmlns=\"urn:oasis:names:tc:xliff:document:1.2\">\n");
    out.push_str(&format!(
        "  <file original=\"{}\" source-language=\"{}\" target-language=\"{}\" datatype=\"plaintext\">\n    <body>\n",
        escape(collection),
        escape(source),
        escape(target)
    ));
    for u in units {
        out.push_str(&format!(
            "      <trans-unit id=\"{}.{}\" xml:space=\"preserve\">\n        <source>{}</source>\n",
            u.id,
            escape(&u.field),
            escape(&u.source)
        ));
        if let Some(t) = &u.target {
            out.push_str(&format!("        <target>{}</target>\n", escape(t)));
        }
        out.push_str("      </trans-unit>\n");
    }
    out.push_str("    </body>\n  </file>\n</xliff>\n");
    out
}

/// Decodes the predefined entities and character references of raw text.
fn unescape(raw: &str) -> CoreResult<String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail
            .find(';')
            .filter(|e| *e <= 10)
            .ok_or_else(|| bad("a stray `&` in the text"))?;
        let name = &tail[..end];
        let ch = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| bad(format!("unknown entity `&{name};`")))?
            }
        };
        out.push(ch);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// A unit id `{item}.{field}`.
fn parse_id(id: &str) -> CoreResult<(i64, String)> {
    let (item, field) = id
        .split_once('.')
        .ok_or_else(|| bad(format!("unit `{id}`: the id must be item.field")))?;
    let item = item
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| bad(format!("unit `{id}`: bad item id")))?;
    Ok((item, field.to_owned()))
}

/// What an XLIFF file holds: its target language and the translated units.
#[derive(Debug, PartialEq)]
pub struct Parsed {
    pub target_language: Option<String>,
    /// (item, field, text); units without a target are left out.
    pub units: Vec<(i64, String, String)>,
}

/// Reads an XLIFF 1.2 file (one `<file>` element).
pub fn parse_xliff(text: &str) -> CoreResult<Parsed> {
    use xmlparser::{ElementEnd, Token, Tokenizer};

    let mut target_language = None;
    let mut files = 0;
    let mut units = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut unit: Option<String> = None;
    let mut target: Option<String> = None;
    let mut open: Option<String> = None;
    for token in Tokenizer::from(text) {
        let token = token.map_err(|e| bad(format!("not valid XML: {e}")))?;
        match token {
            Token::DtdStart { .. } | Token::EmptyDtd { .. } | Token::EntityDeclaration { .. } => {
                return Err(bad("XLIFF files with a DTD are not accepted"));
            }
            Token::ElementStart { local, .. } => {
                let name = local.as_str().to_owned();
                if target.is_some() {
                    return Err(bad(format!(
                        "unit `{}`: markup inside a target is not supported",
                        unit.as_deref().unwrap_or("?")
                    )));
                }
                if name == "file" {
                    files += 1;
                    if files > 1 {
                        return Err(bad("one <file> per document"));
                    }
                }
                open = Some(name);
            }
            Token::Attribute { local, value, .. } => match (open.as_deref(), local.as_str()) {
                (Some("file"), "target-language") => target_language = Some(unescape(value.as_str())?),
                (Some("trans-unit"), "id") => unit = Some(unescape(value.as_str())?),
                _ => {}
            },
            Token::ElementEnd { end, .. } => match end {
                ElementEnd::Open => {
                    let name = open.take().unwrap_or_default();
                    if name == "target" && stack.last().map(String::as_str) == Some("trans-unit") {
                        target = Some(String::new());
                    }
                    stack.push(name);
                }
                ElementEnd::Empty => {
                    open = None;
                }
                ElementEnd::Close(_, local) => {
                    let name = local.as_str();
                    if stack.pop().as_deref() != Some(name) {
                        return Err(bad(format!("mismatched </{name}>")));
                    }
                    if name == "target" {
                        if let (Some(id), Some(t)) = (&unit, target.take()) {
                            if t.chars().count() > MAX_TEXT {
                                return Err(bad(format!("unit `{id}`: text is too long")));
                            }
                            let (item, field) = parse_id(id)?;
                            units.push((item, field, t));
                            if units.len() > MAX_UNITS {
                                return Err(bad(format!("at most {MAX_UNITS} units per file")));
                            }
                        }
                    } else if name == "trans-unit" {
                        unit = None;
                    }
                }
            },
            Token::Text { text } => {
                if let Some(t) = target.as_mut() {
                    t.push_str(&unescape(text.as_str())?);
                }
            }
            Token::Cdata { text, .. } => {
                if let Some(t) = target.as_mut() {
                    t.push_str(text.as_str());
                }
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(bad("the document ends inside an element"));
    }
    if files == 0 {
        return Err(bad("not an XLIFF document"));
    }
    Ok(Parsed { target_language, units })
}

/// A CSV of `units`: `id,field,source,target`.
pub fn to_csv(units: &[Unit]) -> CoreResult<String> {
    let mut w = csv::Writer::from_writer(Vec::new());
    let io = |e: csv::Error| CoreError::InvalidConfig(e.to_string());
    w.write_record(["id", "field", "source", "target"]).map_err(io)?;
    for u in units {
        w.write_record([
            u.id.to_string().as_str(),
            &u.field,
            &crate::csvio::neutralize_formula(&u.source),
            &crate::csvio::neutralize_formula(u.target.as_deref().unwrap_or("")),
        ])
        .map_err(io)?;
    }
    let bytes = w.into_inner().map_err(|e| CoreError::InvalidConfig(e.to_string()))?;
    Ok(format!("\u{feff}{}", String::from_utf8_lossy(&bytes)))
}

/// Drops the quote [`crate::csvio::neutralize_formula`] put before
/// formula-like text, so a round trip gives the text back.
fn undo_neutralize(s: &str) -> &str {
    match s.strip_prefix('\'') {
        Some(rest) if matches!(rest.chars().next(), Some('=' | '+' | '@' | '-' | '\t' | '\r')) => rest,
        _ => s,
    }
}

/// Reads a CSV with `id`, `field` and `target` columns; rows with an empty
/// target are left out.
pub fn parse_csv(text: &str) -> CoreResult<Vec<(i64, String, String)>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut r = csv::ReaderBuilder::new().flexible(false).from_reader(text.as_bytes());
    let headers = r.headers().map_err(|e| bad(format!("bad CSV: {e}")))?.clone();
    let col = |name: &str| {
        headers
            .iter()
            .position(|h| h.trim() == name)
            .ok_or_else(|| bad(format!("missing column `{name}`")))
    };
    let (id, field, target) = (col("id")?, col("field")?, col("target")?);
    let mut out = Vec::new();
    for (i, rec) in r.records().enumerate() {
        let rec = rec.map_err(|e| bad(format!("line {}: {e}", i + 2)))?;
        let t = undo_neutralize(rec.get(target).unwrap_or(""));
        if t.trim().is_empty() {
            continue;
        }
        if t.chars().count() > MAX_TEXT {
            return Err(bad(format!("line {}: text is too long", i + 2)));
        }
        let item = rec
            .get(id)
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|n| *n > 0);
        let item = item.ok_or_else(|| bad(format!("line {}: bad id", i + 2)))?;
        out.push((item, rec.get(field).unwrap_or("").trim().to_owned(), t.to_owned()));
        if out.len() > MAX_UNITS {
            return Err(bad(format!("at most {MAX_UNITS} units per file")));
        }
    }
    Ok(out)
}

/// Checks imported units against the collection: every field must be one of
/// [`fields`], and each (item, field) may appear once.
pub fn check_units(c: &Collection, units: &[(i64, String, String)]) -> CoreResult<()> {
    let allowed: BTreeSet<&str> = fields(c).iter().map(|f| f.name.as_str()).collect();
    let mut seen = BTreeSet::new();
    for (item, field, _) in units {
        if !allowed.contains(field.as_str()) {
            return Err(bad(format!(
                "`{field}` is not a translatable text field of `{}`",
                c.name
            )));
        }
        if !seen.insert((*item, field.as_str())) {
            return Err(bad(format!("item {item}, field `{field}` appears twice")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn posts() -> Collection {
        serde_json::from_value(json!({
            "name": "posts",
            "fields": [
                {"name": "title", "type": "string", "translations": {}},
                {"name": "body", "type": "text", "nullable": true, "translations": {}},
                {"name": "slug", "type": "string"}
            ]
        }))
        .unwrap()
    }

    fn rows() -> Vec<Value> {
        vec![
            json!({"id": 1, "title": {"ar": "مرحبا & أهلا", "en": "Hello"}, "body": {"ar": "نص <b>"}, "slug": "a"}),
            json!({"id": 2, "title": {"ar": "ثانٍ", "en": " "}, "body": null, "slug": "b"}),
            json!({"id": 3, "title": {"en": "Only English"}, "slug": "c"}),
        ]
    }

    #[test]
    fn picks_units() {
        let c = posts();
        assert_eq!(
            fields(&c).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["title", "body"]
        );
        let all = units(&c, &rows(), "ar", "en", false);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].target.as_deref(), Some("Hello"));
        let missing = units(&c, &rows(), "ar", "en", true);
        assert_eq!(
            missing.iter().map(|u| (u.id, u.field.as_str())).collect::<Vec<_>>(),
            [(1, "body"), (2, "title")]
        );
        assert_eq!(
            missing_counts(&c, &rows(), &["ar".into(), "en".into()]),
            [("ar".into(), 1), ("en".into(), 2)]
        );
    }

    #[test]
    fn xliff_round_trip() {
        let c = posts();
        let mut list = units(&c, &rows(), "ar", "en", false);
        list[1].target = Some("Text <b> & \"more\"\nline".into());
        let doc = to_xliff("posts", "ar", "en", &list);
        assert!(doc.contains("مرحبا &amp; أهلا") && doc.contains("نص &lt;b&gt;"));
        let p = parse_xliff(&doc).unwrap();
        assert_eq!(p.target_language.as_deref(), Some("en"));
        assert_eq!(
            p.units,
            vec![
                (1, "title".into(), "Hello".into()),
                (1, "body".into(), "Text <b> & \"more\"\nline".into())
            ]
        );
        check_units(&c, &p.units).unwrap();
    }

    #[test]
    fn xliff_reading_is_strict() {
        let wrap = |body: &str| {
            format!("<xliff version=\"1.2\"><file target-language=\"en\"><body>{body}</body></file></xliff>")
        };
        let ok = parse_xliff(&wrap(
            "<trans-unit id=\"7.title\"><source>x</source><target>&#x41;&#66;<![CDATA[<c>]]></target></trans-unit>",
        ))
        .unwrap();
        assert_eq!(ok.units, vec![(7, "title".into(), "AB<c>".into())]);
        let empty = parse_xliff(&wrap(
            "<trans-unit id=\"7.title\"><source>x</source><target/></trans-unit>",
        ))
        .unwrap();
        assert!(empty.units.is_empty(), "an empty target is no translation");
        for bad_doc in [
            "<!DOCTYPE x [<!ENTITY a \"b\">]><xliff><file><body/></file></xliff>".to_owned(),
            wrap("<trans-unit id=\"7.title\"><target>&ext;</target></trans-unit>"),
            wrap("<trans-unit id=\"7.title\"><target>a <g id=\"1\">b</g></target></trans-unit>"),
            wrap("<trans-unit id=\"x.title\"><target>a</target></trans-unit>"),
            wrap("<trans-unit id=\"7\"><target>a</target></trans-unit>"),
            wrap("<trans-unit id=\"7.title\"><target>a</source></trans-unit>"),
            "<xliff><file><body/></file><file/></xliff>".to_owned(),
            "<html/>".to_owned(),
            "not xml".to_owned(),
        ] {
            assert!(parse_xliff(&bad_doc).is_err(), "{bad_doc}");
        }
    }

    #[test]
    fn csv_round_trip_and_checks() {
        let c = posts();
        let list = units(&c, &rows(), "ar", "en", true);
        let text = to_csv(&list).unwrap();
        assert!(text.starts_with('\u{feff}'));
        let edited = text
            .replace("1,body,نص <b>,", "1,body,نص <b>,Text")
            .replace("2,title,ثانٍ,", "2,title,ثانٍ,Second");
        assert_eq!(
            parse_csv(&edited).unwrap(),
            vec![(1, "body".into(), "Text".into()), (2, "title".into(), "Second".into())]
        );
        assert!(parse_csv("id,field\n1,title\n").is_err());
        assert!(parse_csv("id,field,target\nx,title,a\n").is_err());
        assert!(
            check_units(&c, &[(1, "slug".into(), "x".into())]).is_err(),
            "not translatable"
        );
        assert!(check_units(&c, &[(1, "title".into(), "x".into()), (1, "title".into(), "y".into())]).is_err());
        // Formula-looking text is neutralised in the export.
        let risky = vec![Unit {
            id: 1,
            field: "title".into(),
            source: "=1+1".into(),
            target: None,
        }];
        assert!(to_csv(&risky).unwrap().contains("'=1+1"));
        assert_eq!(parse_csv("id,field,target\n1,title,'=1+1\n").unwrap()[0].2, "=1+1");
    }
}
