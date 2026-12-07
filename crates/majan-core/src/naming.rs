//! Naming conventions for relations, following Laravel (Eloquent):
//!
//! | Relation | Field | Other side |
//! |---|---|---|
//! | m2o (`belongsTo`) | `category_id` | reverse o2m `products` |
//! | o2m (`hasMany`) | `products` | foreign key `category_id` on `products` |
//! | m2m (`belongsToMany`) | `tags` | pivot `post_tag` (`post_id`, `tag_id`), reverse `posts` |
//!
//! The panel mirrors these rules (`admin/src/lib/naming.ts`); both are
//! checked against the same cases (`naming_cases.json`). Every name is a
//! suggestion: the caller may send its own.

/// Word pairs (singular, plural) the suffix rules get wrong.
const IRREGULAR: &[(&str, &str)] = &[
    ("person", "people"),
    ("child", "children"),
    ("man", "men"),
    ("woman", "women"),
    ("tooth", "teeth"),
    ("foot", "feet"),
    ("mouse", "mice"),
    ("goose", "geese"),
    ("ox", "oxen"),
    ("leaf", "leaves"),
    ("life", "lives"),
    ("wife", "wives"),
    ("knife", "knives"),
    ("half", "halves"),
    ("criterion", "criteria"),
    ("analysis", "analyses"),
    ("crisis", "crises"),
    ("thesis", "theses"),
];

/// Words with one form.
const UNCOUNTABLE: &[&str] = &[
    "data", "media", "news", "staff", "series", "species", "equipment", "information", "money", "rice", "sheep",
    "fish", "deer", "feedback", "metadata", "settings", "software", "hardware", "audio", "content", "traffic",
    "inventory", "evidence", "furniture", "luggage", "knowledge",
];

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

/// Applies `f` to the last `_`-separated word only (`order_items` → `order_item`).
fn last_word(name: &str, f: impl Fn(&str) -> String) -> String {
    match name.rsplit_once('_') {
        Some((head, word)) if !word.is_empty() => format!("{head}_{}", f(word)),
        _ => f(name),
    }
}

fn singular_word(w: &str) -> String {
    if UNCOUNTABLE.contains(&w) {
        return w.to_owned();
    }
    if let Some((s, _)) = IRREGULAR.iter().find(|(s, p)| *p == w || *s == w) {
        return (*s).to_owned();
    }
    let n = w.len();
    let before = |suffix: &str| w[..n - suffix.len()].chars().last();
    if w.ends_with("ies") && n > 3 && before("ies").is_some_and(|c| !is_vowel(c)) {
        return format!("{}y", &w[..n - 3]);
    }
    for suffix in ["sses", "xes", "zzes", "ches", "shes"] {
        if w.ends_with(suffix) {
            return w[..n - 2].to_owned();
        }
    }
    // statuses → status, buses → bus; but houses → house, causes → cause.
    if w.ends_with("uses") && before("uses").is_some_and(|c| !is_vowel(c)) {
        return w[..n - 2].to_owned();
    }
    if w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") && n > 1 {
        return w[..n - 1].to_owned();
    }
    w.to_owned()
}

fn plural_word(word: &str) -> String {
    // Already plural names stay as they are (`products` → `products`).
    let singular = singular_word(word);
    let w = singular.as_str();
    if UNCOUNTABLE.contains(&w) {
        return w.to_owned();
    }
    if let Some((_, p)) = IRREGULAR.iter().find(|(s, p)| *s == w || *p == w) {
        return (*p).to_owned();
    }
    let n = w.len();
    if w.ends_with('y') && n > 1 && !is_vowel(w[..n - 1].chars().last().unwrap_or('a')) {
        return format!("{}ies", &w[..n - 1]);
    }
    if ["s", "x", "z", "ch", "sh"].iter().any(|s| w.ends_with(s)) {
        return format!("{w}es");
    }
    format!("{w}s")
}

/// `categories` → `category`, `order_items` → `order_item`.
pub fn singular(name: &str) -> String {
    last_word(name, singular_word)
}

/// `category` → `categories`, `order_item` → `order_items`.
pub fn plural(name: &str) -> String {
    last_word(name, plural_word)
}

/// The m2o column for a relation to `target`: `categories` → `category_id`.
pub fn foreign_key(target: &str) -> String {
    format!("{}_id", singular(target))
}

/// Pivot table of two collections: singular names in alphabetical order
/// (`posts` + `tags` → `post_tag`).
pub fn pivot_table(a: &str, b: &str) -> String {
    let (mut x, mut y) = (singular(a), singular(b));
    if x > y {
        std::mem::swap(&mut x, &mut y);
    }
    format!("{x}_{y}")
}

/// Pivot columns `(here, there)` for an m2m from `owner` to `target`.
/// A collection related to itself gets `related_<name>_id` for the other side.
pub fn pivot_keys(owner: &str, target: &str) -> (String, String) {
    let here = foreign_key(owner);
    let mut there = foreign_key(target);
    if there == here {
        there = format!("related_{there}");
    }
    (here, there)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn shared_cases() {
        let cases: Value = serde_json::from_str(include_str!("naming_cases.json")).unwrap();
        for (from, to) in cases["singular"].as_object().unwrap() {
            assert_eq!(singular(from), to.as_str().unwrap(), "singular({from})");
        }
        for (from, to) in cases["plural"].as_object().unwrap() {
            assert_eq!(plural(from), to.as_str().unwrap(), "plural({from})");
        }
        for case in cases["pivot"].as_array().unwrap() {
            let c: Vec<&str> = case.as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            assert_eq!(pivot_table(c[0], c[1]), c[2], "pivot({}, {})", c[0], c[1]);
        }
    }

    #[test]
    fn keys() {
        assert_eq!(foreign_key("categories"), "category_id");
        assert_eq!(pivot_keys("posts", "tags"), ("post_id".into(), "tag_id".into()));
        assert_eq!(pivot_keys("people", "people"), ("person_id".into(), "related_person_id".into()));
    }
}
