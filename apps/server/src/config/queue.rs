use laravel::config::queue::{ConnectionConfig, DatabaseFailedJobs, DatabaseQueue, Queue, RedisQueue, SqsQueue};
use laravel::config::{self, Env};

#[config::section]
fn queue(env: &Env) -> Queue {
    let mut queue = Queue::from_env(env);

    queue.add_connection("database", DatabaseQueue::from_env(env));
    queue.add_connection("redis", RedisQueue::from_env(env));
    queue.add_connection("sqs", SqsQueue::from_env(env));
    queue.add_connection("sync", ConnectionConfig::Sync);
    queue.add_connection("discard", ConnectionConfig::Discard);
    queue.failed = DatabaseFailedJobs::from_env(env).into();

    queue
}
