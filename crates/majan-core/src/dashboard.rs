//! Dynamic dashboards. A dashboard is a grid of widgets; each widget stores a
//! declarative query (never SQL) that is compiled with the viewer's permissions.
//! So a widget can never show data its viewer could not read through the API.
//!
//! Variables (a date range, a choice) sit above the widgets; a widget binds a
//! variable to one of its fields and the panel turns the chosen value into a
//! filter on that field before it runs the ordinary query.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ddl::Catalog;
use crate::dialect::Dialect;
use crate::error::{CoreError, CoreResult};
use crate::filter::Filter;
use crate::permission::AccessScope;
use crate::query::Compiled;
use crate::schema::{Collection, FieldType};

pub const MAX_WIDGETS: usize = 60;
pub const MAX_VARIABLES: usize = 8;
pub const MAX_LIST_FIELDS: usize = 6;
const MAX_TEXT: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Metric,
    Line,
    Bar,
    Pie,
    Table,
    /// A value against a goal.
    Progress,
    /// The latest items of a collection.
    List,
    /// A note, no data.
    Text,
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
    /// The date field a time series buckets on; `created_at` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_field: Option<String>,
    #[serde(default)]
    pub filter: Option<Value>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Items shown by a `list` widget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListSpec {
    pub fields: Vec<String>,
    /// A field name, `-` first for descending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default = "default_list_limit")]
    pub limit: u32,
}

fn default_list_limit() -> u32 {
    5
}

/// How a value is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Display {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    /// Target of a `progress` widget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<f64>,
    /// A metric also shows the change from the period before its date range.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compare: bool,
}

impl Display {
    fn is_default(&self) -> bool {
        self == &Display::default()
    }
}

/// A widget placed on the 12-column grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub kind: WidgetKind,
    /// Title per locale.
    #[serde(default)]
    pub title: BTreeMap<String, String>,
    /// Every kind but `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<WidgetQuery>,
    /// `list` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<ListSpec>,
    /// `text` only: the note per locale.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub text: BTreeMap<String, String>,
    /// Variable key → field of this widget's collection it filters.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bind: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Display::is_default")]
    pub display: Display,
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VariableKind {
    /// A period; values are presets (`7d`, `this_month`…) or `{from, to}`.
    DateRange,
    /// One value of a field; the panel offers the values the viewer can read.
    Choice { collection: String, field: String },
}

/// A control above the widgets that filters the widgets bound to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub key: String,
    #[serde(default)]
    pub label: BTreeMap<String, String>,
    #[serde(flatten)]
    pub kind: VariableKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

/// A whole dashboard. `{ "widgets": [...] }` (the first stored shape) still reads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dashboard {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub name: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub widgets: Vec<Widget>,
}

fn bad(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(msg.into())
}

fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 40
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && k.as_bytes()[0].is_ascii_lowercase()
}

fn is_date(kind: FieldType) -> bool {
    matches!(kind, FieldType::Date | FieldType::DateTime)
}

/// A field a variable or list may name: a column that is not json or encrypted.
fn plain(c: &Collection, name: &str) -> CoreResult<FieldType> {
    let f = c.field(name)?;
    if matches!(f.kind, FieldType::Json | FieldType::Encrypted) {
        return Err(bad(format!("`{name}` cannot be used here")));
    }
    Ok(f.kind)
}

impl Dashboard {
    /// Checks shape and names against the catalog. Permissions are applied
    /// when each widget runs, never here.
    pub fn check(&self, catalog: &Catalog) -> CoreResult<()> {
        if self.widgets.len() > MAX_WIDGETS {
            return Err(bad(format!("at most {MAX_WIDGETS} widgets")));
        }
        if self.variables.len() > MAX_VARIABLES {
            return Err(bad(format!("at most {MAX_VARIABLES} variables")));
        }
        let collection = |name: &str| {
            catalog
                .get(name)
                .ok_or_else(|| CoreError::UnknownCollection(name.to_owned()))
        };
        let mut keys = HashSet::new();
        for v in &self.variables {
            if !valid_key(&v.key) {
                return Err(bad(format!(
                    "`{}` is not a variable key: lowercase letters, digits and _",
                    v.key
                )));
            }
            if !keys.insert(v.key.as_str()) {
                return Err(bad(format!("variable `{}` is listed twice", v.key)));
            }
            if let VariableKind::Choice {
                collection: c,
                field,
            } = &v.kind
            {
                plain(collection(c)?, field)?;
            }
        }
        for w in &self.widgets {
            w.validate_layout()?;
            if w.title
                .values()
                .chain(w.text.values())
                .any(|t| t.len() > MAX_TEXT)
            {
                return Err(bad("a widget text is too long"));
            }
            if w.kind == WidgetKind::Text {
                if w.query.is_some() || !w.bind.is_empty() {
                    return Err(bad("a text widget has no query"));
                }
                continue;
            }
            let q = w
                .query
                .as_ref()
                .ok_or_else(|| bad("this widget needs a query"))?;
            let c = collection(&q.collection)?;
            for f in [&q.field, &q.group_by].into_iter().flatten() {
                c.field(f)?;
            }
            if let Some(d) = &q.date_field
                && !is_date(c.field(d)?.kind)
            {
                return Err(bad(format!("`{d}` is not a date")));
            }
            if w.kind == WidgetKind::Progress
                && w.display.goal.is_none_or(|g| !g.is_finite() || g <= 0.0)
            {
                return Err(bad("a progress widget needs a goal above zero"));
            }
            match (w.kind, &w.list) {
                (WidgetKind::List, Some(l)) => {
                    if l.fields.is_empty() || l.fields.len() > MAX_LIST_FIELDS {
                        return Err(bad(format!("a list shows 1 to {MAX_LIST_FIELDS} fields")));
                    }
                    for f in &l.fields {
                        plain(c, f)?;
                    }
                    if let Some(s) = &l.sort {
                        plain(c, s.strip_prefix('-').unwrap_or(s))?;
                    }
                    if l.limit == 0 || l.limit > 50 {
                        return Err(bad("a list shows 1 to 50 items"));
                    }
                }
                (WidgetKind::List, None) => return Err(bad("a list widget needs fields")),
                (_, Some(_)) => return Err(bad("only list widgets have list settings")),
                _ => {}
            }
            for (key, field) in &w.bind {
                let v = self
                    .variables
                    .iter()
                    .find(|v| &v.key == key)
                    .ok_or_else(|| bad(format!("no variable `{key}`")))?;
                let kind = plain(c, field)?;
                if matches!(v.kind, VariableKind::DateRange) && !is_date(kind) {
                    return Err(bad(format!(
                        "`{field}` is not a date, so it cannot take `{key}`"
                    )));
                }
            }
        }
        Ok(())
    }

    /// The dashboard as `can_read` sees it: widgets and choice variables on
    /// collections it cannot read are left out, with the bindings to them.
    pub fn for_viewer(&self, can_read: impl Fn(&str) -> bool) -> Dashboard {
        let variables: Vec<Variable> = self
            .variables
            .iter()
            .filter(|v| match &v.kind {
                VariableKind::Choice { collection, .. } => can_read(collection),
                VariableKind::DateRange => true,
            })
            .cloned()
            .collect();
        let widgets = self
            .widgets
            .iter()
            .filter(|w| w.query.as_ref().is_none_or(|q| can_read(&q.collection)))
            .map(|w| {
                let mut w = w.clone();
                w.bind.retain(|k, _| variables.iter().any(|v| &v.key == k));
                w
            })
            .collect();
        Dashboard {
            name: self.name.clone(),
            variables,
            widgets,
        }
    }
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
                .date_field
                .as_deref()
                .or(q.field.as_deref())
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
    // Groups keep the largest values; time series keep the latest buckets, oldest first.
    let inner = match label_sql {
        Some(label) if q.time_bucket.is_some() => format!(
            "SELECT * FROM (SELECT {label} AS label, {value_sql} AS value FROM {table} AS \"t0\"{w} GROUP BY 1 ORDER BY 1 DESC LIMIT {limit}) AS \"b\" ORDER BY 1",
            w = where_part.sql
        ),
        Some(label) => format!(
            "SELECT {label} AS label, {value_sql} AS value FROM {table} AS \"t0\"{w} GROUP BY 1 ORDER BY 2 DESC NULLS LAST, 1 LIMIT {limit}",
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

    fn catalog() -> Catalog {
        let c = sample_collection();
        Catalog::from([(c.name.to_string(), c)])
    }

    fn board(v: Value) -> Dashboard {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_first_stored_shape_still_reads() {
        let d = board(
            json!({"widgets": [{"kind": "metric", "title": {"en": "Products"},
            "query": {"collection": "products", "aggregate": "count"}, "x": 0, "y": 0, "w": 3, "h": 2}]}),
        );
        assert!(d.variables.is_empty() && d.name.is_empty());
        assert_eq!(d.widgets[0].query.as_ref().unwrap().collection, "products");
        d.check(&catalog()).unwrap();
    }

    #[test]
    fn round_trips_every_part() {
        let v = json!({
            "name": {"ar": "المبيعات"},
            "variables": [
                {"key": "period", "label": {"en": "Period"}, "kind": "date_range", "default": "30d"},
                {"key": "state", "kind": "choice", "collection": "products", "field": "status"}
            ],
            "widgets": [
                {"kind": "metric", "title": {}, "query": {"collection": "products", "aggregate": "sum", "field": "price"},
                 "bind": {"period": "created_at", "state": "status"}, "display": {"suffix": " SAR", "compare": true},
                 "x": 0, "y": 0, "w": 3, "h": 2},
                {"kind": "list", "title": {}, "query": {"collection": "products", "aggregate": "count"},
                 "list": {"fields": ["title", "price"], "sort": "-created_at", "limit": 5}, "x": 3, "y": 0, "w": 6, "h": 4},
                {"kind": "text", "title": {}, "text": {"en": "Notes"}, "x": 9, "y": 0, "w": 3, "h": 2}
            ]
        });
        let d = board(v);
        d.check(&catalog()).unwrap();
        assert_eq!(board(serde_json::to_value(&d).unwrap()), d);
    }

    #[test]
    fn checks_bindings_and_kinds() {
        let w = |extra: Value| {
            let mut base = json!({"kind": "metric", "title": {}, "query": {"collection": "products", "aggregate": "count"},
                "x": 0, "y": 0, "w": 3, "h": 2});
            base.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            base
        };
        let vars = json!([{"key": "period", "kind": "date_range"}]);
        let err = |d: Value| board(d).check(&catalog()).unwrap_err();
        // Unknown variable, and a date range on a field that is not a date.
        assert!(matches!(
            err(json!({"variables": vars, "widgets": [w(json!({"bind": {"nope": "status"}}))]})),
            CoreError::InvalidConfig(_)
        ));
        assert!(matches!(
            err(json!({"variables": vars, "widgets": [w(json!({"bind": {"period": "status"}}))]})),
            CoreError::InvalidConfig(_)
        ));
        board(
            json!({"variables": vars, "widgets": [w(json!({"bind": {"period": "updated_at"}}))]}),
        )
        .check(&catalog())
        .unwrap();
        // Unknown field and collection.
        assert!(matches!(
            err(
                json!({"widgets": [w(json!({"query": {"collection": "products", "aggregate": "sum", "field": "nope"}}))]})
            ),
            CoreError::UnknownField { .. }
        ));
        assert!(matches!(
            err(
                json!({"widgets": [w(json!({"query": {"collection": "ghosts", "aggregate": "count"}}))]})
            ),
            CoreError::UnknownCollection(_)
        ));
        // Progress needs a goal; lists need fields; text has no query.
        assert!(matches!(
            err(json!({"widgets": [w(json!({"kind": "progress"}))]})),
            CoreError::InvalidConfig(_)
        ));
        assert!(matches!(
            err(json!({"widgets": [w(json!({"kind": "list"}))]})),
            CoreError::InvalidConfig(_)
        ));
        assert!(matches!(
            err(json!({"widgets": [w(json!({"kind": "text"}))]})),
            CoreError::InvalidConfig(_)
        ));
        // Keys are plain and unique.
        assert!(matches!(
            err(json!({"variables": [{"key": "Bad Key", "kind": "date_range"}]})),
            CoreError::InvalidConfig(_)
        ));
        assert!(matches!(
            err(
                json!({"variables": [{"key": "a", "kind": "date_range"}, {"key": "a", "kind": "date_range"}]})
            ),
            CoreError::InvalidConfig(_)
        ));
        // A time series buckets on a date field only.
        assert!(matches!(
            err(
                json!({"widgets": [w(json!({"query": {"collection": "products", "aggregate": "count", "time_bucket": "day", "date_field": "status"}}))]})
            ),
            CoreError::InvalidConfig(_)
        ));
    }

    #[test]
    fn viewers_see_only_what_they_can_read() {
        let d = board(json!({
            "variables": [
                {"key": "period", "kind": "date_range"},
                {"key": "owner", "kind": "choice", "collection": "secrets", "field": "name"}
            ],
            "widgets": [
                {"kind": "metric", "title": {}, "query": {"collection": "products", "aggregate": "count"},
                 "bind": {"period": "created_at", "owner": "status"}, "x": 0, "y": 0, "w": 3, "h": 2},
                {"kind": "metric", "title": {}, "query": {"collection": "secrets", "aggregate": "count"}, "x": 3, "y": 0, "w": 3, "h": 2},
                {"kind": "text", "title": {}, "text": {"en": "hi"}, "x": 6, "y": 0, "w": 3, "h": 2}
            ]
        }));
        let seen = d.for_viewer(|c| c == "products");
        assert_eq!(seen.variables.len(), 1);
        assert_eq!(seen.widgets.len(), 2);
        assert_eq!(seen.widgets[0].bind.keys().collect::<Vec<_>>(), ["period"]);
        assert_eq!(seen.widgets[1].kind, WidgetKind::Text);
    }

    #[test]
    fn time_series_use_the_named_date_field() {
        let mut c = sample_collection();
        c.fields
            .push(serde_json::from_value(json!({"name": "sold_on", "type": "date"})).unwrap());
        let out = compile(
            &Postgres,
            &c,
            &wq(json!({"collection": "products", "aggregate": "sum", "field": "price", "time_bucket": "week", "date_field": "sold_on"})),
            &AccessScope::full(),
        )
        .unwrap();
        assert!(
            out.sql.contains("date_trunc('week', \"sold_on\")"),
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
