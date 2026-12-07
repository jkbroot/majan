//! A Model Context Protocol server over the data model: JSON-RPC handling,
//! version negotiation, tool definitions and argument checks. Pure; the
//! server adapter authenticates the caller and runs each call through the
//! same data service as REST and GraphQL.
//!
//! Streamable HTTP, stateless: every POST gets one JSON answer, no sessions,
//! no server-sent events.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::ddl::Catalog;
use crate::graphql::{self, Grant, RootKind, Shape};

/// Newest first; a client asking for another version gets the newest.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
pub const MAX_BODY_BYTES: usize = 64 * 1024;
pub const MAX_LIMIT: u32 = 100;
pub const DEFAULT_LIMIT: u32 = 20;

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

/// The version to answer `initialize` with.
pub fn negotiate(requested: Option<&str>) -> &'static str {
    PROTOCOL_VERSIONS
        .iter()
        .find(|v| Some(**v) == requested)
        .copied()
        .unwrap_or(PROTOCOL_VERSIONS[0])
}

/// `MCP-Protocol-Version` on later requests: absent is fine, unknown is not.
pub fn header_version_ok(header: Option<&str>) -> bool {
    header.is_none_or(|v| PROTOCOL_VERSIONS.contains(&v))
}

/// One POST body, classified.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// Notifications and client responses: accepted, nothing to answer.
    NoReply,
    /// Not a single valid JSON-RPC message: answer with this error.
    Invalid {
        id: Value,
        code: i64,
        message: String,
    },
}

pub fn parse(body: &[u8]) -> Incoming {
    let bad = |id: Value, code, message: &str| Incoming::Invalid {
        id,
        code,
        message: message.into(),
    };
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return bad(Value::Null, PARSE_ERROR, "parse error");
    };
    let Value::Object(m) = v else {
        return bad(
            Value::Null,
            INVALID_REQUEST,
            "send one JSON-RPC message per request (no batches)",
        );
    };
    let id = m.get("id").cloned();
    let id_ok = matches!(&id, None | Some(Value::String(_) | Value::Number(_)));
    if m.get("jsonrpc") != Some(&json!("2.0")) || !id_ok {
        return bad(
            if id_ok { id.unwrap_or(Value::Null) } else { Value::Null },
            INVALID_REQUEST,
            "invalid request",
        );
    }
    match (m.get("method").and_then(Value::as_str), id) {
        (Some(method), Some(id)) => {
            let params = m.get("params").cloned().unwrap_or(Value::Null);
            if !matches!(params, Value::Null | Value::Object(_)) {
                return bad(id, INVALID_REQUEST, "params must be an object");
            }
            Incoming::Request {
                id,
                method: method.to_owned(),
                params,
            }
        }
        (Some(_), None) => Incoming::NoReply,
        (None, Some(id)) if m.contains_key("result") || m.contains_key("error") => {
            let _ = id;
            Incoming::NoReply
        }
        (None, id) => bad(id.unwrap_or(Value::Null), INVALID_REQUEST, "invalid request"),
    }
}

pub fn reply(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

pub fn initialize_result(requested: Option<&str>, server_version: &str) -> Value {
    json!({
        "protocolVersion": negotiate(requested),
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "majan", "title": "Majan", "version": server_version },
        "instructions": "Data of an Majan project. Call list_collections first to see the collections and fields you may use, \
                         then query, read or change items. Filters use the Majan filter syntax, e.g. {\"price\":{\"_gt\":10}}."
    })
}

/// What the caller may do with each collection, from the GraphQL plan (so
/// both APIs show the same thing): readable fields and allowed actions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Access {
    pub fields: Vec<(String, String)>,
    pub read: bool,
    pub create: bool,
    pub update: bool,
    pub delete: bool,
}

pub fn access(catalog: &Catalog, grants: &BTreeMap<String, Grant>) -> BTreeMap<String, Access> {
    let plan = graphql::plan(catalog, grants);
    let mut out: BTreeMap<String, Access> = BTreeMap::new();
    for t in &plan.types {
        let fields = t
            .fields
            .iter()
            .map(|f| {
                let ty = match &f.shape {
                    Shape::Scalar(s) => (*s).to_owned(),
                    Shape::One(c) => format!("relation to {c}"),
                    Shape::Many(c) => format!("list of {c}"),
                };
                (f.name.clone(), ty)
            })
            .collect();
        out.insert(
            t.name.clone(),
            Access {
                fields,
                read: true,
                ..Default::default()
            },
        );
    }
    for root in plan.queries.iter().chain(&plan.mutations) {
        let a = out.entry(root.collection.clone()).or_default();
        match root.kind {
            RootKind::List | RootKind::ById => a.read = true,
            RootKind::Create => a.create = true,
            RootKind::Update => a.update = true,
            RootKind::Delete => a.delete = true,
        }
    }
    out
}

pub fn describe(access: &BTreeMap<String, Access>) -> Value {
    let items: Vec<Value> = access
        .iter()
        .map(|(name, a)| {
            let actions: Vec<&str> = [
                ("read", a.read),
                ("create", a.create),
                ("update", a.update),
                ("delete", a.delete),
            ]
            .into_iter()
            .filter_map(|(n, on)| on.then_some(n))
            .collect();
            let fields: Map<String, Value> = a.fields.iter().map(|(f, t)| (f.clone(), json!(t))).collect();
            json!({ "name": name, "actions": actions, "fields": fields })
        })
        .collect();
    json!({ "collections": items })
}

fn tool(name: &str, title: &str, description: &str, props: Value, required: &[&str], hints: Value) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required, "additionalProperties": false },
        "annotations": hints,
    })
}

/// Tools for this caller: write tools only when some collection allows them.
pub fn tools(access: &BTreeMap<String, Access>) -> Vec<Value> {
    let names = |pick: fn(&Access) -> bool| -> Vec<String> {
        access.iter().filter(|(_, a)| pick(a)).map(|(n, _)| n.clone()).collect()
    };
    let collection = |list: Vec<String>| json!({ "type": "string", "enum": list, "description": "Collection name" });
    let id = json!({ "type": "integer", "minimum": 1 });
    let fields = json!({ "type": "array", "items": { "type": "string" }, "description": "Fields to return; dotted paths follow relations (author.name)" });
    let locale = json!({ "type": "string", "description": "Language of translated fields (ar, en, …); * for all" });
    let read_only =
        json!({ "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false });
    let mut out = vec![tool(
        "list_collections",
        "List collections",
        "The collections you may use, their fields and the actions you may take on each.",
        json!({}),
        &[],
        read_only.clone(),
    )];
    let readable = names(|a| a.read);
    if !readable.is_empty() {
        out.push(tool(
            "query_items",
            "Query items",
            "Lists items of a collection with optional filter, sort, search and paging.",
            json!({
                "collection": collection(readable.clone()),
                "fields": fields,
                "filter": { "type": "object", "description": "Majan filter, e.g. {\"status\":{\"_eq\":\"published\"}}" },
                "sort": { "type": "array", "items": { "type": "string" }, "description": "Fields; prefix - for descending" },
                "search": { "type": "string" },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT },
                "offset": { "type": "integer", "minimum": 0 },
                "locale": locale,
            }),
            &["collection"],
            read_only.clone(),
        ));
        out.push(tool(
            "get_item",
            "Get an item",
            "Reads one item by id.",
            json!({ "collection": collection(readable), "id": id, "fields": fields, "locale": locale }),
            &["collection", "id"],
            read_only,
        ));
    }
    let data = json!({ "type": "object", "description": "Field values" });
    let creatable = names(|a| a.create);
    if !creatable.is_empty() {
        out.push(tool(
            "create_item",
            "Create an item",
            "Creates an item and returns it (or its id when you cannot read it).",
            json!({ "collection": collection(creatable), "data": data }),
            &["collection", "data"],
            json!({ "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }),
        ));
    }
    let updatable = names(|a| a.update);
    if !updatable.is_empty() {
        out.push(tool(
            "update_item",
            "Update an item",
            "Changes the given fields of one item.",
            json!({ "collection": collection(updatable), "id": id, "data": data }),
            &["collection", "id", "data"],
            json!({ "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false }),
        ));
    }
    let deletable = names(|a| a.delete);
    if !deletable.is_empty() {
        out.push(tool(
            "delete_item",
            "Delete an item",
            "Deletes one item by id.",
            json!({ "collection": collection(deletable), "id": id }),
            &["collection", "id"],
            json!({ "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false }),
        ));
    }
    out
}

/// A validated tool call.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Collections,
    Query {
        collection: String,
        fields: Option<Vec<String>>,
        filter: Option<Value>,
        sort: Vec<String>,
        search: Option<String>,
        limit: u32,
        offset: u32,
        locale: Option<String>,
    },
    Get {
        collection: String,
        id: i64,
        fields: Option<Vec<String>>,
        locale: Option<String>,
    },
    Create {
        collection: String,
        data: Map<String, Value>,
    },
    Update {
        collection: String,
        id: i64,
        data: Map<String, Value>,
    },
    Delete {
        collection: String,
        id: i64,
    },
}

/// Read-only access (the `mcp:read` scope, read-only API keys): the same
/// collections and fields, with no writes.
pub fn read_only(access: &mut BTreeMap<String, Access>) {
    for a in access.values_mut() {
        a.create = false;
        a.update = false;
        a.delete = false;
    }
    access.retain(|_, a| a.read);
}

/// Tools that change data.
pub fn is_write_tool(name: &str) -> bool {
    matches!(name, "create_item" | "update_item" | "delete_item")
}

/// Checks the arguments against the tool and the caller's access. Errors are
/// for the model to read (a tool error, not a protocol error); unknown tools
/// are `None`.
pub fn call(name: &str, args: &Value, access: &BTreeMap<String, Access>) -> Option<Result<Call, String>> {
    let allowed: &[&str] = match name {
        "list_collections" => &[],
        "query_items" => &[
            "collection",
            "fields",
            "filter",
            "sort",
            "search",
            "limit",
            "offset",
            "locale",
        ],
        "get_item" => &["collection", "id", "fields", "locale"],
        "create_item" => &["collection", "data"],
        "update_item" => &["collection", "id", "data"],
        "delete_item" => &["collection", "id"],
        _ => return None,
    };
    Some(check(name, args, allowed, access))
}

fn check(name: &str, args: &Value, allowed: &[&str], access: &BTreeMap<String, Access>) -> Result<Call, String> {
    let empty = Map::new();
    let a = match args {
        Value::Object(m) => m,
        Value::Null => &empty,
        _ => return Err("arguments must be an object".into()),
    };
    if let Some(k) = a.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(format!("unknown argument `{k}`"));
    }
    if name == "list_collections" {
        return Ok(Call::Collections);
    }
    let collection = a
        .get("collection")
        .and_then(Value::as_str)
        .ok_or("`collection` is required")?
        .to_owned();
    let permitted = access.get(&collection).is_some_and(|c| match name {
        "query_items" | "get_item" => c.read,
        "create_item" => c.create,
        "update_item" => c.update,
        _ => c.delete,
    });
    if !permitted {
        return Err(format!(
            "`{collection}` is not a collection you can use with {name}; call list_collections"
        ));
    }
    let id = || match a.get("id").and_then(Value::as_i64) {
        Some(n) if n > 0 => Ok(n),
        _ => Err("`id` must be a positive integer".to_owned()),
    };
    let strings = |key: &str| -> Result<Option<Vec<String>>, String> {
        match a.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) if items.len() <= 200 => items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or(format!("`{key}` must be a list of strings"))
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(format!("`{key}` must be a list of strings")),
        }
    };
    let text = |key: &str| -> Result<Option<String>, String> {
        match a.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if s.len() <= 200 => Ok(Some(s.clone())),
            Some(_) => Err(format!("`{key}` must be a short string")),
        }
    };
    let data = || match a.get("data") {
        Some(Value::Object(m)) => Ok(m.clone()),
        _ => Err("`data` must be an object".to_owned()),
    };
    match name {
        "query_items" => {
            let filter = match a.get("filter") {
                None | Some(Value::Null) => None,
                Some(f @ Value::Object(_)) if f.to_string().len() <= graphql::MAX_FILTER_BYTES => Some(f.clone()),
                Some(Value::Object(_)) => return Err("`filter` is too large".into()),
                Some(_) => return Err("`filter` must be an object".into()),
            };
            let uint = |key: &str| -> Result<Option<u32>, String> {
                match a.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .map(Some)
                        .ok_or(format!("`{key}` must be 0 or more")),
                }
            };
            Ok(Call::Query {
                collection,
                fields: strings("fields")?,
                filter,
                sort: strings("sort")?.unwrap_or_default(),
                search: text("search")?,
                limit: uint("limit")?.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
                offset: uint("offset")?.unwrap_or(0),
                locale: text("locale")?,
            })
        }
        "get_item" => Ok(Call::Get {
            collection,
            id: id()?,
            fields: strings("fields")?,
            locale: text("locale")?,
        }),
        "create_item" => Ok(Call::Create {
            collection,
            data: data()?,
        }),
        "update_item" => Ok(Call::Update {
            collection,
            id: id()?,
            data: data()?,
        }),
        _ => Ok(Call::Delete { collection, id: id()? }),
    }
}

/// A tool result: JSON as text, and as structured content when it is an object.
pub fn tool_result(value: &Value, is_error: bool) -> Value {
    let text = if let Value::String(s) = value {
        s.clone()
    } else {
        value.to_string()
    };
    let mut out = json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
    if value.is_object() && !is_error {
        out["structuredContent"] = value.clone();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access_fixture() -> BTreeMap<String, Access> {
        let mut m = BTreeMap::new();
        m.insert(
            "posts".into(),
            Access {
                fields: vec![("id".into(), "BigInt".into()), ("title".into(), "String".into())],
                read: true,
                create: true,
                ..Default::default()
            },
        );
        m.insert(
            "logs".into(),
            Access {
                create: true,
                ..Default::default()
            },
        );
        m
    }

    #[test]
    fn versions() {
        assert_eq!(negotiate(Some("2025-06-18")), "2025-06-18");
        assert_eq!(negotiate(Some("2099-01-01")), "2025-11-25");
        assert_eq!(negotiate(None), "2025-11-25");
        assert!(header_version_ok(None));
        assert!(header_version_ok(Some("2025-03-26")));
        assert!(!header_version_ok(Some("2024-01-01")));
    }

    #[test]
    fn parsing() {
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#),
            Incoming::Request {
                id: json!(1),
                method: "tools/list".into(),
                params: Value::Null
            }
        );
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Incoming::NoReply
        );
        assert_eq!(parse(br#"{"jsonrpc":"2.0","id":"a","result":{}}"#), Incoming::NoReply);
        assert!(matches!(parse(b"{nope"), Incoming::Invalid { code: PARSE_ERROR, .. }));
        assert!(matches!(
            parse(br#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#),
            Incoming::Invalid {
                code: INVALID_REQUEST,
                ..
            }
        ));
        assert!(matches!(
            parse(br#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#),
            Incoming::Invalid {
                code: INVALID_REQUEST,
                ..
            }
        ));
        assert!(matches!(
            parse(br#"{"jsonrpc":"2.0","id":{"x":1},"method":"ping"}"#),
            Incoming::Invalid { id: Value::Null, .. }
        ));
        assert!(
            matches!(parse(br#"{"jsonrpc":"2.0","id":2,"method":"ping","params":[1]}"#), Incoming::Invalid { id, .. } if id == json!(2))
        );
    }

    #[test]
    fn tools_follow_access() {
        let names: Vec<String> = tools(&access_fixture())
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["list_collections", "query_items", "get_item", "create_item"]);
        let t = tools(&access_fixture());
        assert_eq!(
            t[1]["inputSchema"]["properties"]["collection"]["enum"],
            json!(["posts"])
        );
        assert_eq!(
            t[3]["inputSchema"]["properties"]["collection"]["enum"],
            json!(["logs", "posts"])
        );
        assert_eq!(t[1]["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(tools(&BTreeMap::new()).len(), 1);
    }

    #[test]
    fn read_only_access_has_no_writes() {
        let mut a = access_fixture();
        read_only(&mut a);
        let names: Vec<String> = tools(&a).iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(names, ["list_collections", "query_items", "get_item"]);
        assert!(a.values().all(|x| x.read && !x.create && !x.update && !x.delete));
        assert!(matches!(call("create_item", &json!({"collection": "posts", "data": {}}), &a), Some(Err(_))));
        assert!(is_write_tool("delete_item") && !is_write_tool("get_item"));
    }

    #[test]
    fn calls_are_checked() {
        let a = access_fixture();
        assert!(call("drop_table", &json!({}), &a).is_none());
        assert_eq!(call("list_collections", &Value::Null, &a), Some(Ok(Call::Collections)));
        let q = call(
            "query_items",
            &json!({"collection": "posts", "limit": 1000, "sort": ["-id"], "filter": {"id": {"_gt": 1}}}),
            &a,
        )
        .unwrap()
        .unwrap();
        assert!(matches!(q, Call::Query { limit: MAX_LIMIT, ref sort, .. } if sort == &["-id"]));
        let q = call("query_items", &json!({"collection": "posts"}), &a)
            .unwrap()
            .unwrap();
        assert!(matches!(
            q,
            Call::Query {
                limit: DEFAULT_LIMIT,
                offset: 0,
                ..
            }
        ));
        assert!(
            call("query_items", &json!({"collection": "logs"}), &a)
                .unwrap()
                .is_err(),
            "write-only collection is not readable"
        );
        assert!(
            call("query_items", &json!({"collection": "users"}), &a)
                .unwrap()
                .is_err()
        );
        assert!(
            call("query_items", &json!({"collection": "posts", "evil": 1}), &a)
                .unwrap()
                .is_err()
        );
        assert!(
            call("query_items", &json!({"collection": "posts", "filter": "x"}), &a)
                .unwrap()
                .is_err()
        );
        assert!(
            call("query_items", &json!({"collection": "posts", "limit": -1}), &a)
                .unwrap()
                .is_err()
        );
        assert!(
            call("query_items", &json!({"collection": "posts", "fields": [1]}), &a)
                .unwrap()
                .is_err()
        );
        let big = json!({"collection": "posts", "filter": {"title": {"_eq": "x".repeat(graphql::MAX_FILTER_BYTES)}}});
        assert!(call("query_items", &big, &a).unwrap().is_err());
        assert!(
            call("get_item", &json!({"collection": "posts", "id": 0}), &a)
                .unwrap()
                .is_err()
        );
        assert!(
            call("update_item", &json!({"collection": "posts", "id": 1, "data": {}}), &a)
                .unwrap()
                .is_err(),
            "no update grant"
        );
        assert!(
            call("create_item", &json!({"collection": "logs", "data": []}), &a)
                .unwrap()
                .is_err()
        );
        assert!(matches!(
            call("create_item", &json!({"collection": "logs", "data": {"m": 1}}), &a),
            Some(Ok(Call::Create { .. }))
        ));
        assert!(call("query_items", &json!([1]), &a).unwrap().is_err());
    }

    #[test]
    fn results() {
        let ok = tool_result(&json!({"data": [1]}), false);
        assert_eq!(ok["structuredContent"], json!({"data": [1]}));
        assert_eq!(ok["content"][0]["text"], json!("{\"data\":[1]}"));
        let bad = tool_result(&json!("no access"), true);
        assert_eq!(bad["isError"], json!(true));
        assert_eq!(bad["content"][0]["text"], json!("no access"));
        assert!(bad.get("structuredContent").is_none());
    }
}
