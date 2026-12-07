//! Schema changes: turns "edit the data model" requests into a plan of DDL
//! statements and updated collection definitions, applied in one transaction.
//!
//! The planner is pure: it never touches the database, so every rule
//! (relation targets, reverse aliases, junction tables, refusal to drop a
//! referenced collection, ...) is unit-tested.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use crate::dialect::Dialect;
use crate::error::{CoreError, CoreResult};
use crate::i18n::TranslationSpec;
use crate::ident::Ident;
use crate::naming;
use crate::schema::{Collection, CollectionMeta, Field, FieldMeta, FieldType, Relation, Rules};

/// All collections, by name.
pub type Catalog = BTreeMap<String, Collection>;

/// The result of planning a change: run `ddl` in order, then store `upsert`
/// definitions and remove `delete` definitions, all in one transaction.
#[derive(Debug, Default, PartialEq)]
pub struct SchemaPlan {
    pub ddl: Vec<String>,
    pub upsert: Vec<Collection>,
    pub delete: Vec<String>,
    /// Column renames as `(collection, from, to)`, so stored copies of rows
    /// (item revisions) can follow them in the same transaction.
    pub renamed_fields: Vec<(String, String, String)>,
    /// Set only by adoption (`introspect`): the one plan allowed to set a
    /// collection's `source`.
    pub adopt: bool,
}

/// Editable properties of an existing field. Type and relation are immutable
/// (changing them would silently corrupt data); create a new field instead.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FieldPatch {
    #[serde(default)]
    pub meta: Option<FieldMeta>,
    #[serde(default)]
    pub rules: Option<Rules>,
    #[serde(default)]
    pub nullable: Option<bool>,
    #[serde(default)]
    pub unique: Option<bool>,
    /// `Some(Value::Null)` removes the default.
    #[serde(default, deserialize_with = "double_option")]
    pub default: Option<Option<Value>>,
    #[serde(default, deserialize_with = "double_option")]
    pub translations: Option<Option<TranslationSpec>>,
}

fn double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Editable properties of a collection.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CollectionPatch {
    #[serde(default)]
    pub labels: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub icon: Option<Option<String>>,
    #[serde(default)]
    pub meta: Option<CollectionMeta>,
}

pub struct Planner<'a> {
    d: &'a dyn Dialect,
    catalog: &'a Catalog,
    tenant_column: bool,
}

/// Deterministic short names for constraints and indexes (PostgreSQL truncates at 63 bytes).
fn object_name(prefix: &str, parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in parts.join(".").bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("majan_{prefix}_{h:016x}")
}

impl<'a> Planner<'a> {
    pub fn new(d: &'a dyn Dialect, catalog: &'a Catalog, tenant_column: bool) -> Self {
        Self {
            d,
            catalog,
            tenant_column,
        }
    }

    fn q(&self, s: &str) -> String {
        self.d.quote(s)
    }

    /// A collection's table as a foreign key target: schema-qualified when adopted.
    fn table_ref(&self, name: &str) -> String {
        match self.catalog.get(name) {
            Some(c) => c.table_sql(self.d),
            None => self.q(name),
        }
    }

    /// Refuses structural changes to a table Majan adopted.
    fn refuse_adopted(c: &Collection, what: &str) -> CoreResult<()> {
        if c.is_adopted() {
            return Err(CoreError::InvalidConfig(format!(
                "`{}` is an adopted table: {what} in your application's migrations, then adopt it again",
                c.name
            )));
        }
        Ok(())
    }

    /// A user collection that may be edited (system collections are read-only).
    fn get(&self, name: &str) -> CoreResult<&'a Collection> {
        if crate::schema::is_system_collection(name) {
            return Err(CoreError::ReservedIdentifier(name.to_owned()));
        }
        self.catalog
            .get(name)
            .ok_or_else(|| CoreError::UnknownCollection(name.to_owned()))
    }

    /// Columns of a unique constraint: per tenant when tenants share tables.
    fn unique_columns(&self, column: &str) -> String {
        if self.tenant_column {
            format!("{}, {}", self.q("tenant_id"), self.q(column))
        } else {
            self.q(column)
        }
    }

    /// Row-Level Security for a tenant table: rows are visible and writable
    /// only for the tenant set on the transaction (`majan.tenant_id`), or for
    /// platform work that sets `majan.rls_bypass`. Without either, nothing.
    /// FORCE applies it to the table owner too.
    pub fn tenant_isolation_ddl(&self, table: &str) -> Vec<String> {
        let t = self.q(table);
        let rule = format!(
            "current_setting('majan.rls_bypass', true) = 'on' OR {} = NULLIF(current_setting('majan.tenant_id', true), '')::bigint",
            self.q("tenant_id")
        );
        vec![
            format!(
                "CREATE INDEX IF NOT EXISTS {} ON {t} ({})",
                self.q(&object_name("ix", &[table, "tenant_id"])),
                self.q("tenant_id")
            ),
            format!("ALTER TABLE {t} ENABLE ROW LEVEL SECURITY"),
            format!("ALTER TABLE {t} FORCE ROW LEVEL SECURITY"),
            format!("DROP POLICY IF EXISTS majan_tenant_isolation ON {t}"),
            format!(
                "CREATE POLICY majan_tenant_isolation ON {t} USING ({rule}) WITH CHECK ({rule})"
            ),
        ]
    }

    /// Converts an existing table to tenant isolation; rows without a tenant
    /// go to `default_tenant`. Idempotent.
    pub fn tenant_retrofit_ddl(&self, table: &str, default_tenant: i64) -> Vec<String> {
        let t = self.q(table);
        let col = self.q("tenant_id");
        let mut ddl = vec![
            format!("ALTER TABLE {t} ADD COLUMN IF NOT EXISTS {col} bigint"),
            format!("UPDATE {t} SET {col} = {default_tenant} WHERE {col} IS NULL"),
            format!("ALTER TABLE {t} ALTER COLUMN {col} SET NOT NULL"),
        ];
        ddl.extend(self.tenant_isolation_ddl(table));
        ddl
    }

    fn column_sql(&self, table: &str, f: &Field) -> CoreResult<String> {
        self.column_sql_with(table, f, true)
    }

    /// Column definition; `with_fk: false` leaves out the m2o foreign key so
    /// it can be added once every table exists (see [`Planner::build_all`]).
    fn column_sql_with(&self, table: &str, f: &Field, with_fk: bool) -> CoreResult<String> {
        let kind = if f.translations.is_some() {
            FieldType::Json
        } else {
            f.kind
        };
        let mut col = format!("{} {}", self.q(f.name.as_str()), self.d.column_type(kind));
        // Translations are validated per locale; the column itself may be NULL.
        let not_null = !f.nullable && f.translations.is_none();
        col.push_str(if not_null { " NOT NULL" } else { " NULL" });
        if let Some(v) = &f.default {
            let lit = self
                .d
                .literal(v)
                .ok_or_else(|| CoreError::InvalidConfig("unsupported default".into()))?;
            col.push_str(&format!(" DEFAULT {lit}"));
        }
        // With tenants, uniqueness is per tenant: a table constraint added by the caller.
        if f.unique && !self.tenant_column {
            col.push_str(&format!(
                " CONSTRAINT {} UNIQUE",
                self.q(&object_name("uq", &[table, f.name.as_str()]))
            ));
        }
        if let Some(Relation::M2o {
            collection,
            on_delete,
            ..
        }) = &f.relation
            && with_fk
        {
            col.push_str(&format!(
                " CONSTRAINT {} REFERENCES {}({}) ON DELETE {}",
                self.q(&object_name("fk", &[table, f.name.as_str()])),
                self.table_ref(collection.as_str()),
                self.q("id"),
                on_delete.as_sql()
            ));
        }
        Ok(col)
    }

    fn fk_index(&self, table: &str, column: &str) -> String {
        format!(
            "CREATE INDEX {} ON {} ({})",
            self.q(&object_name("ix", &[table, column])),
            self.q(table),
            self.q(column)
        )
    }

    /// The GIN index behind full-text search on one field.
    fn search_index(&self, owner: &str, f: &Field, lang: crate::search::Language) -> String {
        let text = crate::search::field_text(&self.q(f.name.as_str()), f.translations.is_some());
        format!(
            "CREATE INDEX IF NOT EXISTS {} ON {} USING gin ({})",
            self.q(&object_name("fts", &[owner, f.name.as_str()])),
            self.q(owner),
            crate::search::vector(lang, &text)
        )
    }

    /// The unique index that keeps a single-item collection at one row (one
    /// per tenant in shared tenancy; soft-deleted rows do not count).
    fn single_index(&self, c: &Collection) -> Option<String> {
        if !c.meta.singleton {
            return None;
        }
        let owner = c.name.as_str();
        let key = if self.tenant_column {
            self.q("tenant_id")
        } else {
            format!("({} IS NOT NULL)", self.q("id"))
        };
        let only_live = if c.soft_delete {
            format!(" WHERE {} IS NULL", self.q("deleted_at"))
        } else {
            String::new()
        };
        Some(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {} ON {} ({key}){only_live}",
            self.q(&object_name("single", &[owner])),
            self.q(owner)
        ))
    }

    /// Indexes for every searchable field of a collection with `meta.search`.
    fn search_indexes(&self, c: &Collection) -> Vec<String> {
        let Some(m) = c.meta.search else { return Vec::new() };
        crate::search::searchable(c)
            .map(|f| self.search_index(c.name.as_str(), f, m.language))
            .collect()
    }

    /// Drops the search indexes of a collection as stored now.
    fn drop_search_indexes(&self, c: &Collection) -> Vec<String> {
        if c.meta.search.is_none() {
            return Vec::new();
        }
        crate::search::searchable(c)
            .map(|f| {
                format!(
                    "DROP INDEX IF EXISTS {}",
                    self.q(&object_name("fts", &[c.name.as_str(), f.name.as_str()]))
                )
            })
            .collect()
    }

    fn junction_ddl(
        &self,
        owner: &str,
        target: &str,
        j: &str,
        here: &str,
        there: &str,
    ) -> Vec<String> {
        vec![
            format!(
                "CREATE TABLE {} ({} bigserial PRIMARY KEY, {} bigint NOT NULL REFERENCES {}({}) ON DELETE CASCADE, \
                 {} bigint NOT NULL REFERENCES {}({}) ON DELETE CASCADE, CONSTRAINT {} UNIQUE ({}, {}))",
                self.q(j),
                self.q("id"),
                self.q(here),
                self.table_ref(owner),
                self.q("id"),
                self.q(there),
                self.table_ref(target),
                self.q("id"),
                self.q(&object_name("uq", &[j, here, there])),
                self.q(here),
                self.q(there)
            ),
            self.fk_index(j, there),
        ]
    }

    /// Validates a relation against the catalog (plus the collection being
    /// created, `pending`) and fills in m2m junction details.
    fn resolve(
        &self,
        owner: &str,
        field: &mut Field,
        pending: Option<&Collection>,
    ) -> CoreResult<()> {
        let lookup = |name: &str| -> Option<&Collection> {
            match pending {
                Some(p) if p.name.as_str() == name => Some(p),
                _ => self.catalog.get(name),
            }
        };
        let field_name = field.name.clone();
        let Some(relation) = field.relation.as_mut() else {
            return Ok(());
        };
        let target_name = relation.related().to_string();
        let target = lookup(&target_name)
            .ok_or_else(|| CoreError::UnknownCollection(target_name.clone()))?;
        match relation {
            Relation::M2o { .. } => {}
            Relation::O2m { field: fk, .. } => {
                let ok = matches!(
                    target.relation(fk.as_str()),
                    Some(Relation::M2o { collection, .. }) if collection.as_str() == owner
                );
                if !ok {
                    return Err(CoreError::InvalidConfig(format!(
                        "`{target_name}.{fk}` must be an m2o field pointing to `{owner}`"
                    )));
                }
            }
            Relation::M2m {
                junction,
                here,
                there,
                ..
            } => {
                let taken = |name: &str| {
                    self.catalog.contains_key(name)
                        || pending.is_some_and(|p| p.name.as_str() == name)
                        || self.junction_in_use(name)
                        || pending.is_some_and(|p| {
                            p.fields.iter().filter(|f| f.name != field_name).any(|f| {
                                matches!(&f.relation, Some(Relation::M2m { junction: Some(j), .. }) if j.as_str() == name)
                            })
                        })
                };
                let j = match junction {
                    // A name the caller chose must not claim a system table.
                    Some(j) => Ident::parse_user(j.as_str())?,
                    None => {
                        // Laravel pivot name (`post_tag`); a second m2m
                        // between the same pair gets the field name added.
                        let pivot = naming::pivot_table(owner, &target_name);
                        let name = if taken(&pivot) {
                            format!("{pivot}_{field_name}")
                        } else {
                            pivot
                        };
                        Ident::parse_user(&name)?
                    }
                };
                if taken(j.as_str()) {
                    return Err(CoreError::InvalidConfig(format!("`{j}` already exists")));
                }
                let (dh, dt) = naming::pivot_keys(owner, &target_name);
                let h = match here {
                    Some(h) => h.clone(),
                    None => Ident::parse(&dh)?,
                };
                let t = match there {
                    Some(t) => t.clone(),
                    None => Ident::parse(&dt)?,
                };
                let fixed = |c: &Ident| matches!(c.as_str(), "id" | "tenant_id");
                if h == t || fixed(&h) || fixed(&t) {
                    return Err(CoreError::InvalidConfig(format!(
                        "junction columns `{h}` and `{t}` must differ from each other, `id` and `tenant_id`"
                    )));
                }
                *junction = Some(j);
                *here = Some(h);
                *there = Some(t);
            }
        }
        Ok(())
    }

    /// True when an m2m field of the catalog already uses `name` as its junction.
    fn junction_in_use(&self, name: &str) -> bool {
        self.catalog.values().flat_map(|c| &c.fields).any(|f| {
            matches!(&f.relation, Some(Relation::M2m { junction: Some(j), .. }) if j.as_str() == name)
        })
    }

    /// Adds the reverse alias described by `reverse` to the related collection.
    fn reverse_alias(&self, owner: &str, field: &Field) -> Option<(String, Field)> {
        let (target, alias) = match field.relation.as_ref()? {
            Relation::M2o {
                collection,
                reverse: Some(rev),
                ..
            } => (
                collection.to_string(),
                Field {
                    name: rev.clone(),
                    kind: FieldType::Alias,
                    nullable: true,
                    unique: false,
                    default: None,
                    meta: FieldMeta {
                        interface: Some("o2m".into()),
                        ..Default::default()
                    },
                    rules: Rules::default(),
                    translations: None,
                    relation: Some(Relation::O2m {
                        collection: Ident::parse(owner).ok()?,
                        field: field.name.clone(),
                    }),
                },
            ),
            Relation::M2m {
                collection,
                reverse: Some(rev),
                junction,
                here,
                there,
            } => (
                collection.to_string(),
                Field {
                    name: rev.clone(),
                    kind: FieldType::Alias,
                    nullable: true,
                    unique: false,
                    default: None,
                    meta: FieldMeta {
                        interface: Some("m2m".into()),
                        ..Default::default()
                    },
                    rules: Rules::default(),
                    translations: None,
                    relation: Some(Relation::M2m {
                        collection: Ident::parse(owner).ok()?,
                        junction: junction.clone(),
                        here: there.clone(),
                        there: here.clone(),
                        reverse: None,
                    }),
                },
            ),
            _ => return None,
        };
        Some((target, alias))
    }

    fn add_reverse(
        &self,
        plan: &mut SchemaPlan,
        owner: &mut Collection,
        field: &Field,
    ) -> CoreResult<()> {
        let Some((target, alias)) = self.reverse_alias(owner.name.as_str(), field) else {
            return Ok(());
        };
        let host: &mut Collection = if target == owner.name.as_str() {
            owner
        } else {
            if !plan.upsert.iter().any(|c| c.name.as_str() == target) {
                plan.upsert.push(self.get(&target)?.clone());
            }
            plan.upsert
                .iter_mut()
                .find(|c| c.name.as_str() == target)
                .unwrap()
        };
        if host.find_field(alias.name.as_str()).is_some() {
            return Err(CoreError::InvalidConfig(format!(
                "`{target}.{}` already exists",
                alias.name
            )));
        }
        host.fields.push(alias);
        Ok(())
    }

    /// DDL that builds every user collection of the catalog in an empty
    /// schema (a new tenant's schema): all tables first, then foreign keys
    /// (so relations may point at each other in any order, even in cycles),
    /// then m2m junction tables (once each) and tenant isolation. The result
    /// matches what the individual edits created, constraint names included.
    pub fn build_all(&self) -> CoreResult<Vec<String>> {
        let user: Vec<&Collection> = self
            .catalog
            .values()
            .filter(|c| !crate::schema::is_system_collection(c.name.as_str()))
            .collect();
        let (mut tables, mut keys, mut junctions, mut isolation) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut seen_junctions = BTreeSet::new();
        // Adopted tables already exist; only their junctions (below) are Majan's.
        for c in user.iter().filter(|c| !c.is_adopted()) {
            let owner = c.name.as_str();
            let mut cols = vec![
                format!("{} bigserial PRIMARY KEY", self.q("id")),
                format!(
                    "{} timestamptz NOT NULL DEFAULT now()",
                    self.q("created_at")
                ),
                format!(
                    "{} timestamptz NOT NULL DEFAULT now()",
                    self.q("updated_at")
                ),
            ];
            if self.tenant_column {
                cols.push(format!("{} bigint NOT NULL", self.q("tenant_id")));
            }
            if c.soft_delete {
                cols.push(format!("{} timestamptz NULL", self.q("deleted_at")));
            }
            for f in c.fields.iter().filter(|f| !f.is_alias()) {
                cols.push(self.column_sql_with(owner, f, false)?);
                if let Some(Relation::M2o {
                    collection,
                    on_delete,
                    ..
                }) = &f.relation
                {
                    keys.push(format!(
                        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}({}) ON DELETE {}",
                        self.q(owner),
                        self.q(&object_name("fk", &[owner, f.name.as_str()])),
                        self.q(f.name.as_str()),
                        self.table_ref(collection.as_str()),
                        self.q("id"),
                        on_delete.as_sql()
                    ));
                    keys.push(self.fk_index(owner, f.name.as_str()));
                }
            }
            if self.tenant_column {
                for f in c.fields.iter().filter(|f| f.unique && !f.is_alias()) {
                    cols.push(format!(
                        "CONSTRAINT {} UNIQUE ({})",
                        self.q(&object_name("uq", &[owner, f.name.as_str()])),
                        self.unique_columns(f.name.as_str())
                    ));
                }
                isolation.extend(self.tenant_isolation_ddl(owner));
            }
            tables.push(format!(
                "CREATE TABLE {} ({})",
                self.q(owner),
                cols.join(", ")
            ));
            keys.extend(self.search_indexes(c));
            keys.extend(self.single_index(c));
            // The owning side of an m2m (the one that named a reverse, or the
            // only side) created the junction; its mirror has `reverse: None`.
            let mut m2m: Vec<&Field> = c
                .fields
                .iter()
                .filter(|f| f.relation.as_ref().and_then(Relation::junction).is_some())
                .collect();
            m2m.sort_by_key(|f| {
                !matches!(
                    &f.relation,
                    Some(Relation::M2m {
                        reverse: Some(_),
                        ..
                    })
                )
            });
            for f in m2m {
                let rel = f.relation.as_ref().expect("filtered above");
                let (j, h, t) = rel.junction().expect("filtered above");
                if self.is_mirror(owner, f) || !seen_junctions.insert(j.to_string()) {
                    continue;
                }
                junctions.extend(self.junction_ddl(
                    owner,
                    rel.related().as_str(),
                    j.as_str(),
                    h.as_str(),
                    t.as_str(),
                ));
            }
        }
        // Mirrors whose owner was skipped above still need their junction.
        for c in &user {
            for f in &c.fields {
                if let Some(rel) = &f.relation
                    && let Some((j, h, t)) = rel.junction()
                    && seen_junctions.insert(j.to_string())
                {
                    junctions.extend(self.junction_ddl(
                        c.name.as_str(),
                        rel.related().as_str(),
                        j.as_str(),
                        h.as_str(),
                        t.as_str(),
                    ));
                }
            }
        }
        tables.extend(keys);
        tables.extend(junctions);
        tables.extend(isolation);
        Ok(tables)
    }

    /// True for the m2m alias the planner added on the other side of a
    /// relation (`reverse: None`, pointing back at a field that names it).
    fn is_mirror(&self, owner: &str, f: &Field) -> bool {
        let Some(Relation::M2m {
            collection,
            junction,
            reverse: None,
            ..
        }) = &f.relation
        else {
            return false;
        };
        self.catalog.get(collection.as_str()).is_some_and(|other| {
            other.fields.iter().any(|g| {
                matches!(&g.relation, Some(Relation::M2m { collection: back, junction: j, reverse: Some(rev), .. })
                    if back.as_str() == owner && j == junction && rev == &f.name)
            })
        })
    }

    pub fn create_collection(&self, mut c: Collection) -> CoreResult<SchemaPlan> {
        Ident::parse_user(c.name.as_str())?;
        if c.is_adopted() {
            return Err(CoreError::InvalidConfig(
                "tables of an existing database are added by adopting them".into(),
            ));
        }
        if self.catalog.contains_key(c.name.as_str()) {
            return Err(CoreError::InvalidConfig(format!(
                "collection `{}` already exists",
                c.name
            )));
        }
        c.validate()?;
        let snapshot = c.clone();
        let owner = c.name.to_string();
        // Each resolved field goes back into `pending`, so a later m2m of
        // the same collection sees the junction names already chosen.
        let mut pending = snapshot.clone();
        for i in 0..c.fields.len() {
            self.resolve(&owner, &mut c.fields[i], Some(&pending))?;
            pending.fields[i] = c.fields[i].clone();
        }
        if let Some(l) = &c.meta.layout {
            crate::layout::check(&c, l)?;
        }
        if let Some(t) = &c.meta.preview_url {
            crate::preview::check(&c, t)?;
        }
        crate::kinds::check(&c)?;

        let mut plan = SchemaPlan::default();
        let mut cols = vec![
            format!("{} bigserial PRIMARY KEY", self.q("id")),
            format!(
                "{} timestamptz NOT NULL DEFAULT now()",
                self.q("created_at")
            ),
            format!(
                "{} timestamptz NOT NULL DEFAULT now()",
                self.q("updated_at")
            ),
        ];
        if self.tenant_column {
            cols.push(format!("{} bigint NOT NULL", self.q("tenant_id")));
        }
        if c.soft_delete {
            cols.push(format!("{} timestamptz NULL", self.q("deleted_at")));
        }
        let mut after = Vec::new();
        for f in c.fields.iter().filter(|f| !f.is_alias()) {
            cols.push(self.column_sql(&owner, f)?);
            if matches!(f.relation, Some(Relation::M2o { .. })) {
                after.push(self.fk_index(&owner, f.name.as_str()));
            }
        }
        if self.tenant_column {
            for f in c.fields.iter().filter(|f| f.unique && !f.is_alias()) {
                cols.push(format!(
                    "CONSTRAINT {} UNIQUE ({})",
                    self.q(&object_name("uq", &[&owner, f.name.as_str()])),
                    self.unique_columns(f.name.as_str())
                ));
            }
        }
        plan.ddl.push(format!(
            "CREATE TABLE {} ({})",
            self.q(&owner),
            cols.join(", ")
        ));
        plan.ddl.extend(after);
        if self.tenant_column {
            plan.ddl.extend(self.tenant_isolation_ddl(&owner));
        }
        plan.ddl.extend(self.search_indexes(&c));
        plan.ddl.extend(self.single_index(&c));
        for f in c.fields.clone() {
            if let Some((j, h, t)) = f.relation.as_ref().and_then(Relation::junction) {
                plan.ddl.extend(self.junction_ddl(
                    &owner,
                    f.relation.as_ref().unwrap().related().as_str(),
                    j.as_str(),
                    h.as_str(),
                    t.as_str(),
                ));
            }
            self.add_reverse(&mut plan, &mut c, &f)?;
        }
        plan.upsert.insert(0, c);
        Ok(plan)
    }

    pub fn update_collection(&self, name: &str, patch: CollectionPatch) -> CoreResult<SchemaPlan> {
        let before = self.get(name)?;
        let mut c = before.clone();
        if let Some(l) = patch.labels {
            c.labels = l;
        }
        if let Some(i) = patch.icon {
            c.icon = i;
        }
        if let Some(m) = patch.meta {
            if let Some(s) = &m.sort_field {
                c.field(s.trim_start_matches('-'))?;
            }
            if let Some(l) = &m.layout {
                crate::layout::check(&c, l)?;
            }
            if let Some(t) = &m.preview_url {
                crate::preview::check(&c, t)?;
            }
            c.meta = m;
            crate::kinds::check(&c)?;
            // Fields of a group that went away leave it.
            crate::form::reconcile(&mut c);
            crate::preview::reconcile(&mut c);
            crate::kinds::reconcile(&mut c);
            crate::form::check(&c)?;
        }
        let mut ddl = Vec::new();
        if c.meta.search != before.meta.search {
            if c.meta.search.is_some() {
                Self::refuse_adopted(before, "add search indexes")?;
            }
            ddl.extend(self.drop_search_indexes(before));
            ddl.extend(self.search_indexes(&c));
        }
        if c.meta.singleton != before.meta.singleton {
            match self.single_index(&c) {
                Some(ix) => ddl.push(ix),
                None => ddl.push(format!(
                    "DROP INDEX IF EXISTS {}",
                    self.q(&object_name("single", &[name]))
                )),
            }
        }
        Ok(SchemaPlan {
            ddl,
            upsert: vec![c],
            ..Default::default()
        })
    }

    pub fn add_field(&self, collection: &str, mut field: Field) -> CoreResult<SchemaPlan> {
        let mut c = self.get(collection)?.clone();
        field.validate()?;
        if c.find_field(field.name.as_str()).is_some() {
            return Err(CoreError::InvalidConfig(format!(
                "field `{}` already exists",
                field.name
            )));
        }
        if !field.is_alias()
            && !field.nullable
            && field.default.is_none()
            && field.translations.is_none()
        {
            return Err(CoreError::InvalidConfig(
                "a required field added to an existing collection needs a default value".into(),
            ));
        }
        if !field.is_alias() {
            Self::refuse_adopted(&c, "add the column")?;
        }
        self.resolve(collection, &mut field, None)?;
        field.meta.sort = c.fields.iter().map(|f| f.meta.sort).max().unwrap_or(0) + 1;

        let mut plan = SchemaPlan::default();
        if !field.is_alias() {
            plan.ddl.push(format!(
                "ALTER TABLE {} ADD COLUMN {}",
                self.q(collection),
                self.column_sql(collection, &field)?
            ));
            if matches!(field.relation, Some(Relation::M2o { .. })) {
                plan.ddl
                    .push(self.fk_index(collection, field.name.as_str()));
            }
            if field.unique && self.tenant_column {
                plan.ddl.push(format!(
                    "ALTER TABLE {} ADD CONSTRAINT {} UNIQUE ({})",
                    self.q(collection),
                    self.q(&object_name("uq", &[collection, field.name.as_str()])),
                    self.unique_columns(field.name.as_str())
                ));
            }
            if let Some(m) = c.meta.search
                && crate::search::is_searchable(&field)
            {
                plan.ddl.push(self.search_index(collection, &field, m.language));
            }
        }
        if let Some((j, h, t)) = field.relation.as_ref().and_then(Relation::junction) {
            plan.ddl.extend(self.junction_ddl(
                collection,
                field.relation.as_ref().unwrap().related().as_str(),
                j.as_str(),
                h.as_str(),
                t.as_str(),
            ));
        }
        c.fields.push(field.clone());
        crate::form::check(&c)?;
        self.add_reverse(&mut plan, &mut c, &field)?;
        plan.upsert.insert(0, c);
        Ok(plan)
    }

    pub fn update_field(
        &self,
        collection: &str,
        name: &str,
        patch: FieldPatch,
    ) -> CoreResult<SchemaPlan> {
        let mut c = self.get(collection)?.clone();
        let idx = c
            .fields
            .iter()
            .position(|f| f.name.as_str() == name)
            .ok_or_else(|| CoreError::UnknownField {
                collection: collection.into(),
                field: name.into(),
            })?;
        let before = c.fields[idx].clone();
        let mut f = before.clone();
        if let Some(m) = patch.meta {
            f.meta = FieldMeta {
                sort: f.meta.sort,
                ..m
            };
        }
        if let Some(r) = patch.rules {
            f.rules = r;
        }
        if let Some(n) = patch.nullable {
            f.nullable = n;
        }
        if let Some(u) = patch.unique {
            f.unique = u;
        }
        if let Some(d) = patch.default {
            f.default = d;
        }
        if let Some(t) = patch.translations {
            if t.is_some() != before.translations.is_some() {
                return Err(CoreError::InvalidConfig(
                    "turning translations on or off changes the storage format; create a new field"
                        .into(),
                ));
            }
            f.translations = t;
        }
        f.validate()?;

        let mut plan = SchemaPlan::default();
        if !f.is_alias() {
            let (t, col) = (self.q(collection), self.q(name));
            if f.nullable != before.nullable && f.translations.is_none() {
                let op = if f.nullable { "DROP" } else { "SET" };
                plan.ddl
                    .push(format!("ALTER TABLE {t} ALTER COLUMN {col} {op} NOT NULL"));
            }
            if f.default != before.default {
                plan.ddl.push(match &f.default {
                    Some(v) => format!(
                        "ALTER TABLE {t} ALTER COLUMN {col} SET DEFAULT {}",
                        self.d.literal(v).ok_or_else(|| CoreError::InvalidConfig(
                            "unsupported default".into()
                        ))?
                    ),
                    None => format!("ALTER TABLE {t} ALTER COLUMN {col} DROP DEFAULT"),
                });
            }
            if f.unique != before.unique {
                let cname = self.q(&object_name("uq", &[collection, name]));
                plan.ddl.push(if f.unique {
                    format!(
                        "ALTER TABLE {t} ADD CONSTRAINT {cname} UNIQUE ({})",
                        self.unique_columns(name)
                    )
                } else {
                    format!("ALTER TABLE {t} DROP CONSTRAINT IF EXISTS {cname}")
                });
            }
        }
        if !plan.ddl.is_empty() {
            Self::refuse_adopted(&c, "change the column")?;
        }
        c.fields[idx] = f;
        crate::form::check(&c)?;
        // A group field that lost its choices, for example, no longer fits.
        crate::layout::reconcile(&mut c);
        crate::preview::reconcile(&mut c);
        crate::kinds::reconcile(&mut c);
        plan.upsert.push(c);
        Ok(plan)
    }

    /// Renames a column field. Aliases and m2m fields keep their name (their
    /// junction is named after them); delete and recreate those instead.
    pub fn rename_field(&self, collection: &str, from: &str, to: &str) -> CoreResult<SchemaPlan> {
        let mut c = self.get(collection)?.clone();
        Self::refuse_adopted(&c, "rename the column")?;
        let to = Ident::parse(to)?;
        let idx = c
            .fields
            .iter()
            .position(|f| f.name.as_str() == from)
            .ok_or_else(|| CoreError::UnknownField {
                collection: collection.into(),
                field: from.into(),
            })?;
        if c.find_field(to.as_str()).is_some() || c.field(to.as_str()).is_ok() {
            return Err(CoreError::InvalidConfig(format!(
                "field `{to}` already exists"
            )));
        }
        let mut plan = SchemaPlan::default();
        let field = &mut c.fields[idx];
        if matches!(field.relation, Some(Relation::M2m { .. })) {
            return Err(CoreError::InvalidConfig(
                "m2m fields cannot be renamed".into(),
            ));
        }
        field.name = to.clone();
        field.validate()?;
        if let Some(l) = c.meta.layout.as_mut() {
            crate::layout::follow_rename(l, from, to.as_str());
        }
        crate::form::follow_rename(&mut c, from, to.as_str());
        crate::preview::follow_rename(&mut c, from, to.as_str());
        crate::kinds::follow_rename(&mut c, from, to.as_str());
        if let Some(s) = c.meta.sort_field.as_mut() {
            if s.trim_start_matches('-') == from {
                *s = format!("{}{to}", if s.starts_with('-') { "-" } else { "" });
            }
        }
        let field = &mut c.fields[idx];
        if !field.is_alias() {
            plan.ddl.push(format!(
                "ALTER TABLE {} RENAME COLUMN {} TO {}",
                self.q(collection),
                self.q(from),
                self.q(to.as_str())
            ));
            plan.renamed_fields.push((collection.to_owned(), from.to_owned(), to.to_string()));
            // The index follows the column; its name must too, or re-adding a
            // field under the old name would find the name taken.
            if c.meta.search.is_some() && crate::search::is_searchable(field) {
                plan.ddl.push(format!(
                    "ALTER INDEX IF EXISTS {} RENAME TO {}",
                    self.q(&object_name("fts", &[collection, from])),
                    self.q(&object_name("fts", &[collection, to.as_str()]))
                ));
            }
        }
        // Keep o2m aliases on other collections pointing at the renamed m2o.
        if matches!(field.relation, Some(Relation::M2o { .. })) {
            for other in self.catalog.values() {
                let mut changed = other.clone();
                let mut touched = false;
                for f in changed.fields.iter_mut() {
                    if let Some(Relation::O2m {
                        collection: rc,
                        field: rf,
                    }) = &mut f.relation
                    {
                        if rc.as_str() == collection && rf.as_str() == from {
                            *rf = to.clone();
                            touched = true;
                        }
                    }
                }
                if touched && other.name.as_str() != collection {
                    plan.upsert.push(changed);
                } else if touched {
                    for f in c.fields.iter_mut() {
                        if let Some(Relation::O2m {
                            collection: rc,
                            field: rf,
                        }) = &mut f.relation
                        {
                            if rc.as_str() == collection && rf.as_str() == from {
                                *rf = to.clone();
                            }
                        }
                    }
                }
            }
        }
        plan.upsert.insert(0, c);
        Ok(plan)
    }

    pub fn reorder_fields(&self, collection: &str, order: &[String]) -> CoreResult<SchemaPlan> {
        let mut c = self.get(collection)?.clone();
        for f in c.fields.iter_mut() {
            f.meta.sort = order
                .iter()
                .position(|n| n == f.name.as_str())
                .map_or(i32::MAX, |i| i as i32);
        }
        c.fields.sort_by_key(|f| f.meta.sort);
        for (i, f) in c.fields.iter_mut().enumerate() {
            f.meta.sort = i as i32;
        }
        Ok(SchemaPlan {
            upsert: vec![c],
            ..Default::default()
        })
    }

    pub fn delete_field(&self, collection: &str, name: &str) -> CoreResult<SchemaPlan> {
        let mut c = self.get(collection)?.clone();
        let field = c
            .find_field(name)
            .cloned()
            .ok_or_else(|| CoreError::UnknownField {
                collection: collection.into(),
                field: name.into(),
            })?;
        let mut plan = SchemaPlan::default();
        c.fields.retain(|f| f.name.as_str() != name);

        // Remove aliases elsewhere that depend on this field.
        let depends = |f: &Field| match (&field.relation, &f.relation) {
            (
                Some(Relation::M2o { .. }),
                Some(Relation::O2m {
                    collection: rc,
                    field: rf,
                }),
            ) => rc.as_str() == collection && rf.as_str() == name,
            (
                Some(Relation::M2m { junction: j1, .. }),
                Some(Relation::M2m { junction: j2, .. }),
            ) => j1 == j2,
            _ => false,
        };
        c.fields.retain(|f| !depends(f));
        for other in self
            .catalog
            .values()
            .filter(|o| o.name.as_str() != collection)
        {
            if other.fields.iter().any(depends) {
                let mut o = other.clone();
                o.fields.retain(|f| !depends(f));
                // Its layout may show the m2m alias that just went away.
                crate::layout::reconcile(&mut o);
                crate::form::reconcile(&mut o);
                crate::preview::reconcile(&mut o);
                crate::kinds::reconcile(&mut o);
                plan.upsert.push(o);
            }
        }

        if c.meta.sort_field.as_deref().is_some_and(|s| s.trim_start_matches('-') == name) {
            c.meta.sort_field = None;
        }
        crate::layout::reconcile(&mut c);
        crate::form::reconcile(&mut c);
        crate::preview::reconcile(&mut c);
        crate::kinds::reconcile(&mut c);
        match &field.relation {
            Some(Relation::M2m {
                junction: Some(j), ..
            }) => plan
                .ddl
                .push(format!("DROP TABLE IF EXISTS {}", self.q(j.as_str()))),
            Some(Relation::O2m { .. }) | Some(Relation::M2m { .. }) => {}
            // An adopted column only stops being shown: the table keeps it.
            _ if c.is_adopted() => {}
            _ => plan.ddl.push(format!(
                "ALTER TABLE {} DROP COLUMN {}",
                self.q(collection),
                self.q(name)
            )),
        }
        plan.upsert.insert(0, c);
        Ok(plan)
    }

    /// Refuses while other collections still point at this one, so data is never
    /// silently orphaned. Junction tables owned by this collection are dropped.
    pub fn delete_collection(&self, name: &str) -> CoreResult<SchemaPlan> {
        let c = self.get(name)?;
        let blockers: Vec<String> = self
            .catalog
            .values()
            .filter(|o| o.name.as_str() != name)
            .flat_map(|o| {
                o.fields
                    .iter()
                    .filter(|f| {
                        f.relation.as_ref().is_some_and(|r| {
                            r.related().as_str() == name && !matches!(r, Relation::O2m { .. })
                        })
                    })
                    .map(move |f| format!("{}.{}", o.name, f.name))
            })
            .collect();
        if !blockers.is_empty() {
            return Err(CoreError::InvalidConfig(format!(
                "remove the relations that point here first: {}",
                blockers.join(", ")
            )));
        }
        let mut plan = SchemaPlan::default();
        for f in &c.fields {
            if let Some((j, _, _)) = f.relation.as_ref().and_then(Relation::junction) {
                plan.ddl
                    .push(format!("DROP TABLE IF EXISTS {}", self.q(j.as_str())));
            }
        }
        // Removing an adopted collection only unregisters it.
        if !c.is_adopted() {
            plan.ddl.push(format!("DROP TABLE {}", self.q(name)));
        }
        // Drop reverse o2m aliases on collections this one points to.
        for other in self.catalog.values().filter(|o| o.name.as_str() != name) {
            if other.fields.iter().any(|f| matches!(&f.relation, Some(Relation::O2m { collection, .. }) if collection.as_str() == name)) {
                let mut o = other.clone();
                o.fields.retain(|f| !matches!(&f.relation, Some(Relation::O2m { collection, .. }) if collection.as_str() == name));
                plan.upsert.push(o);
            }
        }
        plan.delete.push(name.to_owned());
        plan.upsert.iter_mut().for_each(|c| {
            crate::layout::reconcile(c);
            crate::form::reconcile(c);
            crate::preview::reconcile(c);
            crate::kinds::reconcile(c);
        });
        Ok(plan)
    }
}

/// The last check before a plan runs: no statement may change an adopted
/// table (a foreign key may still point at one), and only adoption may set or
/// change a collection's `source`.
pub fn guard(d: &dyn Dialect, catalog: &Catalog, plan: &SchemaPlan) -> CoreResult<()> {
    let refuse = |name: &str| {
        Err(CoreError::InvalidConfig(format!(
            "`{name}` is an adopted table: Majan does not change its structure"
        )))
    };
    for c in &plan.upsert {
        let before = catalog.get(c.name.as_str()).and_then(|b| b.source.as_ref());
        if !plan.adopt && c.source.as_ref() != before {
            return refuse(c.name.as_str());
        }
    }
    let adopted: Vec<&Collection> = catalog
        .values()
        .chain(plan.upsert.iter())
        .filter(|c| c.is_adopted())
        .collect();
    for statement in &plan.ddl {
        for c in &adopted {
            let qualified = c.table_sql(d);
            let rest = statement.replace(&format!("REFERENCES {qualified}("), "");
            let plain = d.quote(c.name.as_str());
            let touches = rest.contains(&qualified)
                || [
                    "TABLE ",
                    "TABLE IF EXISTS ",
                    "TABLE ONLY ",
                    "ON ",
                    "REFERENCES ",
                    "INTO ",
                    "UPDATE ",
                ]
                .iter()
                .any(|kw| rest.contains(&format!("{kw}{plain}")));
            if touches {
                return refuse(c.name.as_str());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::dialect::Postgres;
    use crate::schema::sample_catalog;

    fn field(v: Value) -> Field {
        serde_json::from_value(v).unwrap()
    }

    fn coll(v: Value) -> Collection {
        serde_json::from_value(v).unwrap()
    }

    /// Applies a plan to a catalog the way the server stores it.
    fn absorb(cat: &mut Catalog, plan: &SchemaPlan) {
        for c in &plan.upsert {
            cat.insert(c.name.to_string(), c.clone());
        }
        for name in &plan.delete {
            cat.remove(name);
        }
    }

    type Step = dyn Fn(&Planner<'_>) -> CoreResult<SchemaPlan>;

    #[test]
    fn build_all_recreates_a_model_built_step_by_step() {
        for tenant in [false, true] {
            let mut cat = Catalog::new();
            let mut incremental = Vec::new();
            let steps: Vec<Box<Step>> = vec![
                Box::new(|p| {
                    p.create_collection(coll(json!({"name": "authors", "fields": [{"name": "name", "type": "string", "unique": true}]})))
                }),
                Box::new(|p| {
                    p.create_collection(coll(
                        json!({"name": "tags", "fields": [{"name": "label", "type": "string"}]}),
                    ))
                }),
                Box::new(|p| {
                    p.create_collection(coll(json!({"name": "books", "soft_delete": true, "fields": [
                    {"name": "title", "type": "string"},
                    {"name": "writer", "type": "big_integer", "nullable": true,
                     "relation": {"kind": "m2o", "collection": "authors", "on_delete": "cascade", "reverse": "books"}},
                    {"name": "topics", "type": "alias", "relation": {"kind": "m2m", "collection": "tags", "reverse": "books"}}
                ]})))
                }),
                // A cycle: authors -> books -> authors.
                Box::new(|p| {
                    p.add_field(
                        "authors",
                        field(
                            json!({"name": "favorite", "type": "big_integer", "nullable": true,
                    "relation": {"kind": "m2o", "collection": "books", "on_delete": "set_null"}}),
                        ),
                    )
                }),
            ];
            for step in &steps {
                let plan = step(&Planner::new(&Postgres, &cat, tenant)).unwrap();
                incremental.extend(plan.ddl.clone());
                absorb(&mut cat, &plan);
            }
            let all = Planner::new(&Postgres, &cat, tenant).build_all().unwrap();

            let first_fk = all.iter().position(|s| s.contains("FOREIGN KEY")).unwrap();
            let last_table = all
                .iter()
                .rposition(|s| s.starts_with("CREATE TABLE") && !s.contains("book_tag"))
                .unwrap();
            assert!(last_table < first_fk, "tables before keys: {all:#?}");
            for t in ["authors", "tags", "books"] {
                let create = all
                    .iter()
                    .find(|s| s.starts_with(&format!("CREATE TABLE \"{t}\"")))
                    .unwrap();
                assert!(!create.contains("REFERENCES"), "{create}");
            }
            // Same junction table, created once, exactly as the edit created it.
            let junction = |v: &[String]| {
                v.iter()
                    .filter(|s| s.starts_with("CREATE TABLE \"book_tag\""))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert_eq!(junction(&all), junction(&incremental));
            assert_eq!(junction(&all).len(), 1);
            // Same constraint and index names, so later edits find them.
            for name in [
                object_name("fk", &["books", "writer"]),
                object_name("fk", &["authors", "favorite"]),
                object_name("ix", &["books", "writer"]),
            ] {
                assert!(all.iter().any(|s| s.contains(&name)), "{name} missing");
                assert!(
                    incremental.iter().any(|s| s.contains(&name)),
                    "{name} not in edits"
                );
            }
            assert!(
                all.iter()
                    .any(|s| s.contains("\"deleted_at\" timestamptz NULL"))
            );
            assert_eq!(all.iter().any(|s| s.contains("ROW LEVEL SECURITY")), tenant);
            assert!(
                all.iter()
                    .any(|s| s.contains(&object_name("uq", &["authors", "name"])))
            );
        }
    }

    #[test]
    fn creates_table_with_foreign_keys_and_junction() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let plan = p
            .create_collection(coll(json!({"name": "books", "fields": [
                {"name": "title", "type": "string", "unique": true, "default": "Untitled"},
                {"name": "writer", "type": "big_integer", "nullable": true,
                 "relation": {"kind": "m2o", "collection": "authors", "on_delete": "cascade", "reverse": "books"}},
                {"name": "topics", "type": "alias", "relation": {"kind": "m2m", "collection": "tags", "reverse": "books"}}
            ]})))
            .unwrap();
        let create = &plan.ddl[0];
        assert!(create.starts_with("CREATE TABLE \"books\""));
        assert!(create.contains("\"title\" varchar(255) NOT NULL DEFAULT 'Untitled' CONSTRAINT"));
        assert!(create.contains("REFERENCES \"authors\"(\"id\") ON DELETE CASCADE"));
        assert!(!create.contains("\"topics\""), "aliases have no column");
        assert!(
            plan.ddl
                .iter()
                .any(|s| s.starts_with("CREATE TABLE \"book_tag\"")
                    && s.contains("\"book_id\"")
                    && s.contains("\"tag_id\""))
        );
        // Reverse aliases were added to the related collections.
        let authors = plan
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "authors")
            .unwrap();
        assert!(
            matches!(&authors.find_field("books").unwrap().relation, Some(Relation::O2m { field, .. }) if field.as_str() == "writer")
        );
        let tags = plan
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "tags")
            .unwrap();
        let rev = tags
            .find_field("books")
            .unwrap()
            .relation
            .as_ref()
            .unwrap()
            .junction()
            .unwrap();
        assert_eq!(
            (rev.1.as_str(), rev.2.as_str()),
            ("tag_id", "book_id"),
            "reverse m2m swaps columns"
        );
    }

    #[test]
    fn self_relations_work() {
        let cat = Catalog::new();
        let plan = Planner::new(&Postgres, &cat, false)
            .create_collection(coll(json!({"name": "people", "fields": [
                {"name": "name", "type": "string"},
                {"name": "manager", "type": "big_integer", "nullable": true,
                 "relation": {"kind": "m2o", "collection": "people", "reverse": "reports"}},
                {"name": "friends", "type": "alias", "relation": {"kind": "m2m", "collection": "people"}}
            ]})))
            .unwrap();
        let people = &plan.upsert[0];
        assert!(people.find_field("reports").is_some());
        let (_, h, t) = people
            .find_field("friends")
            .unwrap()
            .relation
            .as_ref()
            .unwrap()
            .junction()
            .unwrap();
        assert_ne!(h, t);
    }

    #[test]
    fn m2m_names_follow_laravel() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let plan = p
            .create_collection(coll(json!({"name": "categories", "fields": [
                {"name": "label", "type": "string"},
                {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}},
                {"name": "featured", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}},
                {"name": "pinned", "type": "alias", "relation": {"kind": "m2m", "collection": "tags",
                 "junction": "pins", "here": "category", "there": "tag"}}
            ]})))
            .unwrap();
        let c = &plan.upsert[0];
        let names = |f: &str| {
            let (j, h, t) = c.find_field(f).unwrap().relation.as_ref().unwrap().junction().unwrap();
            (j.to_string(), h.to_string(), t.to_string())
        };
        assert_eq!(names("tags"), ("category_tag".into(), "category_id".into(), "tag_id".into()));
        // The same pair again: the pivot name is taken, so the field is added.
        assert_eq!(names("featured").0, "category_tag_featured");
        // Names the caller chose are kept.
        assert_eq!(names("pinned"), ("pins".into(), "category".into(), "tag".into()));
    }

    #[test]
    fn m2m_rejects_bad_junction_columns() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        for (h, t) in [("same", "same"), ("id", "tag_id"), ("category_id", "tenant_id")] {
            let r = p.create_collection(coll(json!({"name": "categories", "fields": [
                {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags", "here": h, "there": t}}
            ]})));
            assert!(r.is_err(), "{h}/{t}");
        }
        let r = p.create_collection(coll(json!({"name": "categories", "fields": [
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags", "junction": "majan_users"}}
        ]})));
        assert!(r.is_err(), "system junction name");
    }

    #[test]
    fn rejects_invalid_relations() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        assert!(
            p.add_field(
                "posts",
                field(json!({"name": "x", "type": "big_integer", "nullable": true,
            "relation": {"kind": "m2o", "collection": "nope"}}))
            )
            .is_err()
        );
        assert!(
            p.add_field(
                "authors",
                field(json!({"name": "x", "type": "alias",
            "relation": {"kind": "o2m", "collection": "posts", "field": "title"}}))
            )
            .is_err(),
            "o2m needs an m2o back"
        );
        assert!(
            p.add_field("posts", field(json!({"name": "rank", "type": "integer"})))
                .is_err(),
            "required without default"
        );
        assert!(
            p.add_field(
                "posts",
                field(json!({"name": "title", "type": "string", "nullable": true}))
            )
            .is_err(),
            "duplicate"
        );
    }

    #[test]
    fn adds_columns_and_relations_to_existing_collections() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let plan = p
            .add_field(
                "posts",
                field(json!({"name": "views", "type": "integer", "default": 0})),
            )
            .unwrap();
        assert_eq!(
            plan.ddl,
            vec!["ALTER TABLE \"posts\" ADD COLUMN \"views\" integer NOT NULL DEFAULT 0"]
        );
        let plan = p
            .add_field(
                "comments",
                field(
                    json!({"name": "writer", "type": "big_integer", "nullable": true,
                "relation": {"kind": "m2o", "collection": "authors"}}),
                ),
            )
            .unwrap();
        assert!(plan.ddl[0].contains("REFERENCES \"authors\"(\"id\") ON DELETE SET NULL"));
        assert!(plan.ddl[1].starts_with("CREATE INDEX"));
    }

    #[test]
    fn updates_constraints() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let patch: FieldPatch =
            serde_json::from_value(json!({"nullable": true, "unique": true, "default": null}))
                .unwrap();
        let plan = p.update_field("posts", "status", patch).unwrap();
        assert!(
            plan.ddl
                .iter()
                .any(|s| s.ends_with("ALTER COLUMN \"status\" DROP NOT NULL"))
        );
        assert!(
            plan.ddl
                .iter()
                .any(|s| s.ends_with("ALTER COLUMN \"status\" DROP DEFAULT"))
        );
        assert!(
            plan.ddl
                .iter()
                .any(|s| s.contains("ADD CONSTRAINT") && s.ends_with("UNIQUE (\"status\")"))
        );
        let only_meta: FieldPatch =
            serde_json::from_value(json!({"meta": {"labels": {"ar": "x"}, "width": "half"}}))
                .unwrap();
        assert!(
            p.update_field("posts", "status", only_meta)
                .unwrap()
                .ddl
                .is_empty()
        );
    }

    #[test]
    fn literal_defaults_are_escaped() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let patch: FieldPatch =
            serde_json::from_value(json!({"default": "it's'); DROP TABLE x; --", "rules": {}}))
                .unwrap();
        let plan = p.update_field("posts", "title", patch).unwrap();
        assert_eq!(
            plan.ddl,
            vec![
                "ALTER TABLE \"posts\" ALTER COLUMN \"title\" SET DEFAULT 'it''s''); DROP TABLE x; --'"
            ]
        );
    }

    #[test]
    fn layouts_are_checked_and_follow_field_changes() {
        use crate::layout::Layout;
        let lay = |v: Value| -> Layout { serde_json::from_value(v).unwrap() };
        let meta = |l: Value| CollectionPatch {
            meta: Some(CollectionMeta { layout: Some(lay(l)), sort_field: Some("-status".into()), ..Default::default() }),
            ..Default::default()
        };
        let mut cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        assert!(p.update_collection("posts", meta(json!({"type": "kanban", "group": "title"}))).is_err());
        assert!(p.update_collection("posts", meta(json!({"type": "calendar", "start": "status"}))).is_err());
        let plan = p.update_collection("posts", meta(json!({"type": "kanban", "group": "status", "title": "title"}))).unwrap();
        cat.insert("posts".into(), plan.upsert[0].clone());

        // A rename follows into the layout and the default sort.
        let p = Planner::new(&Postgres, &cat, false);
        let renamed = p.rename_field("posts", "status", "stage").unwrap().upsert[0].clone();
        assert_eq!(renamed.meta.layout, Some(lay(json!({"type": "kanban", "group": "stage", "title": "title"}))));
        assert_eq!(renamed.meta.sort_field.as_deref(), Some("-stage"));

        // Deleting the title keeps the board; deleting the group drops it.
        let after = p.delete_field("posts", "title").unwrap().upsert[0].clone();
        assert_eq!(after.meta.layout, Some(lay(json!({"type": "kanban", "group": "status"}))));
        let after = p.delete_field("posts", "status").unwrap().upsert[0].clone();
        assert_eq!(after.meta.layout, None);
        assert_eq!(after.meta.sort_field, None);

        // A reverse m2m alias removed from another collection leaves its layout too.
        let mut tags = cat["tags"].clone();
        tags.fields.push(serde_json::from_value(json!({"name": "posts", "type": "alias",
            "relation": {"kind": "m2m", "collection": "posts", "junction": "posts_tags", "here": "tags_id", "there": "posts_id"}})).unwrap());
        tags.meta.layout = Some(lay(json!({"type": "table", "columns": ["label", "posts"]})));
        let mut cat2 = cat.clone();
        cat2.insert("tags".into(), tags);
        let plan = Planner::new(&Postgres, &cat2, false).delete_field("posts", "tags").unwrap();
        let tags = plan.upsert.iter().find(|c| c.name.as_str() == "tags").unwrap();
        assert_eq!(tags.meta.layout, Some(lay(json!({"type": "table", "columns": ["label"]}))));

        // Removing the choices of the group field also drops the board.
        let patch = FieldPatch { rules: Some(Rules::default()), ..Default::default() };
        let after = p.update_field("posts", "status", patch).unwrap().upsert[0].clone();
        assert_eq!(after.meta.layout, None);
    }

    #[test]
    fn renaming_an_m2o_updates_reverse_aliases() {
        let cat = sample_catalog();
        let plan = Planner::new(&Postgres, &cat, false)
            .rename_field("posts", "author", "writer")
            .unwrap();
        assert_eq!(
            plan.ddl,
            vec!["ALTER TABLE \"posts\" RENAME COLUMN \"author\" TO \"writer\""]
        );
        assert_eq!(plan.renamed_fields, vec![("posts".into(), "author".into(), "writer".into())]);
        let authors = plan
            .upsert
            .iter()
            .find(|c| c.name.as_str() == "authors")
            .unwrap();
        assert!(
            matches!(&authors.find_field("posts").unwrap().relation, Some(Relation::O2m { field, .. }) if field.as_str() == "writer")
        );
    }

    #[test]
    fn deleting_fields_cleans_up() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let plan = p.delete_field("posts", "tags").unwrap();
        assert_eq!(plan.ddl, vec!["DROP TABLE IF EXISTS \"posts_tags\""]);
        let plan = p.delete_field("posts", "author").unwrap();
        assert_eq!(
            plan.ddl,
            vec!["ALTER TABLE \"posts\" DROP COLUMN \"author\""]
        );
        assert!(
            plan.upsert
                .iter()
                .any(|c| c.name.as_str() == "authors" && c.find_field("posts").is_none())
        );
    }

    #[test]
    fn referenced_collections_cannot_be_dropped() {
        let cat = sample_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let err = p.delete_collection("authors").unwrap_err().to_string();
        assert!(err.contains("posts.author"), "{err}");
        let plan = p.delete_collection("comments").unwrap();
        assert_eq!(plan.ddl, vec!["DROP TABLE \"comments\""]);
        assert!(
            plan.upsert
                .iter()
                .any(|c| c.name.as_str() == "posts" && c.find_field("comments").is_none())
        );
    }

    #[test]
    fn file_fields_reference_the_files_table() {
        let mut cat = sample_catalog();
        cat.insert("majan_files".into(), crate::schema::files_collection());
        let p = Planner::new(&Postgres, &cat, false);
        let plan = p
            .add_field("posts", field(json!({"name": "cover", "type": "big_integer", "nullable": true,
                "meta": {"interface": "image"}, "relation": {"kind": "m2o", "collection": "majan_files"}})))
            .unwrap();
        assert!(plan.ddl[0].contains("REFERENCES \"majan_files\"(\"id\") ON DELETE SET NULL"));
        assert!(
            p.add_field(
                "majan_files",
                field(json!({"name": "x", "type": "string", "nullable": true}))
            )
            .is_err()
        );
        assert!(
            p.delete_collection("majan_files").is_err(),
            "system tables are never dropped"
        );
        assert!(
            p.add_field(
                "posts",
                field(
                    json!({"name": "c2", "type": "big_integer", "nullable": true,
                "relation": {"kind": "m2o", "collection": "majan_files", "reverse": "posts"}})
                )
            )
            .is_err()
        );
    }

    #[test]
    fn reorders_fields() {
        let cat = sample_catalog();
        let plan = Planner::new(&Postgres, &cat, false)
            .reorder_fields("posts", &["slug".into(), "title".into()])
            .unwrap();
        let names: Vec<_> = plan.upsert[0]
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(&names[..2], &["slug", "title"]);
    }

    #[test]
    fn tenant_tables_get_rls_and_per_tenant_uniqueness() {
        let cat = Catalog::new();
        let p = Planner::new(&Postgres, &cat, true);
        let c: Collection = serde_json::from_value(serde_json::json!({
            "name": "shops",
            "fields": [{"name": "slug", "type": "string", "unique": true}]
        }))
        .unwrap();
        let ddl = p.create_collection(c).unwrap().ddl.join(";\n");
        assert!(ddl.contains(r#""tenant_id" bigint NOT NULL"#), "{ddl}");
        assert!(ddl.contains(r#"UNIQUE ("tenant_id", "slug")"#), "{ddl}");
        assert!(
            !ddl.contains(r#""slug" varchar(255) NOT NULL CONSTRAINT"#),
            "{ddl}"
        );
        assert!(ddl.contains("ENABLE ROW LEVEL SECURITY"));
        assert!(ddl.contains("FORCE ROW LEVEL SECURITY"));
        assert!(ddl.contains("CREATE POLICY majan_tenant_isolation"));
        assert!(ddl.contains("NULLIF(current_setting('majan.tenant_id', true), '')::bigint"));

        let single = Planner::new(&Postgres, &cat, false);
        let c: Collection = serde_json::from_value(serde_json::json!({
            "name": "shops",
            "fields": [{"name": "slug", "type": "string", "unique": true}]
        }))
        .unwrap();
        let ddl = single.create_collection(c).unwrap().ddl.join(";\n");
        assert!(
            !ddl.contains("tenant_id") && !ddl.contains("ROW LEVEL"),
            "{ddl}"
        );
    }

    #[test]
    fn retrofit_is_idempotent_and_backfills() {
        let cat = Catalog::new();
        let p = Planner::new(&Postgres, &cat, true);
        let ddl = p.tenant_retrofit_ddl("posts", 1).join(";\n");
        assert!(ddl.contains(r#"ADD COLUMN IF NOT EXISTS "tenant_id" bigint"#));
        assert!(ddl.contains(r#"SET "tenant_id" = 1 WHERE "tenant_id" IS NULL"#));
        assert!(ddl.contains("DROP POLICY IF EXISTS majan_tenant_isolation"));
    }

    #[test]
    fn form_groups_and_conditions_follow_the_model() {
        let mut cat = Catalog::new();
        let orders = coll(json!({"name": "orders", "meta": {"groups": [{"key": "ship", "kind": "accordion"}]}, "fields": [
            {"name": "status", "type": "string"},
            {"name": "address", "type": "text", "nullable": true, "meta": {"group": "ship", "conditions": [{"when": {"field": "status", "op": "eq", "value": "sent"}, "required": true}]}}
        ]}));
        let plan = Planner::new(&Postgres, &cat, false).create_collection(orders).unwrap();
        cat.insert("orders".into(), plan.upsert[0].clone());
        let p = Planner::new(&Postgres, &cat, false);
        let renamed = p.rename_field("orders", "status", "stage").unwrap();
        assert_eq!(renamed.upsert[0].fields[1].meta.conditions[0].when.field, "stage");
        let deleted = p.delete_field("orders", "status").unwrap();
        assert!(deleted.upsert[0].fields[0].meta.conditions.is_empty());
        let ungrouped = p.update_collection("orders", serde_json::from_value(json!({"meta": {}})).unwrap()).unwrap();
        assert_eq!(ungrouped.upsert[0].fields[1].meta.group, None);
        let bad: Field = serde_json::from_value(json!({"name": "x", "type": "string", "nullable": true, "meta": {"group": "ghost"}})).unwrap();
        assert!(p.add_field("orders", bad).is_err());
    }

    #[test]
    fn search_indexes_follow_the_model() {
        let mut cat = Catalog::new();
        let fts = |c: &str, f: &str| object_name("fts", &[c, f]);
        let created = Planner::new(&Postgres, &cat, false)
            .create_collection(coll(json!({"name": "books", "meta": {"search": {}}, "fields": [
                {"name": "title", "type": "string"},
                {"name": "pages", "type": "integer"},
                {"name": "blurb", "type": "text", "nullable": true, "translations": {}}
            ]})))
            .unwrap();
        let idx: Vec<&String> = created.ddl.iter().filter(|d| d.contains("USING gin")).collect();
        assert_eq!(idx.len(), 2, "{:?}", created.ddl);
        assert!(idx[0].contains(&fts("books", "title")) && idx[0].contains("to_tsvector('arabic'::regconfig, \"title\")"), "{}", idx[0]);
        assert!(idx[1].contains("public.majan_json_text(\"blurb\")"), "{}", idx[1]);
        absorb(&mut cat, &created);

        // build_all (a new tenant schema) builds the same indexes.
        let all = Planner::new(&Postgres, &cat, true).build_all().unwrap();
        assert_eq!(all.iter().filter(|d| d.contains("USING gin")).count(), 2);

        let p = Planner::new(&Postgres, &cat, false);
        let added = p.add_field("books", field(json!({"name": "isbn", "type": "string", "nullable": true}))).unwrap();
        assert!(added.ddl.iter().any(|d| d.contains(&fts("books", "isbn"))), "{:?}", added.ddl);
        let num = p.add_field("books", field(json!({"name": "year", "type": "integer", "nullable": true}))).unwrap();
        assert!(!num.ddl.iter().any(|d| d.contains("gin")));
        absorb(&mut cat, &added);

        let p = Planner::new(&Postgres, &cat, false);
        let renamed = p.rename_field("books", "isbn", "code").unwrap();
        assert!(renamed.ddl.iter().any(|d| d.contains("ALTER INDEX IF EXISTS") && d.contains(&fts("books", "isbn")) && d.contains(&fts("books", "code"))), "{:?}", renamed.ddl);

        // Changing the language rebuilds; turning search off drops.
        let mut meta = cat["books"].meta.clone();
        meta.search = Some(crate::search::SearchMeta { language: crate::search::Language::Simple });
        let lang = p.update_collection("books", CollectionPatch { meta: Some(meta.clone()), ..Default::default() }).unwrap();
        assert_eq!(lang.ddl.iter().filter(|d| d.starts_with("DROP INDEX")).count(), 3);
        assert!(lang.ddl.iter().any(|d| d.contains("to_tsvector('simple'::regconfig, public.majan_normalize(\"title\"))")), "{:?}", lang.ddl);
        let same = p.update_collection("books", CollectionPatch { meta: Some(cat["books"].meta.clone()), ..Default::default() }).unwrap();
        assert!(same.ddl.is_empty(), "no change, no DDL");
        meta.search = None;
        let off = p.update_collection("books", CollectionPatch { meta: Some(meta), ..Default::default() }).unwrap();
        assert!(off.ddl.iter().all(|d| d.starts_with("DROP INDEX")) && off.ddl.len() == 3);

        // Without search nothing is indexed.
        let plain = p.create_collection(coll(json!({"name": "notes", "fields": [{"name": "body", "type": "text"}]}))).unwrap();
        assert!(!plain.ddl.iter().any(|d| d.contains("gin")));
    }

    fn adopted_catalog() -> Catalog {
        let posts: Collection = serde_json::from_value(json!({
            "name": "posts",
            "fields": [{"name": "title", "type": "string", "nullable": true}],
            "source": {"schema": "public", "table": "posts", "created_at": true}
        }))
        .unwrap();
        let mut cat = Catalog::new();
        cat.insert("posts".into(), posts);
        cat
    }

    #[test]
    fn adopted_tables_are_never_changed() {
        let cat = adopted_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let col = field(json!({"name": "body", "type": "text", "nullable": true}));
        assert!(p.add_field("posts", col).is_err());
        assert!(p.rename_field("posts", "title", "name").is_err());
        let patch: FieldPatch = serde_json::from_value(json!({"unique": true})).unwrap();
        assert!(p.update_field("posts", "title", patch).is_err());
        let patch: FieldPatch =
            serde_json::from_value(json!({"meta": {"labels": {"ar": "العنوان"}}})).unwrap();
        assert!(
            p.update_field("posts", "title", patch)
                .unwrap()
                .ddl
                .is_empty()
        );
        // Deleting only unregisters.
        let plan = p.delete_field("posts", "title").unwrap();
        assert!(plan.ddl.is_empty());
        let plan = p.delete_collection("posts").unwrap();
        assert!(plan.ddl.is_empty() && plan.delete == ["posts"]);
        let mut c = cat["posts"].clone();
        c.name = Ident::parse("copy").unwrap();
        assert!(p.create_collection(c).is_err());
        assert!(p.build_all().unwrap().is_empty());
    }

    #[test]
    fn relations_to_adopted_tables_use_the_qualified_name() {
        let cat = adopted_catalog();
        let p = Planner::new(&Postgres, &cat, false);
        let c: Collection = serde_json::from_value(json!({
            "name": "reviews",
            "fields": [
                {"name": "post", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "posts"}},
                {"name": "related", "type": "alias", "relation": {"kind": "m2m", "collection": "posts"}}
            ]
        }))
        .unwrap();
        let plan = p.create_collection(c).unwrap();
        let all = plan.ddl.join("\n");
        assert!(
            all.contains("REFERENCES \"public\".\"posts\"(\"id\")"),
            "{all}"
        );
        assert!(!all.contains("REFERENCES \"posts\""), "{all}");
        guard(&Postgres, &cat, &plan).unwrap();
        // Every upserted copy of posts (reverse aliases) keeps its source.
        assert!(
            plan.upsert
                .iter()
                .filter(|c| c.name.as_str() == "posts")
                .all(Collection::is_adopted)
        );
    }

    #[test]
    fn guard_refuses_ddl_on_adopted_tables_and_source_changes() {
        let cat = adopted_catalog();
        for stmt in [
            "DROP TABLE \"posts\"",
            "ALTER TABLE \"public\".\"posts\" ADD COLUMN \"x\" text",
            "CREATE INDEX \"i\" ON \"posts\" (\"title\")",
            "CREATE TABLE \"j\" (\"a\" bigint REFERENCES \"posts\"(\"id\"))",
        ] {
            let plan = SchemaPlan {
                ddl: vec![stmt.into()],
                ..Default::default()
            };
            assert!(guard(&Postgres, &cat, &plan).is_err(), "{stmt}");
        }
        let mut c = cat["posts"].clone();
        c.source = None;
        let plan = SchemaPlan {
            upsert: vec![c.clone()],
            ..Default::default()
        };
        assert!(guard(&Postgres, &cat, &plan).is_err());
        let mut other = c;
        other.name = Ident::parse("other").unwrap();
        other.source = cat["posts"].source.clone();
        let plan = SchemaPlan {
            upsert: vec![other.clone()],
            ..Default::default()
        };
        assert!(guard(&Postgres, &cat, &plan).is_err());
        let plan = SchemaPlan {
            upsert: vec![other],
            adopt: true,
            ..Default::default()
        };
        guard(&Postgres, &cat, &plan).unwrap();
    }
}

#[cfg(test)]
mod kinds_tests {
    use super::*;
    use crate::dialect::Postgres;
    use serde_json::json;

    fn catalog_with(c: Collection) -> Catalog {
        let mut cat = Catalog::new();
        cat.insert(c.name.to_string(), c);
        cat
    }

    #[test]
    fn single_item_collections_get_a_unique_index() {
        let c: Collection = serde_json::from_value(json!({
            "name": "home", "meta": {"singleton": true}, "fields": [{"name": "title", "type": "string"}]
        }))
        .unwrap();
        let empty = Catalog::new();
        let plain = Planner::new(&Postgres, &empty, false)
            .create_collection(c.clone())
            .unwrap();
        let ix = object_name("single", &["home"]);
        assert!(
            plain.ddl.iter().any(|d| d.contains(&ix)
                && d.contains("UNIQUE")
                && d.contains("(\"id\" IS NOT NULL)")),
            "{:?}",
            plain.ddl
        );
        let shared = Planner::new(&Postgres, &empty, true)
            .create_collection(c.clone())
            .unwrap();
        assert!(
            shared
                .ddl
                .iter()
                .any(|d| d.contains(&ix) && d.contains("(\"tenant_id\")")),
            "{:?}",
            shared.ddl
        );

        let cat = catalog_with(c.clone());
        let p = Planner::new(&Postgres, &cat, false);
        let mut meta = c.meta.clone();
        meta.singleton = false;
        let off = p
            .update_collection(
                "home",
                CollectionPatch {
                    labels: None,
                    icon: None,
                    meta: Some(meta.clone()),
                },
            )
            .unwrap();
        assert!(
            off.ddl
                .iter()
                .any(|d| d.starts_with("DROP INDEX IF EXISTS") && d.contains(&ix)),
            "{:?}",
            off.ddl
        );
        meta.singleton = true;
        let same = p
            .update_collection(
                "home",
                CollectionPatch {
                    labels: None,
                    icon: None,
                    meta: Some(meta),
                },
            )
            .unwrap();
        assert!(same.ddl.is_empty(), "{:?}", same.ddl);
        assert!(p.build_all().unwrap().iter().any(|d| d.contains(&ix)));
    }
}
