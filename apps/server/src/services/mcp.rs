//! Use-case: the MCP server. Protocol and tool rules live in `majan_core::mcp`;
//! every tool call runs through `DataService` with the API key's policy, like
//! REST and GraphQL (deny by default, row filters, tenant scope, flows, audit).

use std::collections::BTreeMap;

use majan_core::mcp::{self as m, Access, Call, Incoming};
use majan_core::permission::Principal;
use majan_core::query::ReadQuery;
use serde_json::{Value, json};

use super::data::DataService;
use super::engine::Engine;

/// The HTTP answer for one POST: a status and an optional JSON body.
pub struct Answer {
    pub status: u16,
    pub body: Option<Value>,
    /// A write tool called with read-only OAuth access: the client may ask
    /// for more scope (HTTP 403 `insufficient_scope`).
    pub insufficient_scope: bool,
}

impl Answer {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            body: Some(body),
            insufficient_scope: false,
        }
    }
}

/// How the caller may use the tools.
#[derive(Clone, Copy, Default)]
pub struct Mode {
    /// No writes (the `mcp:read` scope, read-only API keys).
    pub read_only: bool,
    /// The caller came through OAuth and can step up its scope.
    pub oauth: bool,
}

/// Browsers send `Origin`; only the configured app origins may call (DNS
/// rebinding). Clients outside a browser send none.
pub fn origin_allowed(origin: Option<&str>) -> bool {
    let Some(origin) = origin else { return true };
    let allowed = std::env::var("MAJAN_CORS_ORIGINS").unwrap_or_else(|_| "http://localhost:5173".into());
    allowed.split(',').map(str::trim).any(|o| !o.is_empty() && o == origin)
}

pub(crate) struct Session<'a> {
    pub engine: &'a Engine,
    pub principal: Principal,
    pub ip: Option<String>,
    pub read_only: bool,
}

impl Session<'_> {
    fn service(&self, locale: Option<String>) -> DataService<'_> {
        DataService {
            engine: self.engine,
            principal: self.principal.clone(),
            ip: self.ip.clone(),
            locale,
            depth: 0,
        }
    }

    pub(crate) async fn access(&self) -> laravel::Result<BTreeMap<String, Access>> {
        let (catalog, grants) = self.service(None).grants().await?;
        let mut access = m::access(&catalog, &grants);
        if self.read_only {
            m::read_only(&mut access);
        }
        Ok(access)
    }
}

/// Handles one JSON-RPC message from an authenticated key.
pub async fn handle(engine: &Engine, principal: Principal, ip: Option<String>, body: &[u8], mode: Mode) -> laravel::Result<Answer> {
    if body.len() > m::MAX_BODY_BYTES {
        return Ok(Answer::json(
            413,
            m::error(Value::Null, m::INVALID_REQUEST, "request too large"),
        ));
    }
    let (id, method, params) = match m::parse(body) {
        Incoming::NoReply => {
            return Ok(Answer {
                status: 202,
                body: None,
                insufficient_scope: false,
            });
        }
        Incoming::Invalid { id, code, message } => return Ok(Answer::json(400, m::error(id, code, message))),
        Incoming::Request { id, method, params } => (id, method, params),
    };
    let session = Session { engine, principal, ip, read_only: mode.read_only };
    let result = match method.as_str() {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str);
            m::initialize_result(requested, env!("CARGO_PKG_VERSION"))
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": m::tools(&session.access().await?) }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            if mode.read_only && m::is_write_tool(name) {
                if mode.oauth {
                    let mut a = Answer::json(403, m::error(id, m::INVALID_REQUEST, "this connection is read-only"));
                    a.insufficient_scope = true;
                    return Ok(a);
                }
                return Ok(Answer::json(200, m::reply(id, m::tool_result(&json!("403: this key is read-only"), true))));
            }
            let access = session.access().await?;
            match m::call(name, &args, &access) {
                None => {
                    return Ok(Answer::json(
                        200,
                        m::error(id, m::INVALID_PARAMS, format!("unknown tool: {name}")),
                    ));
                }
                Some(Err(reason)) => m::tool_result(&json!(reason), true),
                Some(Ok(call)) => match run(&session, &access, call).await {
                    Ok(v) => m::tool_result(&v, false),
                    Err(e) => m::tool_result(&json!(tool_error(&e)), true),
                },
            }
        }
        _ => {
            return Ok(Answer::json(
                200,
                m::error(id, m::METHOD_NOT_FOUND, format!("method not found: {method}")),
            ));
        }
    };
    Ok(Answer::json(200, m::reply(id, result)))
}

/// What the model sees when a call fails: the reason for 4xx, nothing for 5xx.
pub(crate) fn tool_error(e: &laravel::Error) -> String {
    let status = e.status().as_u16();
    if status >= 500 {
        tracing::error!(error = %e, "MCP tool call failed");
        return "internal error".into();
    }
    format!("{status}: {e}")
}

pub(crate) async fn run(s: &Session<'_>, access: &BTreeMap<String, Access>, call: Call) -> laravel::Result<Value> {
    if s.read_only && matches!(call, Call::Create { .. } | Call::Update { .. } | Call::Delete { .. }) {
        return Err(laravel::abort_with(403, "read-only access"));
    }
    Ok(match call {
        Call::Collections => m::describe(access),
        Call::Query {
            collection,
            fields,
            filter,
            sort,
            search,
            limit,
            offset,
            locale,
        } => {
            let query = ReadQuery {
                fields,
                filter,
                sort,
                limit: Some(limit),
                offset: Some(offset),
                search,
            };
            s.service(locale).list(&collection, &query).await?
        }
        Call::Get {
            collection,
            id,
            fields,
            locale,
        } => {
            s.service(locale)
                .get(
                    &collection,
                    id,
                    &ReadQuery {
                        fields,
                        ..Default::default()
                    },
                )
                .await?
        }
        Call::Create { collection, data } => {
            let out = s.service(None).create(&collection, &data).await?;
            read_back(s, access, &collection, out).await
        }
        Call::Update { collection, id, data } => {
            let out = s.service(None).update(&collection, id, &data).await?;
            read_back(s, access, &collection, out).await
        }
        Call::Delete { collection, id } => {
            s.service(None).delete(&collection, id).await?;
            json!({ "deleted": id })
        }
    })
}

/// Writes answer through the caller's read scope: the row when readable,
/// else only its id.
async fn read_back(s: &Session<'_>, access: &BTreeMap<String, Access>, collection: &str, out: Value) -> Value {
    let id = out.pointer("/data/id").and_then(Value::as_i64).unwrap_or_default();
    if access.get(collection).is_some_and(|a| a.read)
        && let Ok(v) = s.service(None).get(collection, id, &ReadQuery::default()).await
    {
        return v;
    }
    json!({ "data": { "id": id } })
}
