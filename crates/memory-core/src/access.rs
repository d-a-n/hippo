//! Capability tokens and the visibility rule for sensitivity and audience.

use crate::{scope_matches, Error, Result, Sensitivity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a token is allowed to do. `admin` includes the other capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Read,
    Ingest,
    Record,
    Feedback,
    Curate,
    Admin,
}

impl Capability {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Self::Read),
            "ingest" => Some(Self::Ingest),
            "record" => Some(Self::Record),
            "feedback" => Some(Self::Feedback),
            "curate" => Some(Self::Curate),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Ingest => "ingest",
            Self::Record => "record",
            Self::Feedback => "feedback",
            Self::Curate => "curate",
            Self::Admin => "admin",
        }
    }
}

/// The caller resolved from a bearer token, or the loopback default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub name: String,
    pub caps: Vec<Capability>,
    pub read_scopes: Vec<String>,
    pub write_scopes: Vec<String>,
    pub max_sensitivity: Sensitivity,
    /// When true, read ops that can surface private notes require `for_audience`.
    pub require_audience: bool,
    /// Audience forced by a trusted client header (`X-Hippo-Audience`). Never widened by the model.
    pub request_audience: Vec<String>,
}

impl Access {
    /// Loopback caller with no token configured. May do everything.
    pub fn unrestricted() -> Self {
        Self {
            name: "loopback".into(),
            caps: vec![Capability::Admin],
            read_scopes: vec!["*".into()],
            write_scopes: vec!["*".into()],
            max_sensitivity: Sensitivity::Restricted,
            require_audience: false,
            request_audience: Vec::new(),
        }
    }

    /// Reject recalls that omit `for_audience` when this token requires one and no header set it.
    pub fn require_for_audience(&self, for_audience: &[String]) -> Result<()> {
        if self.require_audience && for_audience.is_empty() && self.request_audience.is_empty() {
            return Err(Error::Validation(
                "for_audience required for this token".into(),
            ));
        }
        Ok(())
    }

    /// Effective audience for a read: header ∩ body, or either side when the other is empty.
    pub fn effective_audience(&self, requested: &[String]) -> Vec<String> {
        if self.request_audience.is_empty() {
            return requested.to_vec();
        }
        if requested.is_empty() {
            return self.request_audience.clone();
        }
        requested
            .iter()
            .filter(|id| self.request_audience.iter().any(|have| have == *id))
            .cloned()
            .collect()
    }

    /// Ceiling when `require_audience` is set but no audience was supplied: public/internal only.
    pub fn read_ceiling(
        &self,
        requested: Option<Sensitivity>,
        for_audience: &[String],
    ) -> Sensitivity {
        if self.require_audience && for_audience.is_empty() {
            let capped = Sensitivity::Internal;
            return if capped <= self.max_sensitivity {
                capped
            } else {
                self.max_sensitivity
            };
        }
        self.ceiling(requested, !for_audience.is_empty())
    }

    pub fn allows(&self, cap: Capability) -> bool {
        self.caps.contains(&Capability::Admin) || self.caps.contains(&cap)
    }

    pub fn cap_names(&self) -> Vec<String> {
        self.caps
            .iter()
            .copied()
            .map(Capability::as_str)
            .map(str::to_string)
            .collect()
    }

    pub fn authorize(&self, cap: Capability) -> Result<()> {
        if self.allows(cap) {
            Ok(())
        } else {
            Err(Error::Forbidden(format!(
                "missing capability: {}",
                cap_name(cap)
            )))
        }
    }

    /// Ceiling applied to a read. A `for_audience` query excludes `restricted` unless asked.
    pub fn ceiling(&self, requested: Option<Sensitivity>, for_audience: bool) -> Sensitivity {
        let fallback = if for_audience {
            Sensitivity::Private
        } else {
            Sensitivity::Restricted
        };
        let asked = requested.unwrap_or(fallback);
        if asked <= self.max_sensitivity {
            asked
        } else {
            self.max_sensitivity
        }
    }

    /// Scopes the caller may use. An empty request means "whatever this token can see".
    /// An empty grant (and no `*`) is forbidden — never fail open to every scope.
    pub fn constrain_scopes(&self, requested: &[String], write: bool) -> Result<Vec<String>> {
        let allowed = if write {
            &self.write_scopes
        } else {
            &self.read_scopes
        };
        if allowed.is_empty() {
            return Err(Error::Forbidden(
                "scope is outside this token's grant".into(),
            ));
        }
        if allowed.iter().any(|pat| pat == "*") {
            if requested.is_empty() {
                return Ok(vec!["*".into()]);
            }
            return Ok(requested.to_vec());
        }
        if requested.is_empty() {
            return Ok(allowed.clone());
        }
        let kept: Vec<String> = requested
            .iter()
            .filter(|scope| scope_allowed(allowed, scope))
            .cloned()
            .collect();
        if kept.is_empty() {
            return Err(Error::Forbidden(
                "scope is outside this token's grant".into(),
            ));
        }
        Ok(kept)
    }
}

fn scope_allowed(allowed: &[String], requested: &str) -> bool {
    allowed
        .iter()
        .any(|pat| pat == requested || scope_matches(pat, requested))
}

fn cap_name(cap: Capability) -> &'static str {
    match cap {
        Capability::Read => "read",
        Capability::Ingest => "ingest",
        Capability::Record => "record",
        Capability::Feedback => "feedback",
        Capability::Curate => "curate",
        Capability::Admin => "admin",
    }
}

/// SHA-256 hex of a bearer secret. Config stores this, not the secret.
pub fn token_hash(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn token_hash_eq(presented: &str, hash_hex: &str) -> bool {
    let got = token_hash(presented);
    constant_time_eq(got.as_bytes(), hash_hex.trim().as_bytes())
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Whether a note may be returned.
///
/// Public and internal notes pass when they are at or below the ceiling.
/// Private and restricted notes also need every `for_audience` identity in their audience.
/// Notes with no stored sensitivity are treated as internal.
pub fn note_visible(
    sensitivity: Option<Sensitivity>,
    audience: &[String],
    max_sensitivity: Option<Sensitivity>,
    for_audience: &[String],
) -> bool {
    let sensitivity = sensitivity.unwrap_or(Sensitivity::Internal);
    if let Some(max) = max_sensitivity {
        if sensitivity > max {
            return false;
        }
    }
    if for_audience.is_empty() || sensitivity < Sensitivity::Private {
        return true;
    }
    for_audience
        .iter()
        .all(|id| audience.iter().any(|have| have == id))
}

/// Most restrictive sensitivity, and everyone who was party to the source.
pub fn inherit_trust(
    episode: Sensitivity,
    episode_audience: &[String],
    segments: &[(Option<Sensitivity>, &[String])],
) -> (Sensitivity, Vec<String>) {
    let mut sensitivity = episode;
    let mut audience = episode_audience.to_vec();
    for (segment_sensitivity, segment_audience) in segments {
        if let Some(segment) = segment_sensitivity {
            if *segment > sensitivity {
                sensitivity = *segment;
            }
        }
        for id in *segment_audience {
            if !audience.iter().any(|have| have == id) {
                audience.push(id.clone());
            }
        }
    }
    (sensitivity, audience)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_note_is_hidden_from_someone_outside_the_audience() {
        let audience = ["owner".to_string(), "slack:A".to_string()];
        assert!(!note_visible(
            Some(Sensitivity::Private),
            &audience,
            None,
            &["slack:B".into()],
        ));
        assert!(note_visible(
            Some(Sensitivity::Private),
            &audience,
            Some(Sensitivity::Private),
            &["slack:A".into()],
        ));
        assert!(!note_visible(
            Some(Sensitivity::Restricted),
            &audience,
            Some(Sensitivity::Private),
            &["owner".into()],
        ));
        assert!(note_visible(
            Some(Sensitivity::Internal),
            &[],
            Some(Sensitivity::Private),
            &["slack:B".into()],
        ));
    }

    #[test]
    fn write_scope_grant_rejects_a_different_tree() {
        let access = Access {
            name: "eve".into(),
            caps: vec![Capability::Read, Capability::Ingest, Capability::Record],
            read_scopes: vec!["*".into()],
            write_scopes: vec!["slack/*".into()],
            max_sensitivity: Sensitivity::Private,
            require_audience: false,
            request_audience: vec![],
        };
        assert!(access.authorize(Capability::Admin).is_err());
        assert_eq!(
            access
                .constrain_scopes(&["slack/acme".into()], true)
                .unwrap(),
            vec!["slack/acme".to_string()]
        );
        assert!(access
            .constrain_scopes(&["code/acme".into()], true)
            .is_err());
    }

    #[test]
    fn empty_read_grant_does_not_fail_open() {
        let access = Access {
            name: "locked".into(),
            caps: vec![Capability::Read],
            read_scopes: vec![],
            write_scopes: vec![],
            max_sensitivity: Sensitivity::Internal,
            require_audience: false,
            request_audience: vec![],
        };
        assert!(access.constrain_scopes(&[], false).is_err());
        assert!(access.constrain_scopes(&["default".into()], false).is_err());
    }

    #[test]
    fn star_read_grant_stays_explicit() {
        let access = Access::unrestricted();
        assert_eq!(
            access.constrain_scopes(&[], false).unwrap(),
            vec!["*".to_string()]
        );
    }
}
