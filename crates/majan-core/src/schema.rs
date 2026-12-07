//! Collections (tables) and fields (columns) defined at runtime from the panel.
//!
//! A field is either a **column** (stored in the collection's table) or an
//! **alias** (a relation with no column of its own: one-to-many, many-to-many).
//!
//! Relations:
//! - `m2o`: a `bigint` column with a foreign key to another collection's `id`;
//! - `o2m`: the reverse side of an `m2o` living on the related collection;
//! - `m2m`: a junction table with two foreign keys, created and dropped by Majan.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::i18n::TranslationSpec;
use crate::ident::Ident;

/// Logical field types. Each dialect maps them to a column type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    String,
    Text,
    Integer,
    BigInteger,
    Decimal,
    Boolean,
    Date,
    DateTime,
    Json,
    Uuid,
    /// No column: used by o2m / m2m relation fields.
    Alias,
    /// Text sealed with the application key before it is stored (`Sealer`).
    /// Never filtered, sorted, searched or aggregated.
    Encrypted,
}

impl FieldType {
    /// Validates a JSON value against the type before it is ever bound.
    pub fn accepts(&self, value: &Value) -> bool {
        match (self, value) {
            (_, Value::Null) => true,
            (
                FieldType::String | FieldType::Text | FieldType::Uuid | FieldType::Encrypted,
                Value::String(_),
            ) => true,
            (FieldType::Date | FieldType::DateTime, Value::String(_)) => true,
            (FieldType::Integer | FieldType::BigInteger, Value::Number(n)) => n.is_i64(),
            (FieldType::Decimal, Value::Number(_)) => true,
            (FieldType::Boolean, Value::Bool(_)) => true,
            (FieldType::Json, _) => true,
            _ => false,
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            FieldType::Integer | FieldType::BigInteger | FieldType::Decimal
        )
    }

    pub fn is_textual(&self) -> bool {
        matches!(self, FieldType::String | FieldType::Text)
    }
}

/// What happens to referencing rows when the referenced row is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnDelete {
    #[default]
    SetNull,
    Cascade,
    Restrict,
}

impl OnDelete {
    pub fn as_sql(self) -> &'static str {
        match self {
            OnDelete::SetNull => "SET NULL",
            OnDelete::Cascade => "CASCADE",
            OnDelete::Restrict => "RESTRICT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Relation {
    /// This field stores the id of one row of `collection`.
    M2o {
        collection: Ident,
        #[serde(default)]
        on_delete: OnDelete,
        /// Create an o2m alias with this name on the related collection.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverse: Option<Ident>,
    },
    /// Rows of `collection` whose m2o `field` points at this row.
    O2m { collection: Ident, field: Ident },
    /// Rows of `collection` linked through a junction table.
    M2m {
        collection: Ident,
        /// Filled in by the schema planner when the field is created.
        #[serde(default)]
        junction: Option<Ident>,
        /// Junction column pointing at this collection.
        #[serde(default)]
        here: Option<Ident>,
        /// Junction column pointing at the related collection.
        #[serde(default)]
        there: Option<Ident>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverse: Option<Ident>,
    },
}

impl Relation {
    pub fn related(&self) -> &Ident {
        match self {
            Relation::M2o { collection, .. }
            | Relation::O2m { collection, .. }
            | Relation::M2m { collection, .. } => collection,
        }
    }

    pub fn is_alias(&self) -> bool {
        !matches!(self, Relation::M2o { .. })
    }

    /// `(junction, here, there)` for a resolved m2m relation.
    pub fn junction(&self) -> Option<(&Ident, &Ident, &Ident)> {
        match self {
            Relation::M2m {
                junction: Some(j),
                here: Some(h),
                there: Some(t),
                ..
            } => Some((j, h, t)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Width {
    #[default]
    Full,
    Half,
}

/// Presentation hints for the panel, stored with the field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldMeta {
    /// e.g. "input", "textarea", "markdown", "toggle", "select", "datetime",
    /// "color", "slug", "tags", "json", "m2o", "o2m", "m2m"
    #[serde(default)]
    pub interface: Option<String>,
    /// Interface options (free-form, read by the panel).
    #[serde(default)]
    pub options: Value,
    /// Labels per locale.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Help text per locale.
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    #[serde(default)]
    pub placeholder: BTreeMap<String, String>,
    #[serde(default)]
    pub width: Width,
    /// Display order in forms and tables.
    #[serde(default)]
    pub sort: i32,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub readonly: bool,
    /// The form group it shows in (`CollectionMeta::groups`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Hidden, read-only or required while another field has a value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<crate::form::FieldCondition>,
}

/// Server-enforced validation rules.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    /// Minimum length (text) or value (numbers).
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    /// Regular expression the text must match entirely.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Allowed values (select / radio).
    #[serde(default)]
    pub choices: Vec<Value>,
}

impl Rules {
    pub fn is_empty(&self) -> bool {
        self.min.is_none()
            && self.max.is_none()
            && self.pattern.is_none()
            && self.choices.is_empty()
    }

    fn check(&self, field: &str, value: &Value) -> CoreResult<()> {
        if value.is_null() {
            return Ok(());
        }
        let bad = |reason: String| CoreError::InvalidValue {
            field: field.into(),
            reason,
        };
        let measure = match value {
            Value::String(s) => Some(s.chars().count() as f64),
            Value::Number(n) => n.as_f64(),
            Value::Array(a) => Some(a.len() as f64),
            _ => None,
        };
        if let Some(m) = measure {
            if let Some(min) = self.min.filter(|min| m < *min) {
                return Err(bad(format!("must be at least {min}")));
            }
            if let Some(max) = self.max.filter(|max| m > *max) {
                return Err(bad(format!("must be at most {max}")));
            }
        }
        if let (Some(p), Some(s)) = (&self.pattern, value.as_str()) {
            let re = compile_pattern(p)?;
            if !re.is_match(s) {
                return Err(bad("does not match the required format".into()));
            }
        }
        // A list (tags, checkboxes) is checked item by item.
        let allowed = |v: &Value| self.choices.contains(v);
        let ok = match value {
            Value::Array(items) => items.iter().all(allowed),
            v => allowed(v),
        };
        if !self.choices.is_empty() && !ok {
            return Err(bad("is not one of the allowed choices".into()));
        }
        Ok(())
    }
}

/// Anchored, size-limited regex (the `regex` crate is linear-time: no ReDoS).
fn compile_pattern(p: &str) -> CoreResult<regex::Regex> {
    if p.len() > 512 {
        return Err(CoreError::InvalidConfig("pattern too long".into()));
    }
    regex::RegexBuilder::new(&format!("^(?:{p})$"))
        .size_limit(1 << 20)
        .build()
        .map_err(|e| CoreError::InvalidConfig(format!("invalid pattern: {e}")))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: Ident,
    #[serde(rename = "type")]
    pub kind: FieldType,
    #[serde(default)]
    pub nullable: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub meta: FieldMeta,
    #[serde(default, skip_serializing_if = "Rules::is_empty")]
    pub rules: Rules,
    /// Makes a string/text field translatable (stored as a jsonb object per locale).
    #[serde(default)]
    pub translations: Option<TranslationSpec>,
    #[serde(default)]
    pub relation: Option<Relation>,
}

impl Field {
    /// True when the field has no column (o2m / m2m).
    pub fn is_alias(&self) -> bool {
        self.relation.as_ref().is_some_and(Relation::is_alias)
    }

    /// Checks the field on its own (no knowledge of other collections).
    pub fn validate(&self) -> CoreResult<()> {
        let bad = |m: String| Err(CoreError::InvalidConfig(format!("`{}`: {m}", self.name)));
        if is_system_column(self.name.as_str()) {
            return Err(CoreError::ReservedIdentifier(self.name.to_string()));
        }
        if self.translations.is_some() && !self.kind.is_textual() {
            return bad("only string/text fields can be translatable".into());
        }
        match &self.relation {
            Some(Relation::M2o { .. }) if self.kind != FieldType::BigInteger => {
                return bad("an m2o field must be big_integer".into());
            }
            Some(r) if r.is_alias() && self.kind != FieldType::Alias => {
                return bad("o2m / m2m fields must be of type alias".into());
            }
            None if self.kind == FieldType::Alias => {
                return bad("alias fields need a relation".into());
            }
            _ => {}
        }
        if self.is_alias() && (self.unique || self.default.is_some() || self.translations.is_some())
        {
            return bad("relation aliases cannot be unique, translated or have a default".into());
        }
        if let Some(p) = &self.rules.pattern {
            compile_pattern(p)?;
        }
        crate::interfaces::check_meta(self)?;
        if let Some(d) = &self.default {
            if !self.kind.accepts(d)
                || matches!(d, Value::Array(_) | Value::Object(_)) && self.kind != FieldType::Json
            {
                return bad("default does not match the field type".into());
            }
            self.rules.check(self.name.as_str(), d)?;
            crate::interfaces::check_value(self, d)?;
        }
        Ok(())
    }
}

/// Collection-level presentation settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CollectionMeta {
    /// How a row is shown in relation pickers, e.g. "{{title}} ({{sku}})".
    #[serde(default)]
    pub display_template: Option<String>,
    /// Default sort, e.g. "-created_at".
    #[serde(default)]
    pub sort_field: Option<String>,
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    /// How the panel lists the items (table when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<crate::layout::Layout>,
    /// Items can have named draft versions (`majan_core::version`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub versioning: bool,
    /// Field groups of the item form (`majan_core::form`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<crate::form::FieldGroup>,
    /// Full-text search with indexes (`majan_core::search`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<crate::search::SearchMeta>,
    /// Live preview URL template (`majan_core::preview`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    /// The collection holds one item (`majan_core::kinds`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub singleton: bool,
    /// Integer field for drag-and-drop order in the panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// Field and value that mark an item archived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<crate::kinds::Archive>,
    /// States and allowed transitions (`majan_core::workflow`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<crate::workflow::Workflow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub name: Ident,
    /// Every collection gets a `id bigint` primary key; it is not listed in `fields`.
    pub fields: Vec<Field>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub icon: Option<String>,
    /// Soft-deletes via `deleted_at` instead of removing rows.
    #[serde(default)]
    pub soft_delete: bool,
    #[serde(default)]
    pub meta: CollectionMeta,
    /// Set only for a table Majan adopted from an existing database
    /// (`majan_core::introspect`). Majan reads and writes its rows but never
    /// changes its structure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// Where an adopted collection's rows live, and which system columns it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub schema: Ident,
    pub table: Ident,
    #[serde(default)]
    pub created_at: bool,
    #[serde(default)]
    pub updated_at: bool,
    /// Columns that have a database default, so a create may leave them out.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub defaults: BTreeSet<String>,
}

/// Length of a `string` field (its column is `varchar(255)`).
pub const MAX_STRING_CHARS: usize = 255;

/// Columns every collection has, managed by the system.
pub const SYSTEM_COLUMNS: &[(&str, FieldType)] = &[
    ("id", FieldType::BigInteger),
    ("created_at", FieldType::DateTime),
    ("updated_at", FieldType::DateTime),
];

fn is_system_column(name: &str) -> bool {
    SYSTEM_COLUMNS.iter().any(|(n, _)| *n == name) || name == "tenant_id" || name == "deleted_at"
}

impl Collection {
    /// Structural checks that need no other collection.
    pub fn validate(&self) -> CoreResult<()> {
        let mut seen = std::collections::BTreeSet::new();
        for f in &self.fields {
            f.validate()?;
            if !seen.insert(f.name.as_str()) {
                return Err(CoreError::InvalidConfig(format!(
                    "duplicate field `{}`",
                    f.name
                )));
            }
        }
        if self.fields.len() > 200 {
            return Err(CoreError::LimitExceeded(
                "a collection can have at most 200 fields".into(),
            ));
        }
        crate::form::check(self)
    }

    /// True for a table adopted from an existing database.
    pub fn is_adopted(&self) -> bool {
        self.source.is_some()
    }

    /// False for a system timestamp column an adopted table does not have.
    pub fn has_system_column(&self, name: &str) -> bool {
        match (&self.source, name) {
            (Some(s), "created_at") => s.created_at,
            (Some(s), "updated_at") => s.updated_at,
            _ => true,
        }
    }

    /// The table in SQL: schema-qualified for an adopted table.
    pub fn table_sql(&self, d: &dyn crate::dialect::Dialect) -> String {
        match &self.source {
            Some(s) => format!(
                "{}.{}",
                d.quote(s.schema.as_str()),
                d.quote(s.table.as_str())
            ),
            None => d.quote(self.name.as_str()),
        }
    }

    pub fn find_field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name.as_str() == name)
    }

    /// A column-backed field (or system column). Aliases are not columns.
    pub fn field(&self, name: &str) -> CoreResult<FieldRef<'_>> {
        if let Some(f) = self.find_field(name).filter(|f| !f.is_alias()) {
            return Ok(FieldRef {
                name: f.name.as_str(),
                kind: f.kind,
                translations: f.translations.as_ref(),
            });
        }
        if let Some((n, kind)) = SYSTEM_COLUMNS.iter().find(|(n, _)| *n == name) {
            return Ok(FieldRef::system(n, *kind));
        }
        // Only the server sets it (tenant scope); payloads with it are rejected.
        if name == "tenant_id" {
            return Ok(FieldRef::system("tenant_id", FieldType::BigInteger));
        }
        Err(CoreError::UnknownField {
            collection: self.name.to_string(),
            field: name.to_owned(),
        })
    }

    /// The relation of a field, if it has one.
    pub fn relation(&self, name: &str) -> Option<&Relation> {
        self.find_field(name).and_then(|f| f.relation.as_ref())
    }

    /// Every column name (system columns first), excluding aliases.
    pub fn all_field_names(&self) -> Vec<String> {
        SYSTEM_COLUMNS
            .iter()
            .map(|(n, _)| (*n).to_owned())
            .chain(
                self.fields
                    .iter()
                    .filter(|f| !f.is_alias())
                    .map(|f| f.name.to_string()),
            )
            .collect()
    }

    /// Checks a create/update payload: known fields, right types, rules, no system columns.
    /// Values of m2m aliases must be arrays of ids; o2m aliases are not writable here.
    pub fn validate_payload(
        &self,
        payload: &serde_json::Map<String, Value>,
        creating: bool,
    ) -> CoreResult<()> {
        for (key, value) in payload {
            let field = self
                .find_field(key)
                .ok_or_else(|| CoreError::UnknownField {
                    collection: self.name.to_string(),
                    field: key.clone(),
                })?;
            let bad = |reason: &str| CoreError::InvalidValue {
                field: key.clone(),
                reason: reason.into(),
            };
            if field.meta.readonly {
                return Err(bad("read-only"));
            }
            match &field.relation {
                Some(Relation::O2m { .. }) => {
                    return Err(bad("edit the related items from their own collection"));
                }
                Some(Relation::M2m { .. }) => {
                    let ok = value
                        .as_array()
                        .is_some_and(|a| a.len() <= 1000 && a.iter().all(|v| v.as_i64().is_some()));
                    if !ok {
                        return Err(bad("expected an array of ids"));
                    }
                    continue;
                }
                _ => {}
            }
            if value.is_null() && !field.nullable {
                return Err(bad("required"));
            }
            if field.translations.is_some() {
                continue; // shape and locales are checked by LocaleContext::translation_patch
            }
            if !field.kind.accepts(value) {
                return Err(CoreError::InvalidValue {
                    field: key.clone(),
                    reason: format!("expected {:?}", field.kind),
                });
            }
            // A varchar(255) column: longer text would fail (or, cast, be cut).
            if field.kind == FieldType::String
                && value
                    .as_str()
                    .is_some_and(|s| s.chars().count() > MAX_STRING_CHARS)
            {
                return Err(bad(
                    "at most 255 characters; use a text field for longer values",
                ));
            }
            field.rules.check(key, value)?;
            crate::interfaces::check_value(field, value)?;
        }
        if creating {
            for f in &self.fields {
                let db_default = self
                    .source
                    .as_ref()
                    .is_some_and(|s| s.defaults.contains(f.name.as_str()));
                let required = !f.nullable
                    && !f.is_alias()
                    && f.default.is_none()
                    && f.translations.is_none()
                    && !db_default;
                if required && !payload.contains_key(f.name.as_str()) {
                    return Err(CoreError::InvalidValue {
                        field: f.name.to_string(),
                        reason: "required".into(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// A resolved, validated column reference.
#[derive(Debug, Clone, Copy)]
pub struct FieldRef<'a> {
    pub name: &'a str,
    pub kind: FieldType,
    pub translations: Option<&'a TranslationSpec>,
}

impl<'a> FieldRef<'a> {
    fn system(name: &'a str, kind: FieldType) -> Self {
        Self {
            name,
            kind,
            translations: None,
        }
    }
}

/// Name of the built-in files collection (`majan_files` table).
pub const FILES: &str = "majan_files";

/// The read-only definition of `majan_files`, so file and image fields can be
/// regular m2o relations (`cover.original_name`, filters, permissions).
pub fn files_collection() -> Collection {
    serde_json::from_value(serde_json::json!({
        "name": FILES,
        "labels": {"ar": "الملفات", "en": "Files"},
        "meta": {"display_template": "{{original_name}}", "hidden": true},
        "fields": [
            {"name": "original_name", "type": "string"},
            {"name": "content_type", "type": "string"},
            {"name": "size", "type": "big_integer"},
            {"name": "folder", "type": "string"},
            {"name": "disk", "type": "string"},
            {"name": "visibility", "type": "string"},
            {"name": "key", "type": "string"},
            {"name": "uploaded_by", "type": "string", "nullable": true},
            {"name": "focal_x", "type": "decimal", "nullable": true},
            {"name": "focal_y", "type": "decimal", "nullable": true}
        ]
    }))
    .expect("static definition")
}

/// True for tables owned by Majan itself (never editable through the data model or items API).
pub fn is_system_collection(name: &str) -> bool {
    name.starts_with(crate::ident::SYSTEM_PREFIX)
}

#[cfg(test)]
pub(crate) fn sample_collection() -> Collection {
    serde_json::from_value(serde_json::json!({
        "name": "products",
        "fields": [
            {"name": "title", "type": "string"},
            {"name": "price", "type": "decimal"},
            {"name": "stock", "type": "integer", "nullable": true},
            {"name": "status", "type": "string"},
            {"name": "owner_id", "type": "big_integer", "nullable": true},
            {"name": "cost", "type": "decimal", "nullable": true},
            {"name": "name", "type": "string", "nullable": true, "translations": {"required": ["ar"]}}
        ]
    }))
    .unwrap()
}

/// A small blog: posts (m2o author, m2m tags, o2m comments), authors, tags, comments.
#[cfg(test)]
pub(crate) fn sample_catalog() -> BTreeMap<String, Collection> {
    let cs: Vec<Collection> = serde_json::from_value(serde_json::json!([
        {"name": "authors", "fields": [
            {"name": "name", "type": "string"},
            {"name": "secret", "type": "string", "nullable": true},
            {"name": "posts", "type": "alias", "relation": {"kind": "o2m", "collection": "posts", "field": "author"}}
        ]},
        {"name": "tags", "fields": [{"name": "label", "type": "string"}]},
        {"name": "comments", "fields": [
            {"name": "body", "type": "text"},
            {"name": "post", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "posts"}}
        ]},
        {"name": "posts", "fields": [
            {"name": "title", "type": "string", "rules": {"min": 3, "max": 80}},
            {"name": "status", "type": "string", "default": "draft", "rules": {"choices": ["draft", "published"]}},
            {"name": "slug", "type": "string", "nullable": true, "rules": {"pattern": "[a-z0-9-]+"}},
            {"name": "author", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "authors"}},
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags",
                "junction": "posts_tags", "here": "posts_id", "there": "tags_id"}},
            {"name": "comments", "type": "alias", "relation": {"kind": "o2m", "collection": "comments", "field": "post"}}
        ]}
    ]))
    .unwrap();
    cs.into_iter().map(|c| (c.name.to_string(), c)).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn obj(v: Value) -> serde_json::Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn rejects_unknown_and_mistyped_fields() {
        let c = sample_collection();
        assert!(
            c.validate_payload(&obj(json!({"title": "Pen", "price": 2.5})), false)
                .is_ok()
        );
        assert!(matches!(
            c.validate_payload(&obj(json!({"hack": 1})), false),
            Err(CoreError::UnknownField { .. })
        ));
        assert!(matches!(
            c.validate_payload(&obj(json!({"stock": "many"})), false),
            Err(CoreError::InvalidValue { .. })
        ));
        assert!(
            c.validate_payload(&obj(json!({"id": 5})), false).is_err(),
            "system columns are not writable"
        );
    }

    #[test]
    fn create_requires_non_nullable_fields() {
        let c = sample_collection();
        assert!(
            c.validate_payload(&obj(json!({"title": "Pen"})), true)
                .is_err()
        );
        assert!(
            c.validate_payload(
                &obj(json!({"title": "Pen", "price": 1, "status": "x"})),
                true
            )
            .is_ok()
        );
    }

    #[test]
    fn enforces_rules() {
        let posts = &sample_catalog()["posts"];
        let check = |v: Value| posts.validate_payload(&obj(v), false);
        assert!(check(json!({"title": "Hi"})).is_err(), "min length");
        assert!(check(json!({"title": "Hello"})).is_ok());
        assert!(check(json!({"status": "archived"})).is_err(), "choices");
        assert!(
            check(json!({"slug": "Bad Slug"})).is_err(),
            "pattern is anchored"
        );
        assert!(check(json!({"slug": "good-slug-1"})).is_ok());
        assert!(check(json!({"tags": [1, 2]})).is_ok());
        assert!(check(json!({"tags": ["x"]})).is_err());
        assert!(
            check(json!({"comments": [1]})).is_err(),
            "o2m is edited from the child side"
        );
    }

    #[test]
    fn validates_field_shapes() {
        let f = |v: Value| serde_json::from_value::<Field>(v).unwrap().validate();
        assert!(f(json!({"name": "a", "type": "string", "relation": {"kind": "m2o", "collection": "x"}})).is_err());
        assert!(f(json!({"name": "a", "type": "big_integer", "relation": {"kind": "m2m", "collection": "x"}})).is_err());
        assert!(f(json!({"name": "a", "type": "alias"})).is_err());
        assert!(f(json!({"name": "a", "type": "integer", "default": "x"})).is_err());
        assert!(f(json!({"name": "a", "type": "string", "rules": {"pattern": "("}})).is_err());
        assert!(f(json!({"name": "id", "type": "string"})).is_err());
    }

    #[test]
    fn aliases_are_not_columns() {
        let posts = &sample_catalog()["posts"];
        assert!(!posts.all_field_names().contains(&"tags".to_owned()));
        assert!(posts.field("tags").is_err());
        assert!(posts.field("author").is_ok());
    }

    #[test]
    fn bad_field_names_fail_deserialization() {
        let r: Result<Collection, _> = serde_json::from_value(
            json!({"name": "x", "fields": [{"name": "a; drop", "type": "string"}]}),
        );
        assert!(r.is_err());
    }

    #[test]
    fn list_values_meet_choices_item_by_item() {
        let c: Collection = serde_json::from_value(json!({"name": "posts", "fields": [
            {"name": "topics", "type": "json", "nullable": true,
             "rules": {"choices": ["news", "sport"], "max": 2},
             "meta": {"interface": "checkboxes"}}
        ]}))
        .unwrap();
        c.validate().unwrap();
        let check = |v: Value| c.validate_payload(&obj(json!({"topics": v})), false);
        check(json!(["news"])).unwrap();
        check(json!([])).unwrap();
        assert!(check(json!(["news", "cats"])).is_err(), "not a choice");
        assert!(check(json!(["news", "sport", "news"])).is_err(), "too many");
        assert!(check(json!(["news", "news"])).is_err(), "duplicate");
    }
}
