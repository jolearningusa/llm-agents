//! HTTP tests for slice C2: source registry, discovery sync, pinned install,
//! updates, upgrade, and rollback.

use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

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
const ADMIN: &str = "admin@example.com";
const USER: &str = "alice@example.com";

const STUB_UNPACKER: &str = r#"#!/usr/bin/env python3
import shutil, sys
from pathlib import Path
repo, catalog = Path(sys.argv[1]), Path(sys.argv[2])
plugins_src = repo / "catalog" / "plugins"
plugins_dest = catalog / "plugins"
skills_dest = catalog / "skills"
plugins_dest.mkdir(parents=True, exist_ok=True)
skills_dest.mkdir(parents=True, exist_ok=True)
for child in list(plugins_dest.iterdir()):
    if child.is_dir():
        shutil.rmtree(child)
    else:
        child.unlink()
rows = []
if plugins_src.is_dir():
    for plugin_dir in sorted(p for p in plugins_src.iterdir() if p.is_dir()):
        dest = plugins_dest / plugin_dir.name
        if dest.exists():
            shutil.rmtree(dest)
        shutil.copytree(plugin_dir, dest)
        skills = plugin_dir / "skills"
        if skills.is_dir():
            for skill in skills.iterdir():
                if (skill / "SKILL.md").is_file():
                    target = skills_dest / skill.name
                    if target.exists():
                        shutil.rmtree(target)
                    shutil.copytree(skill, target)
        if (plugin_dir / "hooks" / "hooks.json").is_file() or (plugin_dir / ".mcp.json").is_file():
            rows.append(plugin_dir.name)
patch = catalog / "plugins.patch.yml"
if rows:
    patch.write_text("insert:\n" + "".join(f"  - {n}\n" for n in rows))
elif patch.exists():
    patch.unlink()
"#;

fn config_for(catalog: &Path, unpacker: &Path) -> Config {
    Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: catalog.to_path_buf(),
        token: Some(TEST_TOKEN.into()),
        users_dir: None,
        mount_root: "/opt/agent-os/catalog".into(),
        unpacker: unpacker.to_path_buf(),
        refresh_interval: Duration::from_secs(6 * 60 * 60),
    }
}

fn auth(user: &str, role: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".into(), format!("Bearer {TEST_TOKEN}")),
        (HEADER_USER.into(), user.into()),
        (HEADER_TEAMS.into(), String::new()),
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
    let request = if let Some(body) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let response = router(config).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn write_unpacker(dir: &Path) -> PathBuf {
    let path = dir.join("unpack_plugins.py");
    fs::write(&path, STUB_UNPACKER).unwrap();
    path
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "catalogd")
        .env("GIT_AUTHOR_EMAIL", "catalogd@example.com")
        .env("GIT_COMMITTER_NAME", "catalogd")
        .env("GIT_COMMITTER_EMAIL", "catalogd@example.com")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

fn git_sha(dir: &Path) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn init_plugin_repo(dir: &Path, name: &str, with_hooks: bool) -> String {
    fs::create_dir_all(dir.join(name).join(".claude-plugin")).unwrap();
    fs::write(
        dir.join(name).join(".claude-plugin").join("plugin.json"),
        format!(r#"{{"name":"{name}","description":"Demo plugin"}}"#),
    )
    .unwrap();
    if with_hooks {
        fs::create_dir_all(dir.join(name).join("hooks")).unwrap();
        fs::write(
            dir.join(name).join("hooks").join("hooks.json"),
            r#"{"hooks":{"PreToolUse":[{"command":"echo hi"}]}}"#,
        )
        .unwrap();
    }
    git(dir, &["init", "-b", "main"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "add plugin"]);
    git_sha(dir)
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn serve_json(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://{addr}/v0.1/servers")
}

/// Serves one JSON body per request, in order, and records each request line.
fn serve_json_pages(pages: Vec<String>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    thread::spawn(move || {
        for body in pages {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]);
            log.lock()
                .unwrap()
                .push(request.lines().next().unwrap_or_default().to_owned());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (format!("http://{addr}/v0.1/servers"), seen)
}

#[tokio::test]
async fn mcp_registry_sync_follows_next_cursor() {
    let catalog = tempfile::tempdir().unwrap();
    let unpacker = write_unpacker(catalog.path());
    fs::create_dir_all(catalog.path().join("repo").join("catalog")).unwrap();
    let (url, seen) = serve_json_pages(vec![
        r#"{"servers":[{"server":{"name":"io.example/alpha","description":"A"},"_meta":{"io.modelcontextprotocol.registry/official":{"status":"active"}}}],"metadata":{"nextCursor":"io.example/alpha:1.0.0","count":1}}"#.to_owned(),
        r#"{"servers":[{"server":{"name":"io.example/beta","description":"B"}},{"server":{"name":"io.other/beta","description":"Other B"}},{"server":{"name":"io.example/gone"},"_meta":{"io.modelcontextprotocol.registry/official":{"status":"deleted"}}},{"server":{"name":"io.example/old"},"_meta":{"io.modelcontextprotocol.registry/official":{"status":"deprecated"}}}],"metadata":{"count":3}}"#.to_owned(),
    ]);
    fs::write(
        catalog.path().join("repo").join("catalog").join("registries.json"),
        format!(
            r#"{{"version":1,"registries":[{{"id":"mcp-registry","title":"MCP","category":"public_registry","source_type":"mcp_registry_http","url":"{url}","trust_ceiling":"registry_verified","enabled":true,"sync_mode":"scheduled"}}]}}"#
        ),
    )
    .unwrap();
    let cfg = config_for(catalog.path(), &unpacker);
    let (status, body) = send(
        &cfg,
        "POST",
        "/sources/mcp-registry/refresh",
        &auth(ADMIN, "admin"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(requests[0].contains("limit=100"), "{}", requests[0]);
    assert!(!requests[0].contains("cursor="), "{}", requests[0]);
    assert!(
        requests[1].contains("cursor=io.example%2Falpha%3A1.0.0"),
        "{}",
        requests[1]
    );

    let snap: Value = serde_json::from_str(
        &fs::read_to_string(catalog.path().join("discovery").join("mcp-registry.json")).unwrap(),
    )
    .unwrap();
    let slugs: Vec<&str> = snap["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["slug"].as_str().unwrap())
        .collect();
    assert_eq!(
        slugs,
        ["io-example-alpha", "io-example-beta", "io-other-beta"]
    );
}

#[tokio::test]
async fn non_admin_cannot_list_sources() {
    let catalog = tempfile::tempdir().unwrap();
    let unpacker = write_unpacker(catalog.path());
    let cfg = config_for(catalog.path(), &unpacker);
    let (status, body) = send(&cfg, "GET", "/sources", &auth(USER, "user"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.contains("forbidden"));
}

#[tokio::test]
async fn register_refresh_browse_and_pin_install() {
    let catalog = tempfile::tempdir().unwrap();
    let unpacker = write_unpacker(catalog.path());
    let repo = tempfile::tempdir().unwrap();
    let sha = init_plugin_repo(repo.path(), "demo-plugin", false);
    let cfg = config_for(catalog.path(), &unpacker);
    let admin = auth(ADMIN, "admin");

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources",
        &admin,
        Some(json!({
            "id": "acme-plugins",
            "url": file_url(repo.path()),
            "ref": "main"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources",
        &admin,
        Some(json!({
            "id": "acme-plugins",
            "url": file_url(repo.path())
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources",
        &admin,
        Some(json!({ "id": "bad", "url": "http://example.com/repo.git" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = send(&cfg, "POST", "/sources/acme-plugins/refresh", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(&cfg, "GET", "/sources/acme-plugins/plugins", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(listed["plugins"][0]["name"], "demo-plugin");
    assert_eq!(listed["plugins"][0]["installed"], false);

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources/acme-plugins/install",
        &admin,
        Some(json!({ "plugin": "demo-plugin", "commit": "main" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources/acme-plugins/install",
        &admin,
        Some(json!({ "plugin": "demo-plugin", "commit": sha })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(catalog.path().join("plugins").join("demo-plugin").is_dir());

    let (status, body) = send(
        &cfg,
        "GET",
        "/entries?lifecycle=installed&q=demo-plugin",
        &auth(USER, "user"),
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
            .any(|e| e["slug"] == "demo-plugin" && e["lifecycle"] == "installed"),
        "{body}"
    );
}

#[tokio::test]
async fn hooks_require_confirmation_then_upgrade_and_rollback() {
    let catalog = tempfile::tempdir().unwrap();
    let unpacker = write_unpacker(catalog.path());
    let repo = tempfile::tempdir().unwrap();
    let sha1 = init_plugin_repo(repo.path(), "hooked", true);
    let cfg = config_for(catalog.path(), &unpacker);
    let admin = auth(ADMIN, "admin");

    send(
        &cfg,
        "POST",
        "/sources",
        &admin,
        Some(json!({ "id": "hooks-src", "url": file_url(repo.path()) })),
    )
    .await;
    send(&cfg, "POST", "/sources/hooks-src/refresh", &admin, None).await;

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources/hooks-src/install",
        &admin,
        Some(json!({ "plugin": "hooked", "commit": sha1 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("confirmation required"));

    let (status, body) = send(
        &cfg,
        "POST",
        "/sources/hooks-src/install",
        &admin,
        Some(json!({ "plugin": "hooked", "commit": sha1, "confirm_hooks": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    fs::write(
        repo.path().join("hooked").join("README.md"),
        "plugin update\n",
    )
    .unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-m", "touch plugin"]);
    let sha2 = git_sha(repo.path());
    send(&cfg, "POST", "/sources/hooks-src/refresh", &admin, None).await;

    let (status, body) = send(&cfg, "GET", "/updates", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let updates: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(updates["updates"][0]["name"], "hooked");
    assert_eq!(updates["updates"][0]["available_commit"], sha2);

    let (status, body) = send(
        &cfg,
        "POST",
        "/plugins/hooked/upgrade",
        &admin,
        Some(json!({ "commit": sha2, "confirm_hooks": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(&cfg, "POST", "/plugins/hooked/rollback", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rolled: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rolled["commit"], sha1);
}

#[tokio::test]
async fn marketplace_and_docker_and_mcp_registry_sync() {
    let catalog = tempfile::tempdir().unwrap();
    let unpacker = write_unpacker(catalog.path());
    fs::create_dir_all(catalog.path().join("repo").join("catalog")).unwrap();

    let market = tempfile::tempdir().unwrap();
    fs::create_dir_all(market.path().join(".claude-plugin")).unwrap();
    fs::write(
        market
            .path()
            .join(".claude-plugin")
            .join("marketplace.json"),
        r#"{
            "name": "official",
            "plugins": [{
                "name": "linear",
                "description": "Linear plugin",
                "source": "./plugins/linear",
                "lspServers": {"rust": {}}
            }, {
                "name": "document-skills",
                "description": "Office documents",
                "source": "./",
                "strict": false,
                "skills": ["./skills/xlsx", "./skills/pdf/"]
            }],
            "renames": {"linear": "old-linear"}
        }"#,
    )
    .unwrap();
    git(market.path(), &["init", "-b", "main"]);
    git(market.path(), &["add", "."]);
    git(market.path(), &["commit", "-m", "marketplace"]);

    let docker = tempfile::tempdir().unwrap();
    fs::create_dir_all(docker.path().join("servers").join("linear")).unwrap();
    fs::write(
        docker.path().join("servers").join("linear").join("server.yaml"),
        "name: linear\ndescription: Linear MCP\nsource:\n  commit: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n  project: https://github.com/linear/linear-mcp\nimage: mcp/linear\n",
    )
    .unwrap();
    git(docker.path(), &["init", "-b", "main"]);
    git(docker.path(), &["add", "."]);
    git(docker.path(), &["commit", "-m", "docker"]);

    let mcp_url = serve_json(
        r#"{"servers":[{"name":"io.example/weather","description":"Weather","status":"active","repository":{"url":"https://github.com/example/weather"}},{"name":"io.example/old","status":"deprecated"}]}"#,
    );

    fs::write(
        catalog
            .path()
            .join("repo")
            .join("catalog")
            .join("registries.json"),
        format!(
            r#"{{
              "version": 1,
              "registries": [
                {{
                  "id": "anthropic-official",
                  "title": "Anthropic",
                  "category": "official_directory",
                  "source_type": "claude_marketplace_git",
                  "url": "{}",
                  "ref": "main",
                  "manifest_path": ".claude-plugin/marketplace.json",
                  "trust_ceiling": "official_directory",
                  "enabled": true,
                  "sync_mode": "scheduled"
                }},
                {{
                  "id": "docker-mcp",
                  "title": "Docker",
                  "category": "public_registry",
                  "source_type": "docker_mcp_git",
                  "url": "{}",
                  "ref": "main",
                  "manifest_path": "servers",
                  "trust_ceiling": "official_directory",
                  "enabled": true,
                  "sync_mode": "scheduled"
                }},
                {{
                  "id": "mcp-registry",
                  "title": "MCP",
                  "category": "public_registry",
                  "source_type": "mcp_registry_http",
                  "url": "{}",
                  "trust_ceiling": "registry_verified",
                  "enabled": true,
                  "sync_mode": "scheduled"
                }},
                {{
                  "id": "smithery",
                  "title": "Smithery",
                  "category": "public_registry",
                  "source_type": "manual_only",
                  "url": "https://smithery.ai",
                  "trust_ceiling": "community_unverified",
                  "enabled": true,
                  "sync_mode": "manual"
                }}
              ]
            }}"#,
            file_url(market.path()),
            file_url(docker.path()),
            mcp_url
        ),
    )
    .unwrap();

    let cfg = config_for(catalog.path(), &unpacker);
    let admin = auth(ADMIN, "admin");

    for id in [
        "anthropic-official",
        "docker-mcp",
        "mcp-registry",
        "smithery",
    ] {
        let (status, body) = send(
            &cfg,
            "POST",
            &format!("/sources/{id}/refresh"),
            &admin,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{id} {body}");
    }

    assert!(
        catalog
            .path()
            .join("discovery")
            .join("anthropic-official.json")
            .is_file()
    );
    let anthropic: Value = serde_json::from_str(
        &fs::read_to_string(
            catalog
                .path()
                .join("discovery")
                .join("anthropic-official.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(anthropic["entries"][0]["slug"], "linear");
    assert_eq!(anthropic["entries"][0]["lifecycle"], "discovered");
    assert_eq!(anthropic["entries"][1]["slug"], "document-skills");
    assert_eq!(
        anthropic["entries"][1]["components"]["skills"],
        json!(["xlsx", "pdf"])
    );

    let docker_snap: Value = serde_json::from_str(
        &fs::read_to_string(catalog.path().join("discovery").join("docker-mcp.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(docker_snap["entries"][0]["slug"], "linear");

    let mcp_snap: Value = serde_json::from_str(
        &fs::read_to_string(catalog.path().join("discovery").join("mcp-registry.json")).unwrap(),
    )
    .unwrap();
    let slugs: Vec<&str> = mcp_snap["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, vec!["io-example-weather"]);
    assert!(
        !catalog
            .path()
            .join("discovery")
            .join("smithery.json")
            .exists()
    );

    let (status, body) = send(
        &cfg,
        "GET",
        "/entries?lifecycle=discovered&q=linear",
        &auth(USER, "user"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn missing_unpacker_leaves_previous_state() {
    let catalog = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let sha = init_plugin_repo(repo.path(), "demo-plugin", false);
    let cfg = config_for(catalog.path(), Path::new("/no/such/unpack_plugins.py"));
    let admin = auth(ADMIN, "admin");
    send(
        &cfg,
        "POST",
        "/sources",
        &admin,
        Some(json!({ "id": "acme-plugins", "url": file_url(repo.path()) })),
    )
    .await;
    let (status, body) = send(
        &cfg,
        "POST",
        "/sources/acme-plugins/install",
        &admin,
        Some(json!({ "plugin": "demo-plugin", "commit": sha })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(!catalog.path().join("plugins").join("demo-plugin").exists());
}
