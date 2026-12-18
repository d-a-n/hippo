//! Episode transcripts. One episode is one note. Segments are anchored blocks
//! in that note, so a Slack thread can grow without a file per message.

use crate::{EpisodeMode, Error, Result, SegmentInput, SegmentOp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSegment {
    pub key: String,
    pub at: Option<String>,
    pub author: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SegmentStats {
    pub added: u32,
    pub skipped: u32,
    pub updated: u32,
    /// Text of segments that were added or updated on this call (for embedding).
    pub changed_text: String,
}

/// Parse anchored segments. A body with no anchors is left as unstructured text
/// and returns an empty list.
pub fn parse_transcript(body: &str) -> Vec<StoredSegment> {
    let mut segments = Vec::new();
    let mut current: Option<StoredSegment> = None;
    let mut buf: Vec<&str> = Vec::new();
    for line in body.lines() {
        if let Some(parsed) = parse_anchor(line) {
            if let Some(mut seg) = current.take() {
                seg.text = join_text(&buf);
                segments.push(seg);
                buf.clear();
            }
            current = Some(parsed);
        } else if current.is_some() {
            buf.push(line);
        }
    }
    if let Some(mut seg) = current {
        seg.text = join_text(&buf);
        segments.push(seg);
    }
    segments
}

pub fn render_transcript(segments: &[StoredSegment]) -> String {
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&anchor(seg));
        out.push('\n');
        let text = seg.text.trim_end_matches('\n');
        if !text.is_empty() {
            out.push_str(text);
            out.push('\n');
        }
    }
    out
}

/// Merge incoming segments into an episode body.
///
/// `Append` adds unknown keys and applies `update` / `redact` to known ones.
/// A repeated append of the same key changes nothing. `Replace` rebuilds the
/// transcript from `incoming` only. Unstructured text already in the note is
/// kept in front of appended segments.
pub fn apply_segments(
    existing_body: &str,
    incoming: &[SegmentInput],
    mode: EpisodeMode,
) -> Result<(String, SegmentStats)> {
    if incoming.is_empty() {
        return Ok((existing_body.to_string(), SegmentStats::default()));
    }
    for seg in incoming {
        validate_key(&seg.segment_key)?;
    }
    let mut stats = SegmentStats::default();
    let mut segments = if mode == EpisodeMode::Replace {
        Vec::new()
    } else {
        parse_transcript(existing_body)
    };
    for incoming in incoming {
        let key = incoming.segment_key.trim();
        if let Some(existing) = segments.iter_mut().find(|s| s.key == key) {
            match incoming.op {
                SegmentOp::Append => stats.skipped += 1,
                SegmentOp::Update | SegmentOp::Redact => {
                    if incoming.op == SegmentOp::Redact {
                        existing.text = "<redacted>".into();
                    } else {
                        existing.text = incoming.text.clone();
                    }
                    if incoming.author.is_some() {
                        existing.author = incoming.author.clone();
                    }
                    if let Some(at) = incoming.at {
                        existing.at = Some(at.to_rfc3339());
                    }
                    stats.updated += 1;
                    push_changed_text(&mut stats.changed_text, &existing.text);
                }
            }
        } else if incoming.op == SegmentOp::Redact {
            segments.push(StoredSegment {
                key: key.to_string(),
                at: incoming.at.map(|t| t.to_rfc3339()),
                author: incoming.author.clone(),
                text: "<redacted>".into(),
            });
            stats.added += 1;
            push_changed_text(&mut stats.changed_text, "<redacted>");
        } else {
            segments.push(StoredSegment {
                key: key.to_string(),
                at: incoming.at.map(|t| t.to_rfc3339()),
                author: incoming.author.clone(),
                text: incoming.text.clone(),
            });
            stats.added += 1;
            push_changed_text(&mut stats.changed_text, &incoming.text);
        }
    }
    let rendered = render_transcript(&segments);
    let unstructured = mode != EpisodeMode::Replace
        && parse_transcript(existing_body).is_empty()
        && !existing_body.trim().is_empty();
    let body = if unstructured {
        format!("{}\n\n{rendered}", existing_body.trim_end())
    } else {
        rendered
    };
    Ok((body, stats))
}

fn push_changed_text(buf: &mut String, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(text);
}

fn validate_key(key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() || key.chars().any(|c| c.is_whitespace() || c == '>') {
        return Err(Error::Validation(format!(
            "segment_key `{key}` must be a single token"
        )));
    }
    Ok(())
}

fn join_text(lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    if text.ends_with('\n') {
        text.pop();
    }
    text.trim_end().to_string()
}

fn anchor(seg: &StoredSegment) -> String {
    let mut line = format!("<!-- segment:{}", seg.key);
    if let Some(author) = &seg.author {
        if !author.is_empty() {
            line.push_str(" author:");
            line.push_str(author);
        }
    }
    if let Some(at) = &seg.at {
        line.push_str(" at:");
        line.push_str(at);
    }
    line.push_str(" -->");
    line
}

fn parse_anchor(line: &str) -> Option<StoredSegment> {
    let line = line.trim();
    let rest = line
        .strip_prefix("<!-- segment:")?
        .strip_suffix("-->")?
        .trim();
    let mut parts = rest.split_whitespace();
    let key = parts.next()?.to_string();
    if key.is_empty() {
        return None;
    }
    let mut author = None;
    let mut at = None;
    for part in parts {
        if let Some(value) = part.strip_prefix("author:") {
            author = Some(value.to_string());
        } else if let Some(value) = part.strip_prefix("at:") {
            at = Some(value.to_string());
        }
    }
    Some(StoredSegment {
        key,
        at,
        author,
        text: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SegmentOp;
    use chrono::{TimeZone, Utc};

    fn seg(key: &str, text: &str, op: SegmentOp) -> SegmentInput {
        SegmentInput {
            segment_key: key.into(),
            at: Some(Utc.with_ymd_and_hms(2026, 12, 18, 9, 0, 0).unwrap()),
            author: Some("slack-u123".into()),
            text: text.into(),
            op,
            sensitivity: None,
            audience: vec![],
        }
    }

    #[test]
    fn append_is_idempotent_and_update_keeps_the_key() {
        let (body, stats) = apply_segments(
            "",
            &[seg("m1", "hello", SegmentOp::Append)],
            EpisodeMode::Append,
        )
        .unwrap();
        assert_eq!(stats.added, 1);
        let (again, stats) = apply_segments(
            &body,
            &[seg("m1", "hello", SegmentOp::Append)],
            EpisodeMode::Append,
        )
        .unwrap();
        assert_eq!(stats.skipped, 1);
        assert_eq!(again, body);
        let (updated, stats) = apply_segments(
            &body,
            &[seg("m1", "hello there", SegmentOp::Update)],
            EpisodeMode::Append,
        )
        .unwrap();
        assert_eq!(stats.updated, 1);
        assert!(updated.contains("hello there"));
        assert!(parse_transcript(&updated).iter().any(|s| s.key == "m1"));
        let (redacted, _) = apply_segments(
            &updated,
            &[seg("m1", "", SegmentOp::Redact)],
            EpisodeMode::Append,
        )
        .unwrap();
        assert!(redacted.contains("<redacted>"));
    }
}
