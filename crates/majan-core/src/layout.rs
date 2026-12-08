//! How a collection's items are listed in the panel: a table, cards, a
//! kanban board grouped by a choice field, a calendar by a date field, or a
//! map by a geo point field. A plugin may add its own layouts
//! (`{"type": "extension", "extension": "plugin.name", "options": {...}}`),
//! which the panel draws in a sandboxed frame; they name no fields.
//!
//! The layout is part of the collection's `meta`, so only platform users set
//! it. Each layout names fields of the collection; [`check`] makes sure they
//! exist and suit the layout, and [`follow_rename`] / [`reconcile`] keep the
//! names right when the data model changes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::schema::{Collection, FieldType, Relation, FILES};

/// At most this many table columns.
pub const MAX_COLUMNS: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Layout {
    /// Rows and columns. No columns means the panel picks the first fields.
    Table {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<String>,
    },
    /// A grid of cards with an optional picture.
    Cards {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        /// An m2o field to the files collection.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
    },
    /// One column per choice of `group`; moving a card updates that field.
    Kanban {
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Items placed on the days of `start` (to `end`, when given).
    Calendar {
        start: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Items placed on a map by a `geo_point` field.
    Map {
        field: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A plugin's panel layout (`plugin.name`); `options` is an object the
    /// extension reads. Whether the plugin has it is checked by the server.
    Extension {
        extension: String,
        #[serde(default = "empty_object")]
        options: Value,
    },
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

fn bad(msg: String) -> CoreError {
    CoreError::InvalidConfig(format!("layout: {msg}"))
}

/// A field a layout may show: any field but one-to-many lists, or a system column.
pub(crate) fn shown(c: &Collection, name: &str) -> CoreResult<()> {
    match c.find_field(name) {
        Some(f) if matches!(f.relation, Some(Relation::O2m { .. })) => {
            Err(bad(format!("`{name}` is a one-to-many list and cannot be shown here")))
        }
        Some(_) => Ok(()),
        None if matches!(name, "id" | "created_at" | "updated_at") => Ok(()),
        None => Err(bad(format!("unknown field `{name}`"))),
    }
}

pub(crate) fn date(c: &Collection, name: &str) -> CoreResult<()> {
    let kind = match c.find_field(name) {
        Some(f) if f.translations.is_none() => f.kind,
        Some(_) => return Err(bad(format!("`{name}` is translatable, not a date"))),
        None if matches!(name, "created_at" | "updated_at") => FieldType::DateTime,
        None => return Err(bad(format!("unknown field `{name}`"))),
    };
    match kind {
        FieldType::Date | FieldType::DateTime => Ok(()),
        _ => Err(bad(format!("`{name}` is not a date field"))),
    }
}

pub(crate) fn geo(c: &Collection, name: &str) -> CoreResult<()> {
    match c.find_field(name) {
        Some(f) if f.kind == FieldType::Json && f.meta.interface.as_deref() == Some("geo_point") => Ok(()),
        Some(_) => Err(bad(format!("`{name}` is not a geo point field"))),
        None => Err(bad(format!("unknown field `{name}`"))),
    }
}

/// Checks that every field the layout names exists and suits its role.
pub fn check(c: &Collection, layout: &Layout) -> CoreResult<()> {
    match layout {
        Layout::Table { columns } => {
            if columns.len() > MAX_COLUMNS {
                return Err(bad(format!("at most {MAX_COLUMNS} columns")));
            }
            for (i, col) in columns.iter().enumerate() {
                if columns[..i].contains(col) {
                    return Err(bad(format!("column `{col}` is listed twice")));
                }
                shown(c, col)?;
            }
        }
        Layout::Cards { title, subtitle, image } => {
            for f in [title, subtitle].into_iter().flatten() {
                shown(c, f)?;
            }
            if let Some(name) = image {
                let ok = c.find_field(name).is_some_and(|f| {
                    matches!(&f.relation, Some(Relation::M2o { collection, .. }) if collection.as_str() == FILES)
                });
                if !ok {
                    return Err(bad(format!("`{name}` must be a file field (many-to-one to files)")));
                }
            }
        }
        Layout::Kanban { group, title } => {
            let f = c.find_field(group).ok_or_else(|| bad(format!("unknown field `{group}`")))?;
            let single = matches!(
                f.kind,
                FieldType::String | FieldType::Text | FieldType::Integer | FieldType::BigInteger
            );
            if !single || f.translations.is_some() || f.relation.is_some() || f.rules.choices.is_empty() {
                return Err(bad(format!(
                    "`{group}` must be a text or number field with choices to group by"
                )));
            }
            if f.meta.readonly {
                return Err(bad(format!("`{group}` is read-only, so cards could not move")));
            }
            if let Some(t) = title {
                shown(c, t)?;
            }
        }
        Layout::Calendar { start, end, title } => {
            date(c, start)?;
            if let Some(e) = end {
                if e == start {
                    return Err(bad("the end field must differ from the start field".into()));
                }
                date(c, e)?;
            }
            if let Some(t) = title {
                shown(c, t)?;
            }
        }
        Layout::Map { field, title } => {
            geo(c, field)?;
            if let Some(t) = title {
                shown(c, t)?;
            }
        }
        Layout::Extension { extension, options } => {
            crate::panel_ext::parse_reference(extension).map_err(|e| bad(e.to_string()))?;
            if !options.is_object() {
                return Err(bad("extension options must be an object".into()));
            }
            crate::panel_ext::check_options(options).map_err(|e| bad(e.to_string()))?;
        }
    }
    Ok(())
}

/// Points the layout at a renamed field.
pub fn follow_rename(layout: &mut Layout, from: &str, to: &str) {
    let swap = |s: &mut String| {
        if s == from {
            *s = to.to_owned();
        }
    };
    match layout {
        Layout::Table { columns } => columns.iter_mut().for_each(swap),
        Layout::Cards { title, subtitle, image } => {
            [title, subtitle, image].into_iter().flatten().for_each(swap)
        }
        Layout::Kanban { group, title } => {
            swap(group);
            title.iter_mut().for_each(swap);
        }
        Layout::Calendar { start, end, title } => {
            swap(start);
            [end, title].into_iter().flatten().for_each(swap);
        }
        Layout::Map { field, title } => {
            swap(field);
            title.iter_mut().for_each(swap);
        }
        // Names no fields of the collection.
        Layout::Extension { .. } => {}
    }
}

/// After a field was removed or changed: drops optional references that no
/// longer fit, and the whole layout when its main field no longer fits (the
/// panel then shows the table).
pub fn reconcile(c: &mut Collection) {
    if let Some(layout) = c.meta.layout.take() {
        c.meta.layout = reconciled(c, layout);
    }
    reconcile_presentation(c);
}

/// [`reconcile`] for a layout kept outside the collection (a saved view).
pub fn reconciled(c: &Collection, mut layout: Layout) -> Option<Layout> {
    let fits = |c: &Collection, name: &str| shown(c, name).is_ok();
    match &mut layout {
        Layout::Table { columns } => columns.retain(|n| fits(c, n)),
        Layout::Cards { title, subtitle, image } => {
            for f in [&mut *title, &mut *subtitle] {
                if f.as_deref().is_some_and(|n| !fits(c, n)) {
                    *f = None;
                }
            }
            if let Some(name) = image.clone() {
                let probe = Layout::Cards { title: None, subtitle: None, image: Some(name) };
                if check(c, &probe).is_err() {
                    *image = None;
                }
            }
        }
        Layout::Kanban { title, .. } | Layout::Calendar { title, .. } | Layout::Map { title, .. } => {
            if title.as_deref().is_some_and(|n| !fits(c, n)) {
                *title = None;
            }
            if let Layout::Calendar { start, end, .. } = &mut layout {
                if end.as_deref().is_some_and(|e| e == start.as_str() || date(c, e).is_err()) {
                    *end = None;
                }
            }
        }
        Layout::Extension { .. } => {}
    }
    check(c, &layout).is_ok().then_some(layout)
}

/// How a collection shows by default to each audience: panel staff (and
/// super admins) and app users in the app panel. Presentation only, never a
/// permission: every reader still sees only the fields they may read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff: Option<View>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<View>,
}

/// One audience's defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// Table columns, in order (a saved layout or the reader's own choice wins).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    /// Fields of the item form, in order; empty shows every field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub form: Vec<String>,
    /// Fields that name an item where another item points at it
    /// (`majan_core::display`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub display: Vec<String>,
}

impl View {
    fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.form.is_empty() && self.display.is_empty()
    }
}

fn check_view(c: &Collection, v: &View, who: &str) -> CoreResult<()> {
    let bad = |m: String| CoreError::InvalidConfig(format!("presentation ({who}): {m}"));
    if v.columns.len() > MAX_COLUMNS {
        return Err(bad(format!("at most {MAX_COLUMNS} columns")));
    }
    for (i, col) in v.columns.iter().enumerate() {
        if v.columns[..i].contains(col) {
            return Err(bad(format!("column `{col}` is listed twice")));
        }
        shown(c, col).map_err(|e| bad(crate::display::message(e)))?;
    }
    for (i, f) in v.form.iter().enumerate() {
        if v.form[..i].contains(f) {
            return Err(bad(format!("form field `{f}` is listed twice")));
        }
        if c.find_field(f).is_none() {
            return Err(bad(format!("unknown form field `{f}`")));
        }
    }
    crate::display::check_fields(c, &v.display).map_err(|e| bad(crate::display::message(e)))
}

/// Checks both audiences' defaults against the collection.
pub fn check_presentation(c: &Collection, p: &Presentation) -> CoreResult<()> {
    if let Some(v) = &p.staff {
        check_view(c, v, "staff")?;
    }
    if let Some(v) = &p.app {
        check_view(c, v, "app")?;
    }
    Ok(())
}

/// Points the presentation at a renamed field.
pub fn follow_presentation_rename(p: &mut Presentation, from: &str, to: &str) {
    for v in [&mut p.staff, &mut p.app].into_iter().flatten() {
        for list in [&mut v.columns, &mut v.form, &mut v.display] {
            crate::display::rename_in(list, from, to);
        }
    }
}

/// Drops names that no longer fit; an audience left with nothing goes, and
/// so does a presentation with neither.
pub fn reconcile_presentation(c: &mut Collection) {
    let Some(mut p) = c.meta.presentation.take() else {
        return;
    };
    for slot in [&mut p.staff, &mut p.app] {
        if let Some(v) = slot.as_mut() {
            v.columns.retain(|n| shown(c, n).is_ok());
            v.form.retain(|n| c.find_field(n).is_some());
            v.display.retain(|n| crate::display::fits(c, n));
            if v.is_empty() {
                *slot = None;
            }
        }
    }
    if p.staff.is_some() || p.app.is_some() {
        c.meta.presentation = Some(p);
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
                {"name": "title", "type": "string"},
                {"name": "status", "type": "string", "rules": {"choices": ["draft", "review", "published"]}},
                {"name": "body", "type": "text"},
                {"name": "publish_on", "type": "date", "nullable": true},
                {"name": "ends_at", "type": "date_time", "nullable": true},
                {"name": "cover", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "majan_files"}},
                {"name": "author", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "users"}},
                {"name": "comments", "type": "alias", "relation": {"kind": "o2m", "collection": "comments", "field": "post"}},
                {"name": "name", "type": "string", "translations": {"required": ["ar"]}},
                {"name": "place", "type": "json", "nullable": true, "meta": {"interface": "geo_point"}},
                {"name": "extra", "type": "json", "nullable": true}
            ]
        }))
        .unwrap()
    }

    fn layout(v: serde_json::Value) -> Layout {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn accepts_fitting_fields() {
        let c = posts();
        for l in [
            json!({"type": "table"}),
            json!({"type": "table", "columns": ["title", "author", "created_at"]}),
            json!({"type": "cards", "title": "title", "subtitle": "status", "image": "cover"}),
            json!({"type": "kanban", "group": "status", "title": "title"}),
            json!({"type": "calendar", "start": "publish_on", "end": "ends_at", "title": "name"}),
            json!({"type": "map", "field": "place", "title": "title"}),
            json!({"type": "calendar", "start": "created_at"}),
        ] {
            check(&c, &layout(l.clone())).unwrap_or_else(|e| panic!("{l}: {e}"));
        }
    }

    #[test]
    fn refuses_fields_that_do_not_fit() {
        let c = posts();
        for l in [
            json!({"type": "table", "columns": ["nope"]}),
            json!({"type": "table", "columns": ["title", "title"]}),
            json!({"type": "table", "columns": ["comments"]}),
            json!({"type": "cards", "image": "author"}),
            json!({"type": "cards", "image": "title"}),
            json!({"type": "kanban", "group": "title"}),
            json!({"type": "kanban", "group": "name"}),
            json!({"type": "kanban", "group": "author"}),
            json!({"type": "calendar", "start": "title"}),
            json!({"type": "calendar", "start": "publish_on", "end": "publish_on"}),
            json!({"type": "calendar", "start": "name"}),
            json!({"type": "map", "field": "extra"}),
            json!({"type": "map", "field": "title"}),
            json!({"type": "map", "field": "place", "title": "comments"}),
        ] {
            assert!(check(&c, &layout(l.clone())).is_err(), "{l}");
        }
        let many: Vec<_> = (0..13).map(|_| "title").collect();
        assert!(check(&c, &layout(json!({"type": "table", "columns": many}))).is_err());
        assert!(serde_json::from_value::<Layout>(json!({"type": "map"})).is_err());
        assert!(serde_json::from_value::<Layout>(json!({"type": "kanban", "group": "status", "x": 1})).is_err());
    }

    #[test]
    fn a_read_only_group_cannot_move_cards() {
        let mut c = posts();
        c.fields.iter_mut().find(|f| f.name.as_str() == "status").unwrap().meta.readonly = true;
        assert!(check(&c, &layout(json!({"type": "kanban", "group": "status"}))).is_err());
    }

    #[test]
    fn renames_are_followed() {
        let mut l = layout(json!({"type": "calendar", "start": "publish_on", "end": "ends_at", "title": "publish_on"}));
        follow_rename(&mut l, "publish_on", "go_live");
        assert_eq!(l, layout(json!({"type": "calendar", "start": "go_live", "end": "ends_at", "title": "go_live"})));
        let mut t = layout(json!({"type": "table", "columns": ["a", "b"]}));
        follow_rename(&mut t, "b", "c");
        assert_eq!(t, layout(json!({"type": "table", "columns": ["a", "c"]})));
    }

    #[test]
    fn extension_layouts() {
        let mut c = posts();
        let ext = layout(json!({"type": "extension", "extension": "demo.timeline", "options": {"field": "title"}}));
        check(&c, &ext).unwrap();
        // Options default to an empty object and are always written.
        let bare = layout(json!({"type": "extension", "extension": "demo.timeline"}));
        assert_eq!(
            serde_json::to_value(&bare).unwrap(),
            json!({"type": "extension", "extension": "demo.timeline", "options": {}})
        );
        check(&c, &bare).unwrap();
        for bad in [
            json!({"type": "extension", "extension": "demo"}),
            json!({"type": "extension", "extension": "Demo.x"}),
            json!({"type": "extension", "extension": "majan_x.y"}),
            json!({"type": "extension", "extension": "demo.timeline", "options": [1]}),
            json!({"type": "extension", "extension": "demo.timeline", "options": null}),
            json!({"type": "extension", "extension": "demo.timeline", "options": {"x": "y".repeat(17 * 1024)}}),
        ] {
            assert!(check(&c, &layout(bad.clone())).is_err(), "{bad}");
        }
        assert!(serde_json::from_value::<Layout>(json!({"type": "extension"})).is_err());
        assert!(serde_json::from_value::<Layout>(json!({"type": "extension", "extension": "a.b", "x": 1})).is_err());
        // Renames and field deletes leave it alone.
        let mut l = ext.clone();
        follow_rename(&mut l, "title", "heading");
        assert_eq!(l, ext);
        c.meta.layout = Some(ext.clone());
        c.fields.clear();
        reconcile(&mut c);
        assert_eq!(c.meta.layout, Some(ext));
    }

    #[test]
    fn reconcile_drops_what_no_longer_fits() {
        let mut c = posts();
        c.meta.layout = Some(layout(json!({"type": "cards", "title": "title", "subtitle": "body", "image": "cover"})));
        c.fields.retain(|f| f.name.as_str() != "body" && f.name.as_str() != "cover");
        reconcile(&mut c);
        assert_eq!(c.meta.layout, Some(layout(json!({"type": "cards", "title": "title"}))));

        // The group lost its choices: back to the table (no layout).
        c.meta.layout = Some(layout(json!({"type": "kanban", "group": "status"})));
        c.fields.iter_mut().find(|f| f.name.as_str() == "status").unwrap().rules.choices.clear();
        reconcile(&mut c);
        assert_eq!(c.meta.layout, None);

        c.meta.layout = Some(layout(json!({"type": "calendar", "start": "publish_on", "end": "ends_at"})));
        c.fields.retain(|f| f.name.as_str() != "ends_at");
        reconcile(&mut c);
        assert_eq!(c.meta.layout, Some(layout(json!({"type": "calendar", "start": "publish_on"}))));
    }

    #[test]
    fn presentation_is_checked_followed_and_reconciled() {
        let mut c = posts();
        let p: Presentation = serde_json::from_value(json!({
            "staff": {"columns": ["title", "author", "created_at"], "form": ["title", "body", "comments"], "display": ["title", "status"]},
            "app": {"columns": ["title"], "display": ["name"]}
        }))
        .unwrap();
        check_presentation(&c, &p).unwrap();
        for bad in [
            json!({"staff": {"columns": ["comments"]}}),
            json!({"staff": {"columns": ["title", "title"]}}),
            json!({"app": {"form": ["nope"]}}),
            json!({"app": {"form": ["id"]}}),
            json!({"app": {"form": ["title", "title"]}}),
            json!({"app": {"display": ["extra"]}}),
            json!({"app": {"display": ["comments"]}}),
        ] {
            let p: Presentation = serde_json::from_value(bad.clone()).unwrap();
            assert!(check_presentation(&c, &p).is_err(), "{bad}");
        }
        assert!(serde_json::from_value::<Presentation>(json!({"customers": {}})).is_err());
        assert!(serde_json::from_value::<Presentation>(json!({"app": {"cols": []}})).is_err());

        let mut q = p.clone();
        follow_presentation_rename(&mut q, "title", "heading");
        assert_eq!(q.staff.as_ref().unwrap().columns, ["heading", "author", "created_at"]);
        assert_eq!(q.staff.as_ref().unwrap().display, ["heading", "status"]);
        assert_eq!(q.app.as_ref().unwrap().columns, ["heading"]);

        c.meta.presentation = Some(p);
        c.fields.retain(|f| f.name.as_str() != "title" && f.name.as_str() != "name");
        reconcile_presentation(&mut c);
        let p = c.meta.presentation.clone().unwrap();
        assert_eq!(p.staff.unwrap().form, ["body", "comments"]);
        // The app view named only removed fields: it goes.
        assert_eq!(p.app, None);
        c.fields.clear();
        reconcile_presentation(&mut c);
        // System columns stay.
        assert_eq!(c.meta.presentation.unwrap().staff.unwrap(), View { columns: vec!["created_at".into()], ..Default::default() });
    }
}
