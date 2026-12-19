//! HTTP tests for slice C3: Path B team publishing, quarantine, clash rule,
//! rollback, and unpublish.

use std::path::Path;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use catalogd::{
    Config,
    auth::{HEADER_MAINTAINER_TEAMS, HEADER_ROLE, HEADER_TEAMS, HEADER_USER},
    router,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TEST_TOKEN: &str = "test-catalogd-token";
const ALICE: &str = "alice@example.com";
const BOB: &str = "bob@example.com";
const ADMIN: &str = "admin@example.com";

fn config_for(catalog: &Path) -> Config {
    Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: catalog.to_path_buf(),
        token: Some(TEST_TOKEN.into()),
        users_dir: None,
        mount_root: "/opt/agent-os/catalog".into(),
        unpacker: "/opt/agent-os/scripts/unpack_plugins.py".into(),
        refresh_interval: std::time::Duration::from_secs(6 * 60 * 60),
    }
}

fn auth(user: &str, teams: &str, maintainers: &str, role: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".into(), format!("Bearer {TEST_TOKEN}")),
        (HEADER_USER.into(), user.into()),
        (HEADER_TEAMS.into(), teams.into()),
        (HEADER_MAINTAINER_TEAMS.into(), maintainers.into()),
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

fn skill_md(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: {body}\n---\n# {name}\n")
}

fn skill_body(name: &str) -> Value {
    json!({
        "name": name,
        "kind": "skill",
        "skill_md": skill_md(name, "team skill"),
        "default_for": "opt-in"
    })
}

#[tokio::test]
async fn maintainer_publishes_skill_visible_only_to_team() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path());
    let maintainer = auth(ALICE, "core", "core", "user");
    let member = auth(BOB, "core", "", "user");
    let outsider = auth(BOB, "other", "", "user");

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["version"], 1);
    assert_eq!(created["lifecycle"], "installed");
    assert_eq!(created["active_version"], 1);
    assert!(
        dir.path()
            .join("teams/core/plugins/notes/v1/SKILL.md")
            .is_file()
    );
    assert!(
        dir.path()
            .join("teams/core/plugins/notes/active")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );

    let (status, body) = send(&cfg, "GET", "/teams/core/plugins", &member, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(list["plugins"][0]["name"], "notes");

    let (status, _) = send(&cfg, "GET", "/teams/core/plugins", &outsider, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = send(&cfg, "GET", "/entries?lifecycle=installed", &member, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries: Value = serde_json::from_str(&body).unwrap();
    let found = entries["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"] == "team/core/skill/notes" && e["origin"] == "team_managed");
    assert!(found, "{body}");

    let (status, body) = send(&cfg, "GET", "/entries?lifecycle=installed", &outsider, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries: Value = serde_json::from_str(&body).unwrap();
    let leaked = entries["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["slug"] == "notes");
    assert!(!leaked, "{body}");
}

#[tokio::test]
async fn member_cannot_publish_and_missing_user_is_forbidden() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path());
    let member = auth(BOB, "core", "", "user");

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &member,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("forbidden"));

    let mut no_user = auth(ALICE, "core", "core", "user");
    no_user.retain(|(k, _)| k != HEADER_USER);
    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &no_user,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test]
async fn update_rollback_and_unpublish_keep_immutable_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path());
    let maintainer = auth(ALICE, "core", "core", "user");

    let (status, _) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = send(
        &cfg,
        "PUT",
        "/teams/core/plugins/notes",
        &maintainer,
        Some(json!({
            "kind": "skill",
            "skill_md": skill_md("notes", "second revision")
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let updated: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(updated["version"], 2);
    assert_eq!(updated["active_version"], 2);
    let v1 =
        std::fs::read_to_string(dir.path().join("teams/core/plugins/notes/v1/SKILL.md")).unwrap();
    assert!(v1.contains("team skill"));

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins/notes/rollback",
        &maintainer,
        Some(json!({ "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rolled: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rolled["active_version"], 1);

    let (status, _) = send(
        &cfg,
        "DELETE",
        "/teams/core/plugins/notes",
        &maintainer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(dir.path().join("teams/core/plugins/notes/v1").is_dir());
    assert!(dir.path().join("teams/core/plugins/notes/v2").is_dir());
    assert!(!dir.path().join("teams/core/plugins/notes/active").exists());

    let (status, body) = send(
        &cfg,
        "GET",
        "/entries?lifecycle=installed",
        &maintainer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries: Value = serde_json::from_str(&body).unwrap();
    let still = entries["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["slug"] == "notes");
    assert!(!still, "{body}");
}

#[tokio::test]
async fn hooks_are_quarantined_until_admin_approves() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path());
    let maintainer = auth(ALICE, "core", "core", "user");
    let admin = auth(ADMIN, "", "", "admin");

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(json!({
            "name": "runner",
            "kind": "plugin",
            "files": {
                ".claude-plugin/plugin.json": "{\"name\":\"runner\"}",
                "hooks/hooks.json": "{\"hooks\":[]}"
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(created["lifecycle"], "quarantined");
    assert_eq!(created["active_version"], Value::Null);
    assert!(!dir.path().join("teams/core/plugins/runner/active").exists());

    let (status, body) = send(
        &cfg,
        "GET",
        "/entries?lifecycle=quarantined",
        &maintainer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries: Value = serde_json::from_str(&body).unwrap();
    assert!(
        entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["slug"] == "runner" && e["lifecycle"] == "quarantined"),
        "{body}"
    );

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins/runner/approve",
        &maintainer,
        Some(json!({ "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins/runner/approve",
        &admin,
        Some(json!({ "version": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let approved: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(approved["lifecycle"], "installed");
    assert_eq!(approved["active_version"], 1);
}

#[tokio::test]
async fn git_backed_name_clash_is_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let skill = dir.path().join("teams/core/skills/notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), skill_md("notes", "path a")).unwrap();
    let cfg = config_for(dir.path());
    let maintainer = auth(ALICE, "core", "core", "user");

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("name clashes with a git-backed entry"));
}

#[tokio::test]
async fn rejects_path_escape_and_duplicate_post() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path());
    let maintainer = auth(ALICE, "core", "core", "user");

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(json!({
            "name": "notes",
            "skill_md": skill_md("notes", "ok"),
            "files": { "../secret": "nope" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, _) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/core/plugins",
        &maintainer,
        Some(skill_body("notes")),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("plugin already exists"));
}

#[tokio::test]
async fn admin_can_publish_for_any_team() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config_for(dir.path());
    let admin = auth(ADMIN, "", "", "admin");
    let (status, body) = send(
        &cfg,
        "POST",
        "/teams/finance/plugins",
        &admin,
        Some(skill_body("ledger")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}
