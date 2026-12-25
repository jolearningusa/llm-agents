//! Install-request queue (C1b) and its admin decisions (C5). Installing an
//! approved request happens in `sources.rs`.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{auth::CallerIdentity, catalog::UnifiedCatalog, schema::Lifecycle};

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(1);
const MAX_REASON_LEN: usize = 500;

/// Serializes read-modify-write of `requests.json` within this process.
static QUEUE_LOCK: Mutex<()> = Mutex::new(());

fn lock_queue() -> MutexGuard<'static, ()> {
    QUEUE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One queued install request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRequest {
    pub id: String,
    pub entry_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub status: String,
    pub requested_by: String,
    pub requested_at: String,
    /// Admin who approved or denied. Only admins see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// Why an admin denied it, shown to the requester.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_reason: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RequestFile {
    #[serde(default)]
    requests: Vec<InstallRequest>,
}

/// Body of `POST /requests`.
#[derive(Clone, Debug, Deserialize)]
pub struct InstallRequestBody {
    pub entry_id: String,
    #[serde(default)]
    pub distribution_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Body of `POST /requests/{id}/deny`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DenyBody {
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RequestListResponse {
    pub requests: Vec<InstallRequest>,
}

#[derive(Debug)]
pub enum RequestError {
    Forbidden,
    Invalid,
    NotFound,
    AlreadyInstalled,
    AlreadyDecided,
    NotRequestable,
    RequestNotFound,
    Unavailable(io::ErrorKind),
}

pub fn requests_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("requests.json")
}

fn load_file(catalog_dir: &Path) -> Result<RequestFile, RequestError> {
    match fs::read(requests_path(catalog_dir)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
            tracing::warn!("requests.json is malformed");
            RequestError::Unavailable(io::ErrorKind::InvalidData)
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(RequestFile::default()),
        Err(err) => {
            tracing::error!(kind = ?err.kind(), "reading requests.json failed");
            Err(RequestError::Unavailable(err.kind()))
        }
    }
}

fn save_file(catalog_dir: &Path, file: &RequestFile) -> Result<(), RequestError> {
    fs::create_dir_all(catalog_dir).map_err(|err| RequestError::Unavailable(err.kind()))?;
    let path = requests_path(catalog_dir);
    let tmp = catalog_dir.join("requests.json.tmp");
    let body = serde_json::to_vec_pretty(file)
        .map_err(|_| RequestError::Unavailable(io::ErrorKind::InvalidData))?;
    fs::write(&tmp, body).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "writing requests.json tmp failed");
        RequestError::Unavailable(err.kind())
    })?;
    fs::rename(&tmp, &path).map_err(|err| {
        tracing::error!(kind = ?err.kind(), "renaming requests.json failed");
        RequestError::Unavailable(err.kind())
    })?;
    Ok(())
}

pub(crate) fn rfc3339_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    rfc3339_from_unix(secs)
}

fn rfc3339_from_unix(secs: u64) -> String {
    // Civil date from Unix days, UTC. No extra crate.
    let days = (secs / 86400) as i64;
    let tod = secs % 86400;
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let sec = tod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Howard Hinnant's civil-from-days, Unix epoch.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u32, d as u32)
}

fn new_request_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("req-{nanos}-{seq}")
}

fn require_user(caller: &CallerIdentity) -> Result<&str, RequestError> {
    caller
        .user
        .as_deref()
        .filter(|u| crate::people::is_valid_person_id(u))
        .ok_or(RequestError::Forbidden)
}

fn clean_reason(reason: Option<&str>) -> Result<Option<String>, RequestError> {
    match reason.map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) if r.len() > MAX_REASON_LEN => Err(RequestError::Invalid),
        Some(r) => Ok(Some(r.to_owned())),
        None => Ok(None),
    }
}

/// Queue a discovered entry for admin review.
pub fn submit_request(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    catalog: &UnifiedCatalog,
    body: &InstallRequestBody,
) -> Result<(InstallRequest, bool), RequestError> {
    let user = require_user(caller)?;
    let entry_id = body.entry_id.trim();
    if entry_id.is_empty() || entry_id.len() > 256 {
        return Err(RequestError::Invalid);
    }
    let reason = clean_reason(body.reason.as_deref())?;
    let distribution_id = body
        .distribution_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let Some(entry) = catalog.get_entry(caller, entry_id) else {
        return Err(RequestError::NotFound);
    };
    if entry.lifecycle == Lifecycle::Installed {
        return Err(RequestError::AlreadyInstalled);
    }
    if entry.lifecycle != Lifecycle::Discovered {
        return Err(RequestError::NotRequestable);
    }
    if let Some(dist) = distribution_id.as_deref()
        && !entry.distributions.iter().any(|d| d.id == dist)
    {
        return Err(RequestError::Invalid);
    }

    let _guard = lock_queue();
    let mut file = load_file(catalog_dir)?;
    if let Some(existing) = file
        .requests
        .iter()
        .find(|r| r.requested_by == user && r.entry_id == entry.id && r.status == "pending")
    {
        return Ok((existing.clone(), false));
    }

    let req = InstallRequest {
        id: new_request_id(),
        entry_id: entry.id.clone(),
        distribution_id,
        reason,
        status: "pending".to_owned(),
        requested_by: user.to_owned(),
        requested_at: rfc3339_now(),
        decided_by: None,
        decided_at: None,
        decision_reason: None,
    };
    tracing::info!(
        request = %req.id,
        entry = %req.entry_id,
        person = user,
        "queued install request"
    );
    file.requests.push(req.clone());
    save_file(catalog_dir, &file)?;
    Ok((req, true))
}

/// The pending request `id`. A decided one is `AlreadyDecided`.
pub fn pending_request(catalog_dir: &Path, id: &str) -> Result<InstallRequest, RequestError> {
    let req = load_file(catalog_dir)?
        .requests
        .into_iter()
        .find(|r| r.id == id)
        .ok_or(RequestError::RequestNotFound)?;
    if req.status != "pending" {
        return Err(RequestError::AlreadyDecided);
    }
    Ok(req)
}

/// Turn a pending request down. The person may request the entry again later.
pub fn deny_request(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    id: &str,
    body: &DenyBody,
) -> Result<InstallRequest, RequestError> {
    if !caller.is_admin {
        return Err(RequestError::Forbidden);
    }
    let admin = require_user(caller)?;
    let reason = clean_reason(body.reason.as_deref())?;
    let _guard = lock_queue();
    let mut file = load_file(catalog_dir)?;
    let req = file
        .requests
        .iter_mut()
        .find(|r| r.id == id)
        .ok_or(RequestError::RequestNotFound)?;
    if req.status != "pending" {
        return Err(RequestError::AlreadyDecided);
    }
    req.status = "denied".to_owned();
    req.decided_by = Some(admin.to_owned());
    req.decided_at = Some(rfc3339_now());
    req.decision_reason = reason;
    let denied = req.clone();
    save_file(catalog_dir, &file)?;
    tracing::info!(request = %denied.id, entry = %denied.entry_id, admin, "denied install request");
    Ok(denied)
}

/// Mark every pending request for `entry_id` as installed after a pin.
pub fn mark_requests_installed(
    catalog_dir: &Path,
    entry_id: &str,
    admin: &str,
) -> Result<(), RequestError> {
    let _guard = lock_queue();
    let mut file = load_file(catalog_dir)?;
    let mut changed = false;
    for req in &mut file.requests {
        if req.entry_id == entry_id && req.status == "pending" {
            req.status = "installed".to_owned();
            req.decided_by = Some(admin.to_owned());
            req.decided_at = Some(rfc3339_now());
            changed = true;
        }
    }
    if changed {
        save_file(catalog_dir, &file)?;
    }
    Ok(())
}

pub fn list_requests(
    catalog_dir: &Path,
    caller: &CallerIdentity,
) -> Result<RequestListResponse, RequestError> {
    let user = require_user(caller)?;
    let file = load_file(catalog_dir)?;
    let requests = if caller.is_admin {
        file.requests
    } else {
        file.requests
            .into_iter()
            .filter(|r| r.requested_by == user)
            .map(|r| InstallRequest {
                decided_by: None,
                ..r
            })
            .collect()
    };
    Ok(RequestListResponse { requests })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_epoch() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(86400), "1970-01-02T00:00:00Z");
    }
}
