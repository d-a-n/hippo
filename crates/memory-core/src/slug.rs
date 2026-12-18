use regex::Regex;
use std::sync::OnceLock;

static NON_ALNUM: OnceLock<Regex> = OnceLock::new();
static MULTI_DASH: OnceLock<Regex> = OnceLock::new();

fn non_alnum() -> &'static Regex {
    NON_ALNUM.get_or_init(|| Regex::new(r"[^a-z0-9]+").expect("regex"))
}

fn multi_dash() -> &'static Regex {
    MULTI_DASH.get_or_init(|| Regex::new(r"-{2,}").expect("regex"))
}

/// Produce a filesystem-safe slug for vault filenames and node `name` keys.
pub fn slugify(input: &str) -> String {
    let lower = input.trim().to_lowercase();
    let dashed = non_alnum().replace_all(&lower, "-");
    let collapsed = multi_dash().replace_all(&dashed, "-");
    let trimmed = collapsed.trim_matches('-');
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        // Keep filenames reasonable for Markdown vault keys.
        trimmed.chars().take(120).collect()
    }
}

/// Validate / normalize an already-intended slug; rejects empty and path separators.
pub fn sanitize_slug(input: &str) -> crate::Result<String> {
    let s = input.trim();
    if s.is_empty() {
        return Err(crate::Error::Validation("slug must not be empty".into()));
    }
    if s.contains('/') || s.contains('\\') || s.contains("..") {
        return Err(crate::Error::Validation(
            "slug must not contain path separators or ..".into(),
        ));
    }
    Ok(slugify(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_basic() {
        assert_eq!(slugify("Hello World!"), "hello-world");
        assert_eq!(slugify("  Release Review  "), "release-review");
        assert_eq!(slugify("---"), "untitled");
    }

    #[test]
    fn sanitize_rejects_paths() {
        assert!(sanitize_slug("../x").is_err());
        assert!(sanitize_slug("a/b").is_err());
        assert_eq!(sanitize_slug("Ok Name").unwrap(), "ok-name");
    }
}
