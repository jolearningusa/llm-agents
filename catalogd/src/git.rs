//! Git CLI helpers for C2 source mirrors. No libgit2.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug)]
pub struct GitError {
    pub kind: std::io::ErrorKind,
}

fn git_error() -> GitError {
    GitError {
        kind: std::io::ErrorKind::Other,
    }
}

fn apply_auth(cmd: &mut Command, auth_env: Option<&str>, askpass: Option<&Path>) {
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    if let (Some(var), Some(script)) = (auth_env, askpass)
        && std::env::var_os(var).is_some()
    {
        cmd.env("GIT_ASKPASS", script);
        cmd.env("CATALOGD_GIT_AUTH_ENV", var);
        cmd.env("GIT_ASKPASS_REQUIRE", "force");
    }
}

fn write_askpass(catalog_dir: &Path) -> Result<PathBuf, GitError> {
    let path = catalog_dir.join(".git-askpass");
    let mut file = fs::File::create(&path).map_err(|err| GitError { kind: err.kind() })?;
    file.write_all(
        b"#!/bin/sh\n# Prints the token named by CATALOGD_GIT_AUTH_ENV. Never logs it.\nprintenv \"$CATALOGD_GIT_AUTH_ENV\"\n",
    )
    .map_err(|err| GitError { kind: err.kind() })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = file
            .metadata()
            .map_err(|err| GitError { kind: err.kind() })?
            .permissions();
        perms.set_mode(0o700);
        fs::set_permissions(&path, perms).map_err(|err| GitError { kind: err.kind() })?;
    }
    Ok(path)
}

fn run_git(
    args: &[&str],
    git_dir: Option<&Path>,
    auth_env: Option<&str>,
    askpass: Option<&Path>,
) -> Result<String, GitError> {
    let mut cmd = Command::new("git");
    apply_auth(&mut cmd, auth_env, askpass);
    if let Some(dir) = git_dir {
        cmd.arg("--git-dir").arg(dir);
    }
    cmd.args(args);
    let output = cmd.output().map_err(|err| GitError { kind: err.kind() })?;
    if !output.status.success() {
        tracing::warn!(
            code = output.status.code(),
            kind = ?git_error().kind,
            "git command failed"
        );
        return Err(git_error());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn is_allowed_url(url: &str) -> bool {
    let url = url.trim();
    if url.contains('\0') || url.contains('\n') {
        return false;
    }
    url.starts_with("https://")
        || url.starts_with("ssh://")
        || url.starts_with("file://")
        || url.starts_with("git@")
}

pub fn mirror_path(catalog_dir: &Path, source_id: &str) -> PathBuf {
    catalog_dir.join("sources").join(source_id)
}

fn mirror_ready(dest: &Path) -> bool {
    dest.join("HEAD").is_file()
}

/// Clone a bare mirror, or fetch if it already exists.
pub fn ensure_mirror(
    catalog_dir: &Path,
    source_id: &str,
    url: &str,
    auth_env: Option<&str>,
) -> Result<PathBuf, GitError> {
    let dest = mirror_path(catalog_dir, source_id);
    let askpass = if auth_env.is_some() {
        Some(write_askpass(catalog_dir)?)
    } else {
        None
    };
    if mirror_ready(&dest) {
        fetch_mirror(&dest, auth_env, askpass.as_deref())?;
        return Ok(dest);
    }
    if dest.exists() {
        fs::remove_dir_all(&dest).map_err(|err| GitError { kind: err.kind() })?;
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|err| GitError { kind: err.kind() })?;
    }
    let dest_str = dest.to_string_lossy();
    run_git(
        &["clone", "--bare", url, dest_str.as_ref()],
        None,
        auth_env,
        askpass.as_deref(),
    )?;
    // Some git builds omit remote.origin.fetch on --bare clones; set it so
    // later fetches update refs/heads rather than only FETCH_HEAD.
    let _ = run_git(
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/*",
        ],
        Some(&dest),
        None,
        None,
    );
    fetch_mirror(&dest, auth_env, askpass.as_deref())?;
    Ok(dest)
}

fn fetch_mirror(
    dest: &Path,
    auth_env: Option<&str>,
    askpass: Option<&Path>,
) -> Result<(), GitError> {
    run_git(
        &[
            "fetch",
            "--prune",
            "origin",
            "+refs/heads/*:refs/heads/*",
            "+refs/tags/*:refs/tags/*",
        ],
        Some(dest),
        auth_env,
        askpass,
    )?;
    Ok(())
}

/// Point an existing mirror at `url`. Marketplaces can move a plugin to
/// another repo, and a mirror must not keep serving the old one.
pub fn set_origin(mirror: &Path, url: &str) -> Result<(), GitError> {
    if mirror_ready(mirror) {
        run_git(
            &["config", "remote.origin.url", url],
            Some(mirror),
            None,
            None,
        )?;
    }
    Ok(())
}

pub fn resolve_ref(mirror: &Path, rev: &str) -> Result<String, GitError> {
    if let Ok(sha) = run_git(&["rev-parse", "--verify", rev], Some(mirror), None, None)
        && is_commit_sha(&sha)
    {
        return Ok(sha);
    }
    let heads = format!("refs/heads/{rev}");
    run_git(&["rev-parse", "--verify", &heads], Some(mirror), None, None)
}

pub fn checkout_commit(mirror: &Path, commit: &str, work_tree: &Path) -> Result<(), GitError> {
    if work_tree.exists() {
        fs::remove_dir_all(work_tree).map_err(|err| GitError { kind: err.kind() })?;
    }
    fs::create_dir_all(work_tree).map_err(|err| GitError { kind: err.kind() })?;

    let mut archive = Command::new("git");
    apply_auth(&mut archive, None, None);
    archive
        .arg("--git-dir")
        .arg(mirror)
        .args(["archive", "--format=tar", commit]);
    archive.stdout(Stdio::piped());
    let mut child = archive
        .spawn()
        .map_err(|err| GitError { kind: err.kind() })?;
    let stdout = child.stdout.take().ok_or_else(git_error)?;

    let mut tar = Command::new("tar");
    tar.args(["-x", "-C"]).arg(work_tree);
    tar.stdin(stdout);
    let tar_out = tar.output().map_err(|err| GitError { kind: err.kind() })?;
    let archive_status = child.wait().map_err(|err| GitError { kind: err.kind() })?;
    if !archive_status.success() || !tar_out.status.success() {
        tracing::warn!("git archive checkout failed");
        return Err(git_error());
    }
    Ok(())
}

pub fn log_subjects(mirror: &Path, from: &str, to: &str, path: Option<&str>) -> Vec<String> {
    let range = format!("{from}..{to}");
    let mut args = vec!["log", "--format=%s", range.as_str()];
    if let Some(p) = path {
        args.push("--");
        args.push(p);
    }
    match run_git(&args, Some(mirror), None, None) {
        Ok(out) if !out.is_empty() => out.lines().map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

pub fn changed_files(mirror: &Path, from: &str, to: &str, path: Option<&str>) -> Vec<String> {
    let mut args = vec!["diff", "--name-only", from, to];
    if let Some(p) = path {
        args.push("--");
        args.push(p);
    }
    match run_git(&args, Some(mirror), None, None) {
        Ok(out) if !out.is_empty() => out.lines().map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

pub fn latest_commit_for_path(
    mirror: &Path,
    rev: &str,
    path: Option<&str>,
) -> Result<String, GitError> {
    let mut args = vec!["log", "-1", "--format=%H", rev];
    if let Some(p) = path {
        args.push("--");
        args.push(p);
    }
    let sha = run_git(&args, Some(mirror), None, None)?;
    if sha.is_empty() {
        resolve_ref(mirror, rev)
    } else {
        Ok(sha)
    }
}

pub fn is_commit_sha(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_url_schemes() {
        assert!(is_allowed_url("https://github.com/acme/plugins.git"));
        assert!(is_allowed_url("ssh://git@github.com/acme/plugins.git"));
        assert!(is_allowed_url("git@github.com:acme/plugins.git"));
        assert!(is_allowed_url("file:///tmp/plugins"));
        assert!(!is_allowed_url("http://example.com/repo.git"));
        assert!(!is_allowed_url("ftp://example.com/repo.git"));
    }

    #[test]
    fn commit_sha_is_forty_hex() {
        assert!(is_commit_sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        assert!(!is_commit_sha("main"));
        assert!(!is_commit_sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    }
}
