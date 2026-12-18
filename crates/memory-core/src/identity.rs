//! Public ids and vault file keys.
//!
//! Relate stores one note per node at `Label/<name>.md`, and `name` is unique
//! inside the label. A scope is therefore part of the file key, not a directory.
//! The public id `hippo://<scope>/<label>/<slug>` hides that key.

use crate::{slugify, Error, NodeLabel, Result};

/// Scope used when a write names neither `scope` nor `project`.
pub const DEFAULT_SCOPE: &str = "default";

const MAX_DEPTH: usize = 8;

/// Normalize a scope path. Each segment is slugified separately, so
/// `code/github.com/acme/api` becomes `code/github-com/acme/api`.
pub fn normalize_scope(raw: &str) -> Result<String> {
    let raw = raw.trim().trim_matches('/');
    if raw.is_empty() {
        return Ok(DEFAULT_SCOPE.to_string());
    }
    let mut parts = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Error::Validation(format!(
                "invalid scope segment in `{raw}`"
            )));
        }
        let slug = slugify(segment);
        if slug.is_empty() || slug == "untitled" {
            return Err(Error::Validation(format!(
                "invalid scope segment `{segment}`"
            )));
        }
        parts.push(slug);
    }
    if parts.len() > MAX_DEPTH {
        return Err(Error::Validation(format!(
            "scope `{raw}` is deeper than {MAX_DEPTH} segments"
        )));
    }
    if parts[0] == "scopes" {
        return Err(Error::Validation(
            "scope path `scopes` is reserved for scope notes".into(),
        ));
    }
    Ok(parts.join("/"))
}

/// Scope for a note written with the pre-scope API.
/// A project becomes `default/<project>`. No project becomes `default`.
pub fn legacy_scope(project: Option<&str>) -> String {
    match project.map(str::trim).filter(|p| !p.is_empty()) {
        Some(project) => {
            let slug = slugify(project);
            if slug.is_empty() || slug == "untitled" {
                DEFAULT_SCOPE.to_string()
            } else {
                format!("{DEFAULT_SCOPE}/{slug}")
            }
        }
        None => DEFAULT_SCOPE.to_string(),
    }
}

/// Resolve an explicit scope, otherwise the legacy project scope.
pub fn resolve_scope(scope: Option<&str>, project: Option<&str>) -> Result<String> {
    match scope.map(str::trim).filter(|s| !s.is_empty()) {
        Some(scope) => normalize_scope(scope),
        None => Ok(legacy_scope(project)),
    }
}

/// File key of the open note: `default__hippo__retry-policy`.
pub fn open_key(scope: &str, slug: &str) -> String {
    format!("{}__{slug}", scope.replace('/', "__"))
}

/// File key of a closed revision: `default__hippo__retry-policy__r2`.
pub fn archived_key(scope: &str, slug: &str, revision: u32) -> String {
    format!("{}__r{revision}", open_key(scope, slug))
}

/// File key of a Scope note. The path `default/hippo` is stored as `default__hippo`.
pub fn scope_key(scope: &str) -> String {
    scope.replace('/', "__")
}

/// `hippo://default/hippo/decision/retry-policy` or with `@3` for a closed revision.
pub fn public_id(scope: &str, label: &str, slug: &str, revision: Option<u32>) -> String {
    let base = format!("hippo://{scope}/{}/{slug}", label_snake(label));
    match revision {
        Some(revision) => format!("{base}@{revision}"),
        None => base,
    }
}

/// `hippo://scopes/default/hippo`.
pub fn scope_public_id(scope: &str) -> String {
    format!("hippo://scopes/{scope}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicId {
    pub scope: String,
    pub label: String,
    pub slug: String,
    pub revision: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeRef {
    /// A memory or episode.
    Node(PublicId),
    /// The scope note itself (`hippo://scopes/<path>`).
    Scope(String),
}

/// Parse `hippo://...`.
pub fn parse_public_id(raw: &str) -> Result<NodeRef> {
    let rest = raw
        .trim()
        .strip_prefix("hippo://")
        .ok_or_else(|| Error::Validation(format!("not a hippo id: {raw}")))?;
    if let Some(path) = rest.strip_prefix("scopes/") {
        return Ok(NodeRef::Scope(normalize_scope(path)?));
    }
    let (path, revision) = match rest.rsplit_once('@') {
        Some((path, rev)) => {
            let revision: u32 = rev.parse().map_err(|_| {
                Error::Validation(format!("revision in `{raw}` must be an integer"))
            })?;
            (path, Some(revision))
        }
        None => (rest, None),
    };
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < 3 {
        return Err(Error::Validation(format!(
            "id `{raw}` needs a scope, label, and slug"
        )));
    }
    let slug = slugify(parts[parts.len() - 1]);
    let label = NodeLabel::parse(parts[parts.len() - 2])
        .ok_or_else(|| {
            Error::Validation(format!(
                "id `{raw}` has an unknown or unsafe label `{}`",
                parts[parts.len() - 2]
            ))
        })?
        .as_str()
        .to_ascii_lowercase();
    let scope = normalize_scope(&parts[..parts.len() - 2].join("/"))?;
    if slug.is_empty() || slug == "untitled" {
        return Err(Error::Validation(format!("id `{raw}` has an empty slug")));
    }
    Ok(NodeRef::Node(PublicId {
        scope,
        label,
        slug,
        revision,
    }))
}

/// Labels safe to interpolate into Cypher. Anything else is rejected.
pub fn cypher_node_label(raw: &str) -> Result<&'static str> {
    if let Some(label) = NodeLabel::parse(raw) {
        return Ok(label.as_str());
    }
    match raw.trim() {
        "Scope" | "scope" => Ok("Scope"),
        "Chunk" | "chunk" => Ok("Chunk"),
        "Tombstone" | "tombstone" => Ok("Tombstone"),
        "Meta" | "meta" => Ok("Meta"),
        other => Err(Error::Validation(format!(
            "unknown or unsafe node label `{other}`"
        ))),
    }
}

/// Scope glob matching.
///
/// - `*` as a whole pattern matches every scope.
/// - `*` as a path segment matches exactly one segment (`slack/*` → `slack/dm`).
/// - `**` matches zero or more segments (`code/**` → `code`, `code/a`, `code/a/b/c`).
pub fn scope_matches(pattern: &str, scope: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let pattern: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let scope: Vec<&str> = scope.split('/').filter(|s| !s.is_empty()).collect();
    match_scope_parts(&pattern, &scope)
}

fn match_scope_parts(pattern: &[&str], scope: &[&str]) -> bool {
    match (pattern.first().copied(), scope.first().copied()) {
        (None, None) => true,
        (Some("**"), _) => {
            // Consume zero scope segments, or one and keep `**`.
            match_scope_parts(&pattern[1..], scope)
                || (!scope.is_empty() && match_scope_parts(pattern, &scope[1..]))
        }
        (Some(want), Some(got)) if want == "*" || want == got => {
            match_scope_parts(&pattern[1..], &scope[1..])
        }
        _ => false,
    }
}

/// `code/<host>/<owner>/<repo>` from a git remote URL.
/// `git@github.com:acme/api.git` and `https://github.com/acme/api` both become
/// `code/github-com/acme/api`.
pub fn code_scope_from_remote(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    if url.is_empty() {
        return None;
    }
    let (host, path) = split_remote(url)?;
    let mut parts = vec![slugify(host)];
    for segment in path.split('/').filter(|s| !s.is_empty()) {
        parts.push(slugify(segment));
    }
    if parts.len() < 3 || parts.iter().any(|p| p.is_empty() || p == "untitled") {
        return None;
    }
    Some(format!("code/{}", parts.join("/")))
}

fn split_remote(url: &str) -> Option<(&str, &str)> {
    if let Some(rest) = url.strip_prefix("git@") {
        return rest.split_once(':');
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        return rest.trim_start_matches("git@").split_once('/');
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    rest.split_once('/')
}

pub fn label_snake(label: &str) -> String {
    let mut out = String::new();
    for (i, ch) in label.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Stable short hash of the belief fields. Not a security hash.
pub fn content_hash(parts: &[impl AsRef<str>]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for byte in part.as_ref().as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_segments_keep_their_boundaries() {
        assert_eq!(
            normalize_scope("code/github.com/acme/api").unwrap(),
            "code/github-com/acme/api"
        );
        assert_eq!(legacy_scope(Some("Hippo")), "default/hippo");
        assert_eq!(legacy_scope(None), "default");
    }

    #[test]
    fn ids_round_trip_and_globs_stay_on_one_segment() {
        let id = public_id("default/hippo", "Decision", "retry-policy", None);
        assert_eq!(id, "hippo://default/hippo/decision/retry-policy");
        match parse_public_id(&id).unwrap() {
            NodeRef::Node(parsed) => {
                assert_eq!(parsed.scope, "default/hippo");
                assert_eq!(parsed.label, "decision");
                assert_eq!(parsed.slug, "retry-policy");
                assert_eq!(parsed.revision, None);
            }
            NodeRef::Scope(_) => panic!("expected a node id"),
        }
        assert!(scope_matches("default/*", "default/hippo"));
        assert!(!scope_matches("default/*", "default/hippo/extra"));
        assert!(scope_matches("*", "slack/dm"));
        assert!(scope_matches("code/**", "code/github-com/acme/api"));
        assert!(scope_matches("code/**", "code"));
        assert!(scope_matches("slack/**", "slack/dm"));
        assert!(!scope_matches("code/**", "codex/a"));
        assert!(scope_matches("code/*/*/*", "code/github-com/acme/api"));
        assert_eq!(
            open_key("default/hippo", "retry-policy"),
            "default__hippo__retry-policy"
        );
    }

    #[test]
    fn public_id_rejects_cypher_injection_in_the_label() {
        let evil = "hippo://default/episode) MATCH (m) DETACH DELETE m // /x";
        assert!(parse_public_id(evil).is_err());
        assert!(cypher_node_label("episode) MATCH (m) DETACH DELETE m //").is_err());
    }

    #[test]
    fn git_remotes_become_code_scopes() {
        assert_eq!(
            code_scope_from_remote("git@github.com:acme/api.git").as_deref(),
            Some("code/github-com/acme/api")
        );
        assert_eq!(
            code_scope_from_remote("https://github.com/acme/api").as_deref(),
            Some("code/github-com/acme/api")
        );
    }
}
