use laravel::db::AnyTransaction;

/// SQL functions for search (`majan_core::search`).
///
/// `majan_normalize` folds Arabic spelling variants for substring search:
/// lower case, no harakat, superscript alef or tatweel, one alef, yeh for
/// alef maqsura and Persian yeh, heh for teh marbuta, plain waw and yeh for
/// hamza carriers, Arabic kaf for Persian keheh, ASCII digits.
///
/// `majan_json_text` is the text of a translatable value (a JSON object of
/// locales): its values joined, never its keys.
///
/// Both are IMMUTABLE so index expressions can use them. They are created in
/// the schema Majan is installed in (the first of `search_path`), which is
/// `public` by default; queries name that schema (`search::set_function_schema`).
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        r#"CREATE OR REPLACE FUNCTION majan_normalize(t text) RETURNS text
             LANGUAGE sql IMMUTABLE PARALLEL SAFE
             AS $fn$
               SELECT translate(
                 regexp_replace(lower(t), '[ً-ٰٟـ]', '', 'g'),
                 'أإآٱىیةؤئک٠١٢٣٤٥٦٧٨٩۰۱۲۳۴۵۶۷۸۹',
                 'ااااييهويك01234567890123456789'
               )
             $fn$;
           CREATE OR REPLACE FUNCTION majan_json_text(j jsonb) RETURNS text
             LANGUAGE sql IMMUTABLE PARALLEL SAFE
             AS $fn$
               SELECT CASE jsonb_typeof(j)
                 WHEN 'object' THEN (SELECT string_agg(value, ' ' ORDER BY key) FROM jsonb_each_text(j))
                 WHEN 'string' THEN j #>> '{}'
               END
             $fn$;"#,
    )
    .unprepared()
    .await?;
    Ok(())
}
