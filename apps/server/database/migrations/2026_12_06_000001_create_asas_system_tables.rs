use laravel::db::AnyTransaction;

/// System tables. Every name starts with `majan_`, which user collections may not use.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // Application users get a role and an active flag (panel users live elsewhere).
    tx.schema()
        .alter("users", |t| {
            t.string("role").default("customer");
            t.boolean("active").default(true);
            t.string("phone").nullable().unique();
            t.big_integer("tenant_id").nullable().index();
        })
        .await?;

    tx.schema()
        .create("majan_admins", |t| {
            t.id();
            t.string("name");
            t.string("email").unique();
            t.string("password");
            t.remember_token();
            t.string("role").default("admin");
            t.boolean("super_admin").default(false);
            t.string("locale").default("ar");
            t.string("theme").default("system");
            t.boolean("active").default(true);
            t.string("totp_secret").nullable();
            t.timestamp("last_login_at").nullable();
            t.timestamps();
        })
        .await?;

    for (table, owner) in [("majan_admin_tokens", "admin_id"), ("majan_app_tokens", "user_id")] {
        tx.schema()
            .create(table, |t| {
                t.id();
                t.big_integer(owner).index();
                t.string("token_hash").unique();
                t.string("ip").nullable();
                t.timestamp("expires_at").index();
                t.timestamp("last_used_at").nullable();
                t.timestamps();
            })
            .await?;
    }

    tx.schema()
        .create("majan_collections", |t| {
            t.id();
            t.string("name").unique();
            t.jsonb("definition");
            t.timestamps();
        })
        .await?;

    tx.schema()
        .create("majan_policies", |t| {
            t.id();
            t.string("key").unique();
            t.string("name");
            t.boolean("admin_access").default(false);
            t.boolean("panel_access").default(false);
            t.jsonb("ip_allowlist").nullable();
            t.boolean("enforce_2fa").default(false);
            t.jsonb("active_hours").nullable();
            t.timestamps();
        })
        .await?;

    tx.schema()
        .create("majan_roles", |t| {
            t.id();
            t.string("scope"); // "panel" or "app"
            t.string("name");
            t.string("parent").nullable();
            t.timestamps();
        })
        .await?;

    // Policies attach to roles AND directly to users (user policies).
    tx.schema()
        .create("majan_policy_attachments", |t| {
            t.id();
            t.string("policy_key").index();
            t.string("role").nullable();
            t.string("principal_kind").nullable(); // "admin" | "user"
            t.big_integer("principal_id").nullable();
            t.timestamps();
        })
        .await?;

    tx.schema()
        .create("majan_permissions", |t| {
            t.id();
            t.string("scope"); // "panel" or "app"
            t.string("role").default("*");
            t.string("policy_key").nullable();
            t.string("collection");
            t.string("action");
            t.jsonb("fields").nullable();
            t.jsonb("filter").nullable();
            t.jsonb("presets").nullable();
            t.timestamps();
        })
        .await?;

    for table in ["majan_dashboards", "majan_flows", "majan_endpoints"] {
        tx.schema()
            .create(table, |t| {
                t.id();
                t.string("key").unique();
                t.jsonb("definition");
                t.integer("version").default(1);
                t.timestamps();
            })
            .await?;
    }

    tx.schema()
        .create("majan_flow_runs", |t| {
            t.id();
            t.string("flow_key").index();
            t.integer("flow_version");
            t.string("status").index(); // running | waiting | done | failed
            t.jsonb("context");
            t.jsonb("steps");
            t.timestamps();
        })
        .await?;

    tx.schema()
        .create("majan_files", |t| {
            t.id();
            t.string("disk");
            t.string("key").unique();
            t.string("visibility");
            t.string("original_name");
            t.string("content_type");
            t.big_integer("size");
            t.string("folder").index();
            t.string("uploaded_by").nullable();
            t.timestamps();
        })
        .await?;

    tx.schema()
        .create("majan_activity", |t| {
            t.id();
            t.string("actor").index();
            t.string("action");
            t.string("collection").index();
            t.big_integer("item").nullable();
            t.string("ip").nullable();
            t.jsonb("payload").nullable();
            t.timestamps();
        })
        .await
}
