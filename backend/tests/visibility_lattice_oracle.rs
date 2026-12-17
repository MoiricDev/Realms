#![forbid(unsafe_code)]
//! Room-1 black-box verification oracles for SQLite split-custody visibility lattice triggers.

use realms_app::{
    Assertion, Entity, EpistemicKind, EvidenceInput, MonographInput, Publish, Service, Value,
    Visibility,
};
use realms_service::Database;
use tempfile::TempDir;

#[tokio::test]
async fn visibility_lattice_sql_triggers_reject_public_to_private_citations() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(dir.path().join("vault.sqlite3")).unwrap();

    db.create_entity(Entity {
        id: "ent-priv".into(),
        label: "Private Entity".into(),
        visibility: Visibility::Private,
    })
    .await
    .unwrap();
    db.create_entity(Entity {
        id: "ent-pub".into(),
        label: "Public Entity".into(),
        visibility: Visibility::Public,
    })
    .await
    .unwrap();
    db.create_evidence(EvidenceInput {
        id: "ev-priv".into(),
        source_id: "src-priv".into(),
        source_uri: None,
        content: "private benchmark receipt".into(),
        visibility: Visibility::Private,
    })
    .await
    .unwrap();
    db.create_evidence(EvidenceInput {
        id: "ev-pub".into(),
        source_id: "src-pub".into(),
        source_uri: Some("https://example.org/pub".into()),
        content: "public benchmark receipt".into(),
        visibility: Visibility::Public,
    })
    .await
    .unwrap();

    // Public assertion citing Private entity MUST fail closed.
    let err = db
        .create_assertion(Assertion {
            id: "a-bad-ent".into(),
            subject: "ent-priv".into(),
            predicate: "observes".into(),
            value: Value::Text("leak".into()),
            author: "tester".into(),
            evidence: vec!["ev-pub".into()],
            visibility: Visibility::Public,
            epistemic_kind: Some(EpistemicKind::ConfirmedLaw),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, realms_app::Error::Invalid(_)), "{err:?}");

    // Public assertion citing Private evidence MUST fail closed.
    let err = db
        .create_assertion(Assertion {
            id: "a-bad-ev".into(),
            subject: "ent-pub".into(),
            predicate: "observes".into(),
            value: Value::Text("leak".into()),
            author: "tester".into(),
            evidence: vec!["ev-priv".into()],
            visibility: Visibility::Public,
            epistemic_kind: Some(EpistemicKind::ConfirmedLaw),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, realms_app::Error::Invalid(_)), "{err:?}");

    // Private assertion citing Private U Public MUST succeed.
    let a_priv = db
        .create_assertion(Assertion {
            id: "a-priv".into(),
            subject: "ent-priv".into(),
            predicate: "relates".into(),
            value: Value::Entity("ent-pub".into()),
            author: "tester".into(),
            evidence: vec!["ev-priv".into(), "ev-pub".into()],
            visibility: Visibility::Private,
            epistemic_kind: Some(EpistemicKind::FalsifiedHypothesis),
        })
        .await
        .unwrap();
    assert_eq!(a_priv.visibility, Visibility::Private);

    // Public assertion citing strictly Public closure MUST succeed.
    let a_pub = db
        .create_assertion(Assertion {
            id: "a-pub".into(),
            subject: "ent-pub".into(),
            predicate: "establishes".into(),
            value: Value::Text("public law".into()),
            author: "tester".into(),
            evidence: vec!["ev-pub".into()],
            visibility: Visibility::Public,
            epistemic_kind: Some(EpistemicKind::ConfirmedLaw),
        })
        .await
        .unwrap();
    assert_eq!(a_pub.visibility, Visibility::Public);

    // Public edition on a Private monograph MUST fail closed.
    db.create_monograph(MonographInput {
        id: "m-priv".into(),
        title: "Private Monograph".into(),
        visibility: Visibility::Private,
    })
    .await
    .unwrap();
    let err = db
        .publish(
            "m-priv".into(),
            Publish {
                id: "ed-bad-mono".into(),
                expected_head: None,
                narrative: "cannot publish public edition under private monograph".into(),
                assertions: vec!["a-pub".into()],
                visibility: Visibility::Public,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, realms_app::Error::Invalid(_)), "{err:?}");

    // Public edition citing Private assertion MUST fail closed.
    db.create_monograph(MonographInput {
        id: "m-pub".into(),
        title: "Public Monograph".into(),
        visibility: Visibility::Public,
    })
    .await
    .unwrap();
    let err = db
        .publish(
            "m-pub".into(),
            Publish {
                id: "ed-bad".into(),
                expected_head: None,
                narrative: "should fail".into(),
                assertions: vec!["a-priv".into()],
                visibility: Visibility::Public,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, realms_app::Error::Invalid(_)), "{err:?}");

    // Public edition citing strictly Public closure succeeds.
    let pub_ed = db
        .publish(
            "m-pub".into(),
            Publish {
                id: "ed-ok".into(),
                expected_head: None,
                narrative: "clean public edition".into(),
                assertions: vec!["a-pub".into()],
                visibility: Visibility::Public,
            },
        )
        .await
        .unwrap();
    assert!(pub_ed.created);
    assert_eq!(pub_ed.edition.visibility, Visibility::Public);
}
