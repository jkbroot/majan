//! OpenAPI 3.1 description of the application API, generated from the data
//! model. It always matches the live schema: add a field and the spec, the
//! generated SDKs and Postman collections follow.

use serde_json::{Map, Value, json};

use crate::ddl::Catalog;
use crate::schema::{Collection, Field, FieldType, Relation, is_system_collection};

fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

fn scalar(kind: FieldType) -> Value {
    match kind {
        FieldType::String | FieldType::Text | FieldType::Encrypted => json!({"type": "string"}),
        FieldType::Integer => json!({"type": "integer", "format": "int32"}),
        FieldType::BigInteger => json!({"type": "integer", "format": "int64"}),
        FieldType::Decimal => json!({"type": "number"}),
        FieldType::Boolean => json!({"type": "boolean"}),
        FieldType::Date => json!({"type": "string", "format": "date"}),
        FieldType::DateTime => json!({"type": "string", "format": "date-time"}),
        FieldType::Json => json!({}),
        FieldType::Uuid => json!({"type": "string", "format": "uuid"}),
        FieldType::Alias => json!({}),
    }
}

fn reference(collection: &str) -> Value {
    json!({"$ref": format!("#/components/schemas/{}", pascal(collection))})
}

/// Schema of a field as returned by reads.
fn read_schema(f: &Field) -> Value {
    let mut s = match &f.relation {
        Some(Relation::M2o { collection, .. }) => {
            json!({"oneOf": [{"type": "integer", "format": "int64"}, reference(collection.as_str())],
                   "description": format!("Id, or the related item when requested as `{}.*`", f.name)})
        }
        Some(Relation::O2m { collection, .. } | Relation::M2m { collection, .. }) => json!({
            "type": "array",
            "items": {"oneOf": [{"type": "integer", "format": "int64"}, reference(collection.as_str())]},
            "description": format!("Only present when requested, e.g. `fields={}.*`", f.name)
        }),
        None if f.translations.is_some() => json!({
            "oneOf": [{"type": "string"}, {"type": "object", "additionalProperties": {"type": "string"}}],
            "description": "Translated text: a string with `?locale=`, otherwise an object per locale"
        }),
        None => scalar(f.kind),
    };
    if let (Some(obj), Some(rules)) = (s.as_object_mut(), Some(&f.rules)) {
        // A JSON field with choices is a list of them (checkboxes, tags).
        let list = f.kind == FieldType::Json && f.relation.is_none();
        if !rules.choices.is_empty() {
            if list {
                obj.insert("type".into(), json!("array"));
                obj.insert("items".into(), json!({"enum": rules.choices}));
            } else {
                obj.insert("enum".into(), Value::Array(rules.choices.clone()));
            }
        }
        if let Some(p) = &rules.pattern {
            obj.insert("pattern".into(), Value::String(format!("^(?:{p})$")));
        }
        let text = f.kind.is_textual() && f.translations.is_none();
        let (lo, hi) = if list {
            ("minItems", "maxItems")
        } else if text {
            ("minLength", "maxLength")
        } else {
            ("minimum", "maximum")
        };
        if let Some(min) = rules.min {
            obj.insert(lo.into(), json!(min));
        }
        if let Some(max) = rules.max {
            obj.insert(hi.into(), json!(max));
        }
        if let Some(label) = f
            .meta
            .labels
            .get("en")
            .or_else(|| f.meta.labels.values().next())
        {
            obj.entry("title").or_insert(Value::String(label.clone()));
        }
    }
    if f.nullable && f.relation.as_ref().is_none_or(|r| !r.is_alias()) {
        s = json!({"anyOf": [s, {"type": "null"}]});
    }
    s
}

/// Schema of a field in create/update payloads.
fn write_schema(f: &Field) -> Option<Value> {
    match &f.relation {
        Some(Relation::O2m { .. }) => None,
        Some(Relation::M2m { .. }) => {
            Some(json!({"type": "array", "items": {"type": "integer", "format": "int64"}}))
        }
        Some(Relation::M2o { .. }) => Some(json!({"type": ["integer", "null"], "format": "int64"})),
        None if f.meta.readonly => None,
        None => Some(read_schema(f)),
    }
}

fn collection_schemas(c: &Collection, schemas: &mut Map<String, Value>) {
    let mut props = Map::new();
    props.insert(
        "id".into(),
        json!({"type": "integer", "format": "int64", "readOnly": true}),
    );
    for f in &c.fields {
        props.insert(f.name.to_string(), read_schema(f));
    }
    props.insert(
        "created_at".into(),
        json!({"type": "string", "format": "date-time", "readOnly": true}),
    );
    props.insert(
        "updated_at".into(),
        json!({"type": "string", "format": "date-time", "readOnly": true}),
    );
    let title = c
        .labels
        .get("en")
        .cloned()
        .unwrap_or_else(|| c.name.to_string());
    schemas.insert(
        pascal(c.name.as_str()),
        json!({"type": "object", "title": title, "properties": props}),
    );

    let mut input = Map::new();
    let mut required = Vec::new();
    for f in &c.fields {
        if let Some(s) = write_schema(f) {
            input.insert(f.name.to_string(), s);
            if !f.nullable && f.default.is_none() && !f.is_alias() && f.translations.is_none() {
                required.push(Value::String(f.name.to_string()));
            }
        }
    }
    schemas.insert(
        format!("{}Input", pascal(c.name.as_str())),
        json!({"type": "object", "properties": input, "required": required, "additionalProperties": false}),
    );
}

fn list_params() -> Value {
    json!([
        {"name": "fields", "in": "query", "schema": {"type": "string"}, "example": "id,title,author.name",
         "description": "Comma-separated fields; use `relation.field` or `relation.*` for related items"},
        {"name": "filter", "in": "query", "schema": {"type": "string"}, "example": "{\"status\":{\"_eq\":\"published\"}}",
         "description": "JSON filter: _eq _neq _lt _lte _gt _gte _in _nin _null _nnull _contains _starts_with, _within_radius {lat,lng,km} and _within_box {south,west,north,east} on geo points, _and/_or, relations, _some/_none"},
        {"name": "sort", "in": "query", "schema": {"type": "string"}, "example": "-created_at"},
        {"name": "limit", "in": "query", "schema": {"type": "integer", "maximum": 500, "default": 25}},
        {"name": "offset", "in": "query", "schema": {"type": "integer", "default": 0}},
        {"name": "search", "in": "query", "schema": {"type": "string"}},
        {"name": "locale", "in": "query", "schema": {"type": "string"}, "description": "Resolve translated fields, or `*` for every locale"}
    ])
}

fn keys_schema() -> Value {
    json!({"type": "array", "items": {"type": "integer", "format": "int64"}, "minItems": 1, "maxItems": 100, "uniqueItems": true})
}

fn collection_paths(c: &Collection, paths: &mut Map<String, Value>) {
    let name = c.name.as_str();
    let tag = c
        .labels
        .get("en")
        .cloned()
        .unwrap_or_else(|| name.to_owned());
    let item = reference(name);
    let input = json!({"$ref": format!("#/components/schemas/{}Input", pascal(name))});
    let one = json!({"type": "object", "properties": {"data": item}});
    let errors = json!({
        "401": {"$ref": "#/components/responses/Unauthorized"},
        "403": {"$ref": "#/components/responses/Forbidden"},
        "422": {"$ref": "#/components/responses/Invalid"}
    });
    let with_errors = |mut ok: Value| {
        if let (Some(o), Some(e)) = (ok.as_object_mut(), errors.as_object()) {
            o.extend(e.clone());
        }
        ok
    };
    paths.insert(
        format!("/items/{name}"),
        json!({
            "get": {"tags": [tag], "operationId": format!("list{}", pascal(name)), "parameters": list_params(),
                    "responses": with_errors(json!({"200": {"description": "Items", "content": {"application/json": {"schema": {
                        "type": "object", "properties": {"data": {"type": "array", "items": item},
                        "meta": {"type": "object", "properties": {"total": {"type": "integer"}}}}}}}}}))},
            "post": {"tags": [tag], "operationId": format!("create{}", pascal(name)),
                     "description": "One item, or an array of up to 100 items created in one transaction (all or none).",
                     "requestBody": {"required": true, "content": {"application/json": {"schema": {"oneOf": [
                         input, {"type": "array", "items": input, "minItems": 1, "maxItems": 100}]}}}},
                     "responses": with_errors(json!({"201": {"description": "Created", "content": {"application/json": {"schema": {"oneOf": [
                         one, {"type": "object", "properties": {"data": {"type": "array", "items": item}}}]}}}}}))},
            "patch": {"tags": [tag], "operationId": format!("updateMany{}", pascal(name)),
                      "description": "The same change on every listed item, all or nothing.",
                      "requestBody": {"required": true, "content": {"application/json": {"schema": {"type": "object", "required": ["keys", "data"],
                          "properties": {"keys": keys_schema(), "data": input}}}}},
                      "responses": with_errors(json!({"200": {"description": "Updated", "content": {"application/json": {"schema": {
                          "type": "object", "properties": {"data": {"type": "array", "items": item}}}}}}, "404": {"description": "An item was not found; nothing changed"}}))},
            "delete": {"tags": [tag], "operationId": format!("deleteMany{}", pascal(name)),
                       "description": "Deletes every listed item, all or nothing.",
                       "requestBody": {"required": true, "content": {"application/json": {"schema": {"type": "object", "required": ["keys"],
                           "properties": {"keys": keys_schema()}}}}},
                       "responses": with_errors(json!({"204": {"description": "Deleted"}, "404": {"description": "An item was not found; nothing changed"}}))}
        }),
    );
    paths.insert(
        format!("/items/{name}/aggregate"),
        json!({
            "get": {"tags": [tag], "operationId": format!("aggregate{}", pascal(name)),
                    "parameters": [
                        {"name": "aggregate", "in": "query", "schema": {"type": "string", "enum": ["count", "sum", "avg", "min", "max"], "default": "count"}},
                        {"name": "field", "in": "query", "schema": {"type": "string"}, "description": "Required for everything but count"},
                        {"name": "group_by", "in": "query", "schema": {"type": "string"}},
                        {"name": "time_bucket", "in": "query", "schema": {"type": "string", "enum": ["hour", "day", "week", "month", "year"]}},
                        {"name": "filter", "in": "query", "schema": {"type": "string"}},
                        {"name": "limit", "in": "query", "schema": {"type": "integer", "maximum": 500, "default": 50}}
                    ],
                    "responses": with_errors(json!({"200": {"description": "One row, or one per group", "content": {"application/json": {"schema": {
                        "type": "object", "properties": {"data": {"type": "array", "items": {"type": "object",
                        "properties": {"label": {}, "value": {}}}}}}}}}}))}
        }),
    );
    paths.insert(
        format!("/items/{name}/{{id}}"),
        json!({
            "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "integer", "format": "int64"}}],
            "get": {"tags": [tag], "operationId": format!("get{}", pascal(name)),
                    "parameters": [{"name": "fields", "in": "query", "schema": {"type": "string"}}, {"name": "locale", "in": "query", "schema": {"type": "string"}}],
                    "responses": with_errors(json!({"200": {"description": "Item", "content": {"application/json": {"schema": one}}},
                                                     "404": {"description": "Not found"}}))},
            "patch": {"tags": [tag], "operationId": format!("update{}", pascal(name)),
                      "requestBody": {"required": true, "content": {"application/json": {"schema": input}}},
                      "responses": with_errors(json!({"200": {"description": "Updated", "content": {"application/json": {"schema": one}}}}))},
            "delete": {"tags": [tag], "operationId": format!("delete{}", pascal(name)),
                       "responses": with_errors(json!({"204": {"description": "Deleted"}}))}
        }),
    );
}

/// Builds the spec for the application API (`/api/v1`).
pub fn build(catalog: &Catalog, title: &str, version: &str) -> Value {
    let mut schemas = Map::new();
    let mut paths = Map::new();
    paths.insert(
        "/auth/login".into(),
        json!({"post": {"tags": ["Auth"], "operationId": "login", "security": [],
            "requestBody": {"required": true, "content": {"application/json": {"schema": {"type": "object", "required": ["email", "password"],
                "properties": {"email": {"type": "string", "format": "email"}, "password": {"type": "string"}}}}}},
            "responses": {"200": {"description": "Token", "content": {"application/json": {"schema": {"type": "object",
                "properties": {"token": {"type": "string"}, "expires_in": {"type": "integer"}}}}}},
                "401": {"$ref": "#/components/responses/Unauthorized"}}}}),
    );
    for c in catalog.values() {
        // Files are listed as a schema (relations point to it) but not as CRUD paths.
        collection_schemas(c, &mut schemas);
        if !is_system_collection(c.name.as_str()) {
            collection_paths(c, &mut paths);
        }
    }
    let error = json!({"type": "object", "properties": {"message": {"type": "string"}}});
    json!({
        "openapi": "3.1.0",
        "info": {"title": title, "version": version},
        "servers": [{"url": "/api/v1"}],
        "security": [{"bearer": []}],
        "paths": paths,
        "components": {
            "securitySchemes": {"bearer": {"type": "http", "scheme": "bearer"}},
            "schemas": schemas,
            "responses": {
                "Unauthorized": {"description": "Missing or invalid token", "content": {"application/json": {"schema": error}}},
                "Forbidden": {"description": "Not allowed by your policies", "content": {"application/json": {"schema": error}}},
                "Invalid": {"description": "Validation failed", "content": {"application/json": {"schema": error}}}
            }
        }
    })
}

/// Adds custom endpoints (served under `/x`) to a spec built by [`build`].
pub fn add_endpoints(spec: &mut Value, endpoints: &[crate::endpoint::Endpoint]) {
    use crate::endpoint::{EndpointAuth, InputType, Method};
    for e in endpoints {
        let method = match e.method {
            Method::Get => "get",
            Method::Post => "post",
            Method::Put => "put",
            Method::Patch => "patch",
            Method::Delete => "delete",
        };
        let in_path: Vec<String> = e
            .path
            .split('/')
            .filter_map(|s| {
                s.strip_prefix('{')
                    .and_then(|s| s.strip_suffix('}'))
                    .map(str::to_owned)
            })
            .collect();
        let schema_of = |k: InputType| match k {
            InputType::String => json!({"type": "string"}),
            InputType::Integer => json!({"type": "integer"}),
            InputType::Number => json!({"type": "number"}),
            InputType::Boolean => json!({"type": "boolean"}),
            InputType::Phone => {
                json!({"type": "string", "description": "Phone number, normalized to E.164"})
            }
            InputType::Email => json!({"type": "string", "format": "email"}),
            InputType::Object => json!({"type": "object"}),
            InputType::Array => json!({"type": "array", "items": {}}),
        };
        let mut params = Vec::new();
        let mut body_props = Map::new();
        let mut required = Vec::new();
        for (name, f) in &e.input {
            let mut s = schema_of(f.kind);
            if let Some(o) = s.as_object_mut() {
                if !f.one_of.is_empty() {
                    o.insert("enum".into(), Value::Array(f.one_of.clone()));
                }
                if let Some(d) = &f.default {
                    o.insert("default".into(), d.clone());
                }
            }
            let is_path = in_path.contains(name);
            if is_path || e.method == Method::Get {
                params.push(json!({"name": name, "in": if is_path { "path" } else { "query" }, "required": is_path || f.required, "schema": s}));
            } else {
                body_props.insert(name.clone(), s);
                if f.required {
                    required.push(Value::String(name.clone()));
                }
            }
        }
        let security = match &e.auth {
            EndpointAuth::Public => json!([]),
            EndpointAuth::ApiKey => json!([{"apiKey": []}]),
            _ => json!([{"bearer": []}]),
        };
        let mut op = json!({
            "tags": ["Custom endpoints"],
            "operationId": format!("x_{}", e.id),
            "summary": e.description.get("en").or_else(|| e.description.values().next()).cloned().unwrap_or_else(|| e.id.clone()),
            "parameters": params,
            "security": security,
            "responses": {"200": {"description": "OK"}, "401": {"description": "Unauthorized"}, "422": {"description": "Invalid input"}, "429": {"description": "Rate limited"}}
        });
        if !body_props.is_empty() {
            op["requestBody"] = json!({"content": {"application/json": {"schema": {"type": "object", "properties": body_props, "required": required}}}});
        }
        let path = format!("/x{}", e.path);
        spec["paths"][path.as_str()][method] = op;
    }
    spec["components"]["securitySchemes"]["apiKey"] =
        json!({"type": "apiKey", "in": "header", "name": "X-Api-Key"});
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{files_collection, sample_catalog};

    #[test]
    fn documents_every_collection_with_typed_schemas() {
        let mut cat = sample_catalog();
        cat.insert("majan_files".into(), files_collection());
        let spec = build(&cat, "Shop", "1.0.0");
        assert_eq!(spec["openapi"], "3.1.0");
        assert!(spec["paths"]["/items/posts"]["get"].is_object());
        assert!(spec["paths"]["/items/posts/{id}"]["patch"].is_object());
        assert!(spec["paths"]["/items/posts"]["delete"].is_object());
        assert!(spec["paths"]["/items/posts/aggregate"]["get"].is_object());
        assert!(
            spec["paths"].get("/items/majan_files").is_none(),
            "system tables are not exposed as CRUD"
        );

        let post = &spec["components"]["schemas"]["Posts"]["properties"];
        assert_eq!(post["status"]["enum"], json!(["draft", "published"]));
        assert_eq!(post["title"]["minLength"], json!(3.0));
        assert_eq!(post["tags"]["type"], "array");
        assert!(post["author"]["anyOf"].is_array(), "nullable m2o");

        let input = &spec["components"]["schemas"]["PostsInput"];
        assert_eq!(input["properties"]["tags"]["items"]["type"], "integer");
        assert!(
            input["properties"].get("comments").is_none(),
            "o2m is not writable"
        );
        assert_eq!(input["required"], json!(["title"]));
    }

    #[test]
    fn list_choices_are_documented_per_item() {
        let mut cat = sample_catalog();
        let c: Collection = serde_json::from_value(json!({"name": "notes", "fields": [
            {"name": "topics", "type": "json", "nullable": true,
             "rules": {"choices": ["news", "sport"], "max": 2}, "meta": {"interface": "checkboxes"}}
        ]}))
        .unwrap();
        cat.insert("notes".into(), c);
        let spec = build(&cat, "x", "1");
        let topics = &spec["components"]["schemas"]["Notes"]["properties"]["topics"];
        let topics = topics.get("anyOf").map_or(topics, |a| &a[0]);
        assert_eq!(topics["type"], "array", "{topics}");
        assert_eq!(topics["items"]["enum"], json!(["news", "sport"]));
        assert_eq!(topics["maxItems"], json!(2.0));
        assert!(topics.get("enum").is_none());
    }

    #[test]
    fn every_ref_resolves() {
        let spec = build(&sample_catalog(), "x", "1");
        let text = spec.to_string();
        for part in text.split("\"$ref\":\"#/components/").skip(1) {
            let path: Vec<&str> = part.split('"').next().unwrap().split('/').collect();
            assert!(
                spec["components"][path[0]].get(path[1]).is_some(),
                "dangling ref {path:?}"
            );
        }
    }

    #[test]
    fn documents_custom_endpoints() {
        let mut spec = build(&sample_catalog(), "x", "1");
        let e: crate::endpoint::Endpoint = serde_json::from_value(json!({
            "id": "order_summary", "method": "POST", "path": "/orders/{id}/summary", "auth": {"type": "api_key"},
            "input": {"id": {"type": "integer", "required": true}, "phone": {"type": "phone", "required": true}},
            "handler": {"type": "flow", "flow": "f"}
        }))
        .unwrap();
        add_endpoints(&mut spec, &[e]);
        let op = &spec["paths"]["/x/orders/{id}/summary"]["post"];
        assert_eq!(op["parameters"][0]["in"], "path");
        assert_eq!(
            op["requestBody"]["content"]["application/json"]["schema"]["required"],
            json!(["phone"])
        );
        assert_eq!(op["security"], json!([{"apiKey": []}]));
    }

    #[test]
    fn names_are_pascal_cased() {
        assert_eq!(pascal("blog_posts"), "BlogPosts");
    }
}
