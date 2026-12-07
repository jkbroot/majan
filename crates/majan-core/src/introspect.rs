//! Adopting tables of an existing PostgreSQL database (a Laravel app's, for
//! example) as collections, without changing them.
//!
//! The server reads the database catalog into [`DbTable`]s; this module turns
//! them into collection definitions with a `source`, and explains every table
//! and column it leaves out. Majan then reads and writes the rows through the
//! usual API and permissions, but the planner never runs DDL on these tables
//! (`ddl::guard`): their structure belongs to the application's migrations,
//! and adopting again picks up its changes.
//!
//! Phase 1 limits:
//! - single-tenant installs only (the server refuses the others);
//! - a table needs a one-column integer primary key named `id` with a default;
//! - columns of types without a field type are left out (reported);
//! - a foreign key becomes an m2o only when it is one column pointing at `id`
//!   of another adopted table.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ddl::Catalog;
use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::schema::{Collection, Field, FieldType, OnDelete, Relation, Source};

/// At most this many tables in one adoption.
pub const MAX_TABLES: usize = 200;

/// A column as the database catalog describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbColumn {
    pub name: String,
    /// `pg_type.typname` (`int8`, `varchar`, `timestamptz`, ...; `_text` for arrays).
    pub udt: String,
    /// `pg_type.typtype`: `b` base, `e` enum, `d` domain, ...
    #[serde(default = "base")]
    pub kind: String,
    pub nullable: bool,
    pub has_default: bool,
    /// Declared length of `varchar(n)`/`char(n)`.
    #[serde(default)]
    pub max_length: Option<i32>,
    /// A generated column: read only.
    #[serde(default)]
    pub generated: bool,
}

fn base() -> String {
    "b".into()
}

/// A one-column foreign key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbForeignKey {
    pub column: String,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_column: String,
    /// `pg_constraint.confdeltype`: `a` no action, `r` restrict, `c` cascade, `n` set null, `d` set default.
    pub on_delete: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbTable {
    pub schema: String,
    pub name: String,
    pub columns: Vec<DbColumn>,
    pub primary_key: Vec<String>,
    #[serde(default)]
    pub foreign_keys: Vec<DbForeignKey>,
    /// Columns with a one-column unique constraint or index.
    #[serde(default)]
    pub unique: Vec<String>,
}

/// What to adopt.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// Only these tables (all tables of the schema when empty).
    #[serde(default)]
    pub tables: Vec<String>,
    /// Collection names for tables, where the table name cannot be used.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Columns that look like secrets but should be fields anyway, as `table.column`.
    #[serde(default)]
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub table: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// A stable code the panel translates; `reason` is the English text.
    pub code: &'static str,
    pub reason: String,
    /// The column type, for `column_type`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    New,
    Changed,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Adopted {
    pub table: String,
    pub collection: String,
    pub status: Status,
}

/// The collections to store and a report of what was left out.
#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub adopted: Vec<Adopted>,
    pub skipped: Vec<Skipped>,
    #[serde(skip)]
    pub upsert: Vec<Collection>,
}

/// Columns whose names suggest secrets (password hashes, tokens, keys).
/// They are left out unless named in `Options::columns`: an adopted field is
/// readable by every principal its policies allow, exported, and copied into
/// revisions.
pub fn looks_secret(column: &str) -> bool {
    let c = column.to_ascii_lowercase();
    c.contains("password")
        || c.contains("secret")
        || c == "token"
        || c.ends_with("_token")
        || c.starts_with("two_factor_")
        || c.ends_with("api_key")
        || c.ends_with("private_key")
        || c.contains("otp")
}

/// The field type of a column type, if Majan has one.
fn field_type(c: &DbColumn) -> Option<FieldType> {
    if c.kind != "b" {
        return None; // enums, domains, composites, ranges
    }
    Some(match c.udt.as_str() {
        // Longer or unbounded text would not fit a string field (255 characters).
        "varchar" | "bpchar"
            if c.max_length
                .is_none_or(|n| n > crate::schema::MAX_STRING_CHARS as i32) =>
        {
            FieldType::Text
        }
        "varchar" | "bpchar" => FieldType::String,
        "text" | "citext" => FieldType::Text,
        "int2" | "int4" => FieldType::Integer,
        "int8" => FieldType::BigInteger,
        "numeric" | "float4" | "float8" => FieldType::Decimal,
        "bool" => FieldType::Boolean,
        "date" => FieldType::Date,
        "timestamp" | "timestamptz" => FieldType::DateTime,
        "jsonb" => FieldType::Json,
        "uuid" => FieldType::Uuid,
        _ => return None,
    })
}

fn on_delete(code: &str) -> OnDelete {
    match code {
        "c" => OnDelete::Cascade,
        "n" | "d" => OnDelete::SetNull,
        _ => OnDelete::Restrict,
    }
}

const TIMESTAMPS: [&str; 3] = ["created_at", "updated_at", "deleted_at"];

fn is_timestamp(c: &DbColumn) -> bool {
    c.kind == "b" && matches!(c.udt.as_str(), "timestamp" | "timestamptz")
}

type Why = (&'static str, String);

fn why(code: &'static str, reason: &str) -> Why {
    (code, reason.to_owned())
}

/// Why a table cannot be adopted, if it cannot.
fn table_problem(t: &DbTable) -> Option<Why> {
    if Ident::parse(&t.name).is_err() {
        return Some(why(
            "table_name",
            "the table name is not lowercase letters, digits and underscores",
        ));
    }
    if t.primary_key != ["id"] {
        return Some(why(
            "primary_key",
            "the primary key must be one column named `id`",
        ));
    }
    let id = t.columns.iter().find(|c| c.name == "id")?;
    if !matches!(id.udt.as_str(), "int2" | "int4" | "int8") || id.kind != "b" {
        return Some(why(
            "id_type",
            "`id` must be an integer (uuid and other keys come later)",
        ));
    }
    if !id.has_default {
        return Some(why(
            "id_default",
            "`id` needs a default (serial or identity)",
        ));
    }
    if t.columns.iter().any(|c| c.name == "tenant_id") {
        return Some(why(
            "tenant_column",
            "a `tenant_id` column is reserved for Majan's own tenancy",
        ));
    }
    None
}

fn skipped_table(t: &DbTable, (code, reason): Why) -> Skipped {
    Skipped {
        table: t.name.clone(),
        column: None,
        code,
        reason,
        detail: None,
    }
}

/// The collection name for a table: the table name unless it is reserved or
/// taken by another collection, then `<schema>_<table>`, or the one asked for.
fn collection_name(t: &DbTable, opts: &Options, taken: &BTreeSet<String>) -> Result<String, Why> {
    if let Some(n) = opts.names.get(&t.name) {
        Ident::parse_user(n)
            .map_err(|_| ("name_invalid", format!("`{n}` cannot be a collection name")))?;
        if taken.contains(n) {
            return Err(("name_exists", format!("collection `{n}` already exists")));
        }
        return Ok(n.clone());
    }
    for candidate in [t.name.clone(), format!("{}_{}", t.schema, t.name)] {
        if Ident::parse_user(&candidate).is_ok() && !taken.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Err(why(
        "name_taken",
        "its name is reserved or taken; choose a collection name for it",
    ))
}

/// Plans adopting `tables` (all of one schema) into `catalog`. Tables adopted
/// before are refreshed: new columns appear, gone ones leave, and labels,
/// rules, interfaces and relations added in Majan stay.
pub fn plan(tables: &[DbTable], catalog: &Catalog, opts: &Options) -> CoreResult<Plan> {
    let wanted: Vec<&DbTable> = if opts.tables.is_empty() {
        tables.iter().collect()
    } else {
        for name in &opts.tables {
            if !tables.iter().any(|t| &t.name == name) {
                return Err(CoreError::InvalidConfig(format!(
                    "table `{name}` was not found"
                )));
            }
        }
        tables
            .iter()
            .filter(|t| opts.tables.contains(&t.name))
            .collect()
    };
    if wanted.len() > MAX_TABLES {
        return Err(CoreError::LimitExceeded(format!(
            "adopt at most {MAX_TABLES} tables at a time"
        )));
    }
    let mut out = Plan::default();

    // Collection names first, so foreign keys between these tables resolve.
    let mut taken: BTreeSet<String> = catalog.keys().cloned().collect();
    let mut names: BTreeMap<(String, String), String> = catalog
        .values()
        .filter_map(|c| {
            c.source.as_ref().map(|s| {
                (
                    (s.schema.to_string(), s.table.to_string()),
                    c.name.to_string(),
                )
            })
        })
        .collect();
    let mut ok: Vec<&DbTable> = Vec::new();
    for t in wanted {
        if let Some(w) = table_problem(t) {
            out.skipped.push(skipped_table(t, w));
            continue;
        }
        if Ident::parse(&t.schema).is_err() {
            let w = why(
                "schema_name",
                "the schema name is not lowercase letters, digits and underscores",
            );
            out.skipped.push(skipped_table(t, w));
            continue;
        }
        let key = (t.schema.clone(), t.name.clone());
        if let std::collections::btree_map::Entry::Vacant(slot) = names.entry(key) {
            match collection_name(t, opts, &taken) {
                Ok(n) => {
                    taken.insert(n.clone());
                    slot.insert(n);
                }
                Err(w) => {
                    out.skipped.push(skipped_table(t, w));
                    continue;
                }
            }
        }
        ok.push(t);
    }

    for t in ok {
        let name = names[&(t.schema.clone(), t.name.clone())].clone();
        let before = catalog.get(&name);
        let mut c = build(t, &name, &names, before, opts, &mut out.skipped)?;
        if let Some(b) = before {
            keep_majan_parts(b, &mut c, catalog);
        }
        if let Err(e) = c.validate() {
            out.skipped
                .push(skipped_table(t, ("invalid", e.to_string())));
            continue;
        }
        let status = match before {
            None => Status::New,
            Some(b) if *b == c => Status::Unchanged,
            Some(_) => Status::Changed,
        };
        out.adopted.push(Adopted {
            table: t.name.clone(),
            collection: name,
            status: status.clone(),
        });
        if status != Status::Unchanged {
            out.upsert.push(c);
        }
    }
    Ok(out)
}

/// The collection for one table, as the database describes it now.
fn build(
    t: &DbTable,
    name: &str,
    names: &BTreeMap<(String, String), String>,
    before: Option<&Collection>,
    opts: &Options,
    skipped: &mut Vec<Skipped>,
) -> CoreResult<Collection> {
    let has = |col: &str| t.columns.iter().any(|c| c.name == col && is_timestamp(c));
    let mut source = Source {
        schema: Ident::parse(&t.schema)?,
        table: Ident::parse(&t.name)?,
        created_at: has("created_at"),
        updated_at: has("updated_at"),
        defaults: BTreeSet::new(),
    };
    let soft_delete = t
        .columns
        .iter()
        .any(|c| c.name == "deleted_at" && is_timestamp(c) && c.nullable);
    let skip =
        |skipped: &mut Vec<Skipped>, column: &str, (code, reason): Why, detail: Option<&str>| {
            skipped.push(Skipped {
                table: t.name.clone(),
                column: Some(column.to_owned()),
                code,
                reason,
                detail: detail.map(str::to_owned),
            })
        };
    let mut fields = Vec::new();
    for col in &t.columns {
        if col.name == "id" {
            continue;
        }
        if TIMESTAMPS.contains(&col.name.as_str()) {
            if !is_timestamp(col) {
                skip(
                    skipped,
                    &col.name,
                    why("system_column", "a system column name with another type"),
                    None,
                );
            }
            continue;
        }
        let wanted = opts
            .columns
            .iter()
            .any(|c| *c == format!("{}.{}", t.name, col.name));
        let kept = before.is_some_and(|b| b.find_field(&col.name).is_some());
        if looks_secret(&col.name) && !wanted && !kept {
            let w = why(
                "secret",
                "looks like a secret; name it in `columns` to make it a field",
            );
            skip(skipped, &col.name, w, None);
            continue;
        }
        let Ok(ident) = Ident::parse(&col.name) else {
            let w = why(
                "column_name",
                "the column name is not lowercase letters, digits and underscores",
            );
            skip(skipped, &col.name, w, None);
            continue;
        };
        let Some(mut kind) = field_type(col) else {
            let w = (
                "column_type",
                format!("type `{}` has no field type yet", col.udt),
            );
            skip(skipped, &col.name, w, Some(&col.udt));
            continue;
        };
        let fk = t.foreign_keys.iter().find(|k| k.column == col.name);
        let relation = fk.and_then(|k| {
            let target = names.get(&(k.ref_schema.clone(), k.ref_table.clone()))?;
            if k.ref_column != "id" || !matches!(kind, FieldType::Integer | FieldType::BigInteger) {
                return None;
            }
            Some(Relation::M2o {
                collection: Ident::parse(target).ok()?,
                on_delete: on_delete(&k.on_delete),
                reverse: None,
            })
        });
        if relation.is_some() {
            kind = FieldType::BigInteger;
        }
        if col.has_default || col.generated {
            source.defaults.insert(col.name.clone());
        }
        let mut field: Field = serde_json::from_value(serde_json::json!({
            "name": ident,
            "type": kind,
            "nullable": col.nullable,
            "unique": t.unique.contains(&col.name),
        }))
        .map_err(|e| CoreError::InvalidConfig(format!("`{}.{}`: {e}", t.name, col.name)))?;
        if let (FieldType::String | FieldType::Text, Some(n)) = (kind, col.max_length) {
            field.rules.max = Some(f64::from(n));
        }
        field.relation = relation;
        if field.validate().is_err() {
            skip(
                skipped,
                &col.name,
                why("reserved_field", "a reserved field name"),
                None,
            );
            continue;
        }
        field.meta.sort = fields.len() as i32;
        if field.relation.is_some() {
            field.meta.interface = Some("m2o".into());
        }
        field.meta.readonly = col.generated;
        fields.push(field);
    }
    Ok(Collection {
        name: Ident::parse(name)?,
        fields,
        labels: before.map(|b| b.labels.clone()).unwrap_or_default(),
        icon: before.and_then(|b| b.icon.clone()),
        soft_delete,
        meta: before.map(|b| b.meta.clone()).unwrap_or_default(),
        source: Some(source),
    })
}

/// On a refresh, keeps what was set up in Majan: a column field keeps its
/// presentation and rules while its type and relation are unchanged, and
/// relation aliases stay while their target does.
fn keep_majan_parts(before: &Collection, c: &mut Collection, catalog: &Catalog) {
    for f in &mut c.fields {
        let Some(old) = before.find_field(f.name.as_str()) else {
            continue;
        };
        let same_relation = match (&old.relation, &f.relation) {
            (
                Some(Relation::M2o { collection: a, .. }),
                Some(Relation::M2o { collection: b, .. }),
            ) => a == b,
            (None, None) => true,
            _ => false,
        };
        if old.kind == f.kind && same_relation {
            // A generated column stays read only whatever was set in Majan.
            let generated = f.meta.readonly;
            f.meta = old.meta.clone();
            f.meta.readonly |= generated;
            f.rules = old.rules.clone();
            f.translations = old.translations.clone();
            f.default = old.default.clone();
            if let (Some(Relation::M2o { reverse, .. }), Some(Relation::M2o { reverse: r, .. })) =
                (&mut f.relation, &old.relation)
            {
                *reverse = r.clone();
            }
        }
    }
    for old in before.fields.iter().filter(|f| f.is_alias()) {
        let target = old.relation.as_ref().map(|r| r.related().as_str());
        if target.is_some_and(|t| catalog.contains_key(t) || t == c.name.as_str())
            && c.find_field(old.name.as_str()).is_none()
        {
            c.fields.push(old.clone());
        }
    }
    c.fields.sort_by_key(|f| {
        before
            .fields
            .iter()
            .position(|o| o.name == f.name)
            .unwrap_or(usize::MAX)
    });
    for (i, f) in c.fields.iter_mut().enumerate() {
        f.meta.sort = i as i32;
    }
    crate::layout::reconcile(c);
    crate::preview::reconcile(c);
    crate::kinds::reconcile(c);
    crate::form::reconcile(c);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn col(name: &str, udt: &str, nullable: bool, has_default: bool) -> DbColumn {
        DbColumn {
            name: name.into(),
            udt: udt.into(),
            kind: "b".into(),
            nullable,
            has_default,
            max_length: None,
            generated: false,
        }
    }

    fn laravel() -> Vec<DbTable> {
        vec![
            DbTable {
                schema: "public".into(),
                name: "users".into(),
                columns: vec![
                    col("id", "int8", false, true),
                    DbColumn {
                        max_length: Some(255),
                        ..col("name", "varchar", false, false)
                    },
                    DbColumn {
                        max_length: Some(255),
                        ..col("email", "varchar", false, false)
                    },
                    col("email_verified_at", "timestamp", true, false),
                    col("password", "varchar", false, false),
                    col("remember_token", "varchar", true, false),
                    col("created_at", "timestamp", true, false),
                    col("updated_at", "timestamp", true, false),
                ],
                primary_key: vec!["id".into()],
                foreign_keys: vec![],
                unique: vec!["email".into()],
            },
            DbTable {
                schema: "public".into(),
                name: "posts".into(),
                columns: vec![
                    col("id", "int8", false, true),
                    col("user_id", "int8", false, false),
                    col("title", "varchar", false, false),
                    col("status", "varchar", false, true),
                    col("tags", "_text", true, false),
                    col("Mixed", "text", true, false),
                    col("deleted_at", "timestamp", true, false),
                    col("created_at", "timestamp", true, false),
                ],
                primary_key: vec!["id".into()],
                foreign_keys: vec![DbForeignKey {
                    column: "user_id".into(),
                    ref_schema: "public".into(),
                    ref_table: "users".into(),
                    ref_column: "id".into(),
                    on_delete: "c".into(),
                }],
                unique: vec![],
            },
            DbTable {
                schema: "public".into(),
                name: "post_tag".into(),
                columns: vec![
                    col("post_id", "int8", false, false),
                    col("tag_id", "int8", false, false),
                ],
                primary_key: vec!["post_id".into(), "tag_id".into()],
                foreign_keys: vec![],
                unique: vec![],
            },
        ]
    }

    #[test]
    fn adopts_laravel_tables() {
        let p = plan(&laravel(), &Catalog::new(), &Options::default()).unwrap();
        // `users` is reserved, so it gets the schema prefix.
        let names: Vec<&str> = p.adopted.iter().map(|a| a.collection.as_str()).collect();
        assert_eq!(names, ["public_users", "posts"]);
        let posts = p
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "posts")
            .unwrap();
        let s = posts.source.as_ref().unwrap();
        assert_eq!((s.schema.as_str(), s.table.as_str()), ("public", "posts"));
        assert!(s.created_at && !s.updated_at);
        assert!(s.defaults.contains("status"));
        assert!(posts.soft_delete);
        let user = posts.find_field("user_id").unwrap();
        assert!(
            matches!(&user.relation, Some(Relation::M2o { collection, on_delete: OnDelete::Cascade, .. }) if collection.as_str() == "public_users")
        );
        assert!(posts.find_field("tags").is_none());
        let users = p
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "public_users")
            .unwrap();
        let email = users.find_field("email").unwrap();
        assert!(email.unique && !email.nullable);
        assert_eq!(email.rules.max, Some(255.0));
        let reasons: Vec<(&str, Option<&str>)> = p
            .skipped
            .iter()
            .map(|s| (s.table.as_str(), s.column.as_deref()))
            .collect();
        assert!(reasons.contains(&("posts", Some("tags"))));
        assert!(reasons.contains(&("posts", Some("Mixed"))));
        assert!(reasons.contains(&("post_tag", None)));
        // Secrets are left out by default.
        assert!(users.find_field("password").is_none());
        assert!(users.find_field("remember_token").is_none());
        assert!(reasons.contains(&("users", Some("remember_token"))));
        let opts = Options {
            columns: vec!["users.remember_token".into()],
            ..Default::default()
        };
        let p = plan(&laravel(), &Catalog::new(), &opts).unwrap();
        let users = p
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "public_users")
            .unwrap();
        assert!(users.find_field("remember_token").is_some());
        assert!(users.find_field("password").is_none());
    }

    #[test]
    fn long_varchar_becomes_text() {
        let mut tables = laravel();
        tables[1].columns.push(DbColumn {
            max_length: Some(500),
            ..col("excerpt", "varchar", true, false)
        });
        tables[1].columns.push(col("note", "varchar", true, false));
        let p = plan(&tables, &Catalog::new(), &Options::default()).unwrap();
        let posts = p
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "posts")
            .unwrap();
        let excerpt = posts.find_field("excerpt").unwrap();
        assert_eq!(
            (excerpt.kind, excerpt.rules.max),
            (FieldType::Text, Some(500.0))
        );
        assert_eq!(posts.find_field("note").unwrap().kind, FieldType::Text);
    }

    #[test]
    fn a_create_may_leave_out_columns_with_database_defaults() {
        let p = plan(&laravel(), &Catalog::new(), &Options::default()).unwrap();
        let posts = p
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "posts")
            .unwrap();
        let payload = json!({"user_id": 1, "title": "x"});
        posts
            .validate_payload(payload.as_object().unwrap(), true)
            .unwrap();
        let missing = json!({"user_id": 1});
        assert!(
            posts
                .validate_payload(missing.as_object().unwrap(), true)
                .is_err()
        );
    }

    #[test]
    fn refresh_keeps_majan_settings_and_follows_columns() {
        let first = plan(&laravel(), &Catalog::new(), &Options::default()).unwrap();
        let mut catalog: Catalog = first
            .upsert
            .into_iter()
            .map(|c| (c.name.to_string(), c))
            .collect();
        let posts = catalog.get_mut("posts").unwrap();
        posts.labels.insert("ar".into(), "المقالات".into());
        posts
            .fields
            .iter_mut()
            .find(|f| f.name.as_str() == "title")
            .unwrap()
            .meta
            .labels
            .insert("ar".into(), "العنوان".into());

        let again = plan(&laravel(), &catalog, &Options::default()).unwrap();
        assert!(again.upsert.is_empty());
        assert!(again.adopted.iter().all(|a| a.status == Status::Unchanged));

        let mut tables = laravel();
        tables[1].columns.retain(|c| c.name != "status");
        tables[1].columns.push(col("summary", "text", true, false));
        let changed = plan(&tables, &catalog, &Options::default()).unwrap();
        let posts = changed
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "posts")
            .unwrap();
        assert_eq!(posts.labels["ar"], "المقالات");
        assert_eq!(
            posts.find_field("title").unwrap().meta.labels["ar"],
            "العنوان"
        );
        assert!(posts.find_field("status").is_none());
        assert!(posts.find_field("summary").is_some());
        // The users collection keeps its name on a refresh.
        assert_eq!(changed.adopted[0].collection, "public_users");
    }

    #[test]
    fn names_can_be_chosen_and_must_be_free() {
        let opts = Options {
            tables: vec!["users".into()],
            names: [("users".to_string(), "members".to_string())].into(),
            ..Default::default()
        };
        let p = plan(&laravel(), &Catalog::new(), &opts).unwrap();
        assert_eq!(p.adopted[0].collection, "members");
        // The fk target (users) is not adopted here, so user_id stays a number.
        let opts = Options {
            tables: vec!["posts".into()],
            ..Default::default()
        };
        let p = plan(&laravel(), &Catalog::new(), &opts).unwrap();
        assert!(
            p.upsert[0]
                .find_field("user_id")
                .unwrap()
                .relation
                .is_none()
        );
        let opts = Options {
            tables: vec!["nope".into()],
            ..Default::default()
        };
        assert!(plan(&laravel(), &Catalog::new(), &opts).is_err());
        let opts = Options {
            tables: vec!["users".into()],
            names: [("users".to_string(), "majan_x".to_string())].into(),
            ..Default::default()
        };
        let p = plan(&laravel(), &Catalog::new(), &opts).unwrap();
        assert!(p.upsert.is_empty() && p.skipped[0].table == "users");
    }
}
