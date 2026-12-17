//! Transport-independent domain contracts for Realms.
pub mod visibility;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
pub use visibility::{
    EpistemicKind, ExposureMode, PromoteMode, Visibility, is_private_mesh_ip,
    validate_sovereign_bind,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceInput {
    pub id: String,
    pub source_id: String,
    pub source_uri: Option<String>,
    pub content: String,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub id: String,
    pub source_id: String,
    pub source_uri: Option<String>,
    pub content: String,
    pub sha256: String,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "lowercase",
    deny_unknown_fields
)]
pub enum Value {
    Entity(String),
    Text(String),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assertion {
    pub id: String,
    pub subject: String,
    pub predicate: String,
    pub value: Value,
    pub author: String,
    pub evidence: Vec<String>,
    #[serde(default)]
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epistemic_kind: Option<EpistemicKind>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonographInput {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Monograph {
    pub id: String,
    pub title: String,
    pub head: Option<String>,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    pub id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub expected_head: Option<String>,
    pub narrative: String,
    pub assertions: Vec<String>,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edition {
    pub id: String,
    pub monograph_id: String,
    pub parent: Option<String>,
    pub narrative: String,
    pub assertions: Vec<String>,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Out,
    In,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub direction: Direction,
    pub after: Option<i64>,
    pub limit: Option<u16>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub ordinal: i64,
    pub assertion_id: String,
    pub subject: String,
    pub predicate: String,
    pub object: String,
}
/// Exclusive cursor is selection ordinal * 256 + citation ordinal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRequest {
    pub after: Option<i64>,
    pub limit: u16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceItem {
    pub assertion_id: String,
    pub evidence: Evidence,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidencePage {
    pub items: Vec<EvidenceItem>,
    pub next_after: Option<i64>,
}
/// Limits each page to 25 items and validates the maximum 4096-by-256 cursor.
pub fn validate_evidence_request(request: &EvidenceRequest) -> Result<(), String> {
    if !(1..=25).contains(&request.limit)
        || request
            .after
            .is_some_and(|cursor| !(0..=1_048_575).contains(&cursor))
    {
        return Err("limit must be 1–25 and evidence cursor must be in range".into());
    }
    Ok(())
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgePage {
    pub edges: Vec<Edge>,
    pub next_after: Option<i64>,
}

/// Decisions must be evaluated in the same transaction as the subsequent insert/head update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishDecision {
    Create,
    Replay,
    Conflict,
}
pub fn decide_publish(
    existing: Option<&Edition>,
    head: Option<&str>,
    input: &Publish,
) -> PublishDecision {
    if let Some(edition) = existing {
        if edition.id == input.id
            && edition.parent == input.expected_head
            && edition.narrative == input.narrative
            && edition.assertions == input.assertions
            && edition.visibility == input.visibility
        {
            PublishDecision::Replay
        } else {
            PublishDecision::Conflict
        }
    } else if head == input.expected_head.as_deref() {
        PublishDecision::Create
    } else {
        PublishDecision::Conflict
    }
}
pub fn validate_page(page: &Page) -> Result<u16, String> {
    let limit = page.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) || page.after.is_some_and(|after| after < 0) {
        return Err("limit must be 1–100 and after must be nonnegative".into());
    }
    Ok(limit)
}
pub fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("IDs require 1–128 ASCII letters, digits, hyphens or underscores".into());
    }
    Ok(())
}
pub fn validate_references(values: &[String], max: usize) -> Result<(), String> {
    if values.len() > max {
        return Err(format!("at most {max} references permitted"));
    }
    let mut seen = HashSet::with_capacity(values.len());
    for value in values {
        validate_id(value)?;
        if !seen.insert(value) {
            return Err(format!("duplicate reference {value}"));
        }
    }
    Ok(())
}

// Stable, edition-pinned UI views. IDs refer to persisted domain objects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub body: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassageRef {
    pub monograph_id: String,
    pub edition_id: String,
    pub chapter: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    pub reference: PassageRef,
    pub chapter: Chapter,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    pub id: String,
    pub revision: String,
    pub text: String,
    pub passages: Vec<PassageRef>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtlasNode {
    /// True when the topic can be selected as a draft subject.
    #[serde(default)]
    pub draftable: bool,
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub color: String,
    pub description: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasLink {
    pub from: String,
    pub to: String,
}
/// Exclusive lexicographic cursor over persisted global source/target links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasLinkCursor {
    pub source: String,
    pub target: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasLinkRequest {
    pub after: Option<AtlasLinkCursor>,
    pub limit: u16,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtlasLinkPage {
    /// Distinct endpoints of links in this page, at most twice the requested limit.
    pub nodes: Vec<AtlasNode>,
    pub items: Vec<AtlasLink>,
    pub next_after: Option<AtlasLinkCursor>,
}
pub fn validate_atlas_link_request(request: &AtlasLinkRequest) -> Result<(), String> {
    if !(1..=100).contains(&request.limit) {
        return Err("limit must be 1–100".into());
    }
    if let Some(cursor) = &request.after {
        validate_id(&cursor.source)?;
        validate_id(&cursor.target)?;
    }
    Ok(())
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtlasView {
    pub nodes: Vec<AtlasNode>,
    pub links: Vec<AtlasLink>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Curator {
    pub id: String,
    pub name: String,
    pub description: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub curator_id: String,
    pub kind: String,
    pub color: String,
    pub ink: String,
    pub cover: u32,
    pub subjects: Vec<String>,
    pub head: Option<String>,
    #[serde(default)]
    pub visibility: Visibility,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LibraryFilter {
    pub query: Option<String>,
    pub curator_id: Option<String>,
    pub subject_id: Option<String>,
    pub kind: Option<String>,
    pub bookmarked: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub title: String,
    pub subjects: Vec<String>,
    pub summary: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub passage: PassageRef,
    pub text: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Editorial,
    Nocturne,
    Academia,
    Precision,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    pub theme: Theme,
    pub current_passage: Option<PassageRef>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    pub id: String,
    pub title: String,
    pub source_uri: Option<String>,
    pub content: String,
}
/// A bounded keyset request. Cursor semantics are defined by each operation's stable order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListRequest {
    pub after: Option<String>,
    pub limit: u16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct List<T> {
    pub items: Vec<T>,
    pub next_after: Option<String>,
}
pub fn validate_list(request: &ListRequest) -> Result<(), String> {
    if !(1..=100).contains(&request.limit) {
        return Err("limit must be 1–100".into());
    }
    if let Some(after) = &request.after {
        validate_id(after)?;
    }
    Ok(())
}

/// An immutable edition and zero-based chapter ordinal form a stable passage identity.
/// A migrated legacy narrative maps to chapter ordinal zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterEntry {
    pub ordinal: u32,
    pub chapter: Chapter,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterRequest {
    pub after: Option<u32>,
    pub limit: u16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterPage {
    pub items: Vec<ChapterEntry>,
    pub next_after: Option<u32>,
}
pub fn validate_chapter_request(request: &ChapterRequest) -> Result<(), String> {
    if !(1..=100).contains(&request.limit) {
        return Err("limit must be 1–100".into());
    }
    Ok(())
}
/// Edges are scoped to one immutable edition and retain their predicate and assertion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditionAtlas {
    pub nodes: Vec<AtlasNode>,
    pub edges: Vec<Edge>,
    pub next_after: Option<i64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftPublication {
    pub book: String,
    pub draft_id: String,
    /// When present, creation requires the persisted draft to match this snapshot.
    /// An already-published identical retry is resolved before this check.
    #[serde(default)]
    pub expected_draft: Option<Draft>,
    pub publish: Publish,
    pub chapters: Vec<Chapter>,
}
/// The old browser-storage shape; the source is retained verbatim for recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyAnnotation {
    pub id: String,
    pub book: String,
    pub chapter: u32,
    pub edition: Option<u32>,
    pub text: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyState {
    pub book_id: String,
    pub chapter: u32,
    pub drafts: Vec<Draft>,
    pub annotations: Vec<LegacyAnnotation>,
    pub theme: Theme,
    pub bookmarks: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyImport {
    pub id: String,
    pub source: String,
    pub state: LegacyState,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportIssue {
    pub kind: String,
    pub id: String,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub id: String,
    pub replayed: bool,
    pub imported: u32,
    /// Input items already present and therefore left unchanged. Historical reports
    /// written before this field existed deserialize with a zero count.
    #[serde(default)]
    pub skipped: u32,
    pub collisions: Vec<ImportIssue>,
    pub unresolved: Vec<ImportIssue>,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> Publish {
        Publish {
            id: "v1".into(),
            expected_head: None,
            narrative: "text".into(),
            assertions: vec!["a".into(), "b".into()],
            visibility: Visibility::Private,
        }
    }
    fn snapshot(input: &Publish) -> Edition {
        Edition {
            id: input.id.clone(),
            monograph_id: "book".into(),
            parent: input.expected_head.clone(),
            narrative: input.narrative.clone(),
            assertions: input.assertions.clone(),
            visibility: input.visibility,
        }
    }
    #[test]
    fn replay_precedes_head_check_and_selection_order_is_significant() {
        let input = request();
        let existing = snapshot(&input);
        assert_eq!(
            decide_publish(Some(&existing), Some("later"), &input),
            PublishDecision::Replay
        );
        let mut changed = input.clone();
        changed.assertions.reverse();
        assert_eq!(
            decide_publish(Some(&existing), None, &changed),
            PublishDecision::Conflict
        );
        assert_eq!(
            decide_publish(None, Some("later"), &input),
            PublishDecision::Conflict
        );
        assert_eq!(decide_publish(None, None, &input), PublishDecision::Create);
    }
    #[test]
    fn page_bounds_and_cursor_are_checked() {
        assert_eq!(
            validate_page(&Page {
                direction: Direction::Out,
                after: None,
                limit: None
            }),
            Ok(25)
        );
        for page in [
            Page {
                direction: Direction::Out,
                after: Some(-1),
                limit: Some(1),
            },
            Page {
                direction: Direction::In,
                after: None,
                limit: Some(0),
            },
            Page {
                direction: Direction::In,
                after: None,
                limit: Some(101),
            },
        ] {
            assert!(validate_page(&page).is_err());
        }
        assert!(
            validate_list(&ListRequest {
                after: Some("bad cursor".into()),
                limit: 1
            })
            .is_err()
        );
        assert!(
            validate_chapter_request(&ChapterRequest {
                after: Some(0),
                limit: 100
            })
            .is_ok()
        );
    }
    #[test]
    fn ids_and_reference_lists_are_bounded_and_unique() {
        assert!(validate_id("a-z_09").is_ok());
        assert!(validate_id("").is_err());
        assert!(validate_id(&"a".repeat(129)).is_err());
        assert!(validate_references(&["a".into(), "a".into()], 2).is_err());
        assert!(validate_references(&["a".into()], 0).is_err());
    }
    #[test]
    fn legacy_browser_shape_accepts_numeric_and_missing_editions() {
        let source = r#"{"bookId":"book","chapter":0,"drafts":[],"annotations":[{"id":"a","book":"book","chapter":0,"edition":2,"text":"hi"},{"id":"b","book":"book","chapter":0,"text":"hello"}],"theme":"editorial","bookmarks":[]}"#;
        let state: LegacyState = serde_json::from_str(source).unwrap();
        assert_eq!(state.book_id, "book");
        assert_eq!(state.annotations[0].edition, Some(2));
        assert_eq!(state.annotations[1].edition, None);
    }
    #[test]
    fn older_import_report_without_skipped_remains_readable() {
        let old =
            r#"{"id":"browser","replayed":false,"imported":2,"collisions":[],"unresolved":[]}"#;
        let report: ImportReport = serde_json::from_str(old).unwrap();
        assert_eq!(report.skipped, 0);
        assert_eq!(report.imported, 2);
    }
    #[test]
    fn global_link_cursor_checks_both_keys_and_page_bound() {
        let mut request = AtlasLinkRequest {
            after: Some(AtlasLinkCursor {
                source: "a".into(),
                target: "b".into(),
            }),
            limit: 100,
        };
        assert!(validate_atlas_link_request(&request).is_ok());
        request.after.as_mut().unwrap().target = "bad cursor".into();
        assert!(validate_atlas_link_request(&request).is_err());
        request.after = None;
        request.limit = 101;
        assert!(validate_atlas_link_request(&request).is_err());
    }
    #[test]
    fn old_draft_publication_without_snapshot_is_compatible() {
        let input = r#"{"book":"book","draft_id":"draft","publish":{"id":"v1","expected_head":null,"narrative":"text","assertions":[]},"chapters":[]}"#;
        let publication: DraftPublication = serde_json::from_str(input).unwrap();
        assert_eq!(publication.expected_draft, None);
    }
    #[test]
    fn evidence_cursor_and_page_limits_are_bounded() {
        assert!(
            validate_evidence_request(&EvidenceRequest {
                after: Some(1_048_575),
                limit: 25
            })
            .is_ok()
        );
        for (after, limit) in [(Some(-1), 1), (Some(1_048_576), 1), (None, 0), (None, 26)] {
            assert!(validate_evidence_request(&EvidenceRequest { after, limit }).is_err());
        }
    }
    #[test]
    fn older_atlas_node_defaults_to_not_draftable() {
        let node =
            r##"{"id":"x","name":"X","x":0.0,"y":1.0,"z":2.0,"color":"#fff","description":""}"##;
        assert!(!serde_json::from_str::<AtlasNode>(node).unwrap().draftable);
    }
}
