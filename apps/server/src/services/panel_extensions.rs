//! Panel extensions of installed plugins (`majan_core::panel_ext`).
//!
//! - The frame document (`GET /api/v1/extensions/{plugin}/{kind}/{name}`):
//!   the runtime and the entry's source, each in its own nonce script, under
//!   a CSP that sandboxes the frame (opaque origin) and blocks fetches. That
//!   is not "no network": the frame can still navigate itself, and WebRTC or
//!   DNS prefetch may get out, so extensions are code the platform admin
//!   trusts. The route is public, so a source must hold no secrets.
//! - The list of entries the panel offers (`GET /admin/extensions`).
//! - Data-model saves: a new `ext:` interface or extension layout must name
//!   an entry of an installed, enabled plugin that fits the field
//!   ([`check_plan`], run by `Engine::edit` under the schema lock).

use std::collections::BTreeMap;

use base64::Engine as _;
use majan_core::ddl::{Catalog, SchemaPlan};
use majan_core::panel_ext::{self, Kind, Lookup, Panel};
use majan_core::plugin::Plugin;
use rand::RngCore;
use serde_json::{Value, json};
use sqlx::Row;

use super::engine::Engine;

/// Request context key: the plugin whose panel extension sent this request.
const CALLER: &str = "majan.extension.caller";

/// Marks the current request as sent by a panel extension of `plugin`
/// (the panel's bridge sets `X-Majan-Extension`).
pub fn set_caller(plugin: &str) {
    laravel::context::add_hidden(CALLER, plugin);
}

/// The plugin whose panel extension sent the current request, if any.
/// Such requests never read or write encrypted fields and never write
/// nested relations (`DataService`).
pub fn caller() -> Option<String> {
    laravel::context::get_hidden::<String>(CALLER)
}

/// The in-frame runtime (`window.majan`), run before every entry.
pub const RUNTIME: &str = include_str!("../../resources/extension-runtime.js");

/// Base styles: the page follows the panel's colours (set by the runtime).
const BASE_CSS: &str = "*,*::before,*::after{box-sizing:border-box}\
html,body{margin:0;padding:0}\
html{background:var(--majan-bg);color:var(--majan-fg);color-scheme:light}\
html[data-theme=dark]{color-scheme:dark}\
body{font:14px/1.5 system-ui,-apple-system,'Segoe UI',Tahoma,sans-serif}\
a{color:var(--majan-primary)}\
button,input,select,textarea{font:inherit;color:inherit}\
input,select,textarea{background:var(--majan-bg);border:1px solid var(--majan-border);border-radius:8px;padding:6px 10px}\
button{background:var(--majan-primary);color:var(--majan-bg);border:0;border-radius:8px;padding:6px 12px;cursor:pointer}\
:focus-visible{outline:2px solid var(--majan-primary);outline-offset:2px}\
.majan-muted{color:var(--majan-muted)}";

/// The frame's Content-Security-Policy for one nonce.
pub fn csp(nonce: &str) -> String {
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; \
         img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; \
         frame-ancestors 'self'"
    )
}

/// A fresh nonce (128 random bits, base64).
pub fn nonce() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The frame document: runtime first, then the entry, both escaped for an
/// inline script. Both sit at the end of `<body>`, so the runtime can watch
/// the body's size and starts once the entry has run.
pub fn document(source: &str, nonce: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\" dir=\"ltr\" data-theme=\"light\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"referrer\" content=\"no-referrer\"><style>{BASE_CSS}</style></head><body>\n\
         <script nonce=\"{nonce}\">\n{runtime}\n</script>\n<script nonce=\"{nonce}\">\n{source}\n</script>\n</body></html>\n",
        runtime = panel_ext::escape_script(RUNTIME),
        source = panel_ext::escape_script(source),
    )
}

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// The source of an entry of an installed, enabled plugin; `None` for
/// anything else (the caller answers 404 without saying why). Only that
/// source is read (a JSON path), never the whole manifest.
pub async fn source(engine: &Engine, plugin: &str, kind: &str, name: &str) -> laravel::Result<Option<String>> {
    let Some(kind) = Kind::parse(kind) else {
        return Ok(None);
    };
    if majan_core::ident::Ident::parse_user(plugin).is_err() || !panel_ext::valid_name(name) {
        return Ok(None);
    }
    let section = match kind {
        Kind::Interface => "interfaces",
        Kind::Layout => "layouts",
        Kind::Module => "modules",
    };
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT definition #>> ARRAY['panel', $2::text, $3::text, 'source']
           FROM majan_plugins WHERE id = $1 AND enabled",
    )
    .bind(plugin)
    .bind(section)
    .bind(name)
    .fetch_optional(engine.pool())
    .await
    .map(Option::flatten)
    .map_err(db)
}

/// Entries of enabled plugins, as the panel lists them.
pub async fn entries(engine: &Engine) -> laravel::Result<Vec<Value>> {
    let mut out = Vec::new();
    for installed in super::plugins::list(engine).await? {
        if !installed.enabled {
            continue;
        }
        let p = &installed.plugin;
        let Some(panel) = &p.panel else { continue };
        for e in panel.entries() {
            let mut v = json!({
                "plugin": p.id,
                "version": p.version,
                "kind": e.kind,
                "name": e.name,
                "label": e.label,
                "access": { "read": panel.access.read, "write": panel.access.write },
            });
            match e.kind {
                Kind::Interface => {
                    v["types"] = json!(e.types);
                }
                Kind::Module => {
                    v["icon"] = json!(e.icon);
                }
                Kind::Layout => {}
            }
            out.push(v);
        }
    }
    Ok(out)
}

/// Installed plugins seen by a data-model check, plus the ones a template
/// is about to install (counted as enabled). A template never overrides an
/// installed copy: a disabled one stays disabled.
pub struct Available {
    plugins: BTreeMap<String, (bool, Option<Panel>)>,
}

impl Available {
    pub fn new(installed: impl IntoIterator<Item = (Plugin, bool)>, extra: &[Plugin]) -> Self {
        let mut plugins: BTreeMap<String, (bool, Option<Panel>)> = installed
            .into_iter()
            .map(|(p, enabled)| (p.id, (enabled, p.panel)))
            .collect();
        for p in extra {
            plugins.entry(p.id.clone()).or_insert_with(|| (true, p.panel.clone()));
        }
        Self { plugins }
    }
}

impl Lookup for Available {
    fn panel(&self, plugin: &str) -> Result<Option<&Panel>, String> {
        match self.plugins.get(plugin) {
            None => Err(format!("plugin `{plugin}` is not installed")),
            Some((false, _)) => Err(format!("plugin `{plugin}` is disabled")),
            Some((true, panel)) => Ok(panel.as_ref()),
        }
    }
}

/// The stored definition of `name` with the plan's field renames applied,
/// so a renamed field keeps counting as the same use.
fn before(catalog: &Catalog, plan: &SchemaPlan, name: &str) -> Option<majan_core::schema::Collection> {
    let mut c = catalog.get(name)?.clone();
    for (collection, from, to) in &plan.renamed_fields {
        if collection == name
            && let Some(f) = c.fields.iter_mut().find(|f| f.name.as_str() == from)
            && let Ok(to) = majan_core::ident::Ident::parse(to)
        {
            f.name = to;
        }
    }
    Some(c)
}

/// True when a collection of the plan uses a panel entry its stored
/// definition did not.
fn adds_uses(catalog: &Catalog, plan: &SchemaPlan) -> bool {
    plan.upsert.iter().any(|c| {
        let old = before(catalog, plan, c.name.as_str())
            .map(|o| panel_ext::uses(&o))
            .unwrap_or_default();
        panel_ext::uses(c).iter().any(|u| !old.contains(u))
    })
}

/// Checks the panel entries a plan adds against the plugins installed now
/// (read in `tx`, under the schema lock), plus `extra` ones a template
/// installs with it. Uses already stored are not checked again: disabling
/// a plugin never blocks other edits.
pub async fn check_plan(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    catalog: &Catalog,
    plan: &SchemaPlan,
    extra: &[Plugin],
) -> Result<(), super::engine::EditError> {
    if !adds_uses(catalog, plan) {
        return Ok(());
    }
    let rows = sqlx::query("SELECT definition, enabled FROM majan_plugins")
        .fetch_all(&mut **tx)
        .await?;
    let mut installed = Vec::with_capacity(rows.len());
    for r in rows {
        let def: sqlx::types::Json<Plugin> = r.try_get("definition")?;
        installed.push((def.0, r.try_get::<bool, _>("enabled")?));
    }
    let available = Available::new(installed, extra);
    for c in &plan.upsert {
        panel_ext::check_collection(before(catalog, plan, c.name.as_str()).as_ref(), c, &available)
            .map_err(super::engine::EditError::Plan)?;
    }
    Ok(())
}

/// Every use of the plugin's panel entries in the data model.
pub async fn uses_of(engine: &Engine, plugin: &str) -> laravel::Result<Vec<panel_ext::Use>> {
    let rows: Vec<sqlx::types::Json<majan_core::schema::Collection>> =
        sqlx::query_scalar("SELECT definition FROM majan_collections ORDER BY name")
            .fetch_all(engine.pool())
            .await
            .map_err(db)?;
    Ok(rows
        .iter()
        .flat_map(|c| panel_ext::uses(&c.0))
        .filter(|u| u.reference().plugin == plugin)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_escapes_both_scripts() {
        let html = document("x = '</script><script>alert(1)</script>'; // <!-- y", "abc");
        let scripts = html.matches("<script nonce=\"abc\">").count();
        assert_eq!(scripts, 2);
        assert_eq!(html.matches("</script>").count(), 2, "only the two closing tags");
        assert!(!html.contains("<!--"));
        assert!(html.contains("<\\/script><script>alert(1)<\\/script>"));
        assert!(html.contains("<\\!-- y"));
        assert!(html.find("window.majan").is_some() || html.contains("'majan'"));
    }

    #[test]
    fn the_policy_names_the_nonce() {
        let n = nonce();
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(&n).unwrap().len(), 16);
        assert_ne!(n, nonce());
        assert_eq!(
            csp("N"),
            "sandbox allow-scripts; default-src 'none'; script-src 'nonce-N'; style-src 'unsafe-inline'; \
             img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'; \
             frame-ancestors 'self'"
        );
    }

    #[test]
    fn availability_reasons() {
        let p: Plugin = serde_json::from_value(json!({
            "id": "demo", "version": "1.0.0",
            "panel": {"layouts": {"t": {"label": {"en": "T"}, "source": "x"}}}
        }))
        .unwrap();
        let mut off = p.clone();
        off.id = "off".into();
        let a = Available::new([(p.clone(), true), (off, false)], &[]);
        assert!(a.panel("demo").unwrap().is_some());
        assert!(a.panel("off").unwrap_err().contains("disabled"));
        assert!(a.panel("gone").unwrap_err().contains("not installed"));
        let mut shipped = p.clone();
        shipped.id = "gone".into();
        assert!(Available::new([], &[shipped]).panel("gone").is_ok());
        // A shipped copy of an installed, disabled plugin does not enable it.
        let mut installed_off = p.clone();
        installed_off.id = "off".into();
        let a = Available::new([(installed_off.clone(), false)], &[installed_off]);
        assert!(a.panel("off").unwrap_err().contains("disabled"));
    }
}
