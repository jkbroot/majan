use laravel::config::redis::Redis;
use laravel::config::{self, Env};

#[config::section]
fn redis(env: &Env) -> Redis {
    Redis::from_env(env)
}
