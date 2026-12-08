//! How an item is named where another item shows it: in a relation picker,
//! a relation chip, a one-to-many list or a table cell.
//!
//! Three places choose the fields that name an item, most specific first:
//! - a relation field's interface options `display_fields` (a list of the
//!   related collection's fields) or `display_template` (`{{name}} – {{sku}}`);
//! - the related collection's `meta.presentation` (`display`, per audience);
//! - the related collection's `meta.display_template`.
//!
//! A named field must be something the panel can print as text: a column of
//! the collection (translatable ones read in the reader's content language),
//! or `id`, `created_at`, `updated_at`. Lists (o2m, m2m), JSON and encrypted
//! fields are refused. These are presentation only; what a reader sees is
//! still cut to the fields their policies let them read.
//!
//! Field renames are followed and deleted fields dropped, also across
//! collections: renaming `customers.name` rewrites the option of every
//! relation field, in any collection, that points at `customers`.

use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::preview::{Part, parse};
use crate::schema::{Collection, Field, FieldType};

/// Most fields one item may be named by.
pub const MAX_FIELDS: usize = 5;
/// Longest template, in characters.
pub const MAX_TEMPLATE: usize = 255;
/// Interface options of relation editors that name fields of the related collection.
pub const FIELDS_OPTION: &str = "display_fields";
pub const TEMPLATE_OPTION: &str = "display_template";

const SYSTEM: [&str; 3] = ["id", "created_at", "updated_at"];

/// The message of a configuration error, without its kind (for nesting).
pub(crate) fn message(e: CoreError) -> String {
    match e {
        CoreError::InvalidConfig(m) => m,
        e => e.to_string(),
    }
}

fn bad(m: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(format!("display: {}", m.into()))
}

/// Whether `name` can name an item of `c`.
pub fn fits(c: &Collection, name: &str) -> bool {
    match c.find_field(name) {
        Some(f) => {
            !f.is_alias() && !matches!(f.kind, FieldType::Json | FieldType::Encrypted | FieldType::Alias)
        }
        None => SYSTEM.contains(&name) && c.has_system_column(name),
    }
}

/// The placeholders of a template, or an error when it is malformed.
pub fn slots(template: &str) -> CoreResult<Vec<&str>> {
    let parts = parse(template).map_err(|_| bad("every `{{` needs a matching `}}`"))?;
    Ok(parts
        .into_iter()
        .filter_map(|p| match p {
            Part::Slot(s) => Some(s),
            Part::Text(_) => None,
        })
        .collect())
}

/// Checks a template against the collection whose items it names.
pub fn check_template(c: &Collection, template: &str) -> CoreResult<()> {
    if template.chars().count() > MAX_TEMPLATE {
        return Err(bad(format!("a template is at most {MAX_TEMPLATE} characters")));
    }
    if template.chars().any(char::is_control) {
        return Err(bad("a template cannot hold control characters"));
    }
    let names = slots(template)?;
    if names.is_empty() {
        return Err(bad("a template needs at least one `{{field}}`"));
    }
    for n in names {
        if !fits(c, n) {
            return Err(bad(format!("`{{{{{n}}}}}` is not a field `{}` can be named by", c.name)));
        }
    }
    Ok(())
}

/// Checks a list of fields that name an item of `c`.
pub fn check_fields(c: &Collection, names: &[String]) -> CoreResult<()> {
    if names.len() > MAX_FIELDS {
        return Err(bad(format!("at most {MAX_FIELDS} fields")));
    }
    for (i, n) in names.iter().enumerate() {
        if names[..i].contains(n) {
            return Err(bad(format!("`{n}` is listed twice")));
        }
        if !fits(c, n) {
            return Err(bad(format!("`{n}` is not a field `{}` can be named by", c.name)));
        }
    }
    Ok(())
}

/// Shape of the `display_fields` option, before the related collection is known.
pub(crate) fn fields_shape(v: &Value) -> Result<(), String> {
    let a = v.as_array().ok_or("expected a list of field names")?;
    if a.is_empty() || a.len() > MAX_FIELDS {
        return Err(format!("1-{MAX_FIELDS} fields"));
    }
    for (i, x) in a.iter().enumerate() {
        let s = x.as_str().ok_or("expected a list of field names")?;
        crate::ident::Ident::parse(s).map_err(|e| e.to_string())?;
        if a[..i].contains(x) {
            return Err(format!("`{s}` is listed twice"));
        }
    }
    Ok(())
}

/// Shape of the `display_template` option, before the related collection is known.
pub(crate) fn template_shape(v: &Value) -> Result<(), String> {
    let s = v.as_str().ok_or("expected text")?;
    if s.chars().count() > MAX_TEMPLATE {
        return Err(format!("at most {MAX_TEMPLATE} characters"));
    }
    let names = slots(s).map_err(|e| e.to_string())?;
    if names.is_empty() {
        return Err("needs at least one `{{field}}`".into());
    }
    Ok(())
}

fn option_names(field: &Field) -> Vec<String> {
    field
        .meta
        .options
        .get(FIELDS_OPTION)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn option_template(field: &Field) -> Option<&str> {
    field.meta.options.get(TEMPLATE_OPTION).and_then(Value::as_str)
}

/// Checks a relation field's display options against its related collection.
pub fn check_field(field: &Field, target: &Collection) -> CoreResult<()> {
    let prefix = |e: CoreError| CoreError::InvalidConfig(format!("`{}`: {}", field.name, message(e)));
    check_fields(target, &option_names(field)).map_err(prefix)?;
    if let Some(t) = option_template(field) {
        check_template(target, t).map_err(prefix)?;
    }
    Ok(())
}

/// A template with `from` renamed to `to`; malformed templates are left as they are.
pub fn rename_in_template(template: &str, from: &str, to: &str) -> String {
    let Ok(parts) = parse(template) else {
        return template.to_owned();
    };
    let mut out = String::with_capacity(template.len());
    for part in parts {
        match part {
            Part::Text(s) => out.push_str(s),
            Part::Slot(name) => {
                out.push_str("{{");
                out.push_str(if name == from { to } else { name });
                out.push_str("}}");
            }
        }
    }
    out
}

/// Renames `from` to `to` in a list of names.
pub fn rename_in(names: &mut [String], from: &str, to: &str) {
    names.iter_mut().filter(|n| *n == from).for_each(|n| *n = to.to_owned());
}

/// After `target.from` was renamed to `to`: rewrites the display options of
/// `c`'s relation fields that point at `target`, and, when `c` is the
/// target, its own `display_template` and presentation. True when anything
/// changed.
pub fn follow_rename(c: &mut Collection, target: &str, from: &str, to: &str) -> bool {
    let before = c.clone();
    for f in c.fields.iter_mut() {
        if f.relation.as_ref().is_none_or(|r| r.related().as_str() != target) {
            continue;
        }
        let Some(opts) = f.meta.options.as_object_mut() else {
            continue;
        };
        if let Some(Value::Array(a)) = opts.get_mut(FIELDS_OPTION) {
            for v in a.iter_mut() {
                if v.as_str() == Some(from) {
                    *v = Value::String(to.to_owned());
                }
            }
        }
        if let Some(Value::String(t)) = opts.get_mut(TEMPLATE_OPTION) {
            *t = rename_in_template(t, from, to);
        }
    }
    if c.name.as_str() == target {
        if let Some(t) = c.meta.display_template.as_mut() {
            *t = rename_in_template(t, from, to);
        }
        if let Some(p) = c.meta.presentation.as_mut() {
            crate::layout::follow_presentation_rename(p, from, to);
        }
    }
    *c != before
}

/// Drops display options of `c`'s relation fields that no longer fit their
/// related collection (found through `lookup`; `c` itself for a relation to
/// its own collection), and its own `display_template` when that no longer
/// fits. True when anything changed.
pub fn reconcile<'a>(c: &mut Collection, lookup: impl Fn(&str) -> Option<&'a Collection>) -> bool {
    let before = c.clone();
    for i in 0..c.fields.len() {
        let Some(target_name) = c.fields[i].relation.as_ref().map(|r| r.related().to_string()) else {
            continue;
        };
        let target = if target_name == c.name.as_str() { Some(before.clone()) } else { lookup(&target_name).cloned() };
        let Some(target) = target else {
            continue;
        };
        let f = &mut c.fields[i];
        let Some(opts) = f.meta.options.as_object_mut() else {
            continue;
        };
        if let Some(Value::Array(a)) = opts.get_mut(FIELDS_OPTION) {
            a.retain(|v| v.as_str().is_some_and(|n| fits(&target, n)));
            if a.is_empty() {
                opts.remove(FIELDS_OPTION);
            }
        }
        if opts
            .get(TEMPLATE_OPTION)
            .and_then(Value::as_str)
            .is_some_and(|t| check_template(&target, t).is_err())
        {
            opts.remove(TEMPLATE_OPTION);
        }
    }
    if c.meta.display_template.as_deref().is_some_and(|t| check_template(&before, t).is_err()) {
        c.meta.display_template = None;
    }
    crate::layout::reconcile_presentation(c);
    *c != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn customers() -> Collection {
        serde_json::from_value(json!({
            "name": "customers",
            "meta": {"display_template": "{{name}} ({{phone}})"},
            "fields": [
                {"name": "name", "type": "string", "translations": {"required": ["ar"]}},
                {"name": "phone", "type": "string", "nullable": true},
                {"name": "joined", "type": "date", "nullable": true},
                {"name": "extra", "type": "json", "nullable": true},
                {"name": "secret", "type": "encrypted", "nullable": true},
                {"name": "orders", "type": "alias", "relation": {"kind": "o2m", "collection": "orders", "field": "customer"}},
                {"name": "referrer", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "customers"}}
            ]
        }))
        .unwrap()
    }

    fn orders(options: Value) -> Collection {
        serde_json::from_value(json!({
            "name": "orders",
            "fields": [
                {"name": "number", "type": "string"},
                {"name": "customer", "type": "big_integer", "nullable": true,
                 "relation": {"kind": "m2o", "collection": "customers"},
                 "meta": {"interface": "m2o", "options": options}}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn names_plain_and_translatable_fields_only() {
        let c = customers();
        check_fields(&c, &["name".into(), "joined".into(), "id".into(), "referrer".into()]).unwrap();
        check_template(&c, "{{name}} – {{phone}} #{{ id }}").unwrap();
        for bad in ["extra", "secret", "orders", "nope", "deleted_at"] {
            assert!(check_fields(&c, &[bad.into()]).is_err(), "{bad}");
            assert!(check_template(&c, &format!("{{{{{bad}}}}}")).is_err(), "{bad}");
        }
        assert!(check_fields(&c, &["name".into(), "name".into()]).is_err());
        let six: Vec<String> = ["name", "phone", "joined", "id", "created_at", "updated_at"].map(String::from).into();
        assert!(check_fields(&c, &six).is_err());
        assert!(check_template(&c, "no fields").is_err());
        assert!(check_template(&c, "{{name").is_err());
        assert!(check_template(&c, "{{name}}\n").is_err());
        assert!(check_template(&c, &format!("{{{{name}}}}{}", "x".repeat(MAX_TEMPLATE))).is_err());
    }

    #[test]
    fn option_shapes() {
        assert!(fields_shape(&json!(["name", "phone"])).is_ok());
        for bad in [json!([]), json!("name"), json!(["Name"]), json!(["a", "a"]), json!([1]), json!(["a", "b", "c", "d", "e", "f"])] {
            assert!(fields_shape(&bad).is_err(), "{bad}");
        }
        assert!(template_shape(&json!("{{a}} {{b}}")).is_ok());
        for bad in [json!("plain"), json!("{{a"), json!(3)] {
            assert!(template_shape(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_field_is_checked_against_its_related_collection() {
        let target = customers();
        let ok = orders(json!({"display_fields": ["name", "phone"], "display_template": "{{name}}"}));
        check_field(ok.find_field("customer").unwrap(), &target).unwrap();
        let wrong = orders(json!({"display_fields": ["number"]}));
        assert!(check_field(wrong.find_field("customer").unwrap(), &target).is_err());
        let wrong = orders(json!({"display_template": "{{extra}}"}));
        assert!(check_field(wrong.find_field("customer").unwrap(), &target).is_err());
    }

    #[test]
    fn renames_reach_every_collection_pointing_at_the_target() {
        let mut o = orders(json!({"display_fields": ["name", "phone"], "display_template": "{{phone}}: {{name}}"}));
        assert!(follow_rename(&mut o, "customers", "phone", "mobile"));
        let opts = &o.find_field("customer").unwrap().meta.options;
        assert_eq!(opts["display_fields"], json!(["name", "mobile"]));
        assert_eq!(opts["display_template"], json!("{{mobile}}: {{name}}"));
        // A rename in another collection leaves it alone.
        assert!(!follow_rename(&mut o, "products", "name", "title"));
        // The target's own template follows.
        let mut c = customers();
        follow_rename(&mut c, "customers", "phone", "mobile");
        assert_eq!(c.meta.display_template.as_deref(), Some("{{name}} ({{mobile}})"));
    }

    #[test]
    fn reconcile_drops_what_no_longer_fits() {
        let mut target = customers();
        target.fields.retain(|f| f.name.as_str() != "phone");
        let mut o = orders(json!({"display_fields": ["name", "phone"], "display_template": "{{phone}}", "control": "select"}));
        assert!(reconcile(&mut o, |n| (n == "customers").then_some(&target)));
        assert_eq!(o.find_field("customer").unwrap().meta.options, json!({"display_fields": ["name"], "control": "select"}));
        // All gone: the key goes too.
        let mut o = orders(json!({"display_fields": ["phone"]}));
        reconcile(&mut o, |n| (n == "customers").then_some(&target));
        assert_eq!(o.find_field("customer").unwrap().meta.options, json!({}));
        // The target's own template.
        reconcile(&mut target, |_| None);
        assert_eq!(target.meta.display_template, None);
        // Nothing to do.
        let t2 = customers();
        let mut o = orders(json!({"display_fields": ["name"]}));
        assert!(!reconcile(&mut o, |n| (n == "customers").then_some(&t2)));
    }

    #[test]
    fn self_relations_use_the_collection_itself() {
        let mut c = customers();
        c.fields.iter_mut().find(|f| f.name.as_str() == "referrer").unwrap().meta =
            serde_json::from_value(json!({"interface": "m2o", "options": {"display_fields": ["name", "phone"]}})).unwrap();
        c.fields.iter_mut().find(|f| f.name.as_str() == "name").unwrap().name = crate::ident::Ident::parse("full_name").unwrap();
        follow_rename(&mut c, "customers", "name", "full_name");
        assert_eq!(c.find_field("referrer").unwrap().meta.options["display_fields"], json!(["full_name", "phone"]));
        c.fields.retain(|f| f.name.as_str() != "phone");
        reconcile(&mut c, |_| None);
        assert_eq!(c.find_field("referrer").unwrap().meta.options["display_fields"], json!(["full_name"]));
    }
}
