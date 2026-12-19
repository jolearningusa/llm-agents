//! Staging and unpacker invocation for pinned installs.
//!
//! `unpack_plugins.py` clears its plugins destination, so catalogd always runs
//! it against a staging tree that holds every currently installed plugin plus
//! the one being installed, then swaps the result into Zone 3.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use crate::schema::is_valid_kebab_name;

#[derive(Debug)]
pub enum UnpackError {
    MissingUnpacker,
    Failed,
    Unsafe,
}

pub fn plugin_needs_confirm(plugin_dir: &Path) -> (bool, serde_json::Value) {
    let hooks = plugin_dir.join("hooks").join("hooks.json");
    let mcp = plugin_dir.join(".mcp.json");
    let harness = plugin_dir.join("cordis.patch.yml").is_file();
    let mut review = serde_json::json!({});
    let mut needs = false;
    if hooks.is_file() {
        needs = true;
        if let Ok(text) = fs::read_to_string(&hooks)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
        {
            review["hooks"] = val;
        }
    }
    if mcp.is_file() {
        needs = true;
        if let Ok(text) = fs::read_to_string(&mcp)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
        {
            review["mcp"] = val;
        }
    }
    if harness {
        needs = true;
        review["harness_plugin"] = serde_json::json!(true);
    }
    (needs, review)
}

fn copy_dir_safe(src: &Path, dest: &Path) -> Result<(), UnpackError> {
    fs::create_dir_all(dest).map_err(|_| UnpackError::Failed)?;
    for entry in fs::read_dir(src).map_err(|_| UnpackError::Failed)? {
        let entry = entry.map_err(|_| UnpackError::Failed)?;
        let from = entry.path();
        let name = entry.file_name();
        if name == ".git" || name == "logs" {
            continue;
        }
        let to = dest.join(&name);
        let meta = fs::symlink_metadata(&from).map_err(|_| UnpackError::Failed)?;
        if meta.file_type().is_symlink() {
            return Err(UnpackError::Unsafe);
        }
        if meta.is_dir() {
            copy_dir_safe(&from, &to)?;
        } else if meta.is_file() {
            fs::copy(&from, &to).map_err(|_| UnpackError::Failed)?;
        }
    }
    Ok(())
}

fn is_plugin_dir(dir: &Path) -> bool {
    dir.join(".claude-plugin").join("plugin.json").is_file()
        || dir.join(".codex-plugin").join("plugin.json").is_file()
        || dir.join("plugin.json").is_file()
}

pub fn find_plugin_dir(checkout: &Path, name: &str, subpath: Option<&str>) -> Option<PathBuf> {
    let root = match subpath {
        Some(sub) if !sub.is_empty() => checkout.join(sub),
        _ => checkout.to_path_buf(),
    };
    let candidates = [
        root.join(name),
        root.join("plugins").join(name),
        root.join("catalog").join("plugins").join(name),
        root.clone(),
    ];
    for dir in candidates {
        if !dir.is_dir() {
            continue;
        }
        if is_plugin_dir(&dir) {
            if dir == root {
                if dir.file_name().and_then(|n| n.to_str()) == Some(name) {
                    return Some(dir);
                }
            } else {
                return Some(dir);
            }
        }
        if dir.join("SKILL.md").is_file()
            && (dir.file_name().and_then(|n| n.to_str()) == Some(name) || dir == root)
        {
            return Some(dir);
        }
    }
    None
}

fn present_agent_plugins_manifest(dest: &Path) -> Result<(), UnpackError> {
    if dest.join("plugin.json").is_file()
        && !dest.join(".claude-plugin").join("plugin.json").is_file()
        && !dest.join(".codex-plugin").join("plugin.json").is_file()
    {
        fs::create_dir_all(dest.join(".claude-plugin")).map_err(|_| UnpackError::Failed)?;
        fs::copy(
            dest.join("plugin.json"),
            dest.join(".claude-plugin").join("plugin.json"),
        )
        .map_err(|_| UnpackError::Failed)?;
    }
    Ok(())
}

fn copy_live_plugins(catalog_dir: &Path, staging_plugins: &Path) -> Result<(), UnpackError> {
    let live = catalog_dir.join("plugins");
    if !live.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(&live).map_err(|_| UnpackError::Failed)? {
        let entry = entry.map_err(|_| UnpackError::Failed)?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') || !is_valid_kebab_name(name_str) {
            continue;
        }
        if entry.path().is_dir() {
            copy_dir_safe(&entry.path(), &staging_plugins.join(name_str))?;
        }
    }
    Ok(())
}

/// Stage a plugin or skill at the checked-out tree and unpack into `catalog_dir`.
pub fn install_from_checkout(
    catalog_dir: &Path,
    checkout: &Path,
    name: &str,
    unpacker: &Path,
    mount_root: &str,
    subpath: Option<&str>,
) -> Result<(), UnpackError> {
    if !is_valid_kebab_name(name) {
        return Err(UnpackError::Failed);
    }
    let Some(plugin_dir) = find_plugin_dir(checkout, name, subpath) else {
        return Err(UnpackError::Failed);
    };

    let staging_root = catalog_dir.join(".staging-install");
    let _ = fs::remove_dir_all(&staging_root);
    fs::create_dir_all(&staging_root).map_err(|_| UnpackError::Failed)?;
    let staging_repo = staging_root.join("repo");
    let staging_catalog = staging_root.join("catalog");
    let staging_plugins = staging_repo.join("catalog").join("plugins");
    fs::create_dir_all(&staging_plugins).map_err(|_| UnpackError::Failed)?;
    fs::create_dir_all(&staging_catalog).map_err(|_| UnpackError::Failed)?;

    let is_plugin = is_plugin_dir(&plugin_dir);

    if is_plugin {
        copy_live_plugins(catalog_dir, &staging_plugins)?;
        let dest = staging_plugins.join(name);
        if dest.exists() {
            fs::remove_dir_all(&dest).map_err(|_| UnpackError::Failed)?;
        }
        copy_dir_safe(&plugin_dir, &dest)?;
        present_agent_plugins_manifest(&dest)?;

        let catalog_json = serde_json::json!({
            "version": 1,
            "entries": [{
                "name": name,
                "kind": "plugin",
                "source": format!("catalog/plugins/{name}"),
                "default_for": "opt-in"
            }]
        });
        fs::write(
            staging_repo.join("catalog").join("catalog.json"),
            serde_json::to_vec_pretty(&catalog_json).map_err(|_| UnpackError::Failed)?,
        )
        .map_err(|_| UnpackError::Failed)?;

        if !unpacker.is_file() {
            let _ = fs::remove_dir_all(&staging_root);
            return Err(UnpackError::MissingUnpacker);
        }
        let status = Command::new("python3")
            .arg(unpacker)
            .arg(&staging_repo)
            .arg(&staging_catalog)
            .arg("--mount-root")
            .arg(mount_root)
            .status()
            .map_err(|_| UnpackError::Failed)?;
        if !status.success() || !staging_catalog.join("plugins").join(name).is_dir() {
            let _ = fs::remove_dir_all(&staging_root);
            return Err(UnpackError::Failed);
        }
        swap_unpacked(catalog_dir, &staging_catalog)?;
    } else {
        let skill_dest = catalog_dir.join("skills").join(name);
        let tmp = catalog_dir.join("skills").join(format!(".{name}.tmp"));
        let _ = fs::remove_dir_all(&tmp);
        copy_dir_safe(&plugin_dir, &tmp)?;
        if !tmp.join("SKILL.md").is_file() {
            let _ = fs::remove_dir_all(&tmp);
            let _ = fs::remove_dir_all(&staging_root);
            return Err(UnpackError::Failed);
        }
        if skill_dest.exists() {
            fs::remove_dir_all(&skill_dest).map_err(|_| UnpackError::Failed)?;
        }
        fs::create_dir_all(catalog_dir.join("skills")).map_err(|_| UnpackError::Failed)?;
        fs::rename(&tmp, &skill_dest).map_err(|_| UnpackError::Failed)?;
    }

    let _ = fs::remove_dir_all(&staging_root);
    Ok(())
}

fn swap_unpacked(catalog_dir: &Path, staging_catalog: &Path) -> Result<(), UnpackError> {
    fs::create_dir_all(catalog_dir.join("plugins")).map_err(|_| UnpackError::Failed)?;
    fs::create_dir_all(catalog_dir.join("skills")).map_err(|_| UnpackError::Failed)?;

    let live_plugins = catalog_dir.join("plugins");
    let staged_plugins = staging_catalog.join("plugins");
    let tmp_plugins = catalog_dir.join("plugins.tmp");
    let _ = fs::remove_dir_all(&tmp_plugins);
    if staged_plugins.is_dir() {
        copy_dir_safe(&staged_plugins, &tmp_plugins)?;
    } else {
        fs::create_dir_all(&tmp_plugins).map_err(|_| UnpackError::Failed)?;
    }
    if live_plugins.exists() {
        fs::remove_dir_all(&live_plugins).map_err(|_| UnpackError::Failed)?;
    }
    fs::rename(&tmp_plugins, &live_plugins).map_err(|_| UnpackError::Failed)?;

    let staged_skills = staging_catalog.join("skills");
    if staged_skills.is_dir() {
        for entry in fs::read_dir(&staged_skills).map_err(|_| UnpackError::Failed)? {
            let entry = entry.map_err(|_| UnpackError::Failed)?;
            let skill_name = entry.file_name();
            let dest = catalog_dir.join("skills").join(&skill_name);
            let tmp = catalog_dir
                .join("skills")
                .join(format!(".{}.tmp", skill_name.to_string_lossy()));
            let _ = fs::remove_dir_all(&tmp);
            copy_dir_safe(&entry.path(), &tmp)?;
            if dest.exists() {
                fs::remove_dir_all(&dest).map_err(|_| UnpackError::Failed)?;
            }
            fs::rename(&tmp, &dest).map_err(|_| UnpackError::Failed)?;
        }
    }

    let staged_patch = staging_catalog.join("plugins.patch.yml");
    let dest_patch = catalog_dir.join("plugins.patch.yml");
    if staged_patch.is_file() {
        let tmp = catalog_dir.join("plugins.patch.yml.tmp");
        fs::copy(&staged_patch, &tmp).map_err(|_| UnpackError::Failed)?;
        fs::rename(&tmp, &dest_patch).map_err(|_| UnpackError::Failed)?;
    }
    Ok(())
}

pub fn inspect_checkout_plugin(
    checkout: &Path,
    name: &str,
    subpath: Option<&str>,
) -> Option<(PathBuf, bool, serde_json::Value)> {
    let dir = find_plugin_dir(checkout, name, subpath)?;
    let (needs, review) = plugin_needs_confirm(&dir);
    Some((dir, needs, review))
}

pub fn summarize_plugin(dir: &Path) -> serde_json::Value {
    let mut skills = Vec::new();
    let skills_dir = dir.join("skills");
    if skills_dir.is_dir()
        && let Ok(rd) = fs::read_dir(&skills_dir)
    {
        for entry in rd.flatten() {
            if entry.path().join("SKILL.md").is_file()
                && let Some(name) = entry.file_name().to_str()
            {
                skills.push(name.to_owned());
            }
        }
    }
    if dir.join("SKILL.md").is_file()
        && let Some(name) = dir.file_name().and_then(|n| n.to_str())
    {
        skills.push(name.to_owned());
    }
    let hooks = dir.join("hooks").join("hooks.json").is_file();
    let mcp = dir.join(".mcp.json").is_file();
    serde_json::json!({
        "skills": skills,
        "hooks": hooks,
        "mcp": mcp,
    })
}

pub fn plugin_description(dir: &Path) -> String {
    for rel in [
        ".claude-plugin/plugin.json",
        ".codex-plugin/plugin.json",
        "plugin.json",
    ] {
        let path = dir.join(rel);
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(desc) = val.get("description").and_then(|v| v.as_str())
        {
            return desc.to_owned();
        }
    }
    if let Ok(text) = fs::read_to_string(dir.join("SKILL.md")) {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("description:") {
                return rest.trim().trim_matches('"').to_owned();
            }
        }
    }
    String::new()
}
