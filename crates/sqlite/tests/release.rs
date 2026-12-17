//! Acceptance checks against a real v1 database and the public service boundary.
use realms_app::{Error, Service};
use realms_core::*;
use realms_sqlite::Database;
use rusqlite::Connection;
use std::{
    path::PathBuf,
    sync::{
        Arc, Barrier,
        atomic::{AtomicU64, Ordering},
    },
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct DbFile(PathBuf);
impl DbFile {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "realms-release-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir.join("realms.sqlite"))
    }
}
impl Drop for DbFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}
fn run<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}
fn page() -> ListRequest {
    ListRequest {
        after: None,
        limit: 100,
    }
}
fn publication(id: &str, head: Option<&str>, assertions: &[&str]) -> Publish {
    Publish {
        id: id.into(),
        expected_head: head.map(str::to_string),
        narrative: format!("narrative {id}"),
        assertions: assertions.iter().map(|s| (*s).to_string()).collect(),
        visibility: Visibility::Private,
    }
}
fn legacy_database(path: &std::path::Path) {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("../migrations/001.sql"))
        .unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;
        INSERT INTO entity VALUES ('left','Left'),('right','Right');
        INSERT INTO assertion VALUES ('a','left','relates','right',NULL,'author'),('b','right','describes',NULL,'literal','author');
        INSERT INTO monograph VALUES ('book','Book',NULL);
        INSERT INTO edition VALUES ('book','old',NULL,'Original narrative');
        INSERT INTO selection VALUES ('book','old',0,'b'),('book','old',1,'a');
        UPDATE monograph SET head='old' WHERE id='book';").unwrap();
}
#[test]
fn migration_preserves_order_edges_and_historic_passage() {
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    run(async {
        let edition = db.edition("book".into(), "old".into()).await.unwrap();
        assert_eq!(edition.assertions, ["b", "a"]);
        assert_eq!(edition.narrative, "Original narrative");
        let edges = db
            .atlas_edges(
                "book".into(),
                "old".into(),
                "left".into(),
                Page {
                    direction: Direction::Out,
                    after: None,
                    limit: Some(1),
                },
            )
            .await
            .unwrap();
        assert_eq!(edges.edges.len(), 1);
        assert_eq!(
            (
                edges.edges[0].ordinal,
                edges.edges[0].assertion_id.as_str(),
                edges.edges[0].object.as_str()
            ),
            (1, "a", "right")
        );
        let passage = db
            .passage(PassageRef {
                monograph_id: "book".into(),
                edition_id: "old".into(),
                chapter: 0,
            })
            .await
            .unwrap();
        assert!(
            passage
                .chapter
                .body
                .join("\n")
                .contains("Original narrative")
        );
        assert_eq!(
            db.monograph("book".into()).await.unwrap().head.as_deref(),
            Some("old")
        );
    });
    drop(db);
    let reopened = Database::open(&file.0).unwrap();
    assert_eq!(
        run(reopened.edition("book".into(), "old".into()))
            .unwrap()
            .assertions,
        ["b", "a"]
    );
}
#[test]
fn publication_replays_after_head_moves_and_invalid_selection_rolls_back() {
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    run(async {
        let first = publication("new", Some("old"), &["a", "b"]);
        assert!(
            db.publish("book".into(), first.clone())
                .await
                .unwrap()
                .created
        );
        assert!(
            db.publish("book".into(), publication("later", Some("new"), &["b"]))
                .await
                .unwrap()
                .created
        );
        let replay = db.publish("book".into(), first.clone()).await.unwrap();
        assert!(!replay.created);
        assert_eq!(replay.edition.assertions, ["a", "b"]);
        let mut changed = first;
        changed.assertions.reverse();
        assert!(matches!(
            db.publish("book".into(), changed).await,
            Err(Error::Conflict(_))
        ));
        assert!(
            db.publish(
                "book".into(),
                publication("bad", Some("later"), &["a", "missing"])
            )
            .await
            .is_err()
        );
        assert_eq!(
            db.monograph("book".into()).await.unwrap().head.as_deref(),
            Some("later")
        );
        assert!(matches!(
            db.edition("book".into(), "bad".into()).await,
            Err(Error::Missing(_))
        ));
    });
}
#[test]
fn concurrent_writers_cannot_both_advance_the_same_head() {
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    let barrier = Arc::new(Barrier::new(3));
    let workers: Vec<_> = ["race-a", "race-b"]
        .into_iter()
        .map(|id| {
            let db = db.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                run(db.publish("book".into(), publication(id, Some("old"), &["a"])))
            })
        })
        .collect();
    barrier.wait();
    let outcomes: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    assert_eq!(
        outcomes
            .iter()
            .filter(|r| matches!(r, Ok(x) if x.created))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|r| matches!(r, Err(Error::Conflict(_))))
            .count(),
        1
    );
    let head = run(db.monograph("book".into())).unwrap().head.unwrap();
    assert!(head == "race-a" || head == "race-b");
    let loser = if head == "race-a" { "race-b" } else { "race-a" };
    assert!(matches!(
        run(db.edition("book".into(), loser.into())),
        Err(Error::Missing(_))
    ));
}
#[test]
fn legacy_import_replay_and_collision_preserve_existing_owner_data() {
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    run(async {
        let existing = Draft {
            id: "draft".into(),
            title: "Existing".into(),
            subjects: vec![],
            summary: "kept".into(),
        };
        db.save_draft(existing.clone()).await.unwrap();
        let state = LegacyState {
            book_id: "book".into(),
            chapter: 0,
            drafts: vec![Draft {
                title: "Imported collision".into(),
                ..existing.clone()
            }],
            annotations: vec![],
            theme: Theme::Editorial,
            bookmarks: vec!["book".into()],
        };
        let input = LegacyImport {
            id: "browser".into(),
            source: serde_json::to_string(&state).unwrap(),
            state,
        };
        let first = db.import_legacy(input.clone()).await.unwrap();
        assert!(!first.replayed);
        assert!(!first.collisions.is_empty());
        let replay = db.import_legacy(input.clone()).await.unwrap();
        assert!(replay.replayed);
        assert_eq!(replay.collisions, first.collisions);
        assert_eq!(db.drafts(page()).await.unwrap().items, vec![existing]);
        let before = db.bookmarks(page()).await.unwrap();
        let mut changed = input;
        changed.source.push(' ');
        assert!(matches!(
            db.import_legacy(changed).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(db.bookmarks(page()).await.unwrap(), before);
    });
}

#[test]
fn import_classifies_existing_and_unresolved_items_once_and_replays_counts() {
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    run(async {
        db.publish("book".into(), publication("3", Some("old"), &["a"]))
            .await
            .unwrap();
        let draft = Draft {
            id: "same".into(),
            title: "Same".into(),
            subjects: vec![],
            summary: "body".into(),
        };
        db.save_draft(draft.clone()).await.unwrap();
        db.set_bookmark("book".into(), true).await.unwrap();
        db.save_preferences(Preferences {
            theme: Theme::Nocturne,
            current_passage: None,
        })
        .await
        .unwrap();
        let note = Note {
            id: "note".into(),
            passage: PassageRef {
                monograph_id: "book".into(),
                edition_id: "3".into(),
                chapter: 0,
            },
            text: "same note".into(),
        };
        db.save_note(note).await.unwrap();
        let state = LegacyState {
            book_id: "book".into(),
            chapter: 0,
            drafts: vec![draft],
            annotations: vec![LegacyAnnotation {
                id: "note".into(),
                book: "book".into(),
                chapter: 0,
                edition: Some(3),
                text: "same note".into(),
            }],
            theme: Theme::Editorial,
            bookmarks: vec!["book".into(), "unknown".into()],
        };
        let input = LegacyImport {
            id: "classify".into(),
            source: serde_json::to_string(&state).unwrap(),
            state,
        };
        let report = db.import_legacy(input.clone()).await.unwrap();
        assert_eq!(report.imported, 0);
        assert_eq!(
            report.skipped, 4,
            "draft, annotation, bookmark and existing preferences"
        );
        assert!(report.collisions.is_empty());
        assert_eq!(report.unresolved.len(), 1);
        assert_eq!(report.unresolved[0].kind, "bookmark");
        assert_eq!(db.preferences().await.unwrap().theme, Theme::Nocturne);
        let replay = db.import_legacy(input).await.unwrap();
        assert!(replay.replayed);
        assert_eq!(replay.skipped, report.skipped);
        assert_eq!(replay.unresolved, report.unresolved);
    });
}

#[test]
fn imports_unmodified_browser_storage_with_numeric_and_missing_editions() {
    // Literal v1 browser storage, including a note predating explicit editions.
    let source = r#"{"bookId":"book","chapter":0,"drafts":[{"id":"draft-one","title":"A draft","subjects":[],"summary":"Summary"}],"annotations":[{"id":"numeric","book":"book","chapter":0,"edition":3,"text":"Numbered"},{"id":"implicit","book":"book","chapter":0,"text":"Earlier format"}],"theme":"nocturne","bookmarks":["book"]}"#;
    let state: LegacyState = serde_json::from_str(source).unwrap();
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    run(async {
        db.publish("book".into(), publication("3", Some("old"), &["a"]))
            .await
            .unwrap();
        let report = db
            .import_legacy(LegacyImport {
                id: "original-browser".into(),
                source: source.into(),
                state,
            })
            .await
            .unwrap();
        assert!(report.unresolved.is_empty(), "{:?}", report.unresolved);
        assert!(report.collisions.is_empty());
        let notes = db
            .notes(
                PassageRef {
                    monograph_id: "book".into(),
                    edition_id: "3".into(),
                    chapter: 0,
                },
                page(),
            )
            .await
            .unwrap();
        assert_eq!(notes.items.len(), 2);
        assert_eq!(db.drafts(page()).await.unwrap().items[0].title, "A draft");
        assert_eq!(db.preferences().await.unwrap().theme, Theme::Nocturne);
    });
}

#[test]
fn evidence_pages_preserve_selection_and_citation_order_with_byte_bound() {
    let file = DbFile::new();
    legacy_database(&file.0);
    let db = Database::open(&file.0).unwrap();
    run(async {
        for (id, size) in [("e1", 700_000), ("e2", 700_000), ("e3", 2)] {
            db.create_evidence(EvidenceInput {
                id: id.into(),
                source_id: "source".into(),
                source_uri: None,
                content: "x".repeat(size),
                visibility: Visibility::Private,
            })
            .await
            .unwrap();
        }
        for (id, refs) in [("c", vec!["e1", "e2"]), ("d", vec!["e3", "e1"])] {
            db.create_assertion(Assertion {
                id: id.into(),
                subject: "left".into(),
                predicate: "supports".into(),
                value: Value::Text("claim".into()),
                author: "author".into(),
                evidence: refs.into_iter().map(str::to_string).collect(),
                visibility: Visibility::Private,
                epistemic_kind: None,
            })
            .await
            .unwrap();
        }
        db.publish(
            "book".into(),
            publication("evidence-ed", Some("old"), &["d", "c"]),
        )
        .await
        .unwrap();
        let mut after = None;
        let mut found = Vec::new();
        let mut pages = 0;
        loop {
            let result = db
                .edition_evidence(
                    "book".into(),
                    "evidence-ed".into(),
                    EvidenceRequest { after, limit: 25 },
                )
                .await
                .unwrap();
            pages += 1;
            assert!(!result.items.is_empty());
            assert!(
                result
                    .items
                    .iter()
                    .map(|item| item.evidence.content.len())
                    .sum::<usize>()
                    <= 1_048_576
            );
            found.extend(
                result
                    .items
                    .into_iter()
                    .map(|item| (item.assertion_id, item.evidence.id)),
            );
            match result.next_after {
                Some(next) => {
                    assert!(after.is_none_or(|previous| next > previous));
                    after = Some(next);
                }
                None => break,
            }
            assert!(pages < 10, "cursor must terminate");
        }
        assert!(pages >= 2, "content bound must split this input");
        assert_eq!(
            found,
            [("d", "e3"), ("d", "e1"), ("c", "e1"), ("c", "e2")]
                .map(|(a, e)| (a.to_string(), e.to_string()))
        );
    });
}
