//! `digest-over`: long strings written as a short digest, each reported
//! once.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use sha2::{Digest, Sha256};

use crate::format::Format;
use crate::head::{Head, Kind, Level};
use crate::value::Name;
use crate::{json, scalar, text};

/// Tracks the optional byte limit and the digests already reported.
///
/// A string value longer than `limit` bytes is written
/// `sha:<first 8 hex digits of its SHA-256>/<len>B`, in both outputs. The
/// caller owns `seen`, so rendering stays pure: pass the same `DigestOver`
/// to every [`render`](crate::render) whose reports share one log.
///
/// Two values whose first 8 hex digits and length collide share a digest,
/// and the second is never reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DigestOver {
    /// Strings longer than this many bytes are digested.
    pub limit: usize,
    /// The digests already reported.
    pub seen: BTreeSet<String>,
}

impl DigestOver {
    /// Digests strings longer than `limit` bytes, with nothing seen yet.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            seen: BTreeSet::new(),
        }
    }
}

/// A digest's first appearance: the digest and the full value it stands
/// for. Log it once, at info, with [`report_line`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestReport {
    /// `sha:<8 hex>/<len>B`.
    pub digest: String,
    /// The full string.
    pub value: String,
}

/// The digest of `s`: `sha:<first 8 hex digits of its SHA-256>/<len>B`.
pub(crate) fn digest_of(s: &str) -> String {
    let hash = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(24);
    out.push_str("sha:");
    for byte in hash.iter().take(4) {
        let _ = write!(out, "{byte:02x}");
    }
    let _ = write!(out, "/{}B", s.len());
    out
}

/// One render's view of the caller's [`DigestOver`].
pub(crate) struct Digests<'a> {
    over: Option<&'a mut DigestOver>,
    reports: &'a mut Vec<DigestReport>,
}

impl<'a> Digests<'a> {
    pub(crate) fn new(
        over: Option<&'a mut DigestOver>,
        reports: &'a mut Vec<DigestReport>,
    ) -> Self {
        Self { over, reports }
    }

    /// The digest to write in place of `s`, if `s` is over the limit,
    /// reporting it the first time it is seen.
    pub(crate) fn apply(&mut self, s: &str) -> Option<String> {
        let over = self.over.as_deref_mut()?;
        if s.len() <= over.limit {
            return None;
        }
        let digest = digest_of(s);
        if over.seen.insert(digest.clone()) {
            self.reports.push(DigestReport {
                digest: digest.clone(),
                value: s.into(),
            });
        }
        Some(digest)
    }
}

/// Renders an info record with the digest and its original value.
///
/// The record uses the triggering time, plugin and instance. It writes
/// `digest=sha:…/…B value="…"` without digesting the value again.
pub fn report_line(format: Format, trigger: &Head<'_>, report: &DigestReport) -> String {
    let head = Head {
        plugin: trigger.plugin,
        instance: trigger.instance,
        ..Head::new(trigger.time_ms, Level::Info, Kind::Log)
    };
    let name = Name::Text("digest".into());
    match format {
        Format::Text => {
            let mut out = text::head(&head, &name, None);
            out.push_str(" digest=");
            // Bare only in its canonical shape; anything else a caller
            // built is quoted, so the line stays one line.
            if scalar::is_digest_shaped(&report.digest) {
                out.push_str(&report.digest);
            } else {
                scalar::json_str(&mut out, &report.digest);
            }
            out.push_str(" value=");
            scalar::text_str(&mut out, &report.value);
            out
        }
        Format::Json => {
            let mut out = json::head(&head, &name, None);
            out.push_str(",\"msg\":{\"digest\":");
            scalar::json_str(&mut out, &report.digest);
            out.push_str(",\"value\":");
            scalar::json_str(&mut out, &report.value);
            out.push_str("}}");
            out
        }
    }
}
