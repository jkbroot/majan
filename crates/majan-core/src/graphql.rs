//! GraphQL over the data model: which types and root fields a caller gets, and
//! how a selection set becomes a read query.
//!
//! The schema is built per caller from what their policies allow, so
//! introspection never shows a collection or field they cannot read. Every
//! root field is answered by one ordinary read (`ReadQuery.fields` with dotted
//! paths), so relation depth, field permissions, row filters and tenant scope
//! are enforced by the same compiler as the REST API. Nested relation fields
//! take no arguments; filters, sorting and paging live on root fields only.
//!
//! This module is pure: the server turns a [`Plan`] into an executable schema.

use std::collections::{BTreeMap, BTreeSet};

use crate::ddl::Catalog;
use crate::error::{CoreError, CoreResult};
use crate::schema::{Collection, FieldType, Relation, SYSTEM_COLUMNS};

/// Root data fields (list, by id, mutations) allowed in one operation; aliases count.
pub const MAX_ROOT_FIELDS: usize = 10;
/// Largest query text accepted.
pub const MAX_QUERY_BYTES: usize = 32 * 1024;
/// Selection depth, high enough for the standard introspection query.
pub const MAX_DEPTH: usize = 16;
/// Validation complexity (one per selected field).
pub const MAX_COMPLEXITY: usize = 2_000;
/// Same cap as the REST `filter` query parameter.
pub const MAX_FILTER_BYTES: usize = 8 * 1024;

/// Scalars added to the built-in ones. Values pass through as the database returns them.
pub const CUSTOM_SCALARS: &[&str] = &["BigInt", "Decimal", "Date", "DateTime", "JSON"];

/// What a caller may do with one collection, as their policies resolve.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grant {
    /// `None`: no read access. `Some(None)`: every field. `Some(Some(list))`: those fields.
    pub read: Option<Option<Vec<String>>>,
    pub create: bool,
    pub update: bool,
    pub delete: bool,
}

impl Grant {
    fn reads(&self, field: &str) -> bool {
        match &self.read {
            None => false,
            Some(None) => true,
            Some(Some(list)) => list.iter().any(|f| f == field),
        }
    }
}

/// The GraphQL type of an object field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Scalar(&'static str),
    /// A many-to-one: one object of this type (nullable).
    One(String),
    /// A to-many: a list of objects of this type.
    Many(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDef {
    pub name: String,
    pub shape: Shape,
}

/// One object type per readable collection, named after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDef {
    pub name: String,
    pub fields: Vec<FieldDef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootKind {
    List,
    ById,
    Create,
    Update,
    Delete,
}

/// A root field and the collection it serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootField {
    pub name: String,
    pub collection: String,
    pub kind: RootKind,
    /// Mutations return the object when the caller can read the collection, else its id.
    pub returns_object: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub types: Vec<TypeDef>,
    pub queries: Vec<RootField>,
    pub mutations: Vec<RootField>,
}

/// GraphQL reserves names starting with `__`.
fn usable(name: &str) -> bool {
    !name.starts_with("__")
}

fn scalar(kind: FieldType) -> &'static str {
    match kind {
        FieldType::String | FieldType::Text | FieldType::Encrypted | FieldType::Uuid => "String",
        FieldType::Integer => "Int",
        FieldType::BigInteger => "BigInt",
        FieldType::Decimal => "Decimal",
        FieldType::Boolean => "Boolean",
        FieldType::Date => "Date",
        FieldType::DateTime => "DateTime",
        FieldType::Json | FieldType::Alias => "JSON",
    }
}

fn type_of(c: &Collection, grant: &Grant, grants: &BTreeMap<String, Grant>) -> TypeDef {
    let readable = |name: &str| grants.get(name).is_some_and(|g| g.read.is_some());
    let mut fields: Vec<FieldDef> = SYSTEM_COLUMNS
        .iter()
        .filter(|(n, _)| grant.reads(n))
        .map(|(n, k)| FieldDef { name: (*n).to_owned(), shape: Shape::Scalar(scalar(*k)) })
        .collect();
    for f in &c.fields {
        let name = f.name.as_str();
        if !usable(name) || !grant.reads(name) {
            continue;
        }
        let shape = match &f.relation {
            // Text for one locale, or an object of every translation without one.
            None if f.translations.is_some() => Shape::Scalar("JSON"),
            None => Shape::Scalar(scalar(f.kind)),
            Some(r) => {
                let related = r.related().as_str();
                match r {
                    Relation::M2o { .. } if readable(related) => Shape::One(related.to_owned()),
                    // The related rows are hidden: the column still reads as an id.
                    Relation::M2o { .. } => Shape::Scalar("BigInt"),
                    _ if readable(related) => Shape::Many(related.to_owned()),
                    _ => continue,
                }
            }
        };
        fields.push(FieldDef { name: name.to_owned(), shape });
    }
    TypeDef { name: c.name.to_string(), fields }
}

/// The schema a caller with these grants gets. Collections they cannot read
/// have no type and no query; mutations follow their write grants.
pub fn plan(catalog: &Catalog, grants: &BTreeMap<String, Grant>) -> Plan {
    let mut out = Plan::default();
    let names: BTreeSet<&str> = catalog.keys().map(String::as_str).collect();
    for (name, c) in catalog {
        let Some(grant) = grants.get(name) else { continue };
        if !usable(name) {
            continue;
        }
        let readable = grant.read.is_some();
        if readable {
            let ty = type_of(c, grant, grants);
            // A type with no readable field cannot be expressed in GraphQL.
            if ty.fields.is_empty() {
                continue;
            }
            out.types.push(ty);
            out.queries.push(RootField {
                name: name.clone(),
                collection: name.clone(),
                kind: RootKind::List,
                returns_object: true,
            });
            let by_id = format!("{name}_by_id");
            // A real collection with that name keeps it.
            if !names.contains(by_id.as_str()) {
                out.queries.push(RootField {
                    name: by_id,
                    collection: name.clone(),
                    kind: RootKind::ById,
                    returns_object: true,
                });
            }
        }
        // System tables are written by their own endpoints only.
        if crate::schema::is_system_collection(name) {
            continue;
        }
        let ops = [
            (grant.create, "create", RootKind::Create),
            (grant.update, "update", RootKind::Update),
            (grant.delete, "delete", RootKind::Delete),
        ];
        for (allowed, verb, kind) in ops {
            if allowed {
                out.mutations.push(RootField {
                    name: format!("{verb}_{name}_item"),
                    collection: name.clone(),
                    kind,
                    returns_object: readable && kind != RootKind::Delete,
                });
            }
        }
    }
    // Types that are only referenced must exist: drop relation fields whose
    // related type was skipped (no readable field).
    let defined: BTreeSet<String> = out.types.iter().map(|t| t.name.clone()).collect();
    for t in &mut out.types {
        t.fields.retain(|f| match &f.shape {
            Shape::One(r) | Shape::Many(r) => defined.contains(r),
            Shape::Scalar(_) => true,
        });
    }
    out
}

/// A field picked in a GraphQL selection set, with its own selections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub name: String,
    pub children: Vec<Selection>,
}

impl Selection {
    pub fn leaf(name: &str) -> Self {
        Self { name: name.to_owned(), children: Vec::new() }
    }

    pub fn node(name: &str, children: Vec<Selection>) -> Self {
        Self { name: name.to_owned(), children }
    }
}

/// Turns a selection set on `collection` into `ReadQuery.fields` paths
/// (`writer { name }` becomes `writer.name`). Unknown names are passed on, so
/// the compiler refuses them with its usual error.
pub fn field_paths(catalog: &Catalog, collection: &str, selection: &[Selection]) -> CoreResult<Vec<String>> {
    let c = catalog
        .get(collection)
        .ok_or_else(|| CoreError::UnknownCollection(collection.to_owned()))?;
    let mut out: Vec<String> = Vec::new();
    let mut push = |p: String| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    for s in selection.iter().filter(|s| s.name != "__typename") {
        match c.relation(&s.name) {
            Some(r) if !s.children.is_empty() => {
                for p in field_paths(catalog, r.related().as_str(), &s.children)? {
                    push(format!("{}.{p}", s.name));
                }
            }
            _ => push(s.name.clone()),
        }
    }
    if out.is_empty() {
        out.push("id".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Catalog {
        let make = |v: serde_json::Value| -> (String, Collection) {
            let c: Collection = serde_json::from_value(v).unwrap();
            (c.name.to_string(), c)
        };
        [
            make(json!({"name": "authors", "fields": [
                {"name": "name", "type": "string"},
                {"name": "secret", "type": "string"},
                {"name": "books", "type": "alias", "relation": {"kind": "o2m", "collection": "books", "field": "writer"}}
            ]})),
            make(json!({"name": "books", "fields": [
                {"name": "title", "type": "string"},
                {"name": "blurb", "type": "text", "translations": {"required": ["ar"]}},
                {"name": "pages", "type": "integer"},
                {"name": "price", "type": "decimal"},
                {"name": "extra", "type": "json"},
                {"name": "writer", "type": "big_integer", "relation": {"kind": "m2o", "collection": "authors"}},
                {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}}
            ]})),
            make(json!({"name": "tags", "fields": [{"name": "label", "type": "string"}]})),
            make(json!({"name": "tags_by_id", "fields": [{"name": "x", "type": "string"}]})),
        ]
        .into_iter()
        .collect()
    }

    fn all() -> Grant {
        Grant { read: Some(None), create: true, update: true, delete: true }
    }

    fn type_named<'a>(p: &'a Plan, n: &str) -> &'a TypeDef {
        p.types.iter().find(|t| t.name == n).unwrap()
    }

    fn shape(t: &TypeDef, f: &str) -> Option<Shape> {
        t.fields.iter().find(|x| x.name == f).map(|x| x.shape.clone())
    }

    #[test]
    fn full_access_maps_every_collection() {
        let grants = catalog().keys().map(|k| (k.clone(), all())).collect();
        let p = plan(&catalog(), &grants);
        let books = type_named(&p, "books");
        assert_eq!(shape(books, "id"), Some(Shape::Scalar("BigInt")));
        assert_eq!(shape(books, "pages"), Some(Shape::Scalar("Int")));
        assert_eq!(shape(books, "blurb"), Some(Shape::Scalar("JSON")), "translatable");
        assert_eq!(shape(books, "price"), Some(Shape::Scalar("Decimal")));
        assert_eq!(shape(books, "extra"), Some(Shape::Scalar("JSON")));
        assert_eq!(shape(books, "created_at"), Some(Shape::Scalar("DateTime")));
        assert_eq!(shape(books, "writer"), Some(Shape::One("authors".into())));
        assert_eq!(shape(books, "tags"), Some(Shape::Many("tags".into())));
        let q: Vec<&str> = p.queries.iter().map(|q| q.name.as_str()).collect();
        assert!(q.contains(&"books") && q.contains(&"books_by_id"));
        // A real collection named `tags_by_id` keeps its name.
        assert_eq!(p.queries.iter().filter(|q| q.name == "tags_by_id").count(), 1);
        assert!(p.queries.iter().any(|q| q.name == "tags_by_id" && q.kind == RootKind::List));
        let m: Vec<&str> = p.mutations.iter().map(|q| q.name.as_str()).collect();
        assert!(m.contains(&"create_books_item") && m.contains(&"update_books_item") && m.contains(&"delete_books_item"));
    }

    #[test]
    fn grants_shape_the_schema() {
        let mut grants: BTreeMap<String, Grant> = BTreeMap::new();
        grants.insert(
            "books".into(),
            Grant { read: Some(Some(vec!["id".into(), "title".into(), "writer".into(), "tags".into()])), create: true, ..Default::default() },
        );
        grants.insert("authors".into(), Grant { update: true, ..Default::default() });
        let p = plan(&catalog(), &grants);
        // Unreadable collections have no type and no query.
        assert_eq!(p.types.len(), 1);
        assert!(!p.queries.iter().any(|q| q.collection == "authors" || q.collection == "tags"));
        let books = type_named(&p, "books");
        assert_eq!(shape(books, "pages"), None, "field not granted");
        assert_eq!(shape(books, "writer"), Some(Shape::Scalar("BigInt")), "hidden m2o reads as an id");
        assert_eq!(shape(books, "tags"), None, "hidden to-many is dropped");
        // Writes follow their own grants; without read, the id is returned.
        let create = p.mutations.iter().find(|m| m.name == "create_books_item").unwrap();
        assert!(create.returns_object);
        let update = p.mutations.iter().find(|m| m.name == "update_authors_item").unwrap();
        assert!(!update.returns_object);
        assert!(!p.mutations.iter().any(|m| m.name == "delete_books_item"));
    }

    #[test]
    fn system_collections_are_read_only_and_reserved_names_skipped() {
        let mut cat = catalog();
        cat.insert(crate::schema::FILES.into(), crate::schema::files_collection());
        let grants = cat.keys().map(|k| (k.clone(), all())).collect();
        let p = plan(&cat, &grants);
        assert!(p.queries.iter().any(|q| q.collection == crate::schema::FILES));
        assert!(!p.mutations.iter().any(|m| m.collection == crate::schema::FILES));
        assert!(!usable("__schema") && usable("_private"));
    }

    #[test]
    fn selections_become_dotted_paths() {
        let sel = vec![
            Selection::leaf("title"),
            Selection::leaf("__typename"),
            Selection::node("writer", vec![Selection::leaf("name"), Selection::node("books", vec![Selection::leaf("title")])]),
            Selection::node("tags", vec![Selection::leaf("__typename")]),
            Selection::leaf("title"),
        ];
        assert_eq!(
            field_paths(&catalog(), "books", &sel).unwrap(),
            vec!["title", "writer.name", "writer.books.title", "tags.id"]
        );
        assert_eq!(field_paths(&catalog(), "books", &[Selection::leaf("__typename")]).unwrap(), vec!["id"]);
        // A bare m2o (id only) and unknown names are left to the compiler.
        assert_eq!(field_paths(&catalog(), "books", &[Selection::leaf("writer"), Selection::leaf("nope")]).unwrap(), vec!["writer", "nope"]);
        assert!(field_paths(&catalog(), "missing", &[]).is_err());
    }
}
