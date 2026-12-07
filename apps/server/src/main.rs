use std::process::ExitCode;

fn main() -> ExitCode {
    legacy_env();
    app::configure().run()
}

/// The project was called Asas before it became Majan. Settings still named
/// `ASAS_*` (in the environment or in `.env`) are read under their `MAJAN_*`
/// names, unless those are set as well. The database role was renamed by a
/// migration, so a role setting that still names `asas_app` means `majan_app`.
fn legacy_env() {
    let _ = dotenvy::dotenv();
    let renamed: Vec<(String, String)> = std::env::vars()
        .filter_map(|(k, v)| k.strip_prefix("ASAS_").map(|rest| (format!("MAJAN_{rest}"), v)))
        .filter(|(k, _)| std::env::var_os(k).is_none())
        .map(|(k, v)| {
            if k == "MAJAN_RLS_ROLE" && v == "asas_app" {
                (k, "majan_app".to_owned())
            } else {
                (k, v)
            }
        })
        .collect();
    for (k, v) in renamed {
        // SAFETY: runs first in `main`, before any other thread exists.
        unsafe { std::env::set_var(k, v) };
    }
}
