//! Use-case: GraphQL over the data model.
//!
//! The schema is built for each request from the caller's grants
//! (`majan_core::graphql::plan`), so introspection shows only what they can
//! read. Each root field is one `DataService` call: the selection set becomes
//! `ReadQuery.fields`, and nested fields read from the returned JSON. Policies,
//! row filters, relation depth, tenant scope, flows, audit and realtime all
//! apply exactly as in the REST API. Execution stays in the request task, so
//! the tenant scope (a task-local) is visible to every resolver.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use majan_core::ddl::Catalog;
use majan_core::graphql::{self as g, RootField, RootKind, Selection, Shape};
use majan_core::permission::Principal;
use majan_core::query::ReadQuery;
use async_graphql::dynamic::{
    Field, FieldFuture, FieldValue, InputValue, Object, ResolverContext, Scalar, Schema, TypeRef, ValueAccessor,
};
use async_graphql::{ErrorExtensions, Value as GqlValue};
use serde_json::{Value, json};

use super::data::DataService;
use super::engine::Engine;

/// One GraphQL request as received over HTTP.
pub struct GraphqlRequest {
    pub query: String,
    pub variables: Option<Value>,
    pub operation_name: Option<String>,
}

impl GraphqlRequest {
    /// Reads the POST body: one operation (batches are refused), size-capped.
    pub fn parse(body: Value) -> laravel::Result<Self> {
        let Value::Object(mut body) = body else {
            return Err(laravel::abort_with(400, "send one GraphQL request object; batches are not supported"));
        };
        let query = match body.remove("query") {
            Some(Value::String(q)) if !q.trim().is_empty() => q,
            _ => return Err(laravel::abort_with(400, "`query` is required")),
        };
        if query.len() > g::MAX_QUERY_BYTES {
            return Err(laravel::abort_with(413, "query too large"));
        }
        let variables = match body.remove("variables") {
            None | Some(Value::Null) => None,
            Some(v @ Value::Object(_)) => Some(v),
            Some(_) => return Err(laravel::abort_with(400, "`variables` must be an object")),
        };
        let operation_name = match body.remove("operationName") {
            Some(Value::String(s)) => Some(s),
            _ => None,
        };
        Ok(Self { query, variables, operation_name })
    }
}

/// Request-wide state shared by the resolvers.
struct Exec {
    engine: Engine,
    principal: Principal,
    ip: Option<String>,
    locale: Option<String>,
    catalog: Catalog,
    root_calls: AtomicUsize,
}

impl Exec {
    fn service(&self, locale: Option<String>) -> DataService<'_> {
        DataService {
            engine: &self.engine,
            principal: self.principal.clone(),
            ip: self.ip.clone(),
            locale: locale.or_else(|| self.locale.clone()),
            depth: 0,
        }
    }

    /// Aliases make one operation run many reads: cap root fields per request.
    fn count_root(&self) -> async_graphql::Result<()> {
        if self.root_calls.fetch_add(1, Ordering::SeqCst) >= g::MAX_ROOT_FIELDS {
            return Err(error(laravel::abort_with(
                429,
                format!("at most {} root fields per request", g::MAX_ROOT_FIELDS),
            )));
        }
        Ok(())
    }
}

/// Maps a service error to a GraphQL error with the HTTP status as its code.
fn error(e: laravel::Error) -> async_graphql::Error {
    let status = e.status().as_u16();
    let (code, message) = match status {
        401 => ("UNAUTHENTICATED", e.to_string()),
        403 => ("FORBIDDEN", e.to_string()),
        404 => ("NOT_FOUND", e.to_string()),
        413 | 422 => ("INVALID", e.to_string()),
        409 => ("CONFLICT", e.to_string()),
        429 => ("LIMITED", e.to_string()),
        400..=499 => ("BAD_REQUEST", e.to_string()),
        // Never leak internals; the service already logged it.
        _ => ("INTERNAL", "internal error".to_owned()),
    };
    async_graphql::Error::new(message).extend_with(|_, ext| {
        ext.set("code", code);
        ext.set("status", status);
    })
}

fn invalid(message: impl Into<String>) -> async_graphql::Error {
    error(laravel::abort_with(422, message.into()))
}

fn selection(field: async_graphql::SelectionField<'_>) -> Selection {
    Selection { name: field.name().to_owned(), children: field.selection_set().map(selection).collect() }
}

fn json_arg(v: &ValueAccessor<'_>) -> async_graphql::Result<Value> {
    v.as_value().clone().into_json().map_err(|_| invalid("invalid JSON value"))
}

fn id_arg(ctx: &ResolverContext<'_>) -> async_graphql::Result<i64> {
    match json_arg(&ctx.args.try_get("id")?)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
    .ok_or_else(|| invalid("`id` must be an integer"))
}

fn locale_arg(ctx: &ResolverContext<'_>) -> async_graphql::Result<Option<String>> {
    match ctx.args.get("locale") {
        Some(v) if !v.is_null() => Ok(Some(v.string()?.to_owned())),
        _ => Ok(None),
    }
}

fn list_query(ctx: &ResolverContext<'_>, fields: Vec<String>) -> async_graphql::Result<ReadQuery> {
    let filter = match ctx.args.get("filter") {
        Some(v) if !v.is_null() => {
            let f = json_arg(&v)?;
            if f.to_string().len() > g::MAX_FILTER_BYTES {
                return Err(error(laravel::abort_with(413, "filter too large")));
            }
            Some(f)
        }
        _ => None,
    };
    let sort = match ctx.args.get("sort") {
        Some(v) if !v.is_null() => v.list()?.iter().map(|s| s.string().map(str::to_owned)).collect::<Result<_, _>>()?,
        _ => Vec::new(),
    };
    let uint = |name: &str| -> async_graphql::Result<Option<u32>> {
        match ctx.args.get(name) {
            Some(v) if !v.is_null() => {
                Ok(Some(u32::try_from(v.i64()?).map_err(|_| invalid(format!("`{name}` must be 0 or more")))?))
            }
            _ => Ok(None),
        }
    };
    let search = match ctx.args.get("search") {
        Some(v) if !v.is_null() => Some(v.string()?.to_owned()),
        _ => None,
    };
    Ok(ReadQuery { fields: Some(fields), filter, sort, limit: uint("limit")?, offset: uint("offset")?, search })
}

fn object(v: Value) -> FieldValue<'static> {
    FieldValue::owned_any(v)
}

/// Nested fields read from the row the root resolver fetched.
fn object_field(def: &g::FieldDef) -> Field {
    let key = def.name.clone();
    let ty = match &def.shape {
        Shape::Scalar(s) => TypeRef::named(*s),
        Shape::One(t) => TypeRef::named(t),
        Shape::Many(t) => TypeRef::named_nn_list_nn(t),
    };
    let shape = def.shape.clone();
    Field::new(def.name.clone(), ty, move |ctx| {
        let key = key.clone();
        let shape = shape.clone();
        FieldFuture::new(async move {
            let row = ctx.parent_value.try_downcast_ref::<Value>()?;
            let v = row.get(&key).cloned().unwrap_or(Value::Null);
            Ok(match (shape, v) {
                // Lists are non-null in the schema: no rows is an empty list.
                (Shape::Many(_), Value::Array(items)) => Some(FieldValue::list(items.into_iter().map(object))),
                (Shape::Many(_), _) => Some(FieldValue::list(Vec::<FieldValue>::new())),
                (_, Value::Null) => None,
                (Shape::Scalar(_), v) => Some(FieldValue::value(GqlValue::from_json(v)?)),
                (Shape::One(_), v) => Some(object(v)),
            })
        })
    })
}

fn root_field(root: &RootField) -> Field {
    let collection = root.collection.clone();
    let kind = root.kind;
    let returns_object = root.returns_object;
    let ty = match kind {
        RootKind::List => TypeRef::named_nn_list_nn(&collection),
        RootKind::ById => TypeRef::named(&collection),
        RootKind::Create | RootKind::Update if returns_object => TypeRef::named(&collection),
        RootKind::Create | RootKind::Update | RootKind::Delete => TypeRef::named("BigInt"),
    };
    let field = Field::new(root.name.clone(), ty, move |ctx| {
        let collection = collection.clone();
        FieldFuture::new(async move {
            let exec = ctx.data::<Arc<Exec>>()?;
            exec.count_root()?;
            let picked: Vec<Selection> = ctx.ctx.field().selection_set().map(selection).collect();
            let fields = || g::field_paths(&exec.catalog, &collection, &picked).map_err(|e| invalid(e.to_string()));
            match kind {
                RootKind::List => {
                    let query = list_query(&ctx, fields()?)?;
                    let rows = exec.service(locale_arg(&ctx)?).rows(&collection, &query).await.map_err(error)?;
                    let items = match rows {
                        Value::Array(items) => items,
                        _ => Vec::new(),
                    };
                    Ok(Some(FieldValue::list(items.into_iter().map(object))))
                }
                RootKind::ById => {
                    let query = ReadQuery { fields: Some(fields()?), ..Default::default() };
                    match exec.service(locale_arg(&ctx)?).get(&collection, id_arg(&ctx)?, &query).await {
                        Ok(v) => Ok(v.get("data").cloned().map(object)),
                        Err(e) if e.status().as_u16() == 404 => Ok(None),
                        Err(e) => Err(error(e)),
                    }
                }
                RootKind::Create | RootKind::Update => {
                    let data = match json_arg(&ctx.args.try_get("data")?)? {
                        Value::Object(m) => m,
                        _ => return Err(invalid("`data` must be an object")),
                    };
                    let service = exec.service(None);
                    let out = if kind == RootKind::Create {
                        service.create(&collection, &data).await
                    } else {
                        service.update(&collection, id_arg(&ctx)?, &data).await
                    }
                    .map_err(error)?;
                    let id = out.pointer("/data/id").and_then(Value::as_i64).unwrap_or_default();
                    if !returns_object {
                        return Ok(Some(FieldValue::value(GqlValue::from_json(json!(id))?)));
                    }
                    // Read back with the caller's own selection and read scope.
                    let query = ReadQuery { fields: Some(fields()?), ..Default::default() };
                    // Allowed to write but not to read the row: only the id comes back.
                    // Other failures (a bad selection) are reported, not hidden.
                    let row = match service.get(&collection, id, &query).await {
                        Ok(v) => v.get("data").cloned().unwrap_or_else(|| json!({ "id": id })),
                        Err(e) if matches!(e.status().as_u16(), 403 | 404) => json!({ "id": id }),
                        Err(e) => return Err(error(e)),
                    };
                    Ok(Some(object(row)))
                }
                RootKind::Delete => {
                    let id = id_arg(&ctx)?;
                    exec.service(None).delete(&collection, id).await.map_err(error)?;
                    Ok(Some(FieldValue::value(GqlValue::from_json(json!(id))?)))
                }
            }
        })
    });
    let arg = |name: &str, ty: TypeRef| InputValue::new(name, ty);
    match kind {
        RootKind::List => field
            .argument(arg("filter", TypeRef::named("JSON")))
            .argument(arg("sort", TypeRef::named_nn_list(TypeRef::STRING)))
            .argument(arg("limit", TypeRef::named(TypeRef::INT)))
            .argument(arg("offset", TypeRef::named(TypeRef::INT)))
            .argument(arg("search", TypeRef::named(TypeRef::STRING)))
            .argument(arg("locale", TypeRef::named(TypeRef::STRING))),
        RootKind::ById => field
            .argument(arg("id", TypeRef::named_nn("BigInt")))
            .argument(arg("locale", TypeRef::named(TypeRef::STRING))),
        RootKind::Create => field.argument(arg("data", TypeRef::named_nn("JSON"))),
        RootKind::Update => field
            .argument(arg("id", TypeRef::named_nn("BigInt")))
            .argument(arg("data", TypeRef::named_nn("JSON"))),
        RootKind::Delete => field.argument(arg("id", TypeRef::named_nn("BigInt"))),
    }
}

fn build(plan: &g::Plan, exec: Arc<Exec>) -> laravel::Result<Schema> {
    let mutation = (!plan.mutations.is_empty()).then_some("Mutation");
    let mut builder = Schema::build("Query", mutation, None)
        .data(exec)
        .limit_depth(g::MAX_DEPTH)
        .limit_complexity(g::MAX_COMPLEXITY)
        .limit_directives(8)
        .disable_suggestions();
    for name in g::CUSTOM_SCALARS {
        builder = builder.register(Scalar::new(*name));
    }
    for t in &plan.types {
        builder = builder.register(t.fields.iter().fold(Object::new(&t.name), |o, f| o.field(object_field(f))));
    }
    let mut query = Object::new("Query");
    if plan.queries.is_empty() {
        // GraphQL needs at least one query field; this caller can read nothing.
        query = query.field(Field::new("_empty", TypeRef::named(TypeRef::BOOLEAN), |_| {
            FieldFuture::new(async { Ok(None::<FieldValue>) })
        }));
    }
    builder = builder.register(plan.queries.iter().fold(query, |o, r| o.field(root_field(r))));
    if mutation.is_some() {
        builder = builder.register(plan.mutations.iter().fold(Object::new("Mutation"), |o, r| o.field(root_field(r))));
    }
    builder.finish().map_err(|e| {
        tracing::error!(error = %e, "graphql schema build failed");
        laravel::Error::msg("graphql schema build failed")
    })
}

/// Runs one GraphQL request as `principal`.
pub async fn execute(
    engine: &Engine,
    principal: Principal,
    ip: Option<String>,
    locale: Option<String>,
    request: GraphqlRequest,
) -> laravel::Result<Value> {
    let probe = DataService { engine, principal: principal.clone(), ip: ip.clone(), locale: locale.clone(), depth: 0 };
    let (catalog, grants) = probe.grants().await?;
    let plan = g::plan(&catalog, &grants);
    let exec = Arc::new(Exec { engine: engine.clone(), principal, ip, locale, catalog, root_calls: AtomicUsize::new(0) });
    let schema = build(&plan, exec)?;
    let mut req = async_graphql::Request::new(request.query);
    if let Some(v) = request.variables {
        req = req.variables(async_graphql::Variables::from_json(v));
    }
    if let Some(op) = request.operation_name {
        req = req.operation_name(op);
    }
    let response = schema.execute(req).await;
    serde_json::to_value(&response).map_err(|e| laravel::Error::msg(e.to_string()))
}

/// The SDL of the schema `principal` gets (for tools and the panel).
pub async fn sdl(engine: &Engine, principal: Principal) -> laravel::Result<String> {
    let probe = DataService { engine, principal: principal.clone(), ip: None, locale: None, depth: 0 };
    let (catalog, grants) = probe.grants().await?;
    let plan = g::plan(&catalog, &grants);
    let exec = Arc::new(Exec {
        engine: engine.clone(),
        principal,
        ip: None,
        locale: None,
        catalog,
        root_calls: AtomicUsize::new(0),
    });
    Ok(build(&plan, exec)?.sdl())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn parses_one_request_and_refuses_batches() {
        assert!(GraphqlRequest::parse(json!([{"query": "{a}"}])).is_err());
        assert!(GraphqlRequest::parse(json!({"query": "  "})).is_err());
        assert!(GraphqlRequest::parse(json!({"query": "{a}", "variables": [1]})).is_err());
        assert!(GraphqlRequest::parse(json!({"query": "x".repeat(g::MAX_QUERY_BYTES + 1)})).is_err());
        let r = GraphqlRequest::parse(json!({"query": "{a}", "variables": {"x": 1}, "operationName": "Q"})).unwrap();
        assert_eq!(r.operation_name.as_deref(), Some("Q"));
        assert_eq!(r.variables, Some(json!({"x": 1})));
    }

    #[test]
    fn errors_carry_status_and_hide_internals() {
        let e = error(laravel::abort_with(403, "forbidden"));
        assert_eq!(e.message, "forbidden");
        let e = error(laravel::abort_with(409, "conflict"));
        assert_eq!(e.extensions.as_ref().and_then(|x| x.get("code")).cloned(), Some(async_graphql::Value::from("CONFLICT")));
        let e = error(laravel::Error::msg("connection refused at 10.0.0.3"));
        assert_eq!(e.message, "internal error");
    }

    fn schema(grant: g::Grant) -> (Schema, Arc<Exec>) {
        let mut catalog: Catalog = BTreeMap::new();
        for v in [
            json!({"name": "posts", "fields": [
                {"name": "title", "type": "string"},
                {"name": "secret", "type": "string"},
                {"name": "author", "type": "big_integer", "relation": {"kind": "m2o", "collection": "people", "reverse": "posts"}}
            ]}),
            json!({"name": "people", "fields": [
                {"name": "name", "type": "string"},
                {"name": "posts", "type": "alias", "relation": {"kind": "o2m", "collection": "posts", "field": "author"}}
            ]}),
        ] {
            let c: majan_core::schema::Collection = serde_json::from_value(v).unwrap();
            catalog.insert(c.name.to_string(), c);
        }
        let grants = catalog.keys().map(|k| (k.clone(), grant.clone())).collect();
        let plan = g::plan(&catalog, &grants);
        let exec = Arc::new(Exec {
            engine: Engine::unconnected(),
            principal: Principal::Public,
            ip: None,
            locale: None,
            catalog,
            root_calls: AtomicUsize::new(0),
        });
        (build(&plan, exec.clone()).unwrap(), exec)
    }

    async fn run(s: &Schema, q: &str) -> Value {
        serde_json::to_value(s.execute(q).await).unwrap()
    }

    #[tokio::test]
    async fn schema_follows_grants_and_introspects() {
        let (s, _) = schema(g::Grant { read: Some(None), create: true, update: true, delete: true });
        let sdl = s.sdl();
        assert!(sdl.contains("posts_by_id(id: BigInt!, locale: String): posts"), "{sdl}");
        assert!(sdl.contains("author: people"), "{sdl}");
        assert!(sdl.contains("create_posts_item(data: JSON!): posts"), "{sdl}");
        let out = run(&s, "{ __schema { queryType { name } } __type(name: \"posts\") { fields { name } } }").await;
        assert_eq!(out["data"]["__schema"]["queryType"]["name"], "Query", "{out}");

        // Field grants: the hidden field is not in the schema, and querying it is refused.
        let (s, _) = schema(g::Grant { read: Some(Some(vec!["id".into(), "title".into()])), ..Default::default() });
        let sdl = s.sdl();
        assert!(!sdl.contains("secret") && !sdl.contains("Mutation"), "{sdl}");
        let out = run(&s, "{ posts { secret } }").await;
        assert!(out["errors"][0]["message"].as_str().unwrap().contains("secret"), "{out}");

        // No read grant: nothing to see, but the schema is still valid.
        let (s, _) = schema(g::Grant::default());
        assert!(!s.sdl().contains("posts"));
        assert_eq!(run(&s, "{ _empty }").await["data"]["_empty"], Value::Null);
    }

    #[tokio::test]
    async fn depth_and_root_fields_are_capped() {
        let (s, exec) = schema(g::Grant { read: Some(None), ..Default::default() });
        let deep = format!("{{ posts {{ {}id{} }} }}", "author { posts { ".repeat(8), " } }".repeat(8));
        let out = run(&s, &deep).await;
        assert!(out["errors"][0]["message"].as_str().unwrap().contains("nested too deep"), "{out}");
        for _ in 0..g::MAX_ROOT_FIELDS {
            exec.count_root().unwrap();
        }
        assert!(exec.count_root().is_err());
    }
}
