//! Rich text documents: the JSON tree the panel's editor writes
//! (ProseMirror / Tiptap shape), checked against a fixed schema.
//!
//! A document is stored as data, never as HTML, so the API hands out no
//! markup to trust. The check still keeps the tree small and plain:
//! - only known nodes, marks and attributes (`null` attributes are fine);
//! - links are `http(s)`, `mailto` or site-relative; images are `http(s)`
//!   or site-relative (`/api/v1/assets/...`); never `javascript:` or `data:`;
//! - limits on depth, node count and text length.
//!
//! Renderers (the SDK's `renderRichText`) escape every text and attribute.

use serde_json::{Map, Value};

/// Deepest nesting of nodes.
pub const MAX_DEPTH: usize = 24;
/// Most nodes in one document.
pub const MAX_NODES: usize = 20_000;
/// Most characters of text in one document.
pub const MAX_TEXT: usize = 500_000;

/// Where a node may stand.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// Inside the document, a quote or a list item.
    Block,
    /// Inside a paragraph or heading.
    Inline,
    /// Inside a list.
    ListItem,
    /// Inside a code block: plain text only.
    Code,
}

struct Walk {
    nodes: usize,
    text: usize,
}

fn err<T>(m: impl Into<String>) -> Result<T, String> {
    Err(m.into())
}

/// Checks a rich text document. The error says what is wrong in plain words.
pub fn check_doc(v: &Value) -> Result<(), String> {
    let o = v.as_object().ok_or("expected a rich text document")?;
    if o.get("type").and_then(Value::as_str) != Some("doc") {
        return err("a rich text document has type `doc`");
    }
    if o.keys().any(|k| k != "type" && k != "content") {
        return err("a document has type and content only");
    }
    let mut w = Walk { nodes: 0, text: 0 };
    children(o, Place::Block, 1, &mut w)
}

fn children(
    o: &Map<String, Value>,
    place: Place,
    depth: usize,
    w: &mut Walk,
) -> Result<(), String> {
    let Some(c) = o.get("content") else {
        return Ok(());
    };
    let a = c.as_array().ok_or("content is a list of nodes")?;
    a.iter().try_for_each(|n| node(n, place, depth, w))
}

fn node(v: &Value, place: Place, depth: usize, w: &mut Walk) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return err(format!("nested deeper than {MAX_DEPTH} levels"));
    }
    w.nodes += 1;
    if w.nodes > MAX_NODES {
        return err(format!("more than {MAX_NODES} nodes"));
    }
    let o = v.as_object().ok_or("each node is an object")?;
    let kind = o
        .get("type")
        .and_then(Value::as_str)
        .ok_or("each node has a type")?;
    let (allowed_in, inner, keys): (&[Place], Option<Place>, &[&str]) = match kind {
        "paragraph" => (&[Place::Block], Some(Place::Inline), &["textAlign", "dir"]),
        "heading" => (
            &[Place::Block],
            Some(Place::Inline),
            &["level", "textAlign", "dir"],
        ),
        "blockquote" => (&[Place::Block], Some(Place::Block), &["dir"]),
        "bulletList" => (&[Place::Block], Some(Place::ListItem), &["dir"]),
        "orderedList" => (
            &[Place::Block],
            Some(Place::ListItem),
            &["start", "type", "dir"],
        ),
        "listItem" => (&[Place::ListItem], Some(Place::Block), &[]),
        "codeBlock" => (&[Place::Block], Some(Place::Code), &["language"]),
        "horizontalRule" => (&[Place::Block], None, &[]),
        "image" => (
            &[Place::Block, Place::Inline],
            None,
            &["src", "alt", "title", "width", "height"],
        ),
        "hardBreak" => (&[Place::Inline], None, &[]),
        "text" => (&[Place::Inline, Place::Code], None, &[]),
        _ => return err(format!("`{kind}` is not a rich text node")),
    };
    if !allowed_in.contains(&place) {
        return err(format!("`{kind}` cannot stand here"));
    }
    for k in o.keys() {
        let ok = match k.as_str() {
            "type" => true,
            "attrs" => !keys.is_empty(),
            "content" => inner.is_some(),
            "text" | "marks" => kind == "text",
            _ => false,
        };
        if !ok {
            return err(format!("`{kind}` has no `{k}`"));
        }
    }
    if let Some(attrs) = o.get("attrs") {
        let attrs = attrs.as_object().ok_or("attrs is an object")?;
        for (k, v) in attrs {
            if !keys.contains(&k.as_str()) {
                return err(format!("`{kind}` has no attribute `{k}`"));
            }
            if !v.is_null() {
                attr(kind, k, v)?;
            }
        }
    }
    if kind == "image"
        && !o
            .get("attrs")
            .and_then(|a| a.get("src"))
            .is_some_and(Value::is_string)
    {
        return err("an image needs a src");
    }
    if kind == "text" {
        let t = o
            .get("text")
            .and_then(Value::as_str)
            .ok_or("a text node has text")?;
        if t.is_empty() {
            return err("a text node is never empty");
        }
        w.text += t.chars().count();
        if w.text > MAX_TEXT {
            return err(format!("more than {MAX_TEXT} characters of text"));
        }
        if let Some(m) = o.get("marks") {
            if place == Place::Code {
                return err("code block text has no marks");
            }
            marks(m)?;
        }
        return Ok(());
    }
    match inner {
        Some(p) => children(o, p, depth + 1, w),
        None => Ok(()),
    }
}

fn attr(kind: &str, k: &str, v: &Value) -> Result<(), String> {
    let ok = match k {
        "level" => v.as_u64().is_some_and(|n| (1..=6).contains(&n)),
        "start" => v.as_u64().is_some_and(|n| n <= 1_000_000),
        "type" => v
            .as_str()
            .is_some_and(|s| matches!(s, "1" | "a" | "A" | "i" | "I")),
        "textAlign" => v.as_str().is_some_and(|s| {
            matches!(s, "left" | "right" | "center" | "justify" | "start" | "end")
        }),
        "dir" => v
            .as_str()
            .is_some_and(|s| matches!(s, "ltr" | "rtl" | "auto")),
        "language" => v.as_str().is_some_and(|s| {
            !s.is_empty()
                && s.len() <= 32
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'+' | b'#' | b'_'))
        }),
        "src" => v
            .as_str()
            .is_some_and(|s| s.len() <= 2048 && safe_url(s, false)),
        "alt" | "title" => v.as_str().is_some_and(|s| s.chars().count() <= 500),
        "width" | "height" => v.as_u64().is_some_and(|n| (1..=10_000).contains(&n)),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        err(format!("`{kind}` has a bad `{k}`"))
    }
}

fn marks(v: &Value) -> Result<(), String> {
    let a = v.as_array().ok_or("marks is a list")?;
    if a.len() > 8 {
        return err("too many marks on one text");
    }
    for m in a {
        let o = m.as_object().ok_or("each mark is an object")?;
        let kind = o
            .get("type")
            .and_then(Value::as_str)
            .ok_or("each mark has a type")?;
        let keys: &[&str] = match kind {
            "bold" | "italic" | "underline" | "strike" | "code" | "subscript" | "superscript" => {
                &[]
            }
            "link" => &["href", "target", "rel", "class", "title"],
            _ => return err(format!("`{kind}` is not a rich text mark")),
        };
        if o.keys()
            .any(|k| k != "type" && (k != "attrs" || keys.is_empty()))
        {
            return err(format!("mark `{kind}` has type and attrs only"));
        }
        let attrs = o
            .get("attrs")
            .map(|a| a.as_object().ok_or("attrs is an object"))
            .transpose()?;
        if kind == "link" {
            let attrs = attrs.ok_or("a link needs an href")?;
            for (k, v) in attrs {
                let ok = match k.as_str() {
                    "href" => v
                        .as_str()
                        .is_some_and(|s| s.len() <= 2048 && safe_url(s, true)),
                    "target" => {
                        v.is_null() || v.as_str().is_some_and(|s| matches!(s, "_blank" | "_self"))
                    }
                    "rel" => {
                        v.is_null()
                            || v.as_str().is_some_and(|s| {
                                s.len() <= 100
                                    && s.bytes().all(|b| b.is_ascii_lowercase() || b == b' ')
                            })
                    }
                    "class" => v.is_null(),
                    "title" => v.is_null() || v.as_str().is_some_and(|s| s.chars().count() <= 500),
                    _ => false,
                };
                if !ok {
                    return err(format!("link has a bad `{k}`"));
                }
            }
            if !attrs.get("href").is_some_and(Value::is_string) {
                return err("a link needs an href");
            }
        }
    }
    Ok(())
}

/// `http(s)://host…`, a site path (`/x`, not `//x`), or with `mail` also
/// `mailto:`. No control characters, spaces or backslashes anywhere.
fn safe_url(s: &str, mail: bool) -> bool {
    if s.chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    if mail && lower.starts_with("mailto:") {
        return s.len() > 7;
    }
    (s.starts_with('/') && !s.starts_with("//")) || (mail && s.starts_with('#') && s.len() > 1)
}

/// The document's text, blocks on their own lines: for excerpts and search.
pub fn plain_text(v: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => out.push_str(v.get("text").and_then(Value::as_str).unwrap_or("")),
            "hardBreak" => out.push('\n'),
            _ => {
                for c in v
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    walk(c, out);
                }
                if matches!(kind, "paragraph" | "heading" | "codeBlock") && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
        }
    }
    let mut out = String::new();
    walk(v, &mut out);
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(content: Value) -> Value {
        json!({"type": "doc", "content": content})
    }

    fn para(text: &str) -> Value {
        json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
    }

    #[test]
    fn editor_output_passes() {
        let d = doc(json!([
            {"type": "heading", "attrs": {"level": 2, "textAlign": null}, "content": [{"type": "text", "text": "عنوان"}]},
            {"type": "paragraph", "attrs": {"textAlign": "right", "dir": "rtl"}, "content": [
                {"type": "text", "text": "رابط", "marks": [{"type": "bold"}, {"type": "link", "attrs": {"href": "https://majan.dev/x?a=1", "target": "_blank", "rel": "noopener noreferrer nofollow", "class": null}}]},
                {"type": "hardBreak"},
                {"type": "text", "text": "mail", "marks": [{"type": "link", "attrs": {"href": "mailto:a@b.io"}}]}
            ]},
            {"type": "bulletList", "content": [{"type": "listItem", "content": [para("a")]}]},
            {"type": "orderedList", "attrs": {"start": 3, "type": null}, "content": [{"type": "listItem", "content": [para("b")]}]},
            {"type": "blockquote", "content": [para("q")]},
            {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [{"type": "text", "text": "fn main() {}"}]},
            {"type": "horizontalRule"},
            {"type": "image", "attrs": {"src": "/api/v1/assets/7?width=800", "alt": "صورة", "title": null}},
            {"type": "paragraph"}
        ]));
        check_doc(&d).unwrap();
        check_doc(&doc(json!([]))).unwrap();
        check_doc(&json!({"type": "doc"})).unwrap();
        assert_eq!(plain_text(&d).lines().next(), Some("عنوان"));
    }

    #[test]
    fn unsafe_and_unknown_shapes_fail() {
        let link = |href: &str| {
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": [{"type": "link", "attrs": {"href": href}}]}]}]),
            )
        };
        for href in [
            "javascript:alert(1)",
            "JAVASCRIPT:x",
            "data:text/html,x",
            "//evil.io",
            "java\tscript:x",
            "vbscript:x",
            "https://",
            "http:///x",
            " https://a.io",
            "\\\\evil",
        ] {
            assert!(check_doc(&link(href)).is_err(), "{href}");
        }
        for href in ["https://a.io", "/page", "#top", "mailto:x@y.z"] {
            assert!(check_doc(&link(href)).is_ok(), "{href}");
        }
        let img = |src: &str| doc(json!([{"type": "image", "attrs": {"src": src}}]));
        assert!(check_doc(&img("data:image/svg+xml,<svg>")).is_err());
        assert!(check_doc(&img("mailto:a@b.c")).is_err());
        assert!(check_doc(&img("https://cdn.io/a.png")).is_ok());
        assert!(
            check_doc(&doc(json!([{"type": "image", "attrs": {"alt": "x"}}]))).is_err(),
            "no src"
        );

        for bad in [
            json!("<p>html</p>"),
            json!({"type": "paragraph"}),
            json!({"type": "doc", "content": [], "html": "<b>"}),
            doc(json!([{"type": "script", "content": []}])),
            doc(json!([{"type": "text", "text": "loose"}])),
            doc(json!([{"type": "listItem", "content": []}])),
            doc(json!([{"type": "paragraph", "attrs": {"onclick": "x"}}])),
            doc(json!([{"type": "paragraph", "attrs": {"style": "x"}}])),
            doc(json!([{"type": "heading", "attrs": {"level": 9}}])),
            doc(json!([{"type": "paragraph", "content": [{"type": "text", "text": ""}]}])),
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": [{"type": "font", "attrs": {}}]}]}]),
            ),
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": [{"type": "link", "attrs": {"href": "https://a.io", "class": "evil"}}]}]}]),
            ),
            doc(
                json!([{"type": "codeBlock", "content": [{"type": "text", "text": "x", "marks": [{"type": "bold"}]}]}]),
            ),
            doc(json!([{"type": "codeBlock", "attrs": {"language": "x\" onload"}}])),
            doc(json!([{"type": "horizontalRule", "content": []}])),
        ] {
            assert!(check_doc(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn limits_hold() {
        let mut v = para("x");
        for _ in 0..MAX_DEPTH {
            v = json!({"type": "blockquote", "content": [v]});
        }
        assert!(check_doc(&doc(json!([v]))).is_err(), "too deep");
        let many: Vec<Value> = (0..=MAX_NODES)
            .map(|_| json!({"type": "horizontalRule"}))
            .collect();
        assert!(
            check_doc(&doc(Value::Array(many))).is_err(),
            "too many nodes"
        );
        assert!(
            check_doc(&doc(json!([para(&"x".repeat(MAX_TEXT + 1))]))).is_err(),
            "too long"
        );
    }
}
