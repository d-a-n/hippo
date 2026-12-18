//! Secret redaction. Runs on text before it is stored, embedded, or sent to a model.

use crate::RedactionConfig;
use regex::Regex;
use std::sync::LazyLock;

struct Rule {
    kind: &'static str,
    pattern: Regex,
}

static BUILTIN: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let raw = [
        // Slack bot/user/app tokens and the browser-session `xoxd-` cookie value.
        ("slack_token", r"xox[a-z]-[A-Za-z0-9-]{10,}"),
        (
            "slack_cookie",
            r"(?i)(?:^|[;\s])d=xox[a-z]-[A-Za-z0-9-]{10,}",
        ),
        ("github_token", r"\bgh[pousr]_[A-Za-z0-9]{20,}\b"),
        ("aws_access_key", r"\bAKIA[0-9A-Z]{16}\b"),
        ("openai_key", r"\bsk-[A-Za-z0-9]{20,}\b"),
        (
            "jwt",
            r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
        ),
        (
            "cookie",
            r"(?i)\b(?:session|auth|token)=[A-Za-z0-9+/=_-]{16,}",
        ),
    ];
    raw.iter()
        .map(|(kind, pattern)| Rule {
            kind,
            pattern: Regex::new(pattern).expect("builtin redaction pattern"),
        })
        .collect()
});

/// Replace configured secret shapes with `<redacted:kind>`. The count is the number of replacements.
pub fn redact(text: &str, cfg: &RedactionConfig) -> (String, u32) {
    if !cfg.enabled || text.is_empty() {
        return (text.to_string(), 0);
    }
    let extra: Vec<Rule> = cfg
        .extra
        .iter()
        .filter_map(|pattern| {
            Regex::new(pattern).ok().map(|pattern| Rule {
                kind: "custom",
                pattern,
            })
        })
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut count = 0u32;
    let mut rest = text;
    while !rest.is_empty() {
        let mut best: Option<(usize, usize, &str)> = None;
        for rule in BUILTIN.iter().chain(extra.iter()) {
            if let Some(hit) = rule.pattern.find(rest) {
                let better = best
                    .map(|(start, _, _)| hit.start() < start)
                    .unwrap_or(true);
                if better {
                    best = Some((hit.start(), hit.end(), rule.kind));
                }
            }
        }
        if cfg.entropy_min_len > 0 {
            if let Some((start, end)) = entropy_span(rest, cfg.entropy_min_len) {
                let better = best.map(|(at, _, _)| start < at).unwrap_or(true);
                if better {
                    best = Some((start, end, "secret"));
                }
            }
        }
        let Some((start, end, kind)) = best else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str("<redacted:");
        out.push_str(kind);
        out.push('>');
        count += 1;
        rest = &rest[end..];
    }
    (out, count)
}

pub fn redact_owned(text: &mut String, cfg: &RedactionConfig) -> u32 {
    let (next, count) = redact(text, cfg);
    if count > 0 {
        *text = next;
    }
    count
}

/// A run of token characters whose Shannon entropy is above 4.5 bits.
fn entropy_span(text: &str, min_len: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if is_token_byte(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_token_byte(bytes[i]) {
                i += 1;
            }
            if i - start >= min_len && shannon(&bytes[start..i]) >= 4.5 {
                return Some((start, i));
            }
        } else {
            i += 1;
        }
    }
    None
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')
}

fn shannon(bytes: &[u8]) -> f64 {
    let mut counts = [0u32; 256];
    for b in bytes {
        counts[*b as usize] += 1;
    }
    let n = bytes.len() as f64;
    counts
        .into_iter()
        .filter(|c| *c > 0)
        .map(|c| {
            let p = f64::from(c) / n;
            -p * p.log2()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slack_token_is_replaced_and_counted() {
        let cfg = RedactionConfig::default();
        let (out, n) = redact("token xoxc-1234567890abcdef is here", &cfg);
        assert_eq!(n, 1);
        assert_eq!(out, "token <redacted:slack_token> is here");
        let (again, n) = redact(&out, &cfg);
        assert_eq!(n, 0);
        assert_eq!(again, out);
    }

    #[test]
    fn slack_browser_session_cookie_is_redacted() {
        let cfg = RedactionConfig::default();
        let (out, n) = redact("Cookie: d=xoxd-1234567890abcdef; path=/", &cfg);
        assert!(n >= 1, "{out}");
        assert!(!out.contains("xoxd-1234567890abcdef"), "{out}");
        assert!(out.contains("redacted"), "{out}");
    }
}
