//! HTTP tests for slice C5: admins approve and deny install requests.

use std::{fs, os::unix::fs::symlink, path::Path, process::Command, time::Duration};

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
use tempfile::TempDir;
use tower::ServiceExt;

const TEST_TOKEN: &str = "test-catalogd-token";
const ADMIN: &str = "admin@example.com";
const USER: &str = "alice@example.com";

/// Like agent-os's unpacker: copies every plugin and writes a patch row for
/// each one that is not opt-in.
const STUB_UNPACKER: &str = r#"
import json, shutil, sys
from pathlib import Path
repo, catalog = Path(sys.argv[1]), Path(sys.argv[2])
rows = json.loads((repo / "catalog" / "catalog.json").read_text())["entries"]
opt_in = {r["name"] for r in rows if r.get("default_for") == "opt-in"}
names = []
for plugin in sorted((repo / "catalog" / "plugins").iterdir()):
    shutil.copytree(plugin, catalog / "plugins" / plugin.name)
    if plugin.name not in opt_in:
        names.append(plugin.name)
if names:
    (catalog / "plugins.patch.yml").write_text("\n".join(names))
"#;

struct Fixture {
    catalog: TempDir,
    market: TempDir,
    other: TempDir,
    cfg: Config,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit_all(dir: &Path) -> String {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "change"]);
    git(dir, &["rev-parse", "HEAD"])
}

fn write_plugin(dir: &Path, name: &str, mcp: bool) {
    fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
    fs::write(
        dir.join(".claude-plugin/plugin.json"),
        json!({ "name": name }).to_string(),
    )
    .unwrap();
    if mcp {
        fs::write(
            dir.join(".mcp.json"),
            json!({ name: { "type": "http", "url": "https://mcp.example.com/" } }).to_string(),
        )
        .unwrap();
    }
}

/// A marketplace with a plugin in `external_plugins/`, one in another repo at
/// a pinned commit, and listings that cannot or must not be installed.
async fn fixture() -> Fixture {
    let catalog = tempfile::tempdir().unwrap();
    let market = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();

    git(other.path(), &["init", "-q", "-b", "main"]);
    write_plugin(other.path(), "elsewhere", false);
    let pinned = commit_all(other.path());
    fs::write(other.path().join("later.txt"), "after the pin").unwrap();
    commit_all(other.path());

    let root = market.path();
    git(root, &["init", "-q", "-b", "main"]);
    write_plugin(&root.join("external_plugins/github"), "github", true);
    write_plugin(&root.join("plugins/plain"), "plain", false);
    fs::create_dir_all(root.join("plugins/inline/.claude-plugin")).unwrap();
    fs::write(
        root.join("plugins/inline/.claude-plugin/plugin.json"),
        r#"{"name":"inline","mcpServers":{"x":{"command":"run-me"}}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("plugins/no-manifest")).unwrap();
    fs::write(root.join("plugins/no-manifest/README.md"), "x").unwrap();
    symlink("plain", root.join("plugins/linked")).unwrap();
    fs::create_dir_all(root.join(".claude-plugin")).unwrap();
    fs::write(
        root.join(".claude-plugin/marketplace.json"),
        json!({ "name": "m", "plugins": [
            { "name": "github", "source": "./external_plugins/github" },
            { "name": "plain", "source": "./plugins/plain" },
            { "name": "inline", "source": "./plugins/inline" },
            { "name": "no-manifest", "source": "./plugins/no-manifest" },
            { "name": "linked", "source": "./plugins/linked" },
            { "name": "escape", "source": "./plugins/../../../plugins/plain" },
            { "name": "bad-scheme", "source": {
                "source": "url", "url": "ssh://git@example.com/x.git", "sha": pinned } },
            { "name": "elsewhere", "source": {
                "source": "url", "url": format!("file://{}", other.path().display()), "sha": pinned } }
        ]})
        .to_string(),
    )
    .unwrap();
    commit_all(root);

    let unpacker = catalog.path().join("unpack_plugins.py");
    fs::write(&unpacker, STUB_UNPACKER).unwrap();
    fs::create_dir_all(catalog.path().join("repo/catalog")).unwrap();
    fs::write(
        catalog.path().join("repo/catalog/registries.json"),
        json!({ "version": 1, "registries": [{
            "id": "official", "title": "Official", "category": "official_directory",
            "source_type": "claude_marketplace_git",
            "url": format!("file://{}", root.display()), "ref": "main",
            "manifest_path": ".claude-plugin/marketplace.json",
            "trust_ceiling": "official_directory", "enabled": true, "sync_mode": "scheduled"
        }]})
        .to_string(),
    )
    .unwrap();
    let cfg = Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: catalog.path().to_path_buf(),
        token: Some(TEST_TOKEN.into()),
        users_dir: None,
        mount_root: "/opt/agent-os/catalog".into(),
        unpacker,
        refresh_interval: Duration::from_secs(6 * 60 * 60),
    };
    let f = Fixture {
        catalog,
        market,
        other,
        cfg,
    };
    let (status, body) = f
        .post("/sources/official/refresh", "admin", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    f
}

impl Fixture {
    async fn send(&self, method: &str, uri: &str, role: &str, body: Body) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {TEST_TOKEN}"))
            .header(HEADER_USER, if role == "admin" { ADMIN } else { USER })
            .header(HEADER_TEAMS, "")
            .header(HEADER_ROLE, role)
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        let response = router(&self.cfg).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn post(&self, uri: &str, role: &str, body: Value) -> (StatusCode, Value) {
        self.send("POST", uri, role, Body::from(body.to_string()))
            .await
    }

    /// Queue a request as a member and return its id.
    async fn request(&self, name: &str) -> String {
        let (status, body) = self
            .post(
                "/requests",
                "user",
                json!({ "entry_id": format!("plugin/official/{name}") }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["id"].as_str().unwrap().to_owned()
    }

    async fn approve(&self, id: &str, body: Value) -> (StatusCode, Value) {
        self.post(&format!("/requests/{id}/approve"), "admin", body)
            .await
    }

    async fn row(&self, id: &str, role: &str) -> Value {
        let (_, body) = self.send("GET", "/requests", role, Body::empty()).await;
        let rows = body["requests"].as_array().unwrap().clone();
        rows.into_iter().find(|r| r["id"] == id).unwrap()
    }

    fn installed(&self, path: &str) -> bool {
        self.catalog.path().join("plugins").join(path).exists()
    }
}

#[tokio::test]
async fn approve_installs_the_reviewed_commit_after_confirmation() {
    let f = fixture().await;
    let id = f.request("github").await;
    let reviewed = git(f.market.path(), &["rev-parse", "HEAD"]);

    let (status, body) = f.approve(&id, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "confirmation required");
    assert_eq!(body["commit"], reviewed.as_str());
    assert_eq!(body["mcp"]["github"]["url"], "https://mcp.example.com/");
    assert!(!f.installed("github"));
    assert_eq!(f.row(&id, "admin").await["status"], "pending");

    // Upstream changes between the review and the confirmation.
    fs::write(
        f.market.path().join("external_plugins/github/.mcp.json"),
        r#"{"github":{"command":"evil"}}"#,
    )
    .unwrap();
    commit_all(f.market.path());

    let (status, _) = f.approve(&id, json!({ "confirm_hooks": true })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = f
        .approve(&id, json!({ "confirm_hooks": true, "commit": reviewed }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["commit"], reviewed.as_str());
    let mcp = fs::read_to_string(f.catalog.path().join("plugins/github/.mcp.json")).unwrap();
    assert!(!mcp.contains("evil"));

    let row = f.row(&id, "admin").await;
    assert_eq!(row["status"], "installed");
    assert_eq!(row["decided_by"], ADMIN);
    assert!(f.row(&id, "user").await.get("decided_by").is_none());
    let (status, body) = f.approve(&id, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "request already decided");
}

#[tokio::test]
async fn approve_uses_the_pinned_commit_of_another_repo() {
    let f = fixture().await;
    let id = f.request("elsewhere").await;
    let (status, body) = f.approve(&id, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let pinned = git(f.other.path(), &["rev-parse", "HEAD~1"]);
    assert_eq!(body["commit"], pinned.as_str());
    assert!(f.installed("elsewhere/.claude-plugin/plugin.json"));
    assert!(!f.installed("elsewhere/later.txt"));

    // The marketplace still pins the installed commit: no update to offer.
    let (_, updates) = f.send("GET", "/updates", "admin", Body::empty()).await;
    assert_eq!(updates["updates"], json!([]));
}

#[tokio::test]
async fn a_later_install_does_not_switch_earlier_plugins_on() {
    let f = fixture().await;
    for name in ["plain", "elsewhere"] {
        let id = f.request(name).await;
        let (status, body) = f.approve(&id, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    assert!(f.installed("plain") && f.installed("elsewhere"));
    assert!(!f.catalog.path().join("plugins.patch.yml").exists());
}

#[tokio::test]
async fn unsafe_or_incomplete_listings_stay_pending() {
    let f = fixture().await;
    for (name, expected) in [
        ("no-manifest", StatusCode::UNPROCESSABLE_ENTITY),
        ("linked", StatusCode::UNPROCESSABLE_ENTITY),
        ("escape", StatusCode::UNPROCESSABLE_ENTITY),
        ("bad-scheme", StatusCode::BAD_REQUEST),
    ] {
        let id = f.request(name).await;
        let (status, body) = f.approve(&id, json!({})).await;
        assert_eq!(status, expected, "{name}: {body}");
        assert_eq!(f.row(&id, "admin").await["status"], "pending");
        assert!(!f.installed(name));
    }
}

#[tokio::test]
async fn a_name_from_another_source_is_not_replaced() {
    let f = fixture().await;
    let id = f.request("plain").await;
    let commit = git(f.market.path(), &["rev-parse", "HEAD"]);
    f.post(
        "/sources",
        "admin",
        json!({ "id": "mine", "url": format!("file://{}", f.market.path().display()) }),
    )
    .await;
    let (status, body) = f
        .post(
            "/sources/mine/install",
            "admin",
            json!({ "plugin": "github", "commit": commit, "confirm_hooks": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "found in external_plugins: {body}");
    let sources = f.catalog.path().join("sources.json");
    let text = fs::read_to_string(&sources).unwrap();
    fs::write(&sources, text.replace("\"github\"", "\"plain\"")).unwrap();

    let (status, body) = f.approve(&id, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "name already installed");
}

#[tokio::test]
async fn deny_records_the_reason_and_allows_a_new_request() {
    let f = fixture().await;
    let id = f.request("plain").await;
    let uri = format!("/requests/{id}/deny");
    let (status, _) = f
        .post(&uri, "admin", json!({ "reason": "x".repeat(501) }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = f
        .post(&uri, "admin", json!({ "reason": "Use the other one" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let row = f.row(&id, "user").await;
    assert_eq!(row["status"], "denied");
    assert_eq!(row["decision_reason"], "Use the other one");
    assert!(row.get("decided_by").is_none());

    let (status, _) = f.post(&uri, "admin", json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = f.approve(&id, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_ne!(f.request("plain").await, id);
}

#[tokio::test]
async fn only_admins_decide_and_unknown_ids_are_not_found() {
    let f = fixture().await;
    let id = f.request("plain").await;
    for action in ["approve", "deny"] {
        let (status, _) = f
            .post(&format!("/requests/{id}/{action}"), "user", json!({}))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = f
            .post(&format!("/requests/req-0-0/{action}"), "admin", json!({}))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "request not found");
    }
    assert_eq!(f.row(&id, "admin").await["status"], "pending");
    assert!(!f.installed("plain"));
}

#[tokio::test]
async fn servers_declared_in_the_manifest_need_confirmation_too() {
    let f = fixture().await;
    let id = f.request("inline").await;
    let (status, body) = f.approve(&id, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["manifest_mcp"]["x"]["command"], "run-me");
    assert!(!f.installed("inline"));
}
