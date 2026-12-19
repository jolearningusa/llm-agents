//! HTTP tests for slice C1b: per-person enable/disable, `.catalog-skills`
//! links, and the install-request queue.

use std::path::{Path, PathBuf};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use catalogd::{
    Config,
    auth::{HEADER_ROLE, HEADER_TEAMS, HEADER_USER},
    router,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TEST_TOKEN: &str = "test-catalogd-token";
const ALICE: &str = "alice@example.com";
const BOB: &str = "bob@example.com";

fn config_for(catalog: &Path, users: Option<&Path>) -> Config {
    Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: catalog.to_path_buf(),
        token: Some(TEST_TOKEN.into()),
        users_dir: users.map(Path::to_path_buf),
        mount_root: "/opt/agent-os/catalog".into(),
        unpacker: "/opt/agent-os/scripts/unpack_plugins.py".into(),
        refresh_interval: std::time::Duration::from_secs(6 * 60 * 60),
    }
}

fn auth(user: &str, teams: &str, role: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".into(), format!("Bearer {TEST_TOKEN}")),
        (HEADER_USER.into(), user.into()),
        (HEADER_TEAMS.into(), teams.into()),
        (HEADER_ROLE.into(), role.into()),
    ]
}

async fn send(
    config: &Config,
    method: &str,
    uri: &str,
    headers: &[(String, String)],
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    let request = if let Some(json) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&json).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let response = router(config).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn write_skill(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: test\n---\n# {name}\n"),
    )
    .unwrap();
}

fn seed(catalog: &Path) {
    let repo = catalog.join("repo");
    std::fs::create_dir_all(repo.join("catalog")).unwrap();
    write_skill(&catalog.join("skills").join("spec-writer"), "spec-writer");
    write_skill(&catalog.join("skills").join("tax-helper"), "tax-helper");
    write_skill(
        &repo.join("shared").join("skills").join("spec-writer"),
        "spec-writer",
    );
    write_skill(
        &catalog
            .join("teams")
            .join("alpha")
            .join("skills")
            .join("alpha-runbook"),
        "alpha-runbook",
    );
    write_skill(
        &catalog
            .join("teams")
            .join("beta")
            .join("skills")
            .join("beta-runbook"),
        "beta-runbook",
    );

    std::fs::write(
        repo.join("catalog").join("catalog.json"),
        r#"{
            "version": 2,
            "entries": [
                {
                    "id": "first-party/skill/spec-writer",
                    "slug": "spec-writer",
                    "title": "Spec Writer",
                    "kind": "skill",
                    "origin": "first_party",
                    "scope": "platform",
                    "lifecycle": "installed",
                    "default_for": "everyone",
                    "trust_tier": "first_party"
                },
                {
                    "id": "first-party/skill/tax-helper",
                    "slug": "tax-helper",
                    "title": "Tax Helper",
                    "kind": "skill",
                    "origin": "first_party",
                    "scope": "platform",
                    "lifecycle": "installed",
                    "default_for": "opt-in",
                    "trust_tier": "first_party"
                },
                {
                    "id": "team/alpha/skill/alpha-runbook",
                    "slug": "alpha-runbook",
                    "title": "Alpha Runbook",
                    "kind": "skill",
                    "origin": "team_git",
                    "scope": "team:alpha",
                    "lifecycle": "installed",
                    "default_for": "opt-in",
                    "trust_tier": "team_reviewed"
                },
                {
                    "id": "team/beta/skill/beta-runbook",
                    "slug": "beta-runbook",
                    "title": "Beta Runbook",
                    "kind": "skill",
                    "origin": "team_git",
                    "scope": "team:beta",
                    "lifecycle": "installed",
                    "default_for": "opt-in",
                    "trust_tier": "team_reviewed"
                }
            ]
        }"#,
    )
    .unwrap();

    std::fs::create_dir_all(catalog.join("discovery")).unwrap();
    std::fs::write(
        repo.join("catalog").join("registries.json"),
        r#"{
            "version": 1,
            "registries": [{
                "id": "anthropic-official",
                "title": "Anthropic Official",
                "category": "official_directory",
                "source_type": "claude_marketplace_git",
                "url": "https://github.com/anthropics/claude-plugins-official.git",
                "trust_ceiling": "official_directory",
                "enabled": true,
                "sync_mode": "scheduled"
            }]
        }"#,
    )
    .unwrap();
    std::fs::write(
        catalog.join("discovery").join("anthropic-official.json"),
        r#"{
            "registry_id": "anthropic-official",
            "generated_at": "2026-12-18T01:00:00Z",
            "entries": [{
                "id": "mcp/app.linear/linear",
                "slug": "linear",
                "title": "Linear",
                "kind": "mcp_server",
                "origin": "official_directory",
                "trust_tier": "official_directory",
                "distributions": [{
                    "id": "remote-oauth",
                    "mode": "remote_http",
                    "transport": "streamable-http"
                }]
            }]
        }"#,
    )
    .unwrap();
}

fn links_dir(users: &Path, person: &str) -> PathBuf {
    users.join(person).join("home").join(".catalog-skills")
}

#[tokio::test]
async fn enable_opt_in_skill_links_only_that_person() {
    let catalog = tempfile::tempdir().unwrap();
    let users = tempfile::tempdir().unwrap();
    seed(catalog.path());
    let cfg = config_for(catalog.path(), Some(users.path()));

    let (status, _) = send(
        &cfg,
        "POST",
        &format!("/people/{ALICE}/enable"),
        &auth(ALICE, "alpha", "user"),
        Some(json!({ "name": "tax-helper" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let alice = links_dir(users.path(), ALICE);
    let bob = links_dir(users.path(), BOB);
    assert_eq!(
        std::fs::read_link(alice.join("tax-helper")).unwrap(),
        PathBuf::from("/opt/agent-os/catalog/skills/tax-helper")
    );
    assert_eq!(
        std::fs::read_link(alice.join("spec-writer")).unwrap(),
        PathBuf::from("/opt/agent-os/catalog/skills/spec-writer")
    );
    assert!(!bob.exists(), "Bob must not see Alice enablement");

    let prefs: Value = serde_json::from_str(
        &std::fs::read_to_string(
            catalog
                .path()
                .join("people")
                .join(ALICE)
                .join("enabled.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(prefs["enabled"], json!(["tax-helper"]));
}

#[tokio::test]
async fn disable_removes_default_skill_link() {
    let catalog = tempfile::tempdir().unwrap();
    let users = tempfile::tempdir().unwrap();
    seed(catalog.path());
    let cfg = config_for(catalog.path(), Some(users.path()));

    let (status, _) = send(
        &cfg,
        "POST",
        &format!("/people/{ALICE}/disable"),
        &auth(ALICE, "", "user"),
        Some(json!({ "name": "spec-writer" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!links_dir(users.path(), ALICE).join("spec-writer").exists());
}

#[tokio::test]
async fn enable_is_self_only_and_hides_other_teams() {
    let catalog = tempfile::tempdir().unwrap();
    seed(catalog.path());
    let cfg = config_for(catalog.path(), None);

    let (status, body) = send(
        &cfg,
        "POST",
        &format!("/people/{BOB}/enable"),
        &auth(ALICE, "alpha", "user"),
        Some(json!({ "name": "tax-helper" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.contains("forbidden"));

    let (status, _) = send(
        &cfg,
        "POST",
        &format!("/people/{ALICE}/enable"),
        &[
            ("authorization".into(), format!("Bearer {TEST_TOKEN}")),
            (HEADER_ROLE.into(), "user".into()),
        ],
        Some(json!({ "name": "tax-helper" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = send(
        &cfg,
        "POST",
        &format!("/people/{ALICE}/enable"),
        &auth(ALICE, "alpha", "user"),
        Some(json!({ "name": "beta-runbook" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("catalog entry not found"));

    let (status, _) = send(
        &cfg,
        "POST",
        "/people/alice@example.com/enable",
        &auth(ALICE, "", "user"),
        Some(json!({ "name": "../etc/passwd" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn skill_alias_routes_enable_and_disable() {
    let catalog = tempfile::tempdir().unwrap();
    seed(catalog.path());
    let cfg = config_for(catalog.path(), None);

    let (status, _) = send(
        &cfg,
        "POST",
        &format!("/people/{ALICE}/skills/tax-helper"),
        &auth(ALICE, "", "user"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = send(
        &cfg,
        "GET",
        &format!("/people/{ALICE}/enabled"),
        &auth(ALICE, "", "user"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let state: Value = serde_json::from_str(&body).unwrap();
    assert!(
        state["skills"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "tax-helper")
    );

    let (status, _) = send(
        &cfg,
        "DELETE",
        &format!("/people/{ALICE}/skills/tax-helper"),
        &auth(ALICE, "", "user"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn install_request_queues_discovered_entry_and_hides_others() {
    let catalog = tempfile::tempdir().unwrap();
    seed(catalog.path());
    let cfg = config_for(catalog.path(), None);

    let (status, body) = send(
        &cfg,
        "POST",
        "/requests",
        &auth(ALICE, "", "user"),
        Some(json!({
            "entry_id": "mcp/app.linear/linear",
            "distribution_id": "remote-oauth",
            "reason": "Need Linear triage"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let created: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["status"], "pending");
    assert_eq!(created["entry_id"], "mcp/app.linear/linear");
    assert_eq!(created["requested_by"], ALICE);
    let request_id = created["id"].as_str().unwrap().to_owned();
    assert!(request_id.starts_with("req-"));

    let (status, body) = send(
        &cfg,
        "POST",
        "/requests",
        &auth(ALICE, "", "user"),
        Some(json!({ "entry_id": "mcp/app.linear/linear" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let again: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(again["id"], request_id);

    let (status, body) = send(
        &cfg,
        "POST",
        "/requests",
        &auth(ALICE, "", "user"),
        Some(json!({ "entry_id": "first-party/skill/spec-writer" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("already installed"));

    let (status, body) = send(&cfg, "GET", "/requests", &auth(BOB, "", "user"), None).await;
    assert_eq!(status, StatusCode::OK);
    let bob_list: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bob_list["requests"].as_array().unwrap().len(), 0);

    let (status, body) = send(&cfg, "GET", "/requests", &auth(ALICE, "", "admin"), None).await;
    assert_eq!(status, StatusCode::OK);
    let admin_list: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(admin_list["requests"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn c1b_routes_require_bearer_token() {
    let catalog = tempfile::tempdir().unwrap();
    seed(catalog.path());
    let cfg = Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: catalog.path().to_path_buf(),
        token: Some(TEST_TOKEN.into()),
        users_dir: None,
        mount_root: "/opt/agent-os/catalog".into(),
        unpacker: "/opt/agent-os/scripts/unpack_plugins.py".into(),
        refresh_interval: std::time::Duration::from_secs(6 * 60 * 60),
    };
    let (status, _) = send(
        &cfg,
        "POST",
        &format!("/people/{ALICE}/enable"),
        &[],
        Some(json!({ "name": "tax-helper" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
