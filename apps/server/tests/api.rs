use laravel::testing::prelude::*;

#[laravel::test]
async fn health_check_responds(app: Application) -> laravel::Result<()> {
    app.get("/up").await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn panel_routes_reject_missing_tokens(app: Application) -> laravel::Result<()> {
    app.get("/api/v1/admin/auth/me").await.assert_status(401);
    // Without a token the app API runs as the public role; nothing is granted to it here.
    app.get("/api/v1/items/products").await.assert_status(403);
    app.get("/api/v1/admin/notifications").await.assert_status(401);
    Ok(())
}
