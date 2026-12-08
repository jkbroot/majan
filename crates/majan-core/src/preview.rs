//! Live preview: a collection's `meta.preview_url` is a URL template such as
//! `https://site.test/posts/{{slug}}?preview={{token}}`. The panel renders it
//! for one item and shows the page beside the form.
//!
//! Rules:
//! - only `http(s)` URLs; the scheme and host are fixed text, so an item's
//!   values can never send the preview token to another site;
//! - placeholders name a plain column (no relation, no translation) or one of
//!   `id`, `token`, `version`, `locale`;
//! - every value is percent-encoded when the URL is rendered, so a value can
//!   not add path segments, query keys or a fragment.

use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::schema::{Collection, FieldType};

/// Placeholders every template may use besides field names.
pub const BUILT_IN: [&str; 4] = ["id", "token", "version", "locale"];

const MAX_LEN: usize = 2048;

/// One piece of a parsed template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    Text(&'a str),
    Slot(&'a str),
}

fn bad(m: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(format!("preview URL: {}", m.into()))
}

pub(crate) fn parse(template: &str) -> CoreResult<Vec<Part<'_>>> {
    let mut parts = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            parts.push(Part::Text(&rest[..open]));
        }
        let after = &rest[open + 2..];
        let close = after
            .find("}}")
            .ok_or_else(|| bad("a `{{` has no matching `}}`"))?;
        parts.push(Part::Slot(after[..close].trim()));
        rest = &after[close + 2..];
    }
    if rest.contains("}}") {
        return Err(bad("a `}}` has no matching `{{`"));
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest));
    }
    Ok(parts)
}

/// Whether `name` can fill a placeholder of `c`.
fn slot_fits(c: &Collection, name: &str) -> bool {
    if BUILT_IN.contains(&name) {
        return true;
    }
    c.find_field(name).is_some_and(|f| {
        f.relation.is_none()
            && f.translations.is_none()
            && !matches!(f.kind, FieldType::Alias | FieldType::Json | FieldType::Encrypted)
    })
}

/// Checks a template against its collection.
pub fn check(c: &Collection, template: &str) -> CoreResult<()> {
    if template.len() > MAX_LEN {
        return Err(bad(format!("longer than {MAX_LEN} characters")));
    }
    if template
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(bad("spaces and control characters are not allowed"));
    }
    let lower = template.to_ascii_lowercase();
    let scheme = if lower.starts_with("https://") {
        "https://"
    } else if lower.starts_with("http://") {
        "http://"
    } else {
        return Err(bad("must start with https:// or http://"));
    };
    let parts = parse(template)?;
    // The origin is fixed text: everything up to the first `/`, `?` or `#`
    // after the scheme must come before the first placeholder.
    let Some(Part::Text(head)) = parts.first() else {
        return Err(bad("must start with the site address"));
    };
    let authority_end = template[scheme.len()..]
        .find(['/', '?', '#'])
        .map(|i| i + scheme.len());
    match authority_end {
        Some(end) if end <= head.len() => {}
        None if parts.len() == 1 => {}
        _ => return Err(bad("the site address cannot contain placeholders")),
    }
    let host = &template[scheme.len()..authority_end.unwrap_or(template.len())];
    if host.is_empty() || host.contains('@') || host.contains('\\') {
        return Err(bad("the site address is invalid"));
    }
    for part in &parts {
        if let Part::Slot(name) = part {
            if !slot_fits(c, name) {
                return Err(bad(format!(
                    "`{{{{{name}}}}}` is not a plain field of the collection"
                )));
            }
        }
    }
    Ok(())
}

/// The origin (`scheme://host[:port]`) of a checked template, which the
/// panel compares with the origin of messages from the preview frame.
pub fn origin(template: &str) -> Option<String> {
    let scheme_end = template.find("://")? + 3;
    let end = template[scheme_end..]
        .find(['/', '?', '#', '{'])
        .map_or(template.len(), |i| i + scheme_end);
    Some(template[..end].to_ascii_lowercase())
}

fn encode(value: &str, out: &mut String) {
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

/// What a rendered URL is built from.
pub struct Values<'a> {
    pub item: &'a Map<String, Value>,
    pub token: &'a str,
    pub version: Option<&'a str>,
    pub locale: Option<&'a str>,
}

/// Renders a checked template. Missing and null values render empty.
pub fn render(template: &str, v: &Values<'_>) -> CoreResult<String> {
    let mut out = String::with_capacity(template.len() + 64);
    for part in parse(template)? {
        match part {
            Part::Text(t) => out.push_str(t),
            Part::Slot(name) => {
                let value = match name {
                    "token" => Some(v.token.to_owned()),
                    "version" => v.version.map(str::to_owned),
                    "locale" => v.locale.map(str::to_owned),
                    _ => match v.item.get(name) {
                        Some(Value::String(s)) => Some(s.clone()),
                        Some(Value::Number(n)) => Some(n.to_string()),
                        Some(Value::Bool(b)) => Some(b.to_string()),
                        _ => None,
                    },
                };
                if let Some(value) = value {
                    encode(&value, &mut out);
                }
            }
        }
    }
    Ok(out)
}

/// Follows a field rename in the collection's template.
pub fn follow_rename(c: &mut Collection, from: &str, to: &str) {
    let Some(t) = c.meta.preview_url.as_mut() else {
        return;
    };
    let Ok(parts) = parse(t) else {
        return;
    };
    let mut out = String::with_capacity(t.len());
    for part in parts {
        match part {
            Part::Text(s) => out.push_str(s),
            Part::Slot(name) if name == from => {
                out.push_str("{{");
                out.push_str(to);
                out.push_str("}}");
            }
            Part::Slot(name) => {
                out.push_str("{{");
                out.push_str(name);
                out.push_str("}}");
            }
        }
    }
    *t = out;
}

/// Drops a template that no longer fits, for example after one of its
/// fields was deleted or became translatable.
pub fn reconcile(c: &mut Collection) {
    if c.meta
        .preview_url
        .as_deref()
        .is_some_and(|t| check(c, t).is_err())
    {
        c.meta.preview_url = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn posts() -> Collection {
        serde_json::from_value(json!({
            "name": "posts",
            "fields": [
                {"name": "slug", "type": "string"},
                {"name": "title", "type": "string", "translations": {"required": ["ar"]}},
                {"name": "data", "type": "json"},
                {"name": "rank", "type": "integer"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn checks_templates() {
        let c = posts();
        for ok in [
            "https://site.test/posts/{{slug}}?preview={{token}}",
            "http://localhost:3000/p/{{id}}?v={{version}}&l={{locale}}&r={{rank}}",
            "https://site.test",
            "https://site.test?t={{token}}",
        ] {
            assert!(check(&c, ok).is_ok(), "{ok}");
        }
        for bad in [
            "ftp://site.test/{{slug}}",
            "javascript:alert(1)",
            "https://{{slug}}.site.test/",
            "https://site.test{{slug}}",
            "https://{{slug}}",
            "https://user@site.test/",
            "https:///x",
            "https://site.test/{{title}}",
            "https://site.test/{{data}}",
            "https://site.test/{{nope}}",
            "https://site.test/{{slug}",
            "https://site.test/ {{slug}}",
            "https://site.test/}}",
        ] {
            assert!(check(&c, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn renders_encoded_values() {
        let item = json!({"id": 7, "slug": "مرحبا/../x?y=1#z", "rank": null})
            .as_object()
            .unwrap()
            .clone();
        let url = render(
            "https://site.test/p/{{slug}}?id={{id}}&t={{token}}&v={{version}}&r={{rank}}",
            &Values {
                item: &item,
                token: "ab12",
                version: Some("draft 1"),
                locale: None,
            },
        )
        .unwrap();
        assert_eq!(
            url,
            "https://site.test/p/%D9%85%D8%B1%D8%AD%D8%A8%D8%A7%2F..%2Fx%3Fy%3D1%23z?id=7&t=ab12&v=draft%201&r="
        );
    }

    #[test]
    fn origin_of_templates() {
        assert_eq!(
            origin("https://Site.test:8443/p/{{slug}}").as_deref(),
            Some("https://site.test:8443")
        );
        assert_eq!(
            origin("http://localhost:3000?t={{token}}").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(
            origin("https://site.test").as_deref(),
            Some("https://site.test")
        );
    }

    #[test]
    fn follows_renames_and_drops_broken_templates() {
        let mut c = posts();
        c.meta.preview_url = Some("https://site.test/{{ slug }}?t={{token}}".into());
        follow_rename(&mut c, "slug", "path");
        assert_eq!(
            c.meta.preview_url.as_deref(),
            Some("https://site.test/{{path}}?t={{token}}")
        );
        c.fields[0].name = crate::ident::Ident::parse("path").unwrap();
        reconcile(&mut c);
        assert!(c.meta.preview_url.is_some());
        c.fields.remove(0);
        reconcile(&mut c);
        assert!(c.meta.preview_url.is_none());
    }
}
