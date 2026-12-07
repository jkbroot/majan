//! CSV import / export for collections.
//!
//! Export flattens each item to text cells. Import turns each CSV row into the
//! same JSON payload the REST API accepts, so imports go through exactly the
//! same validation, permissions, presets and audit as API writes.
//!
//! Column conventions:
//! - `id`: when present and non-empty, the row updates that item; otherwise it creates one;
//! - translatable fields: one column per locale (`title.ar`, `title.en`), or a bare
//!   `title` column written in the import locale;
//! - m2o: the related id; m2m: related ids separated by `|` (`3|8|13`);
//! - booleans: true/false, 1/0, yes/no and the Arabic yes/no words; JSON fields: JSON text.

use std::collections::BTreeMap;

use serde_json::{Map, Number, Value};

use crate::error::{CoreError, CoreResult};
use crate::schema::{Collection, Field, FieldType, Relation};

pub const MAX_IMPORT_ROWS: usize = 10_000;
/// Byte-order mark so spreadsheet apps detect UTF-8 (needed for Arabic in Excel).
pub const UTF8_BOM: &str = "\u{feff}";

/// How one CSV header maps onto the collection.
#[derive(Debug, Clone, PartialEq)]
enum Column {
    Id,
    Field(String),
    Translation {
        field: String,
        locale: String,
    },
    /// System columns (`created_at`, …) are exported but ignored on import.
    Ignored,
}

/// A parsed import: per row, the target id (update) or `None` (create), and the payload.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportRow {
    /// 1-based line number in the file (header is line 1).
    pub line: usize,
    pub id: Option<i64>,
    pub payload: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RowError {
    pub line: usize,
    pub message: String,
}

fn map_headers(
    collection: &Collection,
    headers: &[String],
    locales: &[String],
) -> CoreResult<Vec<Column>> {
    let mut unknown = Vec::new();
    let mut columns = Vec::new();
    for h in headers {
        let h = h.trim().trim_start_matches('\u{feff}');
        let col = if h == "id" {
            Column::Id
        } else if matches!(h, "created_at" | "updated_at") {
            Column::Ignored
        } else if let Some((field, locale)) = h.split_once('.') {
            match collection.find_field(field) {
                Some(f) if f.translations.is_some() && locales.iter().any(|l| l == locale) => {
                    Column::Translation {
                        field: field.into(),
                        locale: locale.into(),
                    }
                }
                _ => {
                    unknown.push(h.to_owned());
                    continue;
                }
            }
        } else {
            match collection.find_field(h) {
                Some(f) if !matches!(f.relation, Some(Relation::O2m { .. })) => {
                    Column::Field(h.into())
                }
                _ => {
                    unknown.push(h.to_owned());
                    continue;
                }
            }
        };
        columns.push(col);
    }
    if !unknown.is_empty() {
        return Err(CoreError::InvalidValue {
            field: "csv".into(),
            reason: format!("unknown columns: {}", unknown.join(", ")),
        });
    }
    Ok(columns)
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "y" | "نعم" => Some(true),
        "false" | "0" | "no" | "n" | "لا" => Some(false),
        _ => None,
    }
}

/// Converts one cell to the JSON value the API expects for `field`.
fn cell_value(field: &Field, cell: &str) -> Result<Value, String> {
    let cell = cell.trim();
    if cell.is_empty() {
        return Ok(match field.relation {
            Some(Relation::M2m { .. }) => Value::Array(vec![]),
            _ => Value::Null,
        });
    }
    if let Some(Relation::M2m { .. }) = field.relation {
        return cell
            .split('|')
            .map(|p| {
                p.trim()
                    .parse::<i64>()
                    .map(Value::from)
                    .map_err(|_| format!("`{p}` is not an id"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array);
    }
    Ok(match field.kind {
        FieldType::String
        | FieldType::Text
        | FieldType::Encrypted
        | FieldType::Uuid
        | FieldType::Date
        | FieldType::DateTime => Value::String(cell.to_owned()),
        FieldType::Integer | FieldType::BigInteger => Value::from(
            cell.parse::<i64>()
                .map_err(|_| format!("`{cell}` is not a whole number"))?,
        ),
        FieldType::Decimal => {
            let n: f64 = cell
                .replace(',', "")
                .parse()
                .map_err(|_| format!("`{cell}` is not a number"))?;
            Value::Number(
                Number::from_f64(n).ok_or_else(|| format!("`{cell}` is not a finite number"))?,
            )
        }
        FieldType::Boolean => {
            Value::Bool(parse_bool(cell).ok_or_else(|| format!("`{cell}` is not true/false"))?)
        }
        FieldType::Json => serde_json::from_str(cell).map_err(|_| "invalid JSON".to_owned())?,
        FieldType::Alias => return Err("alias fields cannot be imported".into()),
    })
}

/// Parses CSV text into payloads. Structural problems (unknown columns, too many
/// rows, malformed CSV) fail the whole import; cell problems are reported per row.
pub fn parse_import(
    collection: &Collection,
    csv_text: &str,
    locales: &[String],
    import_locale: &str,
) -> CoreResult<(Vec<ImportRow>, Vec<RowError>)> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(false)
        .trim(csv::Trim::None)
        .from_reader(csv_text.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| CoreError::InvalidValue {
            field: "csv".into(),
            reason: e.to_string(),
        })?
        .iter()
        .map(str::to_owned)
        .collect();
    let columns = map_headers(collection, &headers, locales)?;

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    for (i, record) in reader.records().enumerate() {
        let line = i + 2;
        if i >= MAX_IMPORT_ROWS {
            return Err(CoreError::LimitExceeded(format!(
                "an import can have at most {MAX_IMPORT_ROWS} rows"
            )));
        }
        let record = match record {
            Ok(r) => r,
            Err(e) => {
                errors.push(RowError {
                    line,
                    message: e.to_string(),
                });
                continue;
            }
        };
        let mut id = None;
        let mut payload = Map::new();
        let mut translations: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        let mut problem = None;
        for (col, cell) in columns.iter().zip(record.iter()) {
            match col {
                Column::Ignored => {}
                Column::Id if cell.trim().is_empty() => {}
                Column::Id => match cell.trim().parse::<i64>() {
                    Ok(v) => id = Some(v),
                    Err(_) => problem = Some(format!("id `{cell}` is not a number")),
                },
                // An empty translation cell leaves that language unchanged.
                Column::Translation { field, locale } => {
                    let entry = translations.entry(field.clone()).or_default();
                    if !cell.trim().is_empty() {
                        entry.insert(locale.clone(), Value::String(cell.to_owned()));
                    }
                }
                Column::Field(name) => {
                    let field = collection.find_field(name).expect("mapped above");
                    if field.translations.is_some() {
                        if !cell.trim().is_empty() {
                            translations
                                .entry(name.clone())
                                .or_default()
                                .insert(import_locale.to_owned(), Value::String(cell.to_owned()));
                        }
                        continue;
                    }
                    match cell_value(field, cell) {
                        // On update, an empty cell leaves the value unchanged.
                        Ok(Value::Null) if id.is_some() || field.nullable => {
                            if field.nullable && id.is_none() {
                                payload.insert(name.clone(), Value::Null);
                            }
                        }
                        Ok(Value::Null) => {}
                        Ok(v) => {
                            payload.insert(name.clone(), v);
                        }
                        Err(m) => problem = Some(format!("{name}: {m}")),
                    }
                }
            }
        }
        if let Some(message) = problem {
            errors.push(RowError { line, message });
            continue;
        }
        for (field, obj) in translations.into_iter().filter(|(_, o)| !o.is_empty()) {
            payload.insert(field, Value::Object(obj));
        }
        rows.push(ImportRow { line, id, payload });
    }
    Ok((rows, errors))
}

/// Header and cell order for an export.
pub fn export_headers(
    collection: &Collection,
    locales: &[String],
    locale: Option<&str>,
) -> Vec<String> {
    let mut out = vec!["id".to_owned()];
    for f in &collection.fields {
        match (&f.relation, &f.translations) {
            (Some(Relation::O2m { .. }), _) => {}
            (_, Some(_)) if locale.is_none() => {
                out.extend(locales.iter().map(|l| format!("{}.{l}", f.name)))
            }
            _ => out.push(f.name.to_string()),
        }
    }
    out.push("created_at".into());
    out.push("updated_at".into());
    out
}

/// The fields to request from the API so the export has everything it needs.
pub fn export_fields(collection: &Collection) -> Vec<String> {
    let mut out = vec!["*".to_owned()];
    for f in &collection.fields {
        if let Some(Relation::M2m { .. }) = f.relation {
            out.push(format!("{}.id", f.name));
        }
    }
    out
}

fn cell_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        // m2m: [{"id":1},{"id":2}] → "1|2"
        Some(Value::Array(a)) if a.iter().all(|x| x.get("id").is_some()) => a
            .iter()
            .filter_map(|x| x.get("id"))
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join("|"),
        Some(other) => other.to_string(),
    }
}

/// Renders items (as returned by the API) to CSV text, with a UTF-8 BOM.
pub fn export_csv(headers: &[String], items: &[Value]) -> CoreResult<String> {
    let mut w = csv::Writer::from_writer(Vec::new());
    let io = |e: csv::Error| CoreError::InvalidConfig(e.to_string());
    w.write_record(headers).map_err(io)?;
    for item in items {
        let row: Vec<String> = headers
            .iter()
            .map(|h| match h.split_once('.') {
                Some((field, locale)) => cell_text(item.get(field).and_then(|v| v.get(locale))),
                None => cell_text(item.get(h)),
            })
            .map(|s| neutralize_formula(&s))
            .collect();
        w.write_record(&row).map_err(io)?;
    }
    let bytes = w
        .into_inner()
        .map_err(|e| CoreError::InvalidConfig(e.to_string()))?;
    Ok(format!("{UTF8_BOM}{}", String::from_utf8_lossy(&bytes)))
}

/// Prevents CSV formula injection when the file is opened in a spreadsheet.
pub fn neutralize_formula(s: &str) -> String {
    match s.chars().next() {
        Some('=' | '+' | '@' | '\t' | '\r') => format!("'{s}"),
        Some('-') if s.parse::<f64>().is_err() => format!("'{s}"),
        _ => s.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::schema::sample_catalog;

    fn locales() -> Vec<String> {
        vec!["ar".into(), "en".into()]
    }

    fn articles() -> Collection {
        serde_json::from_value(json!({"name": "articles", "fields": [
            {"name": "title", "type": "string", "translations": {"required": ["ar"]}},
            {"name": "views", "type": "integer", "nullable": true},
            {"name": "price", "type": "decimal", "nullable": true},
            {"name": "featured", "type": "boolean", "default": false},
            {"name": "author", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "authors"}},
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags",
                "junction": "articles_tags", "here": "articles_id", "there": "tags_id"}}
        ]}))
        .unwrap()
    }

    #[test]
    fn imports_typed_rows_with_translations_and_relations() {
        let csv = "\u{feff}id,title.ar,title.en,views,price,featured,author,tags\n\
                   ,قلم,Pen,12,\"1,250.5\",نعم,3,1|2\n\
                   7,دفتر,,,,0,,\n";
        let (rows, errors) = parse_import(&articles(), csv, &locales(), "ar").unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(rows[0].id, None);
        assert_eq!(
            Value::Object(rows[0].payload.clone()),
            json!({"title": {"ar": "قلم", "en": "Pen"}, "views": 12, "price": 1250.5, "featured": true, "author": 3, "tags": [1, 2]})
        );
        assert_eq!(rows[1].id, Some(7));
        assert_eq!(
            rows[1].payload["title"],
            json!({"ar": "دفتر"}),
            "empty translation cells change nothing"
        );
        assert!(
            !rows[1].payload.contains_key("views"),
            "empty cells leave values unchanged on update"
        );
    }

    #[test]
    fn reports_bad_cells_per_row_and_rejects_unknown_columns() {
        let (rows, errors) =
            parse_import(&articles(), "title,views\nA,x\nB,3\n", &locales(), "en").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            errors,
            vec![RowError {
                line: 2,
                message: "views: `x` is not a whole number".into()
            }]
        );
        assert_eq!(
            rows[0].payload["title"],
            json!({"en": "B"}),
            "bare column uses the import locale"
        );
        assert!(parse_import(&articles(), "title,password\nA,B\n", &locales(), "en").is_err());
    }

    #[test]
    fn exports_flat_rows_with_bom_and_neutralizes_formulas() {
        let posts = &sample_catalog()["posts"];
        let headers = export_headers(posts, &locales(), Some("ar"));
        assert_eq!(
            headers,
            vec![
                "id",
                "title",
                "status",
                "slug",
                "author",
                "tags",
                "created_at",
                "updated_at"
            ]
        );
        let items = vec![
            json!({"id": 1, "title": "=HYPERLINK(\"x\")", "status": "draft", "author": 2, "tags": [{"id": 4}, {"id": 5}]}),
        ];
        let out = export_csv(&headers, &items).unwrap();
        assert!(out.starts_with('\u{feff}'));
        assert!(
            out.contains("1,\"'=HYPERLINK(\"\"x\"\")\",draft,,2,4|5,,"),
            "{out}"
        );
    }

    #[test]
    fn export_without_locale_has_one_column_per_language() {
        let h = export_headers(&articles(), &locales(), None);
        assert_eq!(&h[..3], &["id", "title.ar", "title.en"]);
        let out = export_csv(&h, &[json!({"id": 1, "title": {"ar": "قلم", "en": "Pen"}})]).unwrap();
        assert!(out.contains("1,قلم,Pen"));
    }
}
