//! HTTP integration tests for `catalogd` (slices C0 + C1a and the browse page),
//! run against the router in-process.

use std::path::Path;

use axum::{
    body::Body,
    http::{HeaderMap, Request, StatusCode, header},
};
use catalogd::{
    Config,
    auth::{HEADER_ROLE, HEADER_TEAMS, HEADER_USER},
    market_index_path, router,
};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

const TEST_TOKEN: &str = "test-catalogd-token";

fn config_for(dir: &Path, token: Option<&str>) -> Config {
    Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: dir.to_path_buf(),
        token: token.map(str::to_owned),
        users_dir: None,
        mount_root: "/opt/agent-os/catalog".into(),
        unpacker: "/opt/agent-os/scripts/unpack_plugins.py".into(),
        refresh_interval: std::time::Duration::from_secs(6 * 60 * 60),
    }
}

async fn send(
    config: &Config,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, Option<String>, String) {
    let mut builder = Request::get(uri);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let response = router(config)
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned());
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

async fn send_raw(config: &Config, uri: &str) -> (StatusCode, HeaderMap, String) {
    let response = router(config)
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

fn header_str(headers: &HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned()
}

fn auth_headers<'a>(teams: &'a str, role: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("authorization", "Bearer test-catalogd-token"),
        (HEADER_USER, "alice@example.com"),
        (HEADER_TEAMS, teams),
        (HEADER_ROLE, role),
    ]
}

fn seed_unified_fixture(dir: &Path) {
    let repo = dir.join("repo");
    let catalog = repo.join("catalog");
    let skill_dir = repo.join("shared").join("skills").join("local-helper");
    let discovery = dir.join("discovery");
    std::fs::create_dir_all(&catalog).unwrap();
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::create_dir_all(&discovery).unwrap();

    // Loose first-party skill in shared/skills/
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: local-helper\ndescription: A first-party loose skill.\n---\n# Local Helper\n",
    )
    .unwrap();

    // Zone 1 catalog.json with both platform and team entries
    std::fs::write(
        catalog.join("catalog.json"),
        r#"{
            "version": 2,
            "entries": [
                {
                    "id": "first-party/skill/spec-writer",
                    "slug": "spec-writer",
                    "name": "spec-writer",
                    "title": "Spec Writer",
                    "description": "Write design specs before code.",
                    "kind": "skill",
                    "categories": ["engineering"],
                    "origin": "first_party",
                    "scope": "platform",
                    "lifecycle": "installed",
                    "default_for": "everyone",
                    "trust_tier": "first_party",
                    "distributions": [{
                        "id": "files",
                        "mode": "static_files",
                        "transport": "none",
                        "runtime": {"format": "agentskills"},
                        "egress": {"offline_capable": true}
                    }],
                    "sources": [{
                        "registry_id": "llm-agents",
                        "registry_entry_id": "spec-writer",
                        "upstream_kind": "git-subdir",
                        "path": "shared/skills/spec-writer"
                    }]
                },
                {
                    "id": "team/alpha/skill/alpha-runbook",
                    "slug": "alpha-runbook",
                    "title": "Alpha Runbook",
                    "description": "Alpha team internal runbook.",
                    "kind": "skill",
                    "origin": "team_git",
                    "scope": "team:alpha",
                    "lifecycle": "installed",
                    "default_for": "everyone",
                    "trust_tier": "team_reviewed"
                },
                {
                    "id": "team/beta/skill/beta-runbook",
                    "slug": "beta-runbook",
                    "title": "Beta Runbook",
                    "description": "Beta team internal runbook.",
                    "kind": "skill",
                    "origin": "team_git",
                    "scope": "team:beta",
                    "lifecycle": "installed",
                    "default_for": "everyone",
                    "trust_tier": "team_reviewed"
                }
            ]
        }"#,
    )
    .unwrap();

    // Zone 1 registries.json
    std::fs::write(
        catalog.join("registries.json"),
        r#"{
            "version": 1,
            "registries": [
                {
                    "id": "anthropic-official",
                    "title": "Anthropic Official",
                    "category": "official_directory",
                    "source_type": "claude_marketplace_git",
                    "url": "https://github.com/anthropics/claude-plugins-official.git",
                    "trust_ceiling": "official_directory",
                    "enabled": true,
                    "sync_mode": "scheduled"
                },
                {
                    "id": "docker-mcp",
                    "title": "Docker MCP Catalog",
                    "category": "public_registry",
                    "source_type": "docker_mcp_git",
                    "url": "https://github.com/docker/mcp-registry.git",
                    "trust_ceiling": "official_directory",
                    "enabled": true,
                    "sync_mode": "scheduled"
                }
            ]
        }"#,
    )
    .unwrap();

    // Zone 2 discovery snapshots that overlap on Linear
    std::fs::write(
        discovery.join("anthropic-official.json"),
        r#"{
            "registry_id": "anthropic-official",
            "generated_at": "2026-12-18T01:00:00Z",
            "entries": [{
                "id": "mcp/app.linear/linear",
                "slug": "linear",
                "title": "Linear",
                "description": "Manage Linear issues via Streamable HTTP MCP.",
                "kind": "plugin",
                "categories": ["productivity"],
                "canonical_repo": "https://github.com/linear/linear-mcp.git",
                "origin": "official_directory",
                "trust_tier": "official_directory",
                "components": {"skills": ["linear-triage"], "mcp_servers": ["linear"]},
                "distributions": [{
                    "id": "remote-oauth",
                    "mode": "remote_http",
                    "transport": "streamable-http",
                    "runtime": {"url": "https://mcp.linear.app/mcp"},
                    "auth": {"scheme": "oauth2_1", "oauth": {"flow": "pkce", "provider": "linear"}},
                    "egress": {"offline_capable": false, "hosts": ["mcp.linear.app"]}
                }],
                "sources": [{
                    "registry_id": "anthropic-official",
                    "registry_entry_id": "linear",
                    "upstream_kind": "git-subdir",
                    "listing_url": "https://claude.ai/plugins/linear"
                }]
            }]
        }"#,
    )
    .unwrap();

    std::fs::write(
        discovery.join("docker-mcp.json"),
        r#"{
            "registry_id": "docker-mcp",
            "generated_at": "2026-12-18T01:05:00Z",
            "entries": [{
                "id": "mcp/docker/linear",
                "slug": "linear",
                "title": "Linear Container",
                "kind": "mcp_server",
                "canonical_repo": "git@github.com:linear/linear-mcp.git",
                "origin": "public_registry",
                "trust_tier": "official_directory",
                "distributions": [{
                    "id": "docker-oci",
                    "mode": "container_oci",
                    "transport": "stdio",
                    "runtime": {"image": "mcp/linear"}
                }],
                "sources": [{
                    "registry_id": "docker-mcp",
                    "registry_entry_id": "linear",
                    "upstream_kind": "oci",
                    "listing_url": "https://hub.docker.com/r/mcp/linear"
                }],
                "security_signals": {"sbom_verified": true}
            }]
        }"#,
    )
    .unwrap();
}

// ---------------------------------------------------------------------------
// Slice C0 tests (preserved)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn healthz_reports_ok() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _, body) = send(&config_for(dir.path(), None), "/healthz", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, r#"{"status":"ok"}"#);
}

#[tokio::test]
async fn serves_the_market_index_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let index = market_index_path(dir.path());
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    let json = r#"{"format":1,"plugins":[]}"#;
    std::fs::write(&index, json).unwrap();

    let (status, content_type, body) =
        send(&config_for(dir.path(), None), "/index.json", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("application/json"));
    assert_eq!(body, json);
}

#[tokio::test]
async fn missing_index_is_404_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _, body) = send(&config_for(dir.path(), None), "/index.json", &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("catalog index not found"));
}

#[tokio::test]
async fn unknown_routes_are_404() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _, _) = send(&config_for(dir.path(), None), "/no-such-route", &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// Slice C1a auth & unified catalog tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn protected_routes_fail_closed_when_token_unset() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path(), None);

    for path in [
        "/entries",
        "/entries/spec-writer",
        "/registries",
        "/sources",
        "/teams/core/plugins",
    ] {
        let (status, _, body) = send(&cfg, path, &[]).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "path {path}");
        assert!(body.contains("authentication not configured"));
    }
}

#[tokio::test]
async fn protected_routes_reject_missing_or_wrong_token() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path(), Some(TEST_TOKEN));

    let (status, _, _) = send(&cfg, "/entries", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, _) = send(&cfg, "/entries", &[("authorization", "Bearer wrong-token")]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn entries_default_to_installed_and_enforce_team_scope() {
    let dir = tempfile::tempdir().unwrap();
    seed_unified_fixture(dir.path());
    let cfg = config_for(dir.path(), Some(TEST_TOKEN));

    let (status, _, body) = send(&cfg, "/entries", &auth_headers("alpha", "user")).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(data["total"], 3);
    let slugs: Vec<&str> = data["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["slug"].as_str().unwrap())
        .collect();
    assert!(slugs.contains(&"spec-writer"));
    assert!(slugs.contains(&"local-helper"));
    assert!(slugs.contains(&"alpha-runbook"));
    assert!(!slugs.contains(&"beta-runbook"));
    assert!(!slugs.contains(&"linear"));

    // Non-member cannot fetch beta team entry directly.
    let (status, _, _) = send(
        &cfg,
        "/entries/team/beta/skill/beta-runbook",
        &auth_headers("alpha", "user"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Admin can fetch any team entry by slash-containing canonical ID.
    let (status, _, body) = send(
        &cfg,
        "/entries/team/beta/skill/beta-runbook",
        &auth_headers("", "admin"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let entry: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(entry["slug"], "beta-runbook");
}

#[tokio::test]
async fn unified_view_merges_cross_registry_entries_and_filters() {
    let dir = tempfile::tempdir().unwrap();
    seed_unified_fixture(dir.path());
    let cfg = config_for(dir.path(), Some(TEST_TOKEN));

    // lifecycle=all returns Zone 1 + deduplicated Zone 2.
    let (status, _, body) = send(&cfg, "/entries?lifecycle=all", &auth_headers("", "user")).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_str(&body).unwrap();
    // spec-writer + local-helper + deduplicated linear = 3
    assert_eq!(data["total"], 3);

    // Filter by hosting=container_oci + source=docker-mcp finds merged Linear.
    let (status, _, body) = send(
        &cfg,
        "/entries?lifecycle=discovered&hosting=container_oci&source=docker-mcp&q=linear",
        &auth_headers("", "user"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(data["total"], 1);
    let linear = &data["entries"][0];
    assert_eq!(linear["id"], "mcp/app.linear/linear");
    assert_eq!(linear["distributions"].as_array().unwrap().len(), 2);
    assert_eq!(linear["sources"].as_array().unwrap().len(), 2);
    assert_eq!(linear["security_signals"]["sbom_verified"], true);
    assert_eq!(linear["compatibility"]["dsh"]["status"], "adapted");
    assert_eq!(linear["compatibility"]["claude_code"]["status"], "native");

    // Fetch merged entry by slash-containing canonical ID.
    let (status, _, body) = send(
        &cfg,
        "/entries/mcp/app.linear/linear",
        &auth_headers("", "user"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(detail["slug"], "linear");

    // Invalid query param yields 400 Bad Request.
    let (status, _, body) = send(
        &cfg,
        "/entries?kind=unknown_kind",
        &auth_headers("", "user"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("invalid query parameter: kind"));
}

#[tokio::test]
async fn registries_endpoint_reports_configs_and_snapshot_freshness() {
    let dir = tempfile::tempdir().unwrap();
    seed_unified_fixture(dir.path());
    let cfg = config_for(dir.path(), Some(TEST_TOKEN));

    let (status, _, body) = send(&cfg, "/registries", &auth_headers("", "user")).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_str(&body).unwrap();
    let regs = data["registries"].as_array().unwrap();
    assert_eq!(regs.len(), 2);
    assert_eq!(regs[0]["id"], "anthropic-official");
    assert_eq!(regs[0]["snapshot_present"], true);
    assert_eq!(regs[0]["entry_count"], 1);
    assert_eq!(regs[0]["last_synced_at"], "2026-12-18T01:00:00Z");
}

#[tokio::test]
async fn repo_checked_in_catalog_and_registries_parse_cleanly() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(repo_dir.join("catalog")).unwrap();
    std::fs::create_dir_all(repo_dir.join("shared/skills/spec-writer")).unwrap();
    std::fs::copy(
        repo_root.join("catalog/catalog.json"),
        repo_dir.join("catalog/catalog.json"),
    )
    .unwrap();
    std::fs::copy(
        repo_root.join("catalog/registries.json"),
        repo_dir.join("catalog/registries.json"),
    )
    .unwrap();
    std::fs::copy(
        repo_root.join("shared/skills/spec-writer/SKILL.md"),
        repo_dir.join("shared/skills/spec-writer/SKILL.md"),
    )
    .unwrap();

    let cfg = config_for(dir.path(), Some(TEST_TOKEN));

    let (status, _, body) = send(&cfg, "/entries", &auth_headers("", "user")).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(data["total"], 2);
    let entries = data["entries"].as_array().unwrap();
    let by_id = |id: &str| entries.iter().find(|e| e["id"] == id).unwrap();
    let skill = by_id("first-party/skill/spec-writer");
    assert_eq!(skill["compatibility"]["dsh"]["status"], "native");
    assert_eq!(skill["compatibility"]["hermes"]["status"], "native");
    let coding = by_id("first-party/plugin/coding");
    assert_eq!(coding["kind"], "plugin");
    assert_eq!(
        coding["components"]["skills"],
        serde_json::json!(["spec-writer", "pr-review", "pr-watch"])
    );
    assert_eq!(coding["compatibility"]["claude_code"]["status"], "native");

    let (status, _, body) = send(&cfg, "/registries", &auth_headers("", "user")).await;
    assert_eq!(status, StatusCode::OK);
    let regs_val: Value = serde_json::from_str(&body).unwrap();
    let regs = regs_val["registries"].as_array().unwrap();
    assert_eq!(regs.len(), 8);

    let skills = regs.iter().find(|r| r["id"] == "anthropic-skills").unwrap();
    assert_eq!(skills["enabled"], true);
    assert_eq!(skills["source_type"], "claude_marketplace_git");
    assert_eq!(skills["url"], "https://github.com/anthropics/skills.git");

    // Verify approved defaults: Glama disabled + attribution/no-git-redist, Smithery manual_only.
    let glama = regs.iter().find(|r| r["id"] == "glama").unwrap();
    assert_eq!(glama["enabled"], false);
    assert_eq!(glama["attribution_required"], true);
    assert_eq!(glama["license_policy"], "display-only-no-git-redist");

    let smithery = regs.iter().find(|r| r["id"] == "smithery").unwrap();
    assert_eq!(smithery["enabled"], false);
    assert_eq!(smithery["source_type"], "manual_only");
    assert_eq!(smithery["sync_mode"], "manual");
}

#[tokio::test]
async fn browse_page_is_static_and_needs_no_token() {
    let dir = tempfile::tempdir().unwrap();
    // Token unset: catalog reads fail closed, the static page still loads.
    let cfg = config_for(dir.path(), None);

    let (status, _, body) = send(&cfg, "/entries", &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("authentication not configured"));

    let (status, headers, html) = send_raw(&cfg, "/browse").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header_str(&headers, "content-type"),
        "text/html; charset=utf-8"
    );
    assert_eq!(header_str(&headers, "x-content-type-options"), "nosniff");
    assert_eq!(header_str(&headers, "referrer-policy"), "no-referrer");
    assert_eq!(header_str(&headers, "x-frame-options"), "DENY");
    assert_eq!(header_str(&headers, "cache-control"), "no-store");
    assert!(header_str(&headers, "content-security-policy").contains("script-src 'self'"));
    assert_eq!(html, include_str!("../browse/index.html"));
    assert!(html.contains("<h1>Catalog</h1>"));
    assert!(html.contains("/browse/app.js"));
    assert!(html.contains("/browse/app.css"));

    let (status, _, slash) = send_raw(&cfg, "/browse/").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(slash, html);

    let (status, headers, js) = send_raw(&cfg, "/browse/app.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header_str(&headers, "content-type"),
        "text/javascript; charset=utf-8"
    );
    assert_eq!(js, include_str!("../browse/dist/app.js"));
    assert!(js.contains("/entries"));
    assert!(js.contains("/registries"));
    assert!(js.contains("catalogd.browse.token"));
    assert!(!js.contains("innerHTML"));
    assert!(!js.contains("/people/"));
    assert!(!js.contains("/sources"));

    let (status, headers, css) = send_raw(&cfg, "/browse/app.css").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header_str(&headers, "content-type"),
        "text/css; charset=utf-8"
    );
    assert_eq!(css, include_str!("../browse/app.css"));

    for path in [
        "/browse/nope",
        "/browse/index.html",
        "/browse/src/app.ts",
        "/browse/dist/app.js",
        "/browse/app.js.map",
    ] {
        let (status, _, body) = send_raw(&cfg, path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(body, r#"{"error":"not found"}"#);
    }

    for path in [
        "/browse/..%2FCargo.toml",
        "/browse/%2e%2e/%2e%2e/Cargo.toml",
        "/browse/app.js/%2e%2e/Cargo.toml",
    ] {
        let (status, _, body) = send_raw(&cfg, path).await;
        assert_ne!(status, StatusCode::OK, "{path}");
        assert!(!body.contains("[package]"), "{path}");
    }
}
