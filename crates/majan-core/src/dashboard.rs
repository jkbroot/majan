//! Dynamic dashboards. A dashboard is a grid of widgets; each widget stores a
//! declarative query (never SQL) that is compiled with the viewer's permissions.
//! So a widget can never show data its viewer could not read through the API.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dialect::Dialect;
use crate::error::{CoreError, CoreResult};
use crate::filter::Filter;
use crate::permission::AccessScope;
use crate::query::Compiled;
use crate::schema::{Collection, FieldType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Metric,
    Line,
    Bar,
    Pie,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggregate {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeBucket {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl TimeBucket {
    fn as_sql(self) -> &'static str {
        match self {
            TimeBucket::Hour => "hour",
            TimeBucket::Day => "day",
            TimeBucket::Week => "week",
            TimeBucket::Month => "month",
            TimeBucket::Year => "year",
        }
    }
}

/// What a widget computes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetQuery {
    pub collection: String,
    pub aggregate: Aggregate,
    /// Required for everything but `count`.
    #[serde(default)]
    pub field: Option<String>,
    /// Group by a field (bar/pie) …
    #[serde(default)]
    pub group_by: Option<String>,
    /// … or by time bucket on a date field (line).
    #[serde(default)]
    pub time_bucket: Option<TimeBucket>,
    #[serde(default)]
    pub filter: Option<Value>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// A widget placed on the 12-column grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub kind: WidgetKind,
    /// Title per locale.
    #[serde(default)]
    pub title: std::collections::BTreeMap<String, String>,
    pub query: WidgetQuery,
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
}

impl Widget {
    pub fn validate_layout(&self) -> CoreResult<()> {
        if self.w == 0 || self.h == 0 || self.x as u16 + self.w as u16 > 12 || self.h > 12 {
            return Err(CoreError::InvalidConfig(
                "widget does not fit the 12-column grid".into(),
            ));
        }
        Ok(())
    }
}

/// Compiles a widget to `[{label, value}]` JSON.
pub fn compile(
    dialect: &dyn Dialect,
    collection: &Collection,
    q: &WidgetQuery,
    scope: &AccessScope,
) -> CoreResult<Compiled> {
    // A timestamp an adopted table lacks reads as null, as in lists.
    let quote = |s: &str| {
        if collection.has_system_column(s) {
            dialect.quote(s)
        } else {
            "CAST(NULL AS timestamptz)".to_owned()
        }
    };
    let readable = |name: &str| -> CoreResult<FieldType> {
        let f = collection.field(name)?;
        if !scope.can_read_field(name) {
            return Err(CoreError::Forbidden);
        }
        if f.kind == FieldType::Encrypted {
            return Err(CoreError::InvalidConfig(format!(
                "`{name}` is encrypted and cannot be aggregated"
            )));
        }
        Ok(f.kind)
    };

    let value_sql = match (q.aggregate, &q.field) {
        (Aggregate::Count, _) => "COUNT(*)".to_owned(),
        (agg, Some(f)) => {
            let kind = readable(f)?;
            if !kind.is_numeric() && !matches!(agg, Aggregate::Min | Aggregate::Max) {
                return Err(CoreError::InvalidConfig(format!("`{f}` is not numeric")));
            }
            let func = match agg {
                Aggregate::Sum => "SUM",
                Aggregate::Avg => "AVG",
                Aggregate::Min => "MIN",
                Aggregate::Max => "MAX",
                Aggregate::Count => unreachable!(),
            };
            format!("{func}({})", quote(f))
        }
        (_, None) => {
            return Err(CoreError::InvalidConfig(
                "this aggregate needs a field".into(),
            ));
        }
    };

    let label_sql = match (&q.group_by, q.time_bucket) {
        (Some(_), Some(_)) => {
            return Err(CoreError::InvalidConfig(
                "use group_by or time_bucket, not both".into(),
            ));
        }
        (Some(g), None) => {
            readable(g)?;
            Some(format!("CAST({} AS text)", quote(g)))
        }
        (None, Some(bucket)) => {
            let date_field = q
                .field
                .as_deref()
                .filter(|f| {
                    matches!(
                        collection.field(f).map(|r| r.kind),
                        Ok(FieldType::Date | FieldType::DateTime)
                    )
                })
                .unwrap_or("created_at");
            readable(date_field)?;
            Some(format!(
                "date_trunc('{}', {})",
                bucket.as_sql(),
                quote(date_field)
            ))
        }
        (None, None) => None,
    };

    // Reuse the list compiler for WHERE so filters, soft-delete and row scope
    // behave exactly like the REST API.
    let mut filter = q.filter.as_ref().map(Filter::parse).transpose()?;
    if let Some(rows) = scope.row_filter.clone() {
        filter = Some(match filter {
            Some(f) => f.and(rows),
            None => rows,
        });
    }
    let where_part = crate::query::where_only(dialect, collection, filter.as_ref(), scope)?;

    let table = collection.table_sql(dialect);
    let limit = q.limit.unwrap_or(50).min(500);
    let inner = match label_sql {
        Some(label) => format!(
            "SELECT {label} AS label, {value_sql} AS value FROM {table} AS \"t0\"{w} GROUP BY 1 ORDER BY 1 LIMIT {limit}",
            w = where_part.sql
        ),
        None => format!(
            "SELECT NULL AS label, {value_sql} AS value FROM {table} AS \"t0\"{w}",
            w = where_part.sql
        ),
    };
    Ok(Compiled {
        sql: dialect.wrap_json_array(&inner),
        binds: where_part.binds,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::dialect::Postgres;
    use crate::schema::sample_collection;

    fn wq(v: Value) -> WidgetQuery {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn compiles_grouped_sum() {
        let c = sample_collection();
        let out = compile(
            &Postgres,
            &c,
            &wq(json!({"collection": "products", "aggregate": "sum", "field": "price", "group_by": "status",
                       "filter": {"stock": {"_gt": 0}}})),
            &AccessScope::full(),
        )
        .unwrap();
        assert!(out.sql.contains("SELECT CAST(\"status\" AS text) AS label, SUM(\"price\") AS value FROM \"products\" AS \"t0\" WHERE"));
        assert_eq!(out.binds, vec![json!(0)]);
    }

    #[test]
    fn time_series_defaults_to_created_at() {
        let c = sample_collection();
        let out = compile(
            &Postgres,
            &c,
            &wq(json!({"collection": "products", "aggregate": "count", "time_bucket": "month"})),
            &AccessScope::full(),
        )
        .unwrap();
        assert!(out.sql.contains("date_trunc('month', \"created_at\")"));
    }

    #[test]
    fn adopted_tables_are_qualified_and_missing_timestamps_are_null() {
        let mut c = sample_collection();
        c.source =
            Some(serde_json::from_value(json!({"schema": "app", "table": "products"})).unwrap());
        let out = compile(
            &Postgres,
            &c,
            &wq(json!({"collection": "products", "aggregate": "count", "time_bucket": "day"})),
            &AccessScope::full(),
        )
        .unwrap();
        assert!(
            out.sql
                .contains("date_trunc('day', CAST(NULL AS timestamptz))"),
            "{}",
            out.sql
        );
        assert!(
            out.sql.contains("FROM \"app\".\"products\" AS \"t0\""),
            "{}",
            out.sql
        );
    }

    #[test]
    fn widgets_respect_field_permissions() {
        let c = sample_collection();
        let scope = AccessScope {
            readable_fields: Some(vec!["id".into(), "title".into()]),
            ..AccessScope::full()
        };
        let r = compile(
            &Postgres,
            &c,
            &wq(json!({"collection": "products", "aggregate": "sum", "field": "cost"})),
            &scope,
        );
        assert_eq!(r, Err(CoreError::Forbidden));
    }
}
