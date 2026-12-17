use realms_app::{
    Assertion, Entity, Error, EvidenceInput, EvidenceRequest, MonographInput, Publish, Service,
    Value, Visibility,
};
use realms_sqlite::Database;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn evidence_pages_preserve_order_and_bound_content() {
    let path = std::env::temp_dir().join(format!(
        "realms-evidence-{}-{}.sqlite",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let db = Database::open(&path).unwrap();
        db.create_entity(Entity {
            id: "subject".into(),
            label: "Subject".into(),
            visibility: Visibility::Private,
        })
        .await
        .unwrap();
        for key in ["a", "b"] {
            db.create_evidence(EvidenceInput {
                id: key.into(),
                source_id: "source".into(),
                source_uri: None,
                content: "x".repeat(700_000),
                visibility: Visibility::Private,
            })
            .await
            .unwrap();
        }
        db.create_assertion(Assertion {
            id: "claim".into(),
            subject: "subject".into(),
            predicate: "says".into(),
            value: Value::Text("text".into()),
            author: "author".into(),
            evidence: vec!["b".into(), "a".into()],
            visibility: Visibility::Private,
            epistemic_kind: None,
        })
        .await
        .unwrap();
        db.create_monograph(MonographInput {
            id: "book".into(),
            title: "Book".into(),
            visibility: Visibility::Private,
        })
        .await
        .unwrap();
        db.publish(
            "book".into(),
            Publish {
                id: "v1".into(),
                expected_head: None,
                narrative: String::new(),
                assertions: vec!["claim".into()],
                visibility: Visibility::Private,
            },
        )
        .await
        .unwrap();
        let first = db
            .edition_evidence(
                "book".into(),
                "v1".into(),
                EvidenceRequest {
                    after: None,
                    limit: 25,
                },
            )
            .await
            .unwrap();
        assert_eq!(first.items.len(), 1);
        assert_eq!(first.items[0].evidence.id, "b");
        let second = db
            .edition_evidence(
                "book".into(),
                "v1".into(),
                EvidenceRequest {
                    after: first.next_after,
                    limit: 25,
                },
            )
            .await
            .unwrap();
        assert_eq!(second.items.len(), 1);
        assert_eq!(second.items[0].evidence.id, "a");
        assert_eq!(second.next_after, None);
        assert!(matches!(
            db.edition_evidence(
                "book".into(),
                "v1".into(),
                EvidenceRequest {
                    after: None,
                    limit: 26
                }
            )
            .await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            db.edition_evidence(
                "book".into(),
                "missing".into(),
                EvidenceRequest {
                    after: None,
                    limit: 1
                }
            )
            .await,
            Err(Error::Missing(_))
        ));
    });
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
