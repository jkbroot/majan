//! SQL dialects. The compiler only talks to the [`Dialect`] trait (Open/Closed:
//! a new database is a new impl, the compiler stays untouched).

use crate::schema::FieldType;

pub trait Dialect: Send + Sync {
    /// Quotes an identifier that already passed [`crate::ident::Ident`] validation.
    fn quote(&self, ident: &str) -> String;
    /// Placeholder for the n-th bound value (1-based).
    fn placeholder(&self, n: usize) -> String;
    /// Column type used when creating a field.
    fn column_type(&self, kind: FieldType) -> &'static str;
    /// A typed placeholder, so bound JSON values compare correctly with the column.
    fn typed_placeholder(&self, n: usize, kind: FieldType) -> String {
        format!(
            "CAST({} AS {})",
            self.placeholder(n),
            self.column_type(kind)
        )
    }
    /// Text value of one key of a JSON column.
    fn json_text(&self, column: &str, key_placeholder: &str) -> String {
        format!("({column}->>{key_placeholder})")
    }
    /// A safe SQL literal for DDL defaults (DDL cannot take bound parameters).
    /// Returns `None` for values that cannot be a column default.
    fn literal(&self, value: &serde_json::Value) -> Option<String> {
        use serde_json::Value;
        match value {
            Value::Null => Some("NULL".into()),
            Value::Bool(b) => Some(if *b { "TRUE".into() } else { "FALSE".into() }),
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) if !s.contains('\0') => Some(format!("'{}'", s.replace('\'', "''"))),
            Value::Array(_) | Value::Object(_) => {
                let json = value.to_string();
                Some(format!("'{}'::jsonb", json.replace('\'', "''")))
            }
            _ => None,
        }
    }
    /// Case-insensitive LIKE operator.
    fn ilike(&self) -> &'static str;
    /// Wraps a SELECT so the database returns all rows as one JSON array.
    fn wrap_json_array(&self, inner_sql: &str) -> String;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Postgres;

impl Dialect for Postgres {
    fn quote(&self, ident: &str) -> String {
        // Ident never contains quotes, but escape anyway (defence in depth).
        format!("\"{}\"", ident.replace('"', "\"\""))
    }

    fn placeholder(&self, n: usize) -> String {
        format!("${n}")
    }

    fn column_type(&self, kind: FieldType) -> &'static str {
        match kind {
            FieldType::String => "varchar(255)",
            FieldType::Text | FieldType::Encrypted => "text",
            FieldType::Integer => "integer",
            FieldType::BigInteger => "bigint",
            FieldType::Decimal => "numeric(20, 6)",
            FieldType::Boolean => "boolean",
            FieldType::Date => "date",
            FieldType::DateTime => "timestamptz",
            FieldType::Json => "jsonb",
            FieldType::Uuid => "uuid",
            FieldType::Alias => "",
        }
    }

    fn ilike(&self) -> &'static str {
        "ILIKE"
    }

    /// Casts without a length or scale: an explicit cast to `varchar(255)` or
    /// `numeric(20, 6)` would silently cut the value. The column's own
    /// (assignment) cast then refuses text that is too long.
    fn typed_placeholder(&self, n: usize, kind: FieldType) -> String {
        let ty = match kind {
            FieldType::String => "varchar",
            FieldType::Decimal => "numeric",
            other => self.column_type(other),
        };
        format!("CAST({} AS {ty})", self.placeholder(n))
    }

    fn wrap_json_array(&self, inner_sql: &str) -> String {
        format!("SELECT COALESCE(json_agg(t), '[]'::json) AS data FROM ({inner_sql}) t")
    }
}
