//! Bearer-token authentication and gate identity header extraction.
//!
//! `catalogd` trusts only the shared `CATALOGD_TOKEN` bearer secret and the
//! identity headers injected by `agent-os`'s gate — never caller-supplied
//! request bodies.

use std::collections::BTreeSet;

use axum::{
    Json,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

pub const HEADER_USER: &str = "x-agent-os-user";
pub const HEADER_TEAMS: &str = "x-agent-os-teams";
pub const HEADER_ROLE: &str = "x-agent-os-role";
pub const HEADER_MAINTAINER_TEAMS: &str = "x-agent-os-maintainer-teams";

/// Authenticated caller identity extracted from gate headers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallerIdentity {
    pub user: Option<String>,
    pub teams: BTreeSet<String>,
    pub maintainer_teams: BTreeSet<String>,
    pub is_admin: bool,
}

impl CallerIdentity {
    /// True when the caller may list Path B plugins for `team`.
    pub fn can_list_team(&self, team: &str) -> bool {
        self.is_admin || self.teams.contains(team)
    }

    /// True when the caller may publish, update, roll back, or unpublish
    /// Path B plugins for `team`.
    pub fn can_maintain_team(&self, team: &str) -> bool {
        self.is_admin || self.maintainer_teams.contains(team)
    }
}

impl CallerIdentity {
    /// Returns whether this caller may view entries with the given `scope`.
    ///
    /// `platform` and `external` scopes are visible to all authenticated
    /// callers. `team:<team-id>` scopes are visible only to admins or members
    /// of `<team-id>`. Unknown scope formats fail closed for non-admins.
    pub fn can_view_scope(&self, scope: &str) -> bool {
        if self.is_admin || scope == "platform" || scope == "external" {
            return true;
        }
        if let Some(team) = scope.strip_prefix("team:") {
            return !team.is_empty() && self.teams.contains(team);
        }
        false
    }
}

/// Failure reason from [`authenticate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    /// `CATALOGD_TOKEN` is unset or empty; protected routes fail closed.
    NotConfigured,
    /// `Authorization: Bearer <token>` header is missing, malformed, or wrong.
    Unauthorized,
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        match self {
            Self::NotConfigured => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "authentication not configured" })),
            )
                .into_response(),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response(),
        }
    }
}

/// Constant-time byte slice equality check to avoid timing side-channels on
/// bearer token comparisons.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let len_diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    let mut diff = len_diff;
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ba ^ bb);
    }
    diff == 0
}

/// Validates the bearer token and extracts [`CallerIdentity`] from gate headers.
pub fn authenticate(
    headers: &HeaderMap,
    configured_token: Option<&str>,
) -> Result<CallerIdentity, AuthError> {
    let expected = match configured_token {
        Some(t) if !t.is_empty() => t,
        _ => return Err(AuthError::NotConfigured),
    };

    let provided = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(AuthError::Unauthorized)?;

    if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
        return Err(AuthError::Unauthorized);
    }

    let user = headers
        .get(HEADER_USER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let teams = parse_team_header(headers, HEADER_TEAMS);
    let maintainer_teams = parse_team_header(headers, HEADER_MAINTAINER_TEAMS);

    let is_admin = headers
        .get(HEADER_ROLE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().eq_ignore_ascii_case("admin"))
        .unwrap_or(false);

    Ok(CallerIdentity {
        user,
        teams,
        maintainer_teams,
        is_admin,
    })
}

fn parse_team_header(headers: &HeaderMap, name: &str) -> BTreeSet<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn constant_time_eq_handles_equal_and_unequal_slices() {
        assert!(constant_time_eq(b"secret-123", b"secret-123"));
        assert!(!constant_time_eq(b"secret-123", b"secret-124"));
        assert!(!constant_time_eq(b"secret", b"secret-123"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn unset_or_empty_token_fails_closed() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer x"));
        assert_eq!(authenticate(&headers, None), Err(AuthError::NotConfigured));
        assert_eq!(
            authenticate(&headers, Some("")),
            Err(AuthError::NotConfigured)
        );
    }

    #[test]
    fn rejects_missing_or_wrong_bearer_token() {
        let headers = HeaderMap::new();
        assert_eq!(
            authenticate(&headers, Some("top-secret")),
            Err(AuthError::Unauthorized)
        );

        let mut wrong = HeaderMap::new();
        wrong.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer wrong"),
        );
        assert_eq!(
            authenticate(&wrong, Some("top-secret")),
            Err(AuthError::Unauthorized)
        );

        let mut basic = HeaderMap::new();
        basic.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Basic top-secret"),
        );
        assert_eq!(
            authenticate(&basic, Some("top-secret")),
            Err(AuthError::Unauthorized)
        );
    }

    #[test]
    fn parses_gate_identity_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer tok"),
        );
        headers.insert(HEADER_USER, HeaderValue::from_static("alice@example.com"));
        headers.insert(HEADER_TEAMS, HeaderValue::from_static("core, data , "));
        headers.insert(HEADER_MAINTAINER_TEAMS, HeaderValue::from_static("core, "));
        headers.insert(HEADER_ROLE, HeaderValue::from_static("user"));

        let id = authenticate(&headers, Some("tok")).unwrap();
        assert_eq!(id.user.as_deref(), Some("alice@example.com"));
        assert!(!id.is_admin);
        assert!(id.can_view_scope("platform"));
        assert!(id.can_view_scope("external"));
        assert!(id.can_view_scope("team:core"));
        assert!(id.can_view_scope("team:data"));
        assert!(!id.can_view_scope("team:finance"));
        assert!(!id.can_view_scope("unknown:scope"));
        assert!(id.can_list_team("core"));
        assert!(id.can_maintain_team("core"));
        assert!(id.can_list_team("data"));
        assert!(!id.can_maintain_team("data"));
        assert!(!id.can_list_team("finance"));
    }

    #[test]
    fn admin_can_view_all_scopes() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer tok"),
        );
        headers.insert(HEADER_ROLE, HeaderValue::from_static("ADMIN"));

        let id = authenticate(&headers, Some("tok")).unwrap();
        assert!(id.is_admin);
        assert!(id.can_view_scope("team:finance"));
        assert!(id.can_view_scope("platform"));
    }
}
