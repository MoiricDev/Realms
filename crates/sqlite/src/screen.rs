//! SQLite-backed read models and local-owner data.
use crate::{Error, Result};
use realms_app::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

/// Register the same Unicode lowercase transform on each pooled connection.
pub fn register_functions(db: &Connection) -> Result<()> {
    db.create_scalar_function(
        "realms_lower",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<String>(0)?.to_lowercase()),
    )?;
    Ok(())
}
fn id(s: &str) -> Result<()> {
    validate_id(s).map_err(Error::Invalid)
}
fn bounded(s: &str, max: usize, what: &str) -> Result<()> {
    if s.trim().is_empty() || s.len() > max {
        return Err(Error::Invalid(format!("invalid {what}")));
    }
    Ok(())
}
fn page(p: &ListRequest) -> Result<()> {
    validate_list(p).map_err(Error::Invalid)
}
fn finish<T>(mut items: Vec<(String, T)>, p: &ListRequest) -> List<T> {
    let more = items.len() > usize::from(p.limit);
    items.truncate(usize::from(p.limit));
    let next_after = if more {
        items.last().map(|x| x.0.clone())
    } else {
        None
    };
    List {
        items: items.into_iter().map(|x| x.1).collect(),
        next_after,
    }
}
fn limit(p: &ListRequest) -> i64 {
    i64::from(p.limit) + 1
}
fn after(p: &ListRequest) -> &str {
    p.after.as_deref().unwrap_or("")
}
fn json_body(s: String) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}
fn subjects(db: &Connection, book: &str) -> Result<Vec<String>> {
    let mut q = db.prepare(
        "SELECT subject_id FROM screen_monograph_subject WHERE monograph_id=? ORDER BY ordinal",
    )?;
    Ok(q.query_map([book], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
fn parse_vis(raw: String) -> rusqlite::Result<Visibility> {
    Visibility::parse(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        )
    })
}
pub fn library(
    db: &Connection,
    filter: LibraryFilter,
    p: ListRequest,
) -> Result<List<LibraryItem>> {
    page(&p)?;
    let mut q = db.prepare("SELECT m.id,m.title,COALESCE(s.subtitle,''),COALESCE(s.curator,''),COALESCE(s.kind,''),COALESCE(s.color,''),COALESCE(s.ink,''),COALESCE(s.cover,0),m.head,m.visibility FROM monograph m LEFT JOIN screen_monograph s ON s.monograph_id=m.id WHERE m.id>?1 AND (?2 IS NULL OR instr(realms_lower(m.title || ' ' || COALESCE(s.subtitle,'') || ' ' || COALESCE(s.kind,'') || ' ' || COALESCE((SELECT name FROM screen_curator WHERE id=s.curator),'')),realms_lower(?2))>0 OR EXISTS(SELECT 1 FROM screen_monograph_subject ms JOIN screen_subject subject ON subject.id=ms.subject_id WHERE ms.monograph_id=m.id AND instr(realms_lower(subject.name),realms_lower(?2))>0)) AND (?3 IS NULL OR s.curator=?3) AND (?4 IS NULL OR EXISTS(SELECT 1 FROM screen_monograph_subject ms WHERE ms.monograph_id=m.id AND ms.subject_id=?4)) AND (?5 IS NULL OR s.kind=?5) AND (?6 IS NULL OR EXISTS(SELECT 1 FROM owner_bookmark b WHERE b.monograph_id=m.id)=?6) ORDER BY m.id LIMIT ?7")?;
    let rows = q
        .query_map(
            params![
                after(&p),
                filter.query,
                filter.curator_id,
                filter.subject_id,
                filter.kind,
                filter.bookmarked,
                limit(&p)
            ],
            |r| {
                Ok(LibraryItem {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    subtitle: r.get(2)?,
                    curator_id: r.get(3)?,
                    kind: r.get(4)?,
                    color: r.get(5)?,
                    ink: r.get(6)?,
                    cover: r.get(7)?,
                    head: r.get(8)?,
                    subjects: vec![],
                    visibility: parse_vis(r.get(9)?)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = Vec::with_capacity(rows.len());
    for mut x in rows {
        x.subjects = subjects(db, &x.id)?;
        items.push((x.id.clone(), x));
    }
    Ok(finish(items, &p))
}
pub fn chapters(
    db: &Connection,
    book: String,
    edition: String,
    p: ChapterRequest,
) -> Result<ChapterPage> {
    id(&book)?;
    id(&edition)?;
    validate_chapter_request(&p).map_err(Error::Invalid)?;
    let cursor = p.after.map(i64::from).unwrap_or(-1);
    if cursor < -1 {
        return Err(Error::Invalid("invalid chapter cursor".into()));
    }
    let narrative: String = db
        .query_row(
            "SELECT narrative FROM edition WHERE monograph_id=? AND id=?",
            params![book, edition],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| Error::Missing("edition".into()))?;
    let mut q=db.prepare("SELECT ordinal,title,body FROM screen_chapter WHERE monograph_id=? AND edition_id=? AND ordinal>? ORDER BY ordinal LIMIT ?")?;
    let mut items = q
        .query_map(
            params![book, edition, cursor, i64::from(p.limit) + 1],
            |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    Chapter {
                        title: r.get(1)?,
                        body: json_body(r.get(2)?)?,
                    },
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if items.is_empty()
        && cursor < 0
        && !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM screen_chapter WHERE monograph_id=? AND edition_id=?)",
            params![book, edition],
            |r| r.get::<_, bool>(0),
        )?
    {
        items.push((
            0,
            Chapter {
                title: "Narrative".into(),
                body: vec![narrative],
            },
        ));
    }
    let more = items.len() > usize::from(p.limit);
    items.truncate(usize::from(p.limit));
    let next_after = if more {
        items.last().map(|v| v.0)
    } else {
        None
    };
    Ok(ChapterPage {
        items: items
            .into_iter()
            .map(|(ordinal, chapter)| ChapterEntry { ordinal, chapter })
            .collect(),
        next_after,
    })
}
pub fn passage(db: &Connection, reference: PassageRef) -> Result<Passage> {
    id(&reference.monograph_id)?;
    id(&reference.edition_id)?;
    let chapter = db.query_row("SELECT title,body FROM screen_chapter WHERE monograph_id=? AND edition_id=? AND ordinal=?",params![reference.monograph_id,reference.edition_id,reference.chapter],|r|Ok(Chapter{title:r.get(0)?,body:json_body(r.get(1)?)?})).optional()?;
    let chapter = match chapter {
        Some(c) => c,
        None if reference.chapter == 0 => {
            let narrative: Option<String> = db.query_row("SELECT narrative FROM edition e WHERE monograph_id=? AND id=? AND NOT EXISTS(SELECT 1 FROM screen_chapter c WHERE c.monograph_id=e.monograph_id AND c.edition_id=e.id)",params![reference.monograph_id,reference.edition_id],|r|r.get(0)).optional()?;
            Chapter {
                title: "Narrative".into(),
                body: vec![narrative.ok_or_else(|| Error::Missing("passage".into()))?],
            }
        }
        None => return Err(Error::Missing("passage".into())),
    };
    Ok(Passage { reference, chapter })
}
fn comparison_row(db: &Connection, key: &str) -> Result<Comparison> {
    let (revision, text) = db
        .query_row(
            "SELECT revision,text FROM screen_note WHERE id=?",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| Error::Missing(key.into()))?;
    let mut q=db.prepare("SELECT monograph_id,edition_id,chapter_ordinal FROM screen_note_passage WHERE note_id=? ORDER BY monograph_id,edition_id,chapter_ordinal")?;
    let passages = q
        .query_map([key], |r| {
            Ok(PassageRef {
                monograph_id: r.get(0)?,
                edition_id: r.get(1)?,
                chapter: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Comparison {
        id: key.into(),
        revision,
        text,
        passages,
    })
}
pub fn comparison(db: &Connection, key: String) -> Result<Comparison> {
    id(&key)?;
    comparison_row(db, &key)
}
pub fn comparisons(db: &Connection, p: ListRequest) -> Result<List<Comparison>> {
    page(&p)?;
    let mut q = db.prepare("SELECT id FROM screen_note WHERE id>? ORDER BY id LIMIT ?")?;
    let keys = q
        .query_map(params![after(&p), limit(&p)], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut xs = vec![];
    for k in keys {
        xs.push((k.clone(), comparison_row(db, &k)?));
    }
    Ok(finish(xs, &p))
}
fn node(r: &rusqlite::Row<'_>) -> rusqlite::Result<AtlasNode> {
    Ok(AtlasNode {
        id: r.get(0)?,
        name: r.get(1)?,
        x: r.get(2)?,
        y: r.get(3)?,
        z: r.get(4)?,
        color: r.get(5)?,
        description: r.get(6)?,
        draftable: true,
    })
}
pub fn atlas_topic(db: &Connection, key: String) -> Result<AtlasNode> {
    id(&key)?;
    db.query_row(
        "SELECT id,name,x,y,z,color,description FROM screen_subject WHERE id=?",
        [&key],
        node,
    )
    .optional()?
    .ok_or(Error::Missing(key))
}
pub fn atlas_topics(db: &Connection, p: ListRequest) -> Result<List<AtlasNode>> {
    page(&p)?;
    let mut q = db.prepare(
        "SELECT id,name,x,y,z,color,description FROM screen_subject WHERE id>? ORDER BY id LIMIT ?",
    )?;
    let v = q
        .query_map(params![after(&p), limit(&p)], node)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(finish(
        v.into_iter().map(|n| (n.id.clone(), n)).collect(),
        &p,
    ))
}
pub fn atlas_links(db: &Connection, p: AtlasLinkRequest) -> Result<AtlasLinkPage> {
    validate_atlas_link_request(&p).map_err(Error::Invalid)?;
    let (source, target) = p
        .after
        .as_ref()
        .map(|c| (c.source.as_str(), c.target.as_str()))
        .unwrap_or(("", ""));
    let mut q=db.prepare("SELECT source_id,target_id FROM global_atlas_pair WHERE (source_id,target_id)>(?,?) ORDER BY source_id,target_id LIMIT ?")?;
    let mut items = q
        .query_map(params![source, target, i64::from(p.limit) + 1], |r| {
            Ok(AtlasLink {
                from: r.get(0)?,
                to: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = items.len() > usize::from(p.limit);
    items.truncate(usize::from(p.limit));
    let next_after = if more {
        items.last().map(|l| AtlasLinkCursor {
            source: l.from.clone(),
            target: l.to.clone(),
        })
    } else {
        None
    };
    let mut seen = std::collections::HashSet::new();
    let mut nodes = vec![];
    for item in &items {
        for key in [&item.from, &item.to] {
            if seen.insert(key.clone()) {
                nodes.push(graph_node(db, key)?);
            }
        }
    }
    Ok(AtlasLinkPage {
        nodes,
        items,
        next_after,
    })
}
fn graph_node(db: &Connection, key: &str) -> Result<AtlasNode> {
    if let Some(n) = db
        .query_row(
            "SELECT id,name,x,y,z,color,description FROM screen_subject WHERE id=?",
            [key],
            node,
        )
        .optional()?
    {
        return Ok(n);
    }
    let name: String = db
        .query_row("SELECT label FROM entity WHERE id=?", [key], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::Missing(key.into()))?;
    Ok(AtlasNode {
        id: key.into(),
        name,
        x: 0.,
        y: 0.,
        z: 0.,
        color: String::new(),
        description: String::new(),
        draftable: false,
    })
}
pub fn atlas_neighbors(db: &Connection, key: String, p: ListRequest) -> Result<List<AtlasNode>> {
    id(&key)?;
    page(&p)?;
    graph_node(db, &key)?;
    let mut q=db.prepare("SELECT id FROM (SELECT target_id AS id FROM global_atlas_pair WHERE source_id=? AND target_id>? UNION SELECT source_id AS id FROM global_atlas_pair WHERE target_id=? AND source_id>?) ORDER BY id LIMIT ?")?;
    let keys = q
        .query_map(params![key, after(&p), key, after(&p), limit(&p)], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = vec![];
    for id in keys {
        items.push((id.clone(), graph_node(db, &id)?));
    }
    Ok(finish(items, &p))
}
pub fn curators(db: &Connection, p: ListRequest) -> Result<List<Curator>> {
    page(&p)?;
    let mut q = db
        .prepare("SELECT id,name,description FROM screen_curator WHERE id>? ORDER BY id LIMIT ?")?;
    let v = q
        .query_map(params![after(&p), limit(&p)], |r| {
            Ok(Curator {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(finish(
        v.into_iter().map(|n| (n.id.clone(), n)).collect(),
        &p,
    ))
}
pub fn editions(db: &Connection, book: String, p: ListRequest) -> Result<List<Edition>> {
    id(&book)?;
    page(&p)?;
    let exists = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM monograph WHERE id=?)",
        [&book],
        |r| r.get::<_, bool>(0),
    )?;
    if !exists {
        return Err(Error::Missing(book));
    }
    let mut q =
        db.prepare("SELECT id FROM edition WHERE monograph_id=? AND id>? ORDER BY id LIMIT ?")?;
    let keys = q
        .query_map(params![book, after(&p), limit(&p)], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut xs = vec![];
    for k in keys {
        xs.push((k.clone(), crate::legacy::edition(db, &book, &k)?));
    }
    Ok(finish(xs, &p))
}
pub fn atlas_view(db: &Connection, book: String, edition: String, p: Page) -> Result<EditionAtlas> {
    id(&book)?;
    id(&edition)?;
    let n = validate_page(&p).map_err(Error::Invalid)?;
    crate::legacy::edition(db, &book, &edition)?;
    let mut q=db.prepare("SELECT e.ordinal,s.assertion_id,e.subject,a.predicate,e.object FROM edge e JOIN selection s USING(monograph_id,edition_id,ordinal) JOIN assertion a ON a.id=s.assertion_id WHERE e.monograph_id=? AND e.edition_id=? AND e.ordinal>? ORDER BY e.ordinal LIMIT ?")?;
    let mut edges = q
        .query_map(
            params![book, edition, p.after.unwrap_or(-1), i64::from(n) + 1],
            |r| {
                Ok(Edge {
                    ordinal: r.get(0)?,
                    assertion_id: r.get(1)?,
                    subject: r.get(2)?,
                    predicate: r.get(3)?,
                    object: r.get(4)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = edges.len() > usize::from(n);
    edges.truncate(usize::from(n));
    let next_after = if more {
        edges.last().map(|e| e.ordinal)
    } else {
        None
    };
    let mut nodes = vec![];
    let mut seen = std::collections::HashSet::new();
    // Draft subjects are immutable editorial membership, not fabricated assertions.
    let mut topic_query = db.prepare("SELECT s.id,s.name,s.x,s.y,s.z,s.color,s.description FROM screen_edition_subject es JOIN screen_subject s ON s.id=es.subject_id WHERE es.monograph_id=? AND es.edition_id=? ORDER BY es.ordinal LIMIT 100")?;
    for item in topic_query.query_map(params![book, edition], node)? {
        let item = item?;
        seen.insert(item.id.clone());
        nodes.push(item);
    }
    for edge in &edges {
        for key in [&edge.subject, &edge.object] {
            if seen.insert(key.clone()) {
                let v = db
                    .query_row(
                        "SELECT id,name,x,y,z,color,description FROM screen_subject WHERE id=?",
                        [key],
                        node,
                    )
                    .optional()?;
                if let Some(v) = v {
                    nodes.push(v)
                } else {
                    let name = db
                        .query_row("SELECT label FROM entity WHERE id=?", [key], |r| r.get(0))
                        .optional()?
                        .unwrap_or_else(|| key.clone());
                    nodes.push(AtlasNode {
                        id: key.clone(),
                        name,
                        x: 0.,
                        y: 0.,
                        z: 0.,
                        color: String::new(),
                        description: String::new(),
                        draftable: false,
                    });
                }
            }
        }
    }
    Ok(EditionAtlas {
        nodes,
        edges,
        next_after,
    })
}
pub fn passage_comparisons(
    db: &Connection,
    r: PassageRef,
    p: ListRequest,
) -> Result<List<Comparison>> {
    passage(db, r.clone())?;
    page(&p)?;
    let mut q=db.prepare("SELECT note_id FROM screen_note_passage WHERE monograph_id=? AND edition_id=? AND chapter_ordinal=? AND note_id>? ORDER BY note_id LIMIT ?")?;
    let keys = q
        .query_map(
            params![
                r.monograph_id,
                r.edition_id,
                r.chapter,
                after(&p),
                limit(&p)
            ],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut xs = vec![];
    for k in keys {
        xs.push((k.clone(), comparison_row(db, &k)?));
    }
    Ok(finish(xs, &p))
}
pub fn related_works(db: &Connection, r: PassageRef, p: ListRequest) -> Result<List<LibraryItem>> {
    passage(db, r.clone())?;
    page(&p)?;
    let mut q=db.prepare("SELECT DISTINCT other.monograph_id FROM screen_note_passage own JOIN screen_note_passage other ON other.note_id=own.note_id WHERE own.monograph_id=? AND own.edition_id=? AND own.chapter_ordinal=? AND other.monograph_id<>own.monograph_id AND other.monograph_id>? ORDER BY other.monograph_id LIMIT ?")?;
    let keys = q
        .query_map(
            params![
                r.monograph_id,
                r.edition_id,
                r.chapter,
                after(&p),
                limit(&p)
            ],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut xs = vec![];
    for key in keys {
        let mut item=db.query_row("SELECT m.id,m.title,COALESCE(s.subtitle,''),COALESCE(s.curator,''),COALESCE(s.kind,''),COALESCE(s.color,''),COALESCE(s.ink,''),COALESCE(s.cover,0),m.head,m.visibility FROM monograph m LEFT JOIN screen_monograph s ON s.monograph_id=m.id WHERE m.id=?",[&key],|r|Ok(LibraryItem{id:r.get(0)?,title:r.get(1)?,subtitle:r.get(2)?,curator_id:r.get(3)?,kind:r.get(4)?,color:r.get(5)?,ink:r.get(6)?,cover:r.get(7)?,head:r.get(8)?,subjects:vec![],visibility:parse_vis(r.get(9)?)?}))?;
        item.subjects = subjects(db, &key)?;
        xs.push((key, item));
    }
    Ok(finish(xs, &p))
}
fn draft(db: &Connection, key: &str) -> Result<Draft> {
    let (title, summary) = db
        .query_row(
            "SELECT title,summary FROM owner_draft WHERE id=?",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| Error::Missing(key.into()))?;
    let mut q =
        db.prepare("SELECT subject_id FROM owner_draft_subject WHERE draft_id=? ORDER BY ordinal")?;
    let subjects = q
        .query_map([key], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Draft {
        id: key.into(),
        title,
        summary,
        subjects,
    })
}
pub fn read_draft(db: &Connection, key: String) -> Result<Draft> {
    id(&key)?;
    draft(db, &key)
}
pub fn drafts(db: &Connection, p: ListRequest) -> Result<List<Draft>> {
    page(&p)?;
    let mut q = db.prepare("SELECT id FROM owner_draft WHERE id>? ORDER BY id LIMIT ?")?;
    let keys = q
        .query_map(params![after(&p), limit(&p)], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut xs = vec![];
    for k in keys {
        xs.push((k.clone(), draft(db, &k)?));
    }
    Ok(finish(xs, &p))
}
fn save_draft_tx(db: &Connection, d: &Draft) -> Result<()> {
    id(&d.id)?;
    bounded(&d.title, 160, "title")?;
    if d.summary.len() > 3000 {
        return Err(Error::Invalid("summary too long".into()));
    }
    validate_references(&d.subjects, 100).map_err(Error::Invalid)?;
    for s in &d.subjects {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM screen_subject WHERE id=?)",
            [s],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Error::Invalid(format!("unknown subject {s}")));
        }
    }
    db.execute("INSERT INTO owner_draft VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET title=excluded.title,summary=excluded.summary",params![d.id,d.title,d.summary])?;
    db.execute("DELETE FROM owner_draft_subject WHERE draft_id=?", [&d.id])?;
    for (i, s) in d.subjects.iter().enumerate() {
        db.execute(
            "INSERT INTO owner_draft_subject VALUES(?,?,?)",
            params![d.id, s, i as i64],
        )?;
    }
    Ok(())
}
pub fn save_draft(db: &mut Connection, d: Draft) -> Result<Draft> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    save_draft_tx(&tx, &d)?;
    tx.commit()?;
    Ok(d)
}
pub fn delete_draft(db: &mut Connection, key: String) -> Result<()> {
    id(&key)?;
    db.execute("DELETE FROM owner_draft WHERE id=?", [key])?;
    Ok(())
}
pub fn notes(db: &Connection, r: PassageRef, p: ListRequest) -> Result<List<Note>> {
    passage(db, r.clone())?;
    page(&p)?;
    let mut q=db.prepare("SELECT id,text FROM owner_annotation WHERE monograph_id=? AND edition_id=? AND chapter_ordinal=? AND id>? ORDER BY id LIMIT ?")?;
    let xs = q
        .query_map(
            params![
                r.monograph_id,
                r.edition_id,
                r.chapter,
                after(&p),
                limit(&p)
            ],
            |row| {
                let key: String = row.get(0)?;
                Ok((
                    key.clone(),
                    Note {
                        id: key,
                        passage: r.clone(),
                        text: row.get(1)?,
                    },
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(finish(xs, &p))
}
fn ensure_chapter(db: &Connection, r: &PassageRef) -> Result<()> {
    let p = passage(db, r.clone())?;
    let body = serde_json::to_string(&p.chapter.body).map_err(|_| Error::Internal)?;
    db.execute(
        "INSERT OR IGNORE INTO screen_chapter VALUES(?,?,?,?,?)",
        params![
            r.monograph_id,
            r.edition_id,
            r.chapter,
            p.chapter.title,
            body
        ],
    )?;
    Ok(())
}
fn save_note_tx(db: &Connection, n: &Note) -> Result<()> {
    id(&n.id)?;
    bounded(&n.text, 2000, "note")?;
    ensure_chapter(db, &n.passage)?;
    db.execute("INSERT INTO owner_annotation VALUES(?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET monograph_id=excluded.monograph_id,edition_id=excluded.edition_id,chapter_ordinal=excluded.chapter_ordinal,text=excluded.text",params![n.id,n.passage.monograph_id,n.passage.edition_id,n.passage.chapter,n.text])?;
    Ok(())
}
pub fn save_note(db: &mut Connection, n: Note) -> Result<Note> {
    save_note_tx(db, &n)?;
    Ok(n)
}
pub fn delete_note(db: &mut Connection, key: String) -> Result<()> {
    id(&key)?;
    db.execute("DELETE FROM owner_annotation WHERE id=?", [key])?;
    Ok(())
}
fn theme_string(t: Theme) -> &'static str {
    match t {
        Theme::Editorial => "editorial",
        Theme::Nocturne => "nocturne",
        Theme::Academia => "academia",
        Theme::Precision => "precision",
    }
}
fn parse_theme(t: &str) -> Result<Theme> {
    match t {
        "editorial" => Ok(Theme::Editorial),
        "nocturne" => Ok(Theme::Nocturne),
        "academia" => Ok(Theme::Academia),
        "precision" => Ok(Theme::Precision),
        _ => Err(Error::Internal),
    }
}
pub fn preferences(db: &Connection) -> Result<Preferences> {
    let row = db
        .query_row(
            "SELECT theme,book_id,edition_id,chapter FROM owner_preferences WHERE id=1",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    match row {
        None => Ok(Preferences {
            theme: Theme::Editorial,
            current_passage: None,
        }),
        Some((t, b, e, c)) => Ok(Preferences {
            theme: parse_theme(&t)?,
            current_passage: match (b, e, c) {
                (Some(monograph_id), Some(edition_id), Some(chapter)) => Some(PassageRef {
                    monograph_id,
                    edition_id,
                    chapter,
                }),
                (None, None, None) => None,
                _ => return Err(Error::Internal),
            },
        }),
    }
}
fn save_preferences_tx(db: &Connection, p: &Preferences) -> Result<()> {
    if let Some(r) = &p.current_passage {
        ensure_chapter(db, r)?;
    }
    let (b, e, c) = match &p.current_passage {
        Some(r) => (Some(&r.monograph_id), Some(&r.edition_id), Some(r.chapter)),
        None => (None, None, None),
    };
    db.execute("INSERT INTO owner_preferences VALUES(1,?,?,?,?) ON CONFLICT(id) DO UPDATE SET book_id=excluded.book_id,edition_id=excluded.edition_id,chapter=excluded.chapter,theme=excluded.theme",params![b,e,c,theme_string(p.theme)])?;
    Ok(())
}
pub fn save_preferences(db: &mut Connection, p: Preferences) -> Result<Preferences> {
    save_preferences_tx(db, &p)?;
    Ok(p)
}
pub fn bookmarks(db: &Connection, p: ListRequest) -> Result<List<String>> {
    page(&p)?;
    let mut q=db.prepare("SELECT monograph_id FROM owner_bookmark WHERE monograph_id>? ORDER BY monograph_id LIMIT ?")?;
    let xs = q
        .query_map(params![after(&p), limit(&p)], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(finish(xs.into_iter().map(|x| (x.clone(), x)).collect(), &p))
}
pub fn set_bookmark(db: &mut Connection, key: String, saved: bool) -> Result<()> {
    id(&key)?;
    if saved {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM monograph WHERE id=?)",
            [&key],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Error::Missing(key));
        }
        db.execute("INSERT OR IGNORE INTO owner_bookmark VALUES(?)", [key])?;
    } else {
        db.execute("DELETE FROM owner_bookmark WHERE monograph_id=?", [key])?;
    }
    Ok(())
}
pub fn imports(db: &Connection, p: ListRequest) -> Result<List<Import>> {
    page(&p)?;
    let mut q = db.prepare(
        "SELECT id,title,source_uri,content FROM owner_import WHERE id>? ORDER BY id LIMIT ?",
    )?;
    let v = q
        .query_map(params![after(&p), limit(&p)], |r| {
            Ok(Import {
                id: r.get(0)?,
                title: r.get(1)?,
                source_uri: r.get(2)?,
                content: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(finish(
        v.into_iter().map(|n| (n.id.clone(), n)).collect(),
        &p,
    ))
}
pub fn save_import(db: &mut Connection, x: Import) -> Result<Import> {
    id(&x.id)?;
    bounded(&x.title, 256, "title")?;
    bounded(&x.content, 262144, "content")?;
    if x.source_uri.as_ref().is_some_and(|s| s.len() > 2048) {
        return Err(Error::Invalid("source URI too long".into()));
    }
    db.execute("INSERT INTO owner_import VALUES(?,?,?,?) ON CONFLICT(id) DO UPDATE SET title=excluded.title,source_uri=excluded.source_uri,content=excluded.content",params![x.id,x.title,x.source_uri,x.content])?;
    Ok(x)
}
pub fn publish_draft(db: &mut Connection, input: DraftPublication) -> Result<Published> {
    id(&input.draft_id)?;
    if input.chapters.is_empty() || input.chapters.len() > 100 {
        return Err(Error::Invalid("chapters must contain 1–100 entries".into()));
    }
    for c in &input.chapters {
        bounded(&c.title, 256, "chapter title")?;
        if c.body.is_empty() || c.body.len() > 100 || c.body.iter().any(|s| s.len() > 262144) {
            return Err(Error::Invalid("invalid chapter body".into()));
        }
    }
    let chapters = serde_json::to_string(&input.chapters).map_err(|_| Error::Internal)?;
    if chapters.len() > 262144 {
        return Err(Error::Invalid("chapters exceed 256 KiB".into()));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing: Option<(String, String)> = tx
        .query_row(
            "SELECT draft_id,chapters FROM draft_publication WHERE monograph_id=? AND edition_id=?",
            params![input.book, input.publish.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((draft_id, stored)) = &existing
        && (draft_id != &input.draft_id || stored != &chapters)
    {
        return Err(Error::Conflict("publication content differs".into()));
    }
    let snapshot = if existing.is_none() {
        let d = draft(&tx, &input.draft_id)?;
        if input
            .expected_draft
            .as_ref()
            .is_some_and(|expected| expected != &d)
        {
            return Err(Error::Conflict("Save draft before publishing".into()));
        }
        let book_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM monograph WHERE id=?)",
            [&input.book],
            |r| r.get(0),
        )?;
        if !book_exists && input.publish.expected_head.is_none() {
            id(&input.book)?;
            tx.execute(
                "INSERT INTO monograph(id,title,head) VALUES(?,?,NULL)",
                params![input.book, d.title],
            )?;
            for (ordinal, subject) in d.subjects.iter().enumerate() {
                tx.execute(
                    "INSERT INTO screen_monograph_subject VALUES(?,?,?)",
                    params![input.book, subject, ordinal as i64],
                )?;
            }
        }
        Some(serde_json::to_string(&d).map_err(|_| Error::Internal)?)
    } else {
        None
    };
    let (created, edition) = crate::legacy::publish_in_tx(&tx, &input.book, input.publish)?;
    if created {
        let saved: Draft = serde_json::from_str(snapshot.as_ref().ok_or(Error::Internal)?)
            .map_err(|_| Error::Internal)?;
        for (ordinal, subject) in saved.subjects.iter().enumerate() {
            tx.execute(
                "INSERT INTO screen_edition_subject VALUES(?,?,?,?)",
                params![input.book, edition.id, ordinal as i64, subject],
            )?;
        }
        for (ordinal, c) in input.chapters.iter().enumerate() {
            let body = serde_json::to_string(&c.body).map_err(|_| Error::Internal)?;
            tx.execute(
                "INSERT INTO screen_chapter VALUES(?,?,?,?,?)",
                params![input.book, edition.id, ordinal as i64, c.title, body],
            )?;
        }
        tx.execute(
            "INSERT INTO draft_publication VALUES(?,?,?,?,?)",
            params![input.book, edition.id, input.draft_id, snapshot, chapters],
        )?;
    } else if existing.is_none() {
        return Err(Error::Conflict(
            "edition was not created by draft publication".into(),
        ));
    }
    tx.commit()?;
    Ok(Published { created, edition })
}
fn issue(kind: &str, id: &str, reason: impl Into<String>) -> ImportIssue {
    ImportIssue {
        kind: kind.into(),
        id: id.into(),
        reason: reason.into(),
    }
}
pub fn import_legacy(db: &mut Connection, input: LegacyImport) -> Result<ImportReport> {
    id(&input.id)?;
    if input.source.len() > 1_048_576 {
        return Err(Error::Invalid("legacy source exceeds 1 MiB".into()));
    }
    if input.state.drafts.len() > 1000
        || input.state.annotations.len() > 1000
        || input.state.bookmarks.len() > 1000
    {
        return Err(Error::Invalid("too many legacy records".into()));
    }
    let parsed: LegacyState = serde_json::from_str(&input.source)
        .map_err(|_| Error::Invalid("invalid legacy source".into()))?;
    if parsed != input.state {
        return Err(Error::Invalid("legacy source and state differ".into()));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old: Option<(String, String)> = tx
        .query_row(
            "SELECT source,report FROM legacy_import_receipt WHERE id=?",
            [&input.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((source, report)) = old {
        if source != input.source {
            return Err(Error::Conflict("import ID already used".into()));
        }
        let mut result: ImportReport =
            serde_json::from_str(&report).map_err(|_| Error::Internal)?;
        result.replayed = true;
        tx.commit()?;
        return Ok(result);
    }
    let mut report = ImportReport {
        id: input.id.clone(),
        replayed: false,
        imported: 0,
        skipped: 0,
        collisions: vec![],
        unresolved: vec![],
    };
    for d in &input.state.drafts {
        let exists = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM owner_draft WHERE id=?)",
            [&d.id],
            |r| r.get::<_, bool>(0),
        )?;
        if exists {
            if draft(&tx, &d.id)? != *d {
                report
                    .collisions
                    .push(issue("draft", &d.id, "ID already exists"));
            } else {
                report.skipped += 1;
            }
            continue;
        }
        match save_draft_tx(&tx, d) {
            Ok(()) => report.imported += 1,
            Err(Error::Invalid(s) | Error::Missing(s)) => {
                report.unresolved.push(issue("draft", &d.id, s))
            }
            Err(e) => return Err(e),
        }
    }
    for a in &input.state.annotations {
        let edition = a.edition.unwrap_or(3).to_string();
        let n = Note {
            id: a.id.clone(),
            passage: PassageRef {
                monograph_id: a.book.clone(),
                edition_id: edition,
                chapter: a.chapter,
            },
            text: a.text.clone(),
        };
        let old:Option<(String,String,u32,String)>=tx.query_row("SELECT monograph_id,edition_id,chapter_ordinal,text FROM owner_annotation WHERE id=?",[&a.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
        if let Some((b, e, c, t)) = old {
            if b != n.passage.monograph_id
                || e != n.passage.edition_id
                || c != n.passage.chapter
                || t != n.text
            {
                report
                    .collisions
                    .push(issue("note", &a.id, "ID already exists"));
            } else {
                report.skipped += 1;
            }
            continue;
        }
        match save_note_tx(&tx, &n) {
            Ok(()) => report.imported += 1,
            Err(Error::Invalid(s) | Error::Missing(s)) => {
                report.unresolved.push(issue("note", &a.id, s))
            }
            Err(e) => return Err(e),
        }
    }
    for b in &input.state.bookmarks {
        if let Err(e) = id(b) {
            report.unresolved.push(issue("bookmark", b, e.to_string()));
            continue;
        }
        let exists = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM monograph WHERE id=?)",
            [b],
            |r| r.get::<_, bool>(0),
        )?;
        if !exists {
            report
                .unresolved
                .push(issue("bookmark", b, "unknown monograph"));
            continue;
        }
        if tx.execute("INSERT OR IGNORE INTO owner_bookmark VALUES(?)", [b])? == 1 {
            report.imported += 1;
        } else {
            report.skipped += 1;
        }
    }
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM owner_preferences)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        let r = PassageRef {
            monograph_id: input.state.book_id.clone(),
            edition_id: "3".into(),
            chapter: input.state.chapter,
        };
        let p = Preferences {
            theme: input.state.theme,
            current_passage: Some(r),
        };
        match save_preferences_tx(&tx, &p) {
            Ok(()) => report.imported += 1,
            Err(Error::Invalid(s) | Error::Missing(s)) => {
                report
                    .unresolved
                    .push(issue("preference", &input.state.book_id, s));
                save_preferences_tx(
                    &tx,
                    &Preferences {
                        theme: input.state.theme,
                        current_passage: None,
                    },
                )?;
            }
            Err(e) => return Err(e),
        }
    } else {
        report.skipped += 1;
    }
    let encoded = serde_json::to_string(&report).map_err(|_| Error::Internal)?;
    tx.execute(
        "INSERT INTO legacy_import_receipt VALUES(?,?,?)",
        params![input.id, input.source, encoded],
    )?;
    tx.commit()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_import_counts_each_outcome_and_replays() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        db.execute_batch(include_str!("../migrations/001.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/002.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/003.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/004.sql"))
            .unwrap();
        db.execute(
            "INSERT INTO monograph(id,title,head) VALUES('book','Book',NULL)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO edition(monograph_id,id,parent,narrative) VALUES('book','3',NULL,'old')",
            [],
        )
        .unwrap();
        let d = Draft {
            id: "same".into(),
            title: "Same".into(),
            summary: String::new(),
            subjects: vec![],
        };
        let other = Draft {
            id: "collision".into(),
            title: "Existing".into(),
            summary: String::new(),
            subjects: vec![],
        };
        save_draft(&mut db, d.clone()).unwrap();
        save_draft(&mut db, other).unwrap();
        let reference = PassageRef {
            monograph_id: "book".into(),
            edition_id: "3".into(),
            chapter: 0,
        };
        save_note(
            &mut db,
            Note {
                id: "same-note".into(),
                passage: reference.clone(),
                text: "Text".into(),
            },
        )
        .unwrap();
        set_bookmark(&mut db, "book".into(), true).unwrap();
        save_preferences(
            &mut db,
            Preferences {
                theme: Theme::Editorial,
                current_passage: Some(reference),
            },
        )
        .unwrap();
        let state = LegacyState {
            book_id: "book".into(),
            chapter: 0,
            theme: Theme::Nocturne,
            drafts: vec![
                d,
                Draft {
                    id: "collision".into(),
                    title: "Different".into(),
                    summary: String::new(),
                    subjects: vec![],
                },
                Draft {
                    id: "new".into(),
                    title: "New".into(),
                    summary: String::new(),
                    subjects: vec![],
                },
            ],
            annotations: vec![
                LegacyAnnotation {
                    id: "same-note".into(),
                    book: "book".into(),
                    chapter: 0,
                    edition: None,
                    text: "Text".into(),
                },
                LegacyAnnotation {
                    id: "numeric".into(),
                    book: "book".into(),
                    chapter: 0,
                    edition: Some(3),
                    text: "Numeric".into(),
                },
                LegacyAnnotation {
                    id: "unresolved".into(),
                    book: "missing".into(),
                    chapter: 0,
                    edition: None,
                    text: "Text".into(),
                },
            ],
            bookmarks: vec!["book".into()],
        };
        let input = LegacyImport {
            id: "transfer".into(),
            source: serde_json::to_string(&state).unwrap(),
            state,
        };
        let mut mismatched = input.clone();
        mismatched.state.book_id = "different".into();
        assert!(matches!(
            import_legacy(&mut db, mismatched),
            Err(Error::Invalid(_))
        ));
        assert!(
            !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM legacy_import_receipt)",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
        let mut malformed = input.clone();
        malformed.source = "{".into();
        assert!(matches!(
            import_legacy(&mut db, malformed),
            Err(Error::Invalid(_))
        ));
        let result = import_legacy(&mut db, input.clone()).unwrap();
        let mut mismatch_replay = input.clone();
        mismatch_replay.state.chapter = 99;
        assert!(matches!(
            import_legacy(&mut db, mismatch_replay),
            Err(Error::Invalid(_))
        ));
        let stored: String = db
            .query_row(
                "SELECT source FROM legacy_import_receipt WHERE id='transfer'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, input.source);
        let edition: String = db
            .query_row(
                "SELECT edition_id FROM owner_annotation WHERE id='numeric'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(edition, "3");
        assert_eq!(
            (
                result.imported,
                result.skipped,
                result.collisions.len(),
                result.unresolved.len()
            ),
            (2, 4, 1, 1)
        );
        let replay = import_legacy(&mut db, input).unwrap();
        assert!(replay.replayed);
        assert_eq!(
            (
                replay.imported,
                replay.skipped,
                replay.collisions,
                replay.unresolved
            ),
            (
                result.imported,
                result.skipped,
                result.collisions,
                result.unresolved
            )
        );
        assert_eq!(preferences(&db).unwrap().theme, Theme::Editorial);
    }
    #[test]
    fn new_draft_publication_is_atomic_and_replayable() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        db.execute_batch(include_str!("../migrations/001.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/002.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/003.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/004.sql"))
            .unwrap();
        save_draft(
            &mut db,
            Draft {
                id: "draft".into(),
                title: "Title".into(),
                summary: String::new(),
                subjects: vec![],
            },
        )
        .unwrap();
        let input = DraftPublication {
            book: "draft".into(),
            draft_id: "draft".into(),
            expected_draft: None,
            publish: Publish {
                id: "first".into(),
                expected_head: None,
                narrative: "Text".into(),
                assertions: vec!["missing".into()],
                visibility: Visibility::Private,
            },
            chapters: vec![Chapter {
                title: "Start".into(),
                body: vec!["Text".into()],
            }],
        };
        assert!(publish_draft(&mut db, input.clone()).is_err());
        assert!(
            !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM monograph WHERE id='draft')",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
        let mut valid = input;
        valid.publish.assertions.clear();
        valid.expected_draft = Some(Draft {
            id: "draft".into(),
            title: "Outdated".into(),
            summary: String::new(),
            subjects: vec![],
        });
        assert!(matches!(
            publish_draft(&mut db, valid.clone()),
            Err(Error::Conflict(_))
        ));
        valid.expected_draft.as_mut().unwrap().title = "Title".into();
        assert!(publish_draft(&mut db, valid.clone()).unwrap().created);
        delete_draft(&mut db, "draft".into()).unwrap();
        assert!(!publish_draft(&mut db, valid.clone()).unwrap().created);
        valid.chapters[0].body[0] = "Changed".into();
        assert!(matches!(
            publish_draft(&mut db, valid),
            Err(Error::Conflict(_))
        ));
    }
    #[test]
    fn library_searches_curator_kind_and_literal_subject_text() {
        let db = Connection::open_in_memory().unwrap();
        register_functions(&db).unwrap();
        db.execute_batch(include_str!("../migrations/001.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/002.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/003.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/004.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO monograph(id,title,head) VALUES('book','Title',NULL); INSERT INTO screen_curator VALUES('c','A Curator',''); INSERT INTO screen_monograph VALUES('book','','c','Research','','',0); INSERT INTO screen_subject VALUES('topic','100%_Useful Éclair',1,2,3,'',''); INSERT INTO screen_monograph_subject VALUES('book','topic',0);").unwrap();
        for query in ["CURATOR", "RESEARCH", "100%_u", "éCLair"] {
            let items = library(
                &db,
                LibraryFilter {
                    query: Some(query.into()),
                    ..Default::default()
                },
                ListRequest {
                    after: None,
                    limit: 10,
                },
            )
            .unwrap();
            assert_eq!(items.items.len(), 1, "{query}");
        }
        let items = library(
            &db,
            LibraryFilter {
                query: Some("100x".into()),
                ..Default::default()
            },
            ListRequest {
                after: None,
                limit: 10,
            },
        )
        .unwrap();
        assert!(items.items.is_empty());
    }
    #[test]
    fn draft_subjects_remain_pinned_to_each_edition() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        db.execute_batch(include_str!("../migrations/001.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/002.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/003.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/004.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO screen_subject VALUES('a','A',1,2,3,'',''); INSERT INTO screen_subject VALUES('b','B',1,2,3,'','');").unwrap();
        let mut d = Draft {
            id: "draft".into(),
            title: "Title".into(),
            summary: String::new(),
            subjects: vec!["a".into()],
        };
        save_draft(&mut db, d.clone()).unwrap();
        let mut input = DraftPublication {
            book: "draft".into(),
            draft_id: "draft".into(),
            expected_draft: None,
            publish: Publish {
                id: "one".into(),
                expected_head: None,
                narrative: "Text".into(),
                assertions: vec![],
                visibility: Visibility::Private,
            },
            chapters: vec![Chapter {
                title: "Start".into(),
                body: vec!["Text".into()],
            }],
        };
        publish_draft(&mut db, input.clone()).unwrap();
        d.subjects = vec!["b".into()];
        save_draft(&mut db, d).unwrap();
        input.publish.id = "two".into();
        input.publish.expected_head = Some("one".into());
        publish_draft(&mut db, input).unwrap();
        let p = Page {
            direction: Direction::Out,
            after: None,
            limit: Some(10),
        };
        let first = atlas_view(&db, "draft".into(), "one".into(), p.clone()).unwrap();
        let second = atlas_view(&db, "draft".into(), "two".into(), p).unwrap();
        assert_eq!(
            first
                .nodes
                .iter()
                .map(|n| n.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a"]
        );
        assert_eq!(
            second
                .nodes
                .iter()
                .map(|n| n.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
        assert!(first.edges.is_empty() && second.edges.is_empty());
    }
    #[test]
    fn global_atlas_keysets_links_and_includes_isolated_topics() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        db.execute_batch(include_str!("../migrations/001.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/002.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/003.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/004.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO screen_subject VALUES('a','A',1,2,3,'',''),('b','B',1,2,3,'',''),('c','C',1,2,3,'',''),('d','D',1,2,3,'',''); INSERT INTO screen_subject_link VALUES('a','b'),('a','c'),('b','c');").unwrap();
        let mut cursor = None;
        let mut links = vec![];
        loop {
            let page = atlas_links(
                &db,
                AtlasLinkRequest {
                    after: cursor,
                    limit: 1,
                },
            )
            .unwrap();
            assert!(page.nodes.len() <= 2);
            links.extend(page.items.into_iter().map(|x| (x.from, x.to)));
            cursor = page.next_after;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(
            links,
            vec![
                ("a".into(), "b".into()),
                ("a".into(), "c".into()),
                ("b".into(), "c".into())
            ]
        );
        let topics = atlas_topics(
            &db,
            ListRequest {
                after: Some("c".into()),
                limit: 2,
            },
        )
        .unwrap();
        assert_eq!(topics.items[0].id, "d");
    }
    #[test]
    fn global_atlas_projects_only_published_edges_and_backfills_v1() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        db.execute_batch(include_str!("../migrations/001.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO entity VALUES('a','A'),('b','B'),('c','C'),('d','D'); INSERT INTO assertion VALUES('old','a','rel','b',NULL,'author'),('new','b','rel','c',NULL,'author'),('unselected','c','rel','d',NULL,'author'); INSERT INTO monograph VALUES('book','Book',NULL); INSERT INTO edition VALUES('book','one',NULL,'one'); INSERT INTO selection VALUES('book','one',0,'old');").unwrap();
        db.execute_batch(include_str!("../migrations/002.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/003.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/004.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO screen_subject VALUES('a','Curated A',1,2,3,'',''); INSERT INTO screen_subject VALUES('b','Curated B',1,2,3,'',''); INSERT INTO screen_subject_link VALUES('a','b'); INSERT INTO edition(monograph_id,id,parent,narrative) VALUES('book','two','one','two'); INSERT INTO selection VALUES('book','two',0,'new');").unwrap();
        let mut cursor = None;
        let mut pairs = vec![];
        let mut all_nodes = vec![];
        loop {
            let p = atlas_links(
                &db,
                AtlasLinkRequest {
                    after: cursor,
                    limit: 1,
                },
            )
            .unwrap();
            pairs.extend(p.items.into_iter().map(|x| (x.from, x.to)));
            all_nodes.extend(p.nodes);
            cursor = p.next_after;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(
            pairs,
            vec![("a".into(), "b".into()), ("b".into(), "c".into())]
        );
        assert!(all_nodes.iter().any(|n| n.id == "a" && n.draftable));
        assert!(all_nodes.iter().any(|n| n.id == "c" && !n.draftable));
        let p = Page {
            direction: Direction::Out,
            after: None,
            limit: Some(10),
        };
        let old = atlas_view(&db, "book".into(), "one".into(), p.clone()).unwrap();
        let new = atlas_view(&db, "book".into(), "two".into(), p).unwrap();
        assert_eq!(old.edges[0].assertion_id, "old");
        assert_eq!(new.edges[0].assertion_id, "new");
        let neighbors = atlas_neighbors(
            &db,
            "b".into(),
            ListRequest {
                after: None,
                limit: 10,
            },
        )
        .unwrap();
        assert_eq!(
            neighbors
                .items
                .iter()
                .map(|n| n.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "c"]
        );
    }
}
