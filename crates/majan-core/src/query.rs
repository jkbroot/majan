//! Compiles validated queries to SQL + bound values.
//!
//! Every identifier comes from the collection schema (never from raw input)
//! and every value is bound as a parameter. Permission scopes are applied here,
//! at every level of a relational query, so no code path can read a row or
//! field the caller may not see.
//!
//! Relational reads use correlated JSON subqueries, so one round trip returns
//! a whole tree: `?fields=title,author.name,tags.label,comments.body`.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::ddl::Catalog;
use crate::dialect::Dialect;
use crate::error::{CoreError, CoreResult};
use crate::filter::{Filter, Op, Quant};
use crate::i18n::LocaleContext;
use crate::permission::AccessScope;
use crate::schema::{Collection, FieldType, Relation};

pub const DEFAULT_LIMIT: u32 = 25;
pub const MAX_LIMIT: u32 = 500;
/// How deep `a.b.c.d` may go.
pub const MAX_RELATION_DEPTH: usize = 3;
/// Rows returned per to-many relation per parent row.
pub const RELATION_LIMIT: u32 = 100;

/// A list query as received from the API (`?fields=a,b&sort=-price&limit=10`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReadQuery {
    #[serde(default)]
    pub fields: Option<Vec<String>>,
    #[serde(default)]
    pub filter: Option<Value>,
    /// Field names; a leading `-` sorts descending.
    #[serde(default)]
    pub sort: Vec<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    /// Free-text search across string/text fields.
    #[serde(default)]
    pub search: Option<String>,
}

/// SQL ready to run, with values to bind in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub sql: String,
    pub binds: Vec<Value>,
}

/// What the compiler needs to follow relations: every collection, and the
/// caller's read scope for any of them (an error means "not readable").
#[derive(Clone, Copy)]
pub struct Related<'a> {
    pub collections: &'a Catalog,
    pub read_scope: &'a dyn Fn(&str) -> CoreResult<AccessScope>,
}

/// Builds SQL for one collection. Holds the bind list while compiling.
pub struct Compiler<'a> {
    dialect: &'a dyn Dialect,
    collection: &'a Collection,
    binds: Vec<Value>,
    locales: LocaleContext,
    related: Option<Related<'a>>,
    depth: usize,
    /// Relevance of a full-text search, ordered by when no sort is given.
    rank: Option<Rank>,
    /// Seals encrypted values; without one they cannot be written.
    sealer: Option<&'a dyn crate::sealed::Sealer>,
}

/// What a full-text search ranks by: the matched vectors against any word.
struct Rank {
    language: crate::search::Language,
    vectors: Vec<String>,
    query: String,
}

/// m2m values to sync: (field name, related ids).
type Links = Vec<(String, Vec<Value>)>;

/// Fields requested at one level: plain columns plus relation sub-selections.
#[derive(Debug, Default)]
struct Selection {
    columns: Vec<String>,
    relations: BTreeMap<String, Vec<String>>,
}

impl<'a> Compiler<'a> {
    pub fn new(dialect: &'a dyn Dialect, collection: &'a Collection) -> Self {
        Self {
            dialect,
            collection,
            binds: Vec::new(),
            locales: LocaleContext::default(),
            related: None,
            depth: 0,
            rank: None,
            sealer: None,
        }
    }

    /// Enables writes to encrypted fields (`crate::sealed`).
    pub fn with_sealer(mut self, sealer: &'a dyn crate::sealed::Sealer) -> Self {
        self.sealer = Some(sealer);
        self
    }

    /// Sets the request locale and fallback chain for translatable fields.
    pub fn with_locales(mut self, locales: LocaleContext) -> Self {
        self.locales = locales;
        self
    }

    /// Enables relational fields, filters and m2m writes.
    pub fn with_related(mut self, related: Related<'a>) -> Self {
        self.related = Some(related);
        self
    }

    // ---- plumbing -------------------------------------------------------

    fn alias(&self) -> String {
        self.dialect.quote(&format!("t{}", self.depth))
    }

    fn col(&self, field: &str) -> String {
        if !self.collection.has_system_column(field) {
            // An adopted table without this timestamp: it reads as null.
            return "CAST(NULL AS timestamptz)".into();
        }
        format!("{}.{}", self.alias(), self.dialect.quote(field))
    }

    fn table(&self) -> String {
        self.collection.table_sql(self.dialect)
    }

    fn bind(&mut self, value: Value, kind: FieldType) -> String {
        self.binds.push(value);
        self.dialect.typed_placeholder(self.binds.len(), kind)
    }

    /// Binds a value being written to `field`; encrypted values are sealed.
    fn bind_write(&mut self, field: &str, value: Value, kind: FieldType) -> CoreResult<String> {
        if kind != FieldType::Encrypted {
            return Ok(self.bind(value, kind));
        }
        let value = match value {
            Value::Null => Value::Null,
            Value::String(s) => {
                let sealer = self.sealer.ok_or_else(|| CoreError::InvalidValue {
                    field: field.to_owned(),
                    reason: "encrypted fields cannot be written here".into(),
                })?;
                Value::String(sealer.seal(&s)?)
            }
            _ => {
                return Err(CoreError::InvalidValue {
                    field: field.to_owned(),
                    reason: "expected a string".into(),
                });
            }
        };
        Ok(self.bind(value, kind))
    }

    fn bind_untyped(&mut self, value: Value) -> String {
        self.binds.push(value);
        self.dialect.placeholder(self.binds.len())
    }

    fn bind_ids(&mut self, ids: Vec<Value>) -> String {
        let p = self.bind_untyped(Value::Array(ids));
        format!("CAST({p} AS bigint[])")
    }

    /// A compiler for a related collection that continues this bind list.
    fn child(&mut self, collection: &'a Collection) -> CoreResult<Compiler<'a>> {
        if self.depth + 1 > MAX_RELATION_DEPTH {
            return Err(CoreError::LimitExceeded(format!(
                "relations can be nested {MAX_RELATION_DEPTH} levels deep"
            )));
        }
        Ok(Compiler {
            dialect: self.dialect,
            collection,
            binds: std::mem::take(&mut self.binds),
            locales: self.locales.clone(),
            related: self.related,
            depth: self.depth + 1,
            rank: None,
            sealer: self.sealer,
        })
    }

    fn absorb(&mut self, child: Compiler<'a>) {
        self.binds = child.binds;
    }

    /// The relation of `field` plus the related collection and its read scope.
    fn follow(&self, field: &str) -> CoreResult<(&'a Relation, &'a Collection, AccessScope)> {
        let collection: &'a Collection = self.collection;
        let relation = collection
            .relation(field)
            .ok_or_else(|| CoreError::UnknownField {
                collection: collection.name.to_string(),
                field: field.to_owned(),
            })?;
        let related = self.related.ok_or_else(|| {
            CoreError::InvalidConfig("relations are not available in this context".into())
        })?;
        let target = related
            .collections
            .get(relation.related().as_str())
            .ok_or_else(|| CoreError::UnknownCollection(relation.related().to_string()))?;
        let scope = (related.read_scope)(target.name.as_str())?;
        Ok((relation, target, scope))
    }

    fn is_translatable(&self, field: &str) -> bool {
        self.collection
            .field(field)
            .is_ok_and(|f| f.translations.is_some())
    }

    /// Column expression for filtering/sorting: a translatable field is read in the query locale.
    fn column_expr(&mut self, field: &str) -> String {
        let col = self.col(field);
        if self.is_translatable(field) {
            let p = self.bind_untyped(Value::String(self.locales.query_locale().to_owned()));
            self.dialect.json_text(&col, &p)
        } else {
            col
        }
    }

    /// Column for the select list. With a locale, translations resolve through the fallback chain.
    fn select_expr(&mut self, field: &str) -> String {
        let col = self.col(field);
        if !self.collection.has_system_column(field) {
            return format!("{col} AS {}", self.dialect.quote(field));
        }
        if self.locales.locale.is_none() || !self.is_translatable(field) {
            return col;
        }
        let parts: Vec<String> = self
            .locales
            .chain()
            .into_iter()
            .map(|l| {
                let p = self.bind_untyped(Value::String(l));
                format!("NULLIF({}, '')", self.dialect.json_text(&col, &p))
            })
            .collect();
        format!(
            "COALESCE({}) AS {}",
            parts.join(", "),
            self.dialect.quote(field)
        )
    }

    // ---- reads ------------------------------------------------------------

    fn selection(
        &self,
        requested: Option<&[String]>,
        scope: &AccessScope,
    ) -> CoreResult<Selection> {
        let mut sel = Selection::default();
        let all = self.collection.all_field_names();
        let requested: Vec<String> = match requested {
            Some(list) if !list.is_empty() => list.to_vec(),
            _ => vec!["*".into()],
        };
        for path in requested {
            let (head, rest) = match path.split_once('.') {
                Some((h, r)) => (h, Some(r)),
                None => (path.as_str(), None),
            };
            if head == "*" {
                if rest.is_some() {
                    return Err(CoreError::InvalidFilter(
                        "`*.x` is not supported; name the relation".into(),
                    ));
                }
                for f in &all {
                    if scope.can_read_field(f) && !sel.columns.contains(f) {
                        sel.columns.push(f.clone());
                    }
                }
                continue;
            }
            let relation = self.collection.relation(head);
            if relation.is_none() {
                self.collection.field(head)?; // unknown → error, never interpolated
                if rest.is_some() {
                    return Err(CoreError::InvalidFilter(format!(
                        "`{head}` is not a relation"
                    )));
                }
                if !scope.can_read_field(head) {
                    return Err(CoreError::Forbidden);
                }
                if !sel.columns.iter().any(|c| c == head) {
                    sel.columns.push(head.to_owned());
                }
                continue;
            }
            if !scope.can_read_field(head) {
                return Err(CoreError::Forbidden);
            }
            match (relation, rest) {
                // A bare m2o returns the stored id.
                (Some(Relation::M2o { .. }), None) => {
                    if !sel.columns.iter().any(|c| c == head) {
                        sel.columns.push(head.to_owned());
                    }
                }
                // A bare to-many relation returns related ids.
                (_, None) => sel
                    .relations
                    .entry(head.to_owned())
                    .or_default()
                    .push("id".into()),
                (_, Some(r)) => sel
                    .relations
                    .entry(head.to_owned())
                    .or_default()
                    .push(r.to_owned()),
            }
        }
        // A nested m2o replaces its raw id column.
        sel.columns.retain(|c| !sel.relations.contains_key(c));
        if sel.columns.is_empty() && sel.relations.is_empty() {
            return Err(CoreError::Forbidden);
        }
        Ok(sel)
    }

    fn select_list(
        &mut self,
        requested: Option<&[String]>,
        scope: &AccessScope,
    ) -> CoreResult<String> {
        let sel = self.selection(requested, scope)?;
        let mut parts: Vec<String> = sel.columns.iter().map(|c| self.select_expr(c)).collect();
        for (name, sub) in &sel.relations {
            parts.push(self.relation_expr(name, sub)?);
        }
        Ok(parts.join(", "))
    }

    /// Soft-delete and row scope of this level, without user filters.
    fn scope_conditions(&mut self, scope: &AccessScope) -> CoreResult<Vec<String>> {
        let mut parts = Vec::new();
        if self.collection.soft_delete {
            parts.push(format!("{} IS NULL", self.col("deleted_at")));
        }
        if let Some(rows) = scope.row_filter.clone() {
            parts.push(self.filter(&rows)?);
        }
        Ok(parts)
    }

    /// Correlation between this level (`outer`) and a related level (`inner`).
    fn correlation(
        &self,
        relation: &Relation,
        outer_alias: &str,
        inner: &Compiler<'_>,
    ) -> CoreResult<String> {
        let q = |s: &str| self.dialect.quote(s);
        Ok(match relation {
            Relation::M2o { .. } => unreachable!("m2o correlation needs the column name"),
            Relation::O2m { field, .. } => {
                format!("{} = {outer_alias}.{}", inner.col(field.as_str()), q("id"))
            }
            Relation::M2m { .. } => {
                let (j, here, there) = relation.junction().ok_or_else(|| {
                    CoreError::InvalidConfig("m2m relation is missing its junction".into())
                })?;
                format!(
                    "{} IN (SELECT {} FROM {} WHERE {} = {outer_alias}.{})",
                    inner.col("id"),
                    q(there.as_str()),
                    q(j.as_str()),
                    q(here.as_str()),
                    q("id")
                )
            }
        })
    }

    fn relation_expr(&mut self, name: &str, sub: &[String]) -> CoreResult<String> {
        let (relation, target, scope) = self.follow(name)?;
        let outer = self.alias();
        let outer_col = self.col(name);
        let mut child = self.child(target)?;
        let list = child.select_list(Some(sub), &scope)?;
        let mut conds = vec![match relation {
            Relation::M2o { .. } => format!("{} = {outer_col}", child.col("id")),
            _ => self.correlation(relation, &outer, &child)?,
        }];
        conds.extend(child.scope_conditions(&scope)?);
        let from = format!(
            "FROM {} AS {} WHERE {}",
            child.table(),
            child.alias(),
            conds.join(" AND ")
        );
        let sql = match relation {
            Relation::M2o { .. } => {
                format!("(SELECT row_to_json(r) FROM (SELECT {list} {from} LIMIT 1) r)")
            }
            _ => format!(
                "(SELECT COALESCE(json_agg(r), '[]'::json) FROM (SELECT {list} {from} ORDER BY {} LIMIT {RELATION_LIMIT}) r)",
                child.col("id")
            ),
        };
        self.absorb(child);
        Ok(format!("{sql} AS {}", self.dialect.quote(name)))
    }

    /// `SELECT … FROM … WHERE … ORDER BY … LIMIT …`, wrapped to return a JSON array.
    pub fn select(mut self, query: &ReadQuery, scope: &AccessScope) -> CoreResult<Compiled> {
        let columns = self.select_list(query.fields.as_deref(), scope)?;
        let mut sql = format!("SELECT {columns} FROM {} AS {}", self.table(), self.alias());
        if let Some(where_sql) = self.where_clause(query, scope)? {
            sql.push_str(" WHERE ");
            sql.push_str(&where_sql);
        }
        let mut order = self.order_by(&query.sort, scope)?;
        if order.is_empty()
            && let Some(rank) = self.rank.take()
        {
            let p = self.bind_untyped(Value::String(rank.query));
            let q = crate::search::query(rank.language, &p);
            // An empty field has no vector; it adds nothing rather than NULL.
            let sum: Vec<String> = rank.vectors.iter().map(|v| format!("COALESCE(ts_rank_cd({v}, {q}), 0)")).collect();
            order = format!("({}) DESC, {} ASC", sum.join(" + "), self.col("id"));
        }
        if !order.is_empty() {
            sql.push_str(" ORDER BY ");
            sql.push_str(&order);
        }
        let limit = query.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
        let offset = query.offset.unwrap_or(0);
        sql.push_str(&format!(" LIMIT {limit} OFFSET {offset}"));
        Ok(Compiled {
            sql: self.dialect.wrap_json_array(&sql),
            binds: self.binds,
        })
    }

    /// One row by id, with the same rules as [`Compiler::select`].
    pub fn select_by_id(
        self,
        id: i64,
        query: &ReadQuery,
        scope: &AccessScope,
    ) -> CoreResult<Compiled> {
        let by_id = serde_json::json!({"id": {"_eq": id}});
        let filter = match &query.filter {
            Some(f) => serde_json::json!({"_and": [f, by_id]}),
            None => by_id,
        };
        let q = ReadQuery {
            filter: Some(filter),
            limit: Some(1),
            offset: None,
            sort: vec![],
            ..query.clone()
        };
        self.select(&q, scope)
    }

    /// `SELECT COUNT(*)` with the same visibility rules as [`Compiler::select`].
    pub fn count(mut self, query: &ReadQuery, scope: &AccessScope) -> CoreResult<Compiled> {
        let mut sql = format!(
            "SELECT COUNT(*) AS total FROM {} AS {}",
            self.table(),
            self.alias()
        );
        if let Some(where_sql) = self.where_clause(query, scope)? {
            sql.push_str(" WHERE ");
            sql.push_str(&where_sql);
        }
        Ok(Compiled {
            sql,
            binds: self.binds,
        })
    }

    fn where_clause(
        &mut self,
        query: &ReadQuery,
        scope: &AccessScope,
    ) -> CoreResult<Option<String>> {
        let mut parts = Vec::new();
        if let Some(raw) = &query.filter {
            let user_filter = Filter::parse(raw)?;
            self.assert_filter_fields_readable(&user_filter, scope)?;
            parts.push(self.filter(&user_filter)?);
        }
        if let Some(search) = query.search.as_deref().filter(|s| !s.trim().is_empty()) {
            if let Some(cond) = self.search(search, scope) {
                parts.push(cond);
            }
        }
        parts.extend(self.scope_conditions(scope)?);
        Ok(if parts.is_empty() {
            None
        } else {
            Some(parts.join(" AND "))
        })
    }

    /// Search over the text fields the caller may read. Collections with
    /// `meta.search` use their full-text indexes and remember a rank for
    /// [`Compiler::select`]; others (and searches with no word to index) use
    /// normalized substring matching, every word in some field.
    fn search(&mut self, input: &str, scope: &AccessScope) -> Option<String> {
        let fields: Vec<(String, bool)> = crate::search::searchable(self.collection)
            .filter(|f| scope.can_read_field(f.name.as_str()))
            .map(|f| (f.name.to_string(), f.translations.is_some()))
            .collect();
        if fields.is_empty() {
            return None;
        }
        let prefixes = crate::search::prefixes(input);
        if let Some(meta) = self.collection.meta.search
            && !prefixes.is_empty()
        {
            let vectors: Vec<String> = fields
                .iter()
                .map(|(f, tr)| crate::search::vector(meta.language, &crate::search::field_text(&self.col(f), *tr)))
                .collect();
            let mut ands = Vec::new();
            for w in &prefixes {
                let p = self.bind_untyped(Value::String(w.clone()));
                let q = crate::search::query(meta.language, &p);
                let ors: Vec<String> = vectors.iter().map(|v| format!("{v} @@ {q}")).collect();
                ands.push(format!("({})", ors.join(" OR ")));
            }
            self.rank = Some(Rank {
                language: meta.language,
                vectors,
                query: crate::search::any_of(&prefixes),
            });
            return Some(ands.join(" AND "));
        }
        let terms = crate::search::terms(input);
        let mut ands = Vec::new();
        for t in terms {
            let p = self.bind_untyped(Value::String(escape_like(&t)));
            let needle = format!("'%' || {} || '%'", crate::search::normalized(&p));
            let ors: Vec<String> = fields
                .iter()
                .map(|(f, tr)| {
                    let text = if *tr {
                        crate::search::field_text(&self.col(f), true)
                    } else {
                        format!("CAST({} AS text)", self.col(f))
                    };
                    format!("{} LIKE {needle}", crate::search::normalized(&text))
                })
                .collect();
            ands.push(format!("({})", ors.join(" OR ")));
        }
        (!ands.is_empty()).then(|| ands.join(" AND "))
    }

    /// A client may not filter on a field it cannot read (it could infer values).
    fn assert_filter_fields_readable(&self, f: &Filter, scope: &AccessScope) -> CoreResult<()> {
        match f {
            Filter::And(v) | Filter::Or(v) => v
                .iter()
                .try_for_each(|c| self.assert_filter_fields_readable(c, scope)),
            Filter::Cond { field, .. } | Filter::Rel { field, .. }
                if !scope.can_read_field(field) =>
            {
                Err(CoreError::Forbidden)
            }
            // Fields inside a relational filter are checked against the related scope when compiled.
            Filter::Cond { .. } | Filter::Rel { .. } => Ok(()),
        }
    }

    fn filter(&mut self, f: &Filter) -> CoreResult<String> {
        Ok(match f {
            Filter::And(v) | Filter::Or(v) if v.is_empty() => "TRUE".into(),
            Filter::And(v) => {
                let parts = v
                    .iter()
                    .map(|c| self.filter(c))
                    .collect::<CoreResult<Vec<_>>>()?;
                format!("({})", parts.join(" AND "))
            }
            Filter::Or(v) => {
                let parts = v
                    .iter()
                    .map(|c| self.filter(c))
                    .collect::<CoreResult<Vec<_>>>()?;
                format!("({})", parts.join(" OR "))
            }
            Filter::Cond { field, op, value } => self.condition(field, *op, value)?,
            Filter::Rel {
                field,
                quant,
                filter,
            } => self.relational_condition(field, *quant, filter)?,
        })
    }

    fn relational_condition(
        &mut self,
        field: &str,
        quant: Quant,
        inner: &Filter,
    ) -> CoreResult<String> {
        let (relation, target, scope) = self.follow(field)?;
        let outer = self.alias();
        let outer_col = self.col(field);
        let mut child = self.child(target)?;
        child.assert_filter_fields_readable(inner, &scope)?;
        let mut conds = vec![match relation {
            Relation::M2o { .. } => format!("{} = {outer_col}", child.col("id")),
            _ => self.correlation(relation, &outer, &child)?,
        }];
        conds.push(child.filter(inner)?);
        conds.extend(child.scope_conditions(&scope)?);
        let exists = format!(
            "EXISTS (SELECT 1 FROM {} AS {} WHERE {})",
            child.table(),
            child.alias(),
            conds.join(" AND ")
        );
        self.absorb(child);
        Ok(match quant {
            Quant::Some => exists,
            Quant::None => format!("NOT {exists}"),
        })
    }

    fn condition(&mut self, field: &str, op: Op, value: &Value) -> CoreResult<String> {
        let kind = self.collection.field(field)?.kind;
        if kind == FieldType::Encrypted && !matches!(op, Op::Null | Op::NotNull) {
            return Err(CoreError::InvalidFilter(format!(
                "`{field}` is encrypted: only _null and _nnull apply"
            )));
        }
        let col = if matches!(op, Op::Null | Op::NotNull) {
            self.col(field)
        } else {
            self.column_expr(field)
        };
        let cmp = |c: &mut Self, sym: &str| -> CoreResult<String> {
            if !kind.accepts(value) || value.is_null() {
                return Err(CoreError::InvalidFilter(format!("bad value for `{field}`")));
            }
            let p = c.bind(value.clone(), kind);
            Ok(format!("{col} {sym} {p}"))
        };
        Ok(match op {
            Op::Eq => cmp(self, "=")?,
            Op::Neq => cmp(self, "<>")?,
            Op::Lt => cmp(self, "<")?,
            Op::Lte => cmp(self, "<=")?,
            Op::Gt => cmp(self, ">")?,
            Op::Gte => cmp(self, ">=")?,
            Op::Null => format!("{col} IS NULL"),
            Op::NotNull => format!("{col} IS NOT NULL"),
            Op::In | Op::Nin => {
                let items = value.as_array().cloned().unwrap_or_default();
                if items.is_empty() {
                    return Ok(if op == Op::In {
                        "FALSE".into()
                    } else {
                        "TRUE".into()
                    });
                }
                let mut ps = Vec::new();
                for item in items {
                    if !kind.accepts(&item) {
                        return Err(CoreError::InvalidFilter(format!("bad value for `{field}`")));
                    }
                    ps.push(self.bind(item, kind));
                }
                let not = if op == Op::Nin { "NOT " } else { "" };
                format!("{col} {not}IN ({})", ps.join(", "))
            }
            Op::Contains | Op::StartsWith => {
                let s = value.as_str().ok_or_else(|| {
                    CoreError::InvalidFilter(format!("`{field}` expects a string"))
                })?;
                let pattern = if op == Op::Contains {
                    format!("%{}%", escape_like(s))
                } else {
                    format!("{}%", escape_like(s))
                };
                let p = self.bind_untyped(Value::String(pattern));
                format!("CAST({col} AS text) {} {p}", self.dialect.ilike())
            }
            Op::WithinRadius | Op::WithinBox => self.geo_condition(field, op, value)?,
        })
    }

    /// Geographic filters on a `geo_point` field (`crate::geo`). The values
    /// are bound as numbers; rows without a point never match.
    fn geo_condition(&mut self, field: &str, op: Op, value: &Value) -> CoreResult<String> {
        let geo = self
            .collection
            .find_field(field)
            .is_some_and(|f| f.kind == FieldType::Json && f.meta.interface.as_deref() == Some("geo_point"));
        if !geo {
            return Err(CoreError::InvalidFilter(format!("`{field}` is not a geo point field")));
        }
        let col = self.col(field);
        let lat = format!("CAST(({col}->>'lat') AS double precision)");
        let lng = format!("CAST(({col}->>'lng') AS double precision)");
        // CASE keeps the casts away from values that are not points.
        let guard =
            format!("(CASE WHEN jsonb_typeof({col}->'lat') = 'number' AND jsonb_typeof({col}->'lng') = 'number' THEN");
        let num = |c: &mut Self, x: f64| format!("CAST({} AS double precision)", c.bind_untyped(Value::from(x)));
        Ok(if op == Op::WithinRadius {
            let c = crate::geo::Circle::parse(value, field)?;
            let (plat, plng, km) = (num(self, c.lat), num(self, c.lng), num(self, c.km));
            format!(
                "{guard} 2 * {earth} * asin(least(1.0, sqrt(power(sin(radians({lat} - {plat}) / 2), 2) \
                 + cos(radians({plat})) * cos(radians({lat})) * power(sin(radians({lng} - {plng}) / 2), 2)))) <= {km} ELSE FALSE END)",
                earth = crate::geo::EARTH_KM
            )
        } else {
            let b = crate::geo::Bbox::parse(value, field)?;
            let (s, w, n, e) = (
                num(self, b.south),
                num(self, b.west),
                num(self, b.north),
                num(self, b.east),
            );
            let lng_ok = if b.west <= b.east {
                format!("{lng} BETWEEN {w} AND {e}")
            } else {
                format!("({lng} >= {w} OR {lng} <= {e})")
            };
            format!("{guard} {lat} BETWEEN {s} AND {n} AND {lng_ok} ELSE FALSE END)")
        })
    }

    fn order_by(&mut self, sort: &[String], scope: &AccessScope) -> CoreResult<String> {
        let mut parts = Vec::new();
        for s in sort.iter().take(5) {
            let (name, dir) = match s.strip_prefix('-') {
                Some(n) => (n, "DESC"),
                None => (s.as_str(), "ASC"),
            };
            if self.collection.field(name)?.kind == FieldType::Encrypted {
                return Err(CoreError::InvalidFilter(format!(
                    "`{name}` is encrypted and cannot be sorted"
                )));
            }
            if !scope.can_read_field(name) {
                return Err(CoreError::Forbidden);
            }
            let expr = self.column_expr(name);
            parts.push(format!("{expr} {dir}"));
        }
        Ok(parts.join(", "))
    }

    // ---- writes -------------------------------------------------------------

    /// Splits m2m values (written to junction tables) from column values.
    fn split_payload(&self, payload: &Map<String, Value>) -> (Map<String, Value>, Links) {
        let mut columns = Map::new();
        let mut links = Vec::new();
        for (k, v) in payload {
            match self.collection.relation(k) {
                Some(Relation::M2m { .. }) => {
                    links.push((k.clone(), v.as_array().cloned().unwrap_or_default()))
                }
                _ => {
                    columns.insert(k.clone(), v.clone());
                }
            }
        }
        (columns, links)
    }

    /// Turns translatable values into validated jsonb patches.
    fn prepare_payload(
        &self,
        payload: &Map<String, Value>,
        creating: bool,
    ) -> CoreResult<Map<String, Value>> {
        let mut out = Map::new();
        for (k, v) in payload {
            let f = self.collection.field(k)?;
            match f.translations {
                Some(spec) => {
                    let patch = self.locales.translation_patch(k, spec, v, creating)?;
                    out.insert(k.clone(), Value::Object(patch));
                }
                None => {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        if creating {
            for f in &self.collection.fields {
                if let Some(spec) = &f.translations {
                    if !spec.required.is_empty() && !out.contains_key(f.name.as_str()) {
                        return Err(CoreError::InvalidValue {
                            field: f.name.to_string(),
                            reason: format!("`{}` translation is required", spec.required[0]),
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    /// CTEs that sync m2m junction rows for the row(s) in CTE `t`. Only rows
    /// the caller can read may be linked.
    fn link_ctes(
        &mut self,
        links: Vec<(String, Vec<Value>)>,
        replace: bool,
    ) -> CoreResult<Vec<String>> {
        let mut ctes = Vec::new();
        for (i, (name, ids)) in links.into_iter().enumerate() {
            let (relation, target, scope) = self.follow(&name)?;
            let (j, here, there) = relation.junction().ok_or_else(|| {
                CoreError::InvalidConfig("m2m relation is missing its junction".into())
            })?;
            let (jq, hq, tq) = (
                self.dialect.quote(j.as_str()),
                self.dialect.quote(here.as_str()),
                self.dialect.quote(there.as_str()),
            );
            let ids_sql = self.bind_ids(ids);
            if replace {
                ctes.push(format!(
                    "d{i} AS (DELETE FROM {jq} USING t WHERE {jq}.{hq} = t.{id} AND NOT ({jq}.{tq} = ANY({ids_sql})))",
                    id = self.dialect.quote("id")
                ));
            }
            let mut child = self.child(target)?;
            let mut conds = vec![format!("{} = ANY({ids_sql})", child.col("id"))];
            conds.extend(child.scope_conditions(&scope)?);
            let visible = format!(
                "SELECT {} FROM {} AS {} WHERE {}",
                child.col("id"),
                child.table(),
                child.alias(),
                conds.join(" AND ")
            );
            self.absorb(child);
            ctes.push(format!(
                "l{i} AS (INSERT INTO {jq} ({hq}, {tq}) SELECT t.{id}, x.{id} FROM t CROSS JOIN LATERAL ({visible}) x ON CONFLICT DO NOTHING)",
                id = self.dialect.quote("id")
            ));
        }
        Ok(ctes)
    }

    fn finish_write(&self, ctes: Vec<String>) -> String {
        format!(
            "WITH {} SELECT COALESCE(json_agg(t), '[]'::json) AS data FROM t",
            ctes.join(", ")
        )
    }

    /// `INSERT … RETURNING id` (+ junction rows). Read the row back with the read scope.
    pub fn insert(
        mut self,
        payload: &Map<String, Value>,
        scope: &AccessScope,
    ) -> CoreResult<Compiled> {
        self.collection.validate_payload(payload, true)?;
        scope.check_writable_fields(payload.keys())?;
        let (columns, links) = self.split_payload(payload);
        let mut payload = self.prepare_payload(&columns, true)?;
        for (k, v) in &scope.presets {
            payload.insert(k.clone(), v.clone());
        }
        let id = self.dialect.quote("id");
        // Adopted tables may have timestamps with no database default.
        let collection: &'a Collection = self.collection;
        let stamps: Vec<&str> = match &collection.source {
            Some(s) => [("created_at", s.created_at), ("updated_at", s.updated_at)]
                .into_iter()
                .filter(|(_, has)| *has)
                .map(|(n, _)| n)
                .collect(),
            None => Vec::new(),
        };
        let main = if payload.is_empty() && stamps.is_empty() {
            format!(
                "t AS (INSERT INTO {} DEFAULT VALUES RETURNING {id})",
                self.table()
            )
        } else {
            let mut cols = Vec::new();
            let mut vals = Vec::new();
            for (k, v) in payload {
                let translatable = self.is_translatable(&k);
                let kind = if translatable {
                    FieldType::Json
                } else {
                    self.collection.field(&k)?.kind
                };
                cols.push(self.dialect.quote(&k));
                let p = self.bind_write(&k, v, kind)?;
                vals.push(if translatable {
                    format!("jsonb_strip_nulls({p})")
                } else {
                    p
                });
            }
            for n in stamps {
                cols.push(self.dialect.quote(n));
                vals.push("now()".into());
            }
            format!(
                "t AS (INSERT INTO {} ({}) VALUES ({}) RETURNING {id})",
                self.table(),
                cols.join(", "),
                vals.join(", ")
            )
        };
        let mut ctes = vec![main];
        ctes.extend(self.link_ctes(links, false)?);
        Ok(Compiled {
            sql: self.finish_write(ctes),
            binds: self.binds,
        })
    }

    /// `UPDATE … WHERE id = ? AND <row scope> RETURNING id` (+ junction sync).
    pub fn update(
        mut self,
        id: i64,
        payload: &Map<String, Value>,
        scope: &AccessScope,
    ) -> CoreResult<Compiled> {
        self.collection.validate_payload(payload, false)?;
        scope.check_writable_fields(payload.keys())?;
        if payload.is_empty() {
            return Err(CoreError::InvalidValue {
                field: "*".into(),
                reason: "nothing to update".into(),
            });
        }
        let (columns, links) = self.split_payload(payload);
        let payload = self.prepare_payload(&columns, false)?;
        let mut sets = Vec::new();
        for (k, v) in &payload {
            let col = self.dialect.quote(k);
            if self.is_translatable(k) {
                // Merge so other locales survive; a null removes one translation.
                let p = self.bind(v.clone(), FieldType::Json);
                let current = self.col(k);
                sets.push(format!(
                    "{col} = jsonb_strip_nulls(COALESCE({current}, '{{}}'::jsonb) || {p})"
                ));
            } else {
                let kind = self.collection.field(k)?.kind;
                let p = self.bind_write(k, v.clone(), kind)?;
                sets.push(format!("{col} = {p}"));
            }
        }
        if self.collection.has_system_column("updated_at") {
            sets.push(format!("{} = now()", self.dialect.quote("updated_at")));
        }
        let where_sql = self.id_and_scope(id, scope)?;
        let main = format!(
            "t AS (UPDATE {} AS {} SET {} WHERE {where_sql} RETURNING {})",
            self.table(),
            self.alias(),
            sets.join(", "),
            self.col("id")
        );
        let mut ctes = vec![main];
        ctes.extend(self.link_ctes(links, true)?);
        Ok(Compiled {
            sql: self.finish_write(ctes),
            binds: self.binds,
        })
    }

    /// `DELETE … WHERE id = ? AND <row scope>` (or a soft delete).
    pub fn delete(mut self, id: i64, scope: &AccessScope) -> CoreResult<Compiled> {
        let where_sql = self.id_and_scope(id, scope)?;
        let sql = if self.collection.soft_delete {
            format!(
                "UPDATE {} AS {} SET {} = now() WHERE {where_sql}",
                self.table(),
                self.alias(),
                self.dialect.quote("deleted_at")
            )
        } else {
            format!(
                "DELETE FROM {} AS {} WHERE {where_sql}",
                self.table(),
                self.alias()
            )
        };
        Ok(Compiled {
            sql,
            binds: self.binds,
        })
    }

    /// Clears `deleted_at` of a soft-deleted row the scope may update.
    pub fn undelete(mut self, id: i64, scope: &AccessScope) -> CoreResult<Compiled> {
        if !self.collection.soft_delete {
            return Err(CoreError::InvalidConfig("the collection does not keep deleted items".into()));
        }
        let p = self.bind(Value::from(id), FieldType::BigInteger);
        let mut parts = vec![format!("{} = {p}", self.col("id")), format!("{} IS NOT NULL", self.col("deleted_at"))];
        if let Some(rows) = scope.row_filter.clone() {
            parts.push(self.filter(&rows)?);
        }
        let sql = format!(
            "UPDATE {} AS {} SET {} = NULL WHERE {}",
            self.table(),
            self.alias(),
            self.dialect.quote("deleted_at"),
            parts.join(" AND ")
        );
        Ok(Compiled { sql, binds: self.binds })
    }

    fn id_and_scope(&mut self, id: i64, scope: &AccessScope) -> CoreResult<String> {
        let p = self.bind(Value::from(id), FieldType::BigInteger);
        let mut parts = vec![format!("{} = {p}", self.col("id"))];
        for c in self.scope_conditions(scope)? {
            parts.push(format!("({c})"));
        }
        Ok(parts.join(" AND "))
    }
}

/// Compiles only a ` WHERE …` clause (or empty) for `filter`, honouring
/// soft-delete and field readability. Used by dashboards (table alias `t0`);
/// the caller merges the row scope into `filter`.
pub fn where_only(
    dialect: &dyn Dialect,
    collection: &Collection,
    filter: Option<&Filter>,
    scope: &AccessScope,
) -> CoreResult<Compiled> {
    let mut c = Compiler::new(dialect, collection);
    let mut parts = Vec::new();
    if collection.soft_delete {
        parts.push(format!("{} IS NULL", c.col("deleted_at")));
    }
    if let Some(f) = filter {
        c.assert_filter_fields_readable(
            f,
            &AccessScope {
                row_filter: None,
                ..scope.clone()
            },
        )?;
        parts.push(c.filter(f)?);
    }
    let sql = if parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", parts.join(" AND "))
    };
    Ok(Compiled {
        sql,
        binds: c.binds,
    })
}

/// Escapes `%`, `_` and `\` so user text is matched literally in LIKE.
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::dialect::Postgres;
    use crate::schema::{sample_catalog, sample_collection};

    fn q(v: Value) -> ReadQuery {
        serde_json::from_value(v).unwrap()
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn compiles_geo_filters_with_bound_numbers() {
        let c: Collection = serde_json::from_value(json!({"name": "shops", "fields": [
            {"name": "loc", "type": "json", "nullable": true, "meta": {"interface": "geo_point"}},
            {"name": "data", "type": "json", "nullable": true}
        ]}))
        .unwrap();
        let near = q(json!({"filter": {"loc": {"_within_radius": {"lat": 24.7, "lng": 46.7, "km": 5}}}}));
        let out = Compiler::new(&Postgres, &c)
            .select(&near, &AccessScope::full())
            .unwrap();
        assert!(
            out.sql.contains("asin(") && out.sql.contains("ELSE FALSE END"),
            "{}",
            out.sql
        );
        assert_eq!(out.binds, vec![json!(24.7), json!(46.7), json!(5.0)]);
        let boxed =
            q(json!({"filter": {"loc": {"_within_box": {"south": 10, "west": 170, "north": 20, "east": -170}}}}));
        let out = Compiler::new(&Postgres, &c)
            .select(&boxed, &AccessScope::full())
            .unwrap();
        assert!(out.sql.contains(" OR "), "antimeridian: {}", out.sql);
        assert_eq!(out.binds.len(), 4);
        let other = q(json!({"filter": {"data": {"_within_radius": {"lat": 0, "lng": 0, "km": 1}}}}));
        assert!(
            Compiler::new(&Postgres, &c)
                .select(&other, &AccessScope::full())
                .is_err(),
            "not a geo field"
        );
        let injected = q(json!({"filter": {"loc": {"_within_radius": {"lat": "0) OR 1=1 --", "lng": 0, "km": 1}}}}));
        assert!(
            Compiler::new(&Postgres, &c)
                .select(&injected, &AccessScope::full())
                .is_err()
        );
        let hidden = AccessScope {
            readable_fields: Some(vec!["id".into()]),
            ..AccessScope::default()
        };
        assert!(
            Compiler::new(&Postgres, &c).select(&near, &hidden).is_err(),
            "unreadable field"
        );
    }

    #[test]
    fn compiles_a_filtered_sorted_page() {
        let c = sample_collection();
        let out = Compiler::new(&Postgres, &c)
            .select(
                &q(json!({"fields": ["id", "title"], "filter": {"price": {"_gt": 10}}, "sort": ["-price"], "limit": 10})),
                &AccessScope::full(),
            )
            .unwrap();
        assert_eq!(
            out.sql,
            "SELECT COALESCE(json_agg(t), '[]'::json) AS data FROM (SELECT \"t0\".\"id\", \"t0\".\"title\" FROM \"products\" AS \"t0\" \
             WHERE \"t0\".\"price\" > CAST($1 AS numeric) ORDER BY \"t0\".\"price\" DESC LIMIT 10 OFFSET 0) t"
        );
        assert_eq!(out.binds, vec![json!(10)]);
    }

    #[test]
    fn values_are_never_interpolated() {
        let c = sample_collection();
        let evil = "x'; DROP TABLE products; --";
        let out = Compiler::new(&Postgres, &c)
            .select(
                &q(json!({"filter": {"title": {"_eq": evil}}})),
                &AccessScope::full(),
            )
            .unwrap();
        assert!(!out.sql.contains("DROP"));
        assert_eq!(out.binds, vec![json!(evil)]);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let c = sample_collection();
        let r = Compiler::new(&Postgres, &c)
            .select(&q(json!({"sort": ["password"]})), &AccessScope::full());
        assert!(matches!(r, Err(CoreError::UnknownField { .. })));
    }

    #[test]
    fn search_and_sort_skip_hidden_fields() {
        let c = sample_collection();
        let scope = AccessScope {
            readable_fields: Some(vec!["id".into(), "title".into()]),
            ..AccessScope::full()
        };
        let out = Compiler::new(&Postgres, &c)
            .select(&q(json!({"search": "x"})), &scope)
            .unwrap();
        assert!(out.sql.contains("\"title\""), "{}", out.sql);
        assert!(
            !out.sql.contains("\"status\"") && !out.sql.contains("\"name\""),
            "hidden text fields are not searched: {}",
            out.sql
        );
        let sorted = Compiler::new(&Postgres, &c).select(&q(json!({"sort": ["-status"]})), &scope);
        assert!(
            matches!(sorted, Err(CoreError::Forbidden)),
            "sorting by a hidden field would leak its order"
        );
    }

    #[test]
    fn limit_is_capped() {
        let c = sample_collection();
        let out = Compiler::new(&Postgres, &c)
            .select(&q(json!({"limit": 100000})), &AccessScope::full())
            .unwrap();
        assert!(out.sql.contains("LIMIT 500"));
    }

    #[test]
    fn row_scope_is_always_applied() {
        let c = sample_collection();
        let scope = AccessScope {
            row_filter: Some(Filter::parse(&json!({"owner_id": {"_eq": 7}})).unwrap()),
            ..AccessScope::full()
        };
        let upd = Compiler::new(&Postgres, &c)
            .update(1, &obj(json!({"title": "x"})), &scope)
            .unwrap();
        assert!(
            upd.sql.contains(
                "\"t0\".\"id\" = CAST($2 AS bigint) AND (\"t0\".\"owner_id\" = CAST($3 AS bigint))"
            ),
            "{}",
            upd.sql
        );
        assert!(
            upd.sql.contains("RETURNING \"t0\".\"id\""),
            "writes only return ids"
        );
    }

    #[test]
    fn hidden_fields_are_dropped_and_not_filterable() {
        let c = sample_collection();
        let scope = AccessScope {
            readable_fields: Some(vec!["id".into(), "title".into()]),
            ..AccessScope::full()
        };
        let out = Compiler::new(&Postgres, &c)
            .select(&ReadQuery::default(), &scope)
            .unwrap();
        assert!(
            out.sql
                .contains("SELECT \"t0\".\"id\", \"t0\".\"title\" FROM")
        );
        let r = Compiler::new(&Postgres, &c)
            .select(&q(json!({"filter": {"cost": {"_gt": 1}}})), &scope);
        assert_eq!(r, Err(CoreError::Forbidden));
    }

    fn ar() -> LocaleContext {
        LocaleContext::new(Some("ar"), vec!["ar".into(), "en".into()], "en").unwrap()
    }

    #[test]
    fn translatable_select_uses_fallback_chain() {
        let c = sample_collection();
        let out = Compiler::new(&Postgres, &c)
            .with_locales(ar())
            .select(
                &q(json!({"fields": ["id", "name"], "filter": {"name": {"_contains": "قلم"}}, "sort": ["name"]})),
                &AccessScope::full(),
            )
            .unwrap();
        assert!(
            out.sql.contains("COALESCE(NULLIF((\"t0\".\"name\"->>$1), ''), NULLIF((\"t0\".\"name\"->>$2), '')) AS \"name\""),
            "{}",
            out.sql
        );
        assert!(
            out.sql
                .contains("CAST((\"t0\".\"name\"->>$3) AS text) ILIKE $4"),
            "{}",
            out.sql
        );
        assert!(
            out.sql.contains("ORDER BY (\"t0\".\"name\"->>$5) ASC"),
            "{}",
            out.sql
        );
        assert_eq!(out.binds[..3], [json!("ar"), json!("en"), json!("ar")]);
    }

    #[test]
    fn translatable_update_merges_one_locale() {
        let c = sample_collection();
        let upd = Compiler::new(&Postgres, &c)
            .with_locales(ar())
            .update(1, &obj(json!({"name": "قلم"})), &AccessScope::full())
            .unwrap();
        assert!(
            upd.sql.contains("\"name\" = jsonb_strip_nulls(COALESCE(\"t0\".\"name\", '{}'::jsonb) || CAST($1 AS jsonb))"),
            "{}",
            upd.sql
        );
        assert_eq!(upd.binds[0], json!({"ar": "قلم"}));
    }

    #[test]
    fn translatable_insert_requires_required_locales() {
        let c = sample_collection();
        let base = json!({"title": "Pen", "price": 1, "status": "x"});
        assert!(
            Compiler::new(&Postgres, &c)
                .with_locales(ar())
                .insert(&obj(base.clone()), &AccessScope::full())
                .is_err()
        );
        let mut ok = obj(base);
        ok.insert("name".into(), json!({"ar": "قلم", "en": "Pen"}));
        let out = Compiler::new(&Postgres, &c)
            .insert(&ok, &AccessScope::full())
            .unwrap();
        assert!(out.sql.contains("jsonb_strip_nulls(CAST("));
    }

    #[test]
    fn like_input_is_escaped() {
        assert_eq!(escape_like("50%_off\\"), "50\\%\\_off\\\\");
    }

    // ---- relations ----

    fn compile_posts(query: Value, deny: &'static [&'static str]) -> CoreResult<Compiled> {
        let cat = sample_catalog();
        let read = move |name: &str| -> CoreResult<AccessScope> {
            if deny.contains(&name) {
                return Err(CoreError::Forbidden);
            }
            Ok(if name == "authors" {
                AccessScope {
                    readable_fields: Some(vec!["id".into(), "name".into()]),
                    ..AccessScope::full()
                }
            } else {
                AccessScope::full()
            })
        };
        let related = Related {
            collections: &cat,
            read_scope: &read,
        };
        Compiler::new(&Postgres, &cat["posts"])
            .with_related(related)
            .select(&q(query), &AccessScope::full())
    }

    #[test]
    fn reads_nested_relations_in_one_query() {
        let out = compile_posts(
            json!({"fields": ["title", "author.name", "tags.label", "comments.body"]}),
            &[],
        )
        .unwrap();
        let sql = out.sql;
        assert!(
            sql.contains("(SELECT row_to_json(r) FROM (SELECT \"t1\".\"name\" FROM \"authors\" AS \"t1\" WHERE \"t1\".\"id\" = \"t0\".\"author\" LIMIT 1) r) AS \"author\""),
            "{sql}"
        );
        assert!(
            sql.contains("WHERE \"t1\".\"id\" IN (SELECT \"tags_id\" FROM \"posts_tags\" WHERE \"posts_id\" = \"t0\".\"id\")"),
            "{sql}"
        );
        assert!(sql.contains("WHERE \"t1\".\"post\" = \"t0\".\"id\" ORDER BY \"t1\".\"id\" LIMIT 100) r) AS \"comments\""), "{sql}");
    }

    #[test]
    fn bare_relations_return_ids() {
        let sql = compile_posts(json!({"fields": ["author", "tags"]}), &[])
            .unwrap()
            .sql;
        assert!(sql.contains("\"t0\".\"author\""), "m2o id column");
        assert!(sql.contains("SELECT \"t1\".\"id\" FROM \"tags\""), "{sql}");
    }

    #[test]
    fn related_permissions_apply() {
        assert_eq!(
            compile_posts(json!({"fields": ["author.secret"]}), &[]).unwrap_err(),
            CoreError::Forbidden
        );
        assert_eq!(
            compile_posts(json!({"fields": ["tags.label"]}), &["tags"]).unwrap_err(),
            CoreError::Forbidden
        );
        assert!(compile_posts(json!({"fields": ["author.name"]}), &[]).is_ok());
    }

    #[test]
    fn filters_through_relations() {
        let out = compile_posts(
            json!({"fields": ["id"], "filter": {"_and": [
                {"author": {"name": {"_eq": "Sara"}}},
                {"comments": {"_none": {"body": {"_contains": "spam"}}}},
                {"tags": {"_some": {"label": {"_in": ["rust", "web"]}}}}
            ]}}),
            &[],
        )
        .unwrap();
        let sql = out.sql;
        assert!(sql.contains("EXISTS (SELECT 1 FROM \"authors\" AS \"t1\" WHERE \"t1\".\"id\" = \"t0\".\"author\" AND \"t1\".\"name\" = CAST($1 AS varchar))"), "{sql}");
        assert!(sql.contains("NOT EXISTS (SELECT 1 FROM \"comments\" AS \"t1\" WHERE \"t1\".\"post\" = \"t0\".\"id\""), "{sql}");
        assert_eq!(
            out.binds,
            vec![json!("Sara"), json!("%spam%"), json!("rust"), json!("web")]
        );
        assert_eq!(
            compile_posts(json!({"filter": {"author": {"secret": {"_eq": "x"}}}}), &[])
                .unwrap_err(),
            CoreError::Forbidden,
            "cannot filter on a hidden related field"
        );
    }

    #[test]
    fn nesting_depth_is_limited() {
        let r = compile_posts(
            json!({"fields": ["comments.post.comments.post.title"]}),
            &[],
        );
        assert!(matches!(r, Err(CoreError::LimitExceeded(_))), "{r:?}");
    }

    #[test]
    fn m2m_writes_only_link_visible_rows() {
        let cat = sample_catalog();
        let read = |_: &str| Ok(AccessScope::full());
        let related = Related {
            collections: &cat,
            read_scope: &read,
        };
        let out = Compiler::new(&Postgres, &cat["posts"])
            .with_related(related)
            .update(5, &obj(json!({"tags": [1, 2]})), &AccessScope::full())
            .unwrap();
        assert!(out.sql.contains("d0 AS (DELETE FROM \"posts_tags\" USING t WHERE \"posts_tags\".\"posts_id\" = t.\"id\""), "{}", out.sql);
        assert!(out.sql.contains("INSERT INTO \"posts_tags\" (\"posts_id\", \"tags_id\") SELECT t.\"id\", x.\"id\" FROM t CROSS JOIN LATERAL (SELECT \"t1\".\"id\" FROM \"tags\" AS \"t1\" WHERE \"t1\".\"id\" = ANY("), "{}", out.sql);
        assert!(out.sql.contains("ON CONFLICT DO NOTHING"));
        assert!(out.binds.contains(&json!([1, 2])));
    }

    #[test]
    fn search_is_normalized_and_per_word() {
        let c = sample_collection();
        let out = Compiler::new(&Postgres, &c)
            .select(&q(json!({"search": "  مدرسة 50% "})), &AccessScope::full())
            .unwrap();
        assert!(out.sql.contains("public.majan_normalize(CAST(\"t0\".\"title\" AS text)) LIKE '%' || public.majan_normalize($1) || '%'"), "{}", out.sql);
        assert!(out.sql.contains("public.majan_normalize(public.majan_json_text(\"t0\".\"name\"))"), "{}", out.sql);
        assert_eq!(out.binds[0], json!("مدرسة"));
        assert_eq!(out.binds[1], json!("50\\%"));
        assert!(!out.sql.contains("ts_rank"), "no full-text without meta.search");
    }

    #[test]
    fn full_text_search_ranks_readable_fields_only() {
        let mut c = sample_collection();
        c.meta.search = Some(crate::search::SearchMeta::default());
        let scope = AccessScope {
            readable_fields: Some(vec!["id".into(), "title".into(), "name".into()]),
            ..AccessScope::full()
        };
        let out = Compiler::new(&Postgres, &c)
            .select(&q(json!({"search": "كتب' & !x"})), &scope)
            .unwrap();
        assert_eq!(out.binds, vec![json!("'كتب':*"), json!("'x':*"), json!("'كتب':* | 'x':*")]);
        assert!(out.sql.contains("@@ to_tsquery('arabic'::regconfig, $1) OR "), "a word may match any field: {}", out.sql);
        assert!(out.sql.contains(") AND ("), "every word must match: {}", out.sql);
        assert!(out.sql.contains("to_tsvector('arabic'::regconfig, \"t0\".\"title\") @@ to_tsquery('arabic'::regconfig, $1)"), "{}", out.sql);
        assert!(out.sql.contains("to_tsvector('arabic'::regconfig, public.majan_json_text(\"t0\".\"name\"))"), "{}", out.sql);
        assert!(!out.sql.contains("\"status\""), "unreadable fields are neither matched nor ranked: {}", out.sql);
        assert!(out.sql.contains("ORDER BY (COALESCE(ts_rank_cd("), "{}", out.sql);

        let sorted = Compiler::new(&Postgres, &c)
            .select(&q(json!({"search": "كتب", "sort": ["-title"]})), &scope)
            .unwrap();
        assert!(!sorted.sql.contains("ts_rank_cd"), "an explicit sort wins: {}", sorted.sql);
        let count = Compiler::new(&Postgres, &c).count(&q(json!({"search": "كتب"})), &scope).unwrap();
        assert!(count.sql.contains("@@") && !count.sql.contains("ORDER BY"));
        assert_eq!(count.binds.len(), 1, "no rank bind without ranking");

        // Nothing to index: substring search instead.
        let punct = Compiler::new(&Postgres, &c).select(&q(json!({"search": "!!"})), &scope).unwrap();
        assert!(punct.sql.contains("LIKE") && !punct.sql.contains("@@"), "{}", punct.sql);
    }

    #[test]
    fn adopted_tables_are_qualified_and_may_lack_timestamps() {
        let c: Collection = serde_json::from_value(serde_json::json!({
            "name": "posts",
            "fields": [{"name": "title", "type": "string", "nullable": true}],
            "source": {"schema": "public", "table": "posts", "created_at": true}
        }))
        .unwrap();
        let scope = AccessScope::full();
        let read = Compiler::new(&Postgres, &c)
            .select(
                &ReadQuery {
                    sort: vec!["-updated_at".into()],
                    ..Default::default()
                },
                &scope,
            )
            .unwrap();
        assert!(
            read.sql.contains("FROM \"public\".\"posts\" AS \"t0\""),
            "{}",
            read.sql
        );
        assert!(
            read.sql
                .contains("CAST(NULL AS timestamptz) AS \"updated_at\""),
            "{}",
            read.sql
        );
        assert!(read.sql.contains("\"t0\".\"created_at\""), "{}", read.sql);
        let payload = serde_json::json!({"title": "x"});
        let ins = Compiler::new(&Postgres, &c)
            .insert(payload.as_object().unwrap(), &scope)
            .unwrap();
        assert!(
            ins.sql.contains(
                "INSERT INTO \"public\".\"posts\" (\"title\", \"created_at\") VALUES (CAST($1"
            ),
            "{}",
            ins.sql
        );
        let upd = Compiler::new(&Postgres, &c)
            .update(1, payload.as_object().unwrap(), &scope)
            .unwrap();
        assert!(!upd.sql.contains("updated_at"), "{}", upd.sql);
    }
}
