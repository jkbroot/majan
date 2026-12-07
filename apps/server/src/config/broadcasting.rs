use laravel::config::broadcasting::Broadcasting;
use laravel::config::{self, Env};

#[config::section]
fn broadcasting(env: &Env) -> Broadcasting {
    Broadcasting::from_env(env)
}
