use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application with isolated configuration and fast defaults...
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .refresh_database()
}
