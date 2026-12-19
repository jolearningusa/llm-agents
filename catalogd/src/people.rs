//! Per-person enable/disable, `enabled.json`, and `.catalog-skills` links.
//!
//! Spec: `docs/specs/catalogd.md` ("Per-person enable and install requests").

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    auth::CallerIdentity,
    catalog::UnifiedCatalog,
    schema::{DefaultFor, ItemKind, Lifecycle, is_valid_kebab_name},
};

const MAX_PERSON_ID_LEN: usize = 256;

/// Stored per-person skill choices.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnabledPrefs {
    #[serde(default)]
    pub enabled: Vec<String>,
    #[serde(default)]
    pub disabled: Vec<String>,
}

/// Response for `GET /people/{id}/enabled`.
#[derive(Clone, Debug, Serialize)]
pub struct EnabledState {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
    pub skills: Vec<String>,
}

/// Failure while reading or writing per-person catalog state.
#[derive(Debug)]
pub enum PeopleError {
    Forbidden,
    InvalidId,
    InvalidName,
    NotFound,
    Unavailable(io::ErrorKind),
}

/// True when `id` is a single path segment safe to use as a directory name.
pub fn is_valid_person_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_PERSON_ID_LEN || id == "." || id == ".." {
        return false;
    }
    !id.bytes()
        .any(|b| b == b'/' || b == b'\\' || b == 0 || b == b'\n' || b == b'\r')
}

/// Requires the gate user header and that it matches the path person id.
pub fn require_self(caller: &CallerIdentity, path_id: &str) -> Result<(), PeopleError> {
    if !is_valid_person_id(path_id) {
        return Err(PeopleError::InvalidId);
    }
    match caller.user.as_deref() {
        Some(user) if user == path_id && is_valid_person_id(user) => Ok(()),
        Some(_) | None => Err(PeopleError::Forbidden),
    }
}

pub fn enabled_path(catalog_dir: &Path, person_id: &str) -> PathBuf {
    catalog_dir
        .join("people")
        .join(person_id)
        .join("enabled.json")
}

/// Reads stored prefs, treating a missing file as empty.
pub fn read_prefs(catalog_dir: &Path, person_id: &str) -> Result<EnabledPrefs, PeopleError> {
    let path = enabled_path(catalog_dir, person_id);
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
            tracing::warn!(person = person_id, "enabled.json is malformed");
            PeopleError::Unavailable(io::ErrorKind::InvalidData)
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(EnabledPrefs::default()),
        Err(err) => {
            tracing::error!(kind = ?err.kind(), "reading enabled.json failed");
            Err(PeopleError::Unavailable(err.kind()))
        }
    }
}

fn write_prefs(
    catalog_dir: &Path,
    person_id: &str,
    prefs: &EnabledPrefs,
) -> Result<(), PeopleError> {
    let dir = catalog_dir.join("people").join(person_id);
    fs::create_dir_all(&dir).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "creating people dir failed");
        PeopleError::Unavailable(err.kind())
    })?;
    let path = dir.join("enabled.json");
    let tmp = dir.join("enabled.json.tmp");
    let body = serde_json::to_vec_pretty(prefs)
        .map_err(|_| PeopleError::Unavailable(io::ErrorKind::InvalidData))?;
    fs::write(&tmp, body).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "writing enabled.json tmp failed");
        PeopleError::Unavailable(err.kind())
    })?;
    fs::rename(&tmp, &path).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "renaming enabled.json failed");
        PeopleError::Unavailable(err.kind())
    })?;
    Ok(())
}

fn normalize_prefs(prefs: &mut EnabledPrefs) {
    prefs.enabled.retain(|s| is_valid_kebab_name(s));
    prefs.disabled.retain(|s| is_valid_kebab_name(s));
    prefs.enabled.sort();
    prefs.enabled.dedup();
    prefs.disabled.sort();
    prefs.disabled.dedup();
    prefs
        .enabled
        .retain(|name| !prefs.disabled.iter().any(|d| d == name));
}

/// Visible installed skills the caller may enable, keyed by slug.
fn enableable_skill<'a>(
    catalog: &'a UnifiedCatalog,
    caller: &CallerIdentity,
    slug: &str,
) -> Option<&'a crate::schema::CatalogEntry> {
    let mut chosen: Option<&crate::schema::CatalogEntry> = None;
    for entry in &catalog.entries {
        if entry.kind != ItemKind::Skill
            || entry.lifecycle != Lifecycle::Installed
            || entry.slug != slug
            || !caller.can_view_scope(&entry.scope)
            || entry.default_for == DefaultFor::None
        {
            continue;
        }
        chosen = Some(match chosen {
            Some(current) if current.scope.starts_with("team:") => current,
            Some(_) if entry.scope.starts_with("team:") => entry,
            Some(current) => current,
            None => entry,
        });
    }
    chosen
}

fn skill_is_on(entry: &crate::schema::CatalogEntry, prefs: &EnabledPrefs) -> bool {
    match entry.default_for {
        DefaultFor::Everyone => !prefs.disabled.iter().any(|n| n == &entry.slug),
        DefaultFor::OptIn => prefs.enabled.iter().any(|n| n == &entry.slug),
        DefaultFor::None => false,
    }
}

/// Effective skill slugs that should be linked for this caller.
pub fn effective_skills(
    catalog: &UnifiedCatalog,
    caller: &CallerIdentity,
    prefs: &EnabledPrefs,
) -> Vec<String> {
    let mut by_slug: Vec<&crate::schema::CatalogEntry> = Vec::new();
    for entry in &catalog.entries {
        if entry.kind != ItemKind::Skill
            || entry.lifecycle != Lifecycle::Installed
            || !caller.can_view_scope(&entry.scope)
            || !skill_is_on(entry, prefs)
        {
            continue;
        }
        if let Some(existing) = by_slug.iter_mut().find(|e| e.slug == entry.slug) {
            if entry.scope.starts_with("team:") && !existing.scope.starts_with("team:") {
                *existing = entry;
            }
        } else {
            by_slug.push(entry);
        }
    }
    let mut slugs: Vec<String> = by_slug.into_iter().map(|e| e.slug.clone()).collect();
    slugs.sort();
    slugs
}

fn catalog_contains(canonical_catalog: &Path, candidate: &Path) -> bool {
    match fs::canonicalize(candidate) {
        Ok(resolved) => resolved.starts_with(canonical_catalog),
        Err(_) => false,
    }
}

fn skill_dir_ok(canonical_catalog: &Path, dir: &Path) -> bool {
    dir.is_dir()
        && catalog_contains(canonical_catalog, dir)
        && catalog_contains(canonical_catalog, &dir.join("SKILL.md"))
}

/// Relative path of an unpacked skill folder inside the catalog, if present.
fn skill_rel_path(
    catalog_dir: &Path,
    canonical_catalog: &Path,
    entry: &crate::schema::CatalogEntry,
) -> Option<String> {
    let slug = &entry.slug;
    let mut candidates: Vec<PathBuf> = Vec::new();
    if entry.scope == "platform" {
        candidates.push(catalog_dir.join("skills").join(slug));
        candidates.push(
            catalog_dir
                .join("repo")
                .join("shared")
                .join("skills")
                .join(slug),
        );
    } else if let Some(team) = entry.scope.strip_prefix("team:")
        && is_valid_kebab_name(team)
    {
        let team_root = catalog_dir.join("teams").join(team);
        candidates.push(team_root.join("skills").join(slug));
        candidates.push(team_root.join("plugins").join(slug).join("active"));
        let plugins = team_root.join("plugins");
        if let Ok(read) = fs::read_dir(&plugins) {
            for plugin in read.filter_map(Result::ok) {
                candidates.push(plugin.path().join("active").join("skills").join(slug));
            }
        }
    }
    if let Some(source) = entry.source.as_deref()
        && is_safe_rel_path(source)
    {
        candidates.push(catalog_dir.join("repo").join(source));
        candidates.push(catalog_dir.join(source));
    }
    for dir in candidates {
        if skill_dir_ok(canonical_catalog, &dir) {
            if let Ok(rel) = dir.strip_prefix(catalog_dir) {
                return Some(rel.to_string_lossy().replace('\\', "/"));
            }
            if let Ok(canon) = fs::canonicalize(&dir)
                && let Ok(rel) = canon.strip_prefix(canonical_catalog)
            {
                return Some(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    None
}

fn is_safe_rel_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    path.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn mount_target(mount_root: &str, rel: &str) -> String {
    format!(
        "{}/{}",
        mount_root.trim_end_matches('/'),
        rel.trim_start_matches('/')
    )
}

fn users_contains(canonical_users: &Path, candidate: &Path) -> bool {
    if let Ok(resolved) = fs::canonicalize(candidate) {
        return resolved.starts_with(canonical_users);
    }
    candidate.starts_with(canonical_users)
}

/// Rebuilds `<users>/<id>/home/.catalog-skills` from current prefs.
pub fn reconcile_links(
    catalog_dir: &Path,
    users_dir: &Path,
    mount_root: &str,
    person_id: &str,
    catalog: &UnifiedCatalog,
    caller: &CallerIdentity,
    prefs: &EnabledPrefs,
) -> Result<(), PeopleError> {
    fs::create_dir_all(users_dir).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "creating users dir failed");
        PeopleError::Unavailable(err.kind())
    })?;
    let canonical_users = fs::canonicalize(users_dir).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "canonicalizing users dir failed");
        PeopleError::Unavailable(err.kind())
    })?;
    let canonical_catalog = match fs::canonicalize(catalog_dir) {
        Ok(p) => p,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(PeopleError::Unavailable(err.kind()));
        }
        Err(err) => return Err(PeopleError::Unavailable(err.kind())),
    };

    let person_dir = canonical_users.join(person_id);
    let home = person_dir.join("home");
    if person_dir.exists() && !users_contains(&canonical_users, &person_dir) {
        tracing::warn!(person = person_id, "person dir escapes users root");
        return Err(PeopleError::InvalidId);
    }
    fs::create_dir_all(&home).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "creating person home failed");
        PeopleError::Unavailable(err.kind())
    })?;
    if !users_contains(&canonical_users, &home) {
        tracing::warn!(person = person_id, "person home escapes users root");
        return Err(PeopleError::InvalidId);
    }

    let skills_dir = home.join(".catalog-skills");
    let staging = home.join(".catalog-skills.staging");
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|err| PeopleError::Unavailable(err.kind()))?;
    }
    fs::create_dir(&staging).map_err(|err| PeopleError::Unavailable(err.kind()))?;

    let mut linked = BTreeSet::new();
    for slug in effective_skills(catalog, caller, prefs) {
        let Some(entry) = enableable_skill(catalog, caller, &slug).or_else(|| {
            catalog.entries.iter().find(|e| {
                e.kind == ItemKind::Skill
                    && e.slug == slug
                    && caller.can_view_scope(&e.scope)
                    && e.lifecycle == Lifecycle::Installed
            })
        }) else {
            continue;
        };
        let Some(rel) = skill_rel_path(catalog_dir, &canonical_catalog, entry) else {
            continue;
        };
        let target = mount_target(mount_root, &rel);
        let link = staging.join(&slug);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&target, &link).map_err(|err| {
                tracing::error!(kind = ?err.kind(), skill = %slug, "creating skill link failed");
                PeopleError::Unavailable(err.kind())
            })?;
        }
        #[cfg(not(unix))]
        {
            let _ = (target, link);
        }
        linked.insert(slug);
    }
    let _ = linked;

    if skills_dir.exists() {
        fs::remove_dir_all(&skills_dir).map_err(|err| PeopleError::Unavailable(err.kind()))?;
    }
    fs::rename(&staging, &skills_dir).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "replacing .catalog-skills failed");
        PeopleError::Unavailable(err.kind())
    })?;
    Ok(())
}

/// Enable or disable one skill for the caller, then reconcile links.
#[allow(clippy::too_many_arguments)]
pub fn set_enabled(
    catalog_dir: &Path,
    users_dir: Option<&Path>,
    mount_root: &str,
    caller: &CallerIdentity,
    path_id: &str,
    name: &str,
    enable: bool,
    catalog: &UnifiedCatalog,
) -> Result<(), PeopleError> {
    require_self(caller, path_id)?;
    if !is_valid_kebab_name(name) {
        return Err(PeopleError::InvalidName);
    }
    if enable && enableable_skill(catalog, caller, name).is_none() {
        return Err(PeopleError::NotFound);
    }
    if !enable {
        // Disable is allowed for a currently visible installed skill, including
        // default_for everyone. Unknown names still 404 so callers cannot probe.
        let visible = catalog.entries.iter().any(|e| {
            e.kind == ItemKind::Skill
                && e.lifecycle == Lifecycle::Installed
                && e.slug == name
                && caller.can_view_scope(&e.scope)
        });
        if !visible {
            return Err(PeopleError::NotFound);
        }
    }

    let mut prefs = read_prefs(catalog_dir, path_id)?;
    if enable {
        prefs.enabled.retain(|n| n != name);
        prefs.disabled.retain(|n| n != name);
        prefs.enabled.push(name.to_owned());
    } else {
        prefs.enabled.retain(|n| n != name);
        prefs.disabled.retain(|n| n != name);
        prefs.disabled.push(name.to_owned());
    }
    normalize_prefs(&mut prefs);
    write_prefs(catalog_dir, path_id, &prefs)?;
    tracing::info!(
        person = path_id,
        skill = name,
        enable,
        "updated person skill enablement"
    );

    if let Some(users) = users_dir {
        reconcile_links(
            catalog_dir,
            users,
            mount_root,
            path_id,
            catalog,
            caller,
            &prefs,
        )?;
    }
    Ok(())
}

pub fn enabled_state(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    path_id: &str,
    catalog: &UnifiedCatalog,
) -> Result<EnabledState, PeopleError> {
    require_self(caller, path_id)?;
    let mut prefs = read_prefs(catalog_dir, path_id)?;
    normalize_prefs(&mut prefs);
    Ok(EnabledState {
        skills: effective_skills(catalog, caller, &prefs),
        enabled: prefs.enabled,
        disabled: prefs.disabled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn person_id_rejects_path_escape() {
        assert!(is_valid_person_id("alice@example.com"));
        assert!(is_valid_person_id("ualice234567a"));
        assert!(!is_valid_person_id(""));
        assert!(!is_valid_person_id("."));
        assert!(!is_valid_person_id(".."));
        assert!(!is_valid_person_id("../etc"));
        assert!(!is_valid_person_id("a/b"));
        assert!(!is_valid_person_id("a\\b"));
    }

    #[test]
    fn safe_rel_path_rejects_dotdot() {
        assert!(is_safe_rel_path("shared/skills/spec-writer"));
        assert!(!is_safe_rel_path("../etc/passwd"));
        assert!(!is_safe_rel_path("/abs"));
        assert!(!is_safe_rel_path("a/../b"));
    }
}
