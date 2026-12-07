//! Free-text search.
//!
//! Every collection gets normalized substring search: Arabic diacritics and
//! tatweel are ignored, alef, yeh, teh marbuta and hamza carriers are unified,
//! Arabic-Indic digits match ASCII ones, and every word must match some
//! readable text field. The normalizer is the SQL function
//! `public.majan_normalize` (one definition, applied to both sides).
//!
//! A collection with `meta.search` also gets full-text search: one GIN
//! expression index per text field, a stemming configuration (Arabic by
//! default), prefix matching for type-ahead, and ranking. Indexes are per
//! field so a caller only ever matches (and ranks) on fields it may read.

use serde::{Deserialize, Serialize};

use crate::schema::{Collection, Field};

/// Words of one search that are matched (the rest are ignored).
pub const MAX_TERMS: usize = 8;
/// Characters kept from one word.
pub const MAX_TERM_CHARS: usize = 64;

/// Text search configurations offered. The name is a fixed literal in SQL,
/// never taken from input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Arabic,
    English,
    French,
    German,
    Spanish,
    Turkish,
    Indonesian,
    /// No stemming: words are matched as written (after normalizing).
    Simple,
}

impl Language {
    pub fn regconfig(self) -> &'static str {
        match self {
            Language::Arabic => "arabic",
            Language::English => "english",
            Language::French => "french",
            Language::German => "german",
            Language::Spanish => "spanish",
            Language::Turkish => "turkish",
            Language::Indonesian => "indonesian",
            Language::Simple => "simple",
        }
    }

    /// The Arabic stemmer does its own normalization; mapping teh marbuta to
    /// heh before it would split stems (madrasa with and without al-), so Arabic text
    /// goes to it as written. Other configurations get normalized text.
    fn normalizes(self) -> bool {
        self != Language::Arabic
    }
}

/// `meta.search` on a collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchMeta {
    #[serde(default)]
    pub language: Language,
}

/// Fields that are searched: string and text columns.
pub fn searchable(c: &Collection) -> impl Iterator<Item = &Field> {
    c.fields
        .iter()
        .filter(|f| f.kind.is_textual() && !f.is_alias())
}

pub fn is_searchable(f: &Field) -> bool {
    f.kind.is_textual() && !f.is_alias()
}

/// The text of a column: translatable values are a JSON object of locales,
/// whose values (not keys) are searched.
pub fn field_text(column_sql: &str, translatable: bool) -> String {
    if translatable {
        format!("{}.majan_json_text({column_sql})", function_schema())
    } else {
        column_sql.to_owned()
    }
}

/// Normalized text for substring search.
pub fn normalized(text_sql: &str) -> String {
    format!("{}.majan_normalize({text_sql})", function_schema())
}

static FUNCTION_SCHEMA: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Sets the schema of Majan's SQL functions: the schema Majan is installed in
/// (`current_schema()`), so an install beside another app's tables creates
/// nothing in that app's schema. Set once at startup; `public` until then.
pub fn set_function_schema(schema: &str) -> crate::error::CoreResult<()> {
    let s = crate::ident::Ident::parse(schema)?;
    let _ = FUNCTION_SCHEMA.set(s.as_str().to_owned());
    Ok(())
}

fn function_schema() -> &'static str {
    FUNCTION_SCHEMA.get().map_or("public", String::as_str)
}

/// The `tsvector` of a field. The index and the query use this same
/// expression, so PostgreSQL can match one to the other.
pub fn vector(lang: Language, text_sql: &str) -> String {
    let text = if lang.normalizes() {
        normalized(text_sql)
    } else {
        text_sql.to_owned()
    };
    format!("to_tsvector('{}'::regconfig, {text})", lang.regconfig())
}

/// The `tsquery` from a bound string made by [`prefixes`] or [`any_of`].
pub fn query(lang: Language, placeholder: &str) -> String {
    let q = if lang.normalizes() {
        normalized(placeholder)
    } else {
        placeholder.to_owned()
    };
    format!("to_tsquery('{}'::regconfig, {q})", lang.regconfig())
}

/// Arabic marks that are dropped inside a word (harakat, superscript alef,
/// tatweel), so a vowelled word stays one word.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}')
}

/// Characters kept inside a word besides letters and digits (emails, codes).
fn is_joiner(c: char) -> bool {
    matches!(c, '@' | '.' | '_' | '-')
}

/// Words for full-text search: letters, digits and `@ . _ -` only; anything
/// else separates words. Words without a letter or digit are dropped.
pub fn words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        let w: String = cur.chars().take(MAX_TERM_CHARS).collect();
        let w = w.trim_matches(is_joiner).to_owned();
        if w.chars().any(char::is_alphanumeric) && !out.contains(&w) {
            out.push(w);
        }
        cur.clear();
    };
    for c in input.chars() {
        if is_mark(c) {
            continue;
        }
        if c.is_alphanumeric() || is_joiner(c) {
            cur.push(c);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out.truncate(MAX_TERMS);
    out
}

/// One `to_tsquery` string per word, each a prefix match. Words hold no
/// quote, colon or operator, so the strings always parse. Every word must
/// match some field; empty when there is nothing to search for.
pub fn prefixes(input: &str) -> Vec<String> {
    words(input).iter().map(|w| format!("'{w}':*")).collect()
}

/// The words as alternatives, for ranking.
pub fn any_of(prefixes: &[String]) -> String {
    prefixes.join(" | ")
}

/// Words for substring search: whitespace separated, as typed.
pub fn terms(input: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in input.split_whitespace() {
        let t: String = t.chars().take(MAX_TERM_CHARS).collect();
        if !out.contains(&t) {
            out.push(t);
        }
        if out.len() == MAX_TERMS {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_keep_letters_digits_and_emails() {
        assert_eq!(words("  المدرسة   الكبيرة "), vec!["المدرسة", "الكبيرة"]);
        assert_eq!(words("مُعَلِّمٌ"), vec!["معلم"], "marks do not split a word");
        assert_eq!(words("كتـــاب"), vec!["كتاب"], "tatweel is dropped");
        assert_eq!(words("user@mail.com"), vec!["user@mail.com"]);
        assert_eq!(
            words("a'b:c&d|e!(f)\\g<h>*"),
            vec!["a", "b", "c", "d", "e", "f", "g", "h"]
        );
        assert_eq!(words("-- ... '' :*"), Vec::<String>::new());
        assert_eq!(words("-x-"), vec!["x"]);
        assert_eq!(words("٢٠٢٦ Books"), vec!["٢٠٢٦", "Books"]);
        assert_eq!(words("a a b"), vec!["a", "b"]);
    }

    #[test]
    fn words_are_capped() {
        let many = (0..20)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(words(&many).len(), MAX_TERMS);
        let long = "ب".repeat(500);
        assert_eq!(words(&long)[0].chars().count(), MAX_TERM_CHARS);
    }

    #[test]
    fn prefixes_parse_safely() {
        let p = prefixes("مدرسة كبي");
        assert_eq!(p, vec!["'مدرسة':*", "'كبي':*"]);
        assert_eq!(any_of(&p), "'مدرسة':* | 'كبي':*");
        assert_eq!(prefixes("'); DROP TABLE x; --"), vec!["'DROP':*", "'TABLE':*", "'x':*"]);
        assert!(prefixes("  !!! ").is_empty());
        assert!(prefixes("").is_empty());
    }

    #[test]
    fn terms_split_on_whitespace() {
        assert_eq!(terms(" 50% off_ "), vec!["50%", "off_"]);
        assert!(terms("   ").is_empty());
        assert_eq!(terms(&"x ".repeat(30)).len(), 1);
    }

    #[test]
    fn sql_fragments() {
        assert_eq!(
            vector(Language::Arabic, "\"t0\".\"title\""),
            "to_tsvector('arabic'::regconfig, \"t0\".\"title\")"
        );
        assert_eq!(
            vector(Language::Simple, "c"),
            "to_tsvector('simple'::regconfig, public.majan_normalize(c))"
        );
        assert_eq!(
            query(Language::Arabic, "$3"),
            "to_tsquery('arabic'::regconfig, $3)"
        );
        assert_eq!(field_text("c", true), "public.majan_json_text(c)");
        let meta: SearchMeta = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(meta.language, Language::Arabic);
        assert!(
            serde_json::from_value::<SearchMeta>(serde_json::json!({"language": "klingon"}))
                .is_err()
        );
    }
}
