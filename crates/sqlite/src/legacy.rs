use crate::{Error, Result};
use realms_core::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

pub enum Resource {
    Entity,
    Evidence,
    Assertion,
    Monograph,
}
impl Resource {
    fn lookup(&self) -> &'static str {
        match self {
            Self::Entity => "SELECT 1 FROM entity WHERE id=?1",
            Self::Evidence => "SELECT 1 FROM evidence WHERE id=?1",
            Self::Assertion => "SELECT 1 FROM assertion WHERE id=?1",
            Self::Monograph => "SELECT 1 FROM monograph WHERE id=?1",
        }
    }
    fn exists(&self, db: &Connection, key: &str) -> Result<bool> {
        Ok(db
            .query_row(self.lookup(), [key], |_| Ok(()))
            .optional()?
            .is_some())
    }
    fn fresh(&self, db: &Connection, key: &str) -> Result<()> {
        id(key)?;
        if self.exists(db, key)? {
            return Err(Error::Conflict(format!("ID already exists: {key}")));
        }
        Ok(())
    }
    fn required(&self, db: &Connection, key: &str) -> Result<()> {
        if !self.exists(db, key)? {
            return Err(Error::Invalid(format!("missing required reference {key}")));
        }
        Ok(())
    }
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
fn parse_kind(raw: Option<String>) -> rusqlite::Result<Option<EpistemicKind>> {
    raw.map(|s| {
        EpistemicKind::parse(&s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            )
        })
    })
    .transpose()
}

pub fn entity(db: &mut Connection, input: Entity) -> Result<Entity> {
    label(&input.label, "label", 512)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    Resource::Entity.fresh(&tx, &input.id)?;
    tx.execute(
        "INSERT INTO entity(id,label,visibility) VALUES (?,?,?)",
        params![input.id, input.label, input.visibility.as_str()],
    )?;
    tx.commit()?;
    Ok(input)
}
pub fn evidence(db: &mut Connection, input: EvidenceInput) -> Result<Evidence> {
    id(&input.source_id)?;
    if let Some(uri) = &input.source_uri {
        label(uri, "source_uri", 4096)?;
    }
    if input.content.len() > 1_048_576 {
        return Err(Error::Invalid("content exceeds 1 MiB".into()));
    }
    use std::fmt::Write;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(input.content.as_bytes()) {
        write!(digest, "{byte:02x}").expect("formatting into a String is infallible");
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    Resource::Evidence.fresh(&tx, &input.id)?;
    tx.execute(
        "INSERT INTO evidence(id,source_id,source_uri,content,sha256,visibility) VALUES (?,?,?,?,?,?)",
        params![
            input.id,
            input.source_id,
            input.source_uri,
            input.content,
            digest,
            input.visibility.as_str()
        ],
    )?;
    let result = read_evidence(&tx, &input.id)?;
    tx.commit()?;
    Ok(result)
}
pub fn assertion(db: &mut Connection, input: Assertion) -> Result<Assertion> {
    id(&input.subject)?;
    label(&input.predicate, "predicate", 256)?;
    label(&input.author, "author", 512)?;
    refs(&input.evidence, 256)?;
    let (object, literal) = match &input.value {
        Value::Entity(s) => {
            id(s)?;
            (Some(s), None)
        }
        Value::Text(s) => {
            label(s, "text", 65536)?;
            (None, Some(s))
        }
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    Resource::Assertion.fresh(&tx, &input.id)?;
    Resource::Entity.required(&tx, &input.subject)?;
    if let Some(obj) = object {
        Resource::Entity.required(&tx, obj)?;
    }
    for reference in &input.evidence {
        Resource::Evidence.required(&tx, reference)?;
    }
    tx.execute(
        "INSERT INTO assertion(id,subject,predicate,object,literal,author,visibility,epistemic_kind) VALUES (?,?,?,?,?,?,?,?)",
        params![
            input.id,
            input.subject,
            input.predicate,
            object,
            literal,
            input.author,
            input.visibility.as_str(),
            input.epistemic_kind.map(EpistemicKind::as_str)
        ],
    )?;
    let mut insert = tx.prepare("INSERT INTO citation VALUES (?,?,?)")?;
    for (i, e) in input.evidence.iter().enumerate() {
        insert.execute(params![input.id, i as i64, e])?;
    }
    drop(insert);
    tx.commit()?;
    Ok(input)
}
pub fn monograph(db: &mut Connection, input: MonographInput) -> Result<Monograph> {
    label(&input.title, "title", 512)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    Resource::Monograph.fresh(&tx, &input.id)?;
    tx.execute(
        "INSERT INTO monograph(id,title,head,visibility) VALUES (?,?,NULL,?)",
        params![input.id, input.title, input.visibility.as_str()],
    )?;
    tx.commit()?;
    Ok(Monograph {
        id: input.id,
        title: input.title,
        head: None,
        visibility: input.visibility,
    })
}
pub fn read_entity(db: &Connection, key: &str) -> Result<Entity> {
    id(key)?;
    db.query_row(
        "SELECT label,visibility FROM entity WHERE id=?",
        [key],
        |r| {
            Ok(Entity {
                id: key.into(),
                label: r.get(0)?,
                visibility: parse_vis(r.get(1)?)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| Error::Missing(key.into()))
}
pub fn read_evidence(db: &Connection, key: &str) -> Result<Evidence> {
    id(key)?;
    db.query_row(
        "SELECT source_id,source_uri,content,sha256,visibility FROM evidence WHERE id=?",
        [key],
        |r| {
            Ok(Evidence {
                id: key.into(),
                source_id: r.get(0)?,
                source_uri: r.get(1)?,
                content: r.get(2)?,
                sha256: r.get(3)?,
                visibility: parse_vis(r.get(4)?)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| Error::Missing(key.into()))
}
pub fn read_monograph(db: &Connection, key: &str) -> Result<Monograph> {
    id(key)?;
    db.query_row(
        "SELECT title,head,visibility FROM monograph WHERE id=?",
        [key],
        |r| {
            Ok(Monograph {
                id: key.into(),
                title: r.get(0)?,
                head: r.get(1)?,
                visibility: parse_vis(r.get(2)?)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| Error::Missing(key.into()))
}
pub fn read_assertion(db: &Connection, key: &str) -> Result<Assertion> {
    id(key)?;
    let mut claim = db
        .query_row(
            "SELECT subject,predicate,object,literal,author,visibility,epistemic_kind FROM assertion WHERE id=?",
            [key],
            |r| {
                Ok(Assertion {
                    id: key.into(),
                    subject: r.get(0)?,
                    predicate: r.get(1)?,
                    value: match r.get::<_, Option<String>>(2)? {
                        Some(v) => Value::Entity(v),
                        None => Value::Text(r.get(3)?),
                    },
                    author: r.get(4)?,
                    evidence: Vec::new(),
                    visibility: parse_vis(r.get(5)?)?,
                    epistemic_kind: parse_kind(r.get(6)?)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| Error::Missing(key.into()))?;
    let mut stmt =
        db.prepare("SELECT evidence_id FROM citation WHERE assertion_id=? ORDER BY ordinal")?;
    claim.evidence = stmt
        .query_map([key], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(claim)
}

fn edition_row(
    db: &Connection,
    book: &str,
    key: &str,
) -> Result<Option<(Option<String>, String, Visibility)>> {
    Ok(db
        .query_row(
            "SELECT parent,narrative,visibility FROM edition WHERE monograph_id=? AND id=?",
            [book, key],
            |r| Ok((r.get(0)?, r.get(1)?, parse_vis(r.get(2)?)?)),
        )
        .optional()?)
}
fn selection(db: &Connection, book: &str, key: &str) -> Result<Vec<String>> {
    let mut stmt = db.prepare(
        "SELECT assertion_id FROM selection WHERE monograph_id=? AND edition_id=? ORDER BY ordinal",
    )?;
    Ok(stmt
        .query_map([book, key], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn edition(db: &Connection, book: &str, key: &str) -> Result<Edition> {
    id(book)?;
    id(key)?;
    let (parent, narrative, visibility) =
        edition_row(db, book, key)?.ok_or_else(|| Error::Missing(key.into()))?;
    Ok(Edition {
        id: key.into(),
        monograph_id: book.into(),
        parent,
        narrative,
        assertions: selection(db, book, key)?,
        visibility,
    })
}
pub fn publish(db: &mut Connection, book: &str, input: Publish) -> Result<(bool, Edition)> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = publish_in_tx(&tx, book, input)?;
    tx.commit()?;
    Ok(result)
}

pub(crate) fn publish_in_tx(
    tx: &Connection,
    book: &str,
    input: Publish,
) -> Result<(bool, Edition)> {
    id(book)?;
    id(&input.id)?;
    if let Some(parent) = &input.expected_head {
        id(parent)?;
    }
    if input.narrative.len() > 262144 {
        return Err(Error::Invalid("narrative exceeds 256 KiB".into()));
    }
    refs(&input.assertions, 4096)?;
    if let Some((parent, narrative, visibility)) = edition_row(tx, book, &input.id)? {
        let existing = Edition {
            id: input.id.clone(),
            monograph_id: book.into(),
            parent,
            narrative,
            assertions: selection(tx, book, &input.id)?,
            visibility,
        };
        return match decide_publish(Some(&existing), None, &input) {
            PublishDecision::Replay => Ok((false, existing)),
            _ => Err(Error::Conflict(format!(
                "edition ID already used: {}",
                input.id
            ))),
        };
    }
    let head: Option<String> = tx
        .query_row("SELECT head FROM monograph WHERE id=?", [book], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or_else(|| Error::Missing(book.into()))?;
    if decide_publish(None, head.as_deref(), &input) != PublishDecision::Create {
        return Err(Error::Conflict(
            "expected_head differs from current head".into(),
        ));
    }
    tx.execute(
        "INSERT INTO edition(monograph_id,id,parent,narrative,visibility) VALUES (?,?,?,?,?)",
        params![
            book,
            input.id,
            head,
            input.narrative,
            input.visibility.as_str()
        ],
    )?;
    let mut insert = tx.prepare("INSERT INTO selection VALUES (?,?,?,?)")?;
    for (i, a) in input.assertions.iter().enumerate() {
        Resource::Assertion.required(tx, a)?;
        insert.execute(params![book, input.id, i as i64, a])?;
    }
    drop(insert);
    tx.execute(
        "UPDATE monograph SET head=? WHERE id=?",
        params![input.id, book],
    )?;
    let result = edition(tx, book, &input.id)?;
    Ok((true, result))
}
pub fn atlas(db: &Connection, book: &str, key: &str, entity: &str, page: Page) -> Result<EdgePage> {
    id(book)?;
    id(key)?;
    id(entity)?;
    let limit = validate_page(&page).map_err(Error::Invalid)?;
    if db
        .query_row(
            "SELECT 1 FROM edition WHERE monograph_id=? AND id=?",
            [book, key],
            |_| Ok(()),
        )
        .optional()?
        .is_none()
    {
        return Err(Error::Missing(key.into()));
    }
    if !Resource::Entity.exists(db, entity)? {
        return Err(Error::Missing(entity.into()));
    }
    let column = match page.direction {
        Direction::Out => "subject",
        Direction::In => "object",
    };
    let sql=format!("SELECT e.ordinal,s.assertion_id,e.subject,a.predicate,e.object FROM edge e
        JOIN selection s USING (monograph_id,edition_id,ordinal) JOIN assertion a ON a.id=s.assertion_id
        WHERE e.monograph_id=? AND e.edition_id=? AND e.{column}=? AND e.ordinal>? ORDER BY e.ordinal LIMIT ?");
    let mut stmt = db.prepare(&sql)?;
    let mut edges = stmt
        .query_map(
            params![book, key, entity, page.after.unwrap_or(-1), limit + 1],
            |row| {
                Ok(Edge {
                    ordinal: row.get(0)?,
                    assertion_id: row.get(1)?,
                    subject: row.get(2)?,
                    predicate: row.get(3)?,
                    object: row.get(4)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if edges.len() > usize::from(limit) {
        edges.pop();
        edges.last().map(|edge| edge.ordinal)
    } else {
        None
    };
    Ok(EdgePage {
        edges,
        next_after: next,
    })
}

fn id(value: &str) -> Result<()> {
    validate_id(value).map_err(Error::Invalid)
}
fn refs(values: &[String], max: usize) -> Result<()> {
    validate_references(values, max).map_err(Error::Invalid)
}
fn label(value: &str, field: &str, limit: usize) -> Result<()> {
    if value.trim().is_empty() || value.len() > limit {
        return Err(Error::Invalid(format!(
            "invalid {field} (maximum {limit} bytes)"
        )));
    }
    Ok(())
}

/// Returns one bounded, edition-ordered page of citations, with a stable composite cursor.
pub fn edition_evidence(
    db: &Connection,
    book: String,
    edition_id: String,
    page: EvidenceRequest,
) -> Result<EvidencePage> {
    id(&book)?;
    id(&edition_id)?;
    const MAX_BYTES: usize = 1_048_576;
    validate_evidence_request(&page).map_err(Error::Invalid)?;
    if db
        .query_row(
            "SELECT 1 FROM edition WHERE monograph_id=? AND id=?",
            [&book, &edition_id],
            |_| Ok(()),
        )
        .optional()?
        .is_none()
    {
        return Err(Error::Missing(edition_id));
    }
    let (selection_after, citation_after) = page.after.map_or((0, -1), |v| (v / 256, v % 256));
    let mut stmt = db.prepare("SELECT s.ordinal,c.ordinal,s.assertion_id,e.id,e.source_id,e.source_uri,e.content,e.sha256,e.visibility \
        FROM selection s JOIN citation c ON c.assertion_id=s.assertion_id JOIN evidence e ON e.id=c.evidence_id \
        WHERE s.monograph_id=?1 AND s.edition_id=?2 AND s.ordinal>=?3 \
          AND (s.ordinal>?3 OR c.ordinal>?4) ORDER BY s.ordinal,c.ordinal LIMIT ?5")?;
    let mut rows = stmt.query(params![
        book,
        edition_id,
        selection_after,
        citation_after,
        i64::from(page.limit) + 1
    ])?;
    let mut items = Vec::new();
    let mut bytes = 0usize;
    let mut last = None;
    let mut more = false;
    while let Some(row) = rows.next()? {
        let selection: i64 = row.get(0)?;
        let citation: i64 = row.get(1)?;
        if !(0..4096).contains(&selection) || !(0..256).contains(&citation) {
            return Err(Error::Internal);
        }
        let content: String = row.get(6)?;
        if content.len() > MAX_BYTES {
            return Err(Error::Internal);
        }
        if items.len() == usize::from(page.limit) || bytes + content.len() > MAX_BYTES {
            more = true;
            break;
        }
        bytes += content.len();
        last = Some(selection * 256 + citation);
        items.push(EvidenceItem {
            assertion_id: row.get(2)?,
            evidence: Evidence {
                id: row.get(3)?,
                source_id: row.get(4)?,
                source_uri: row.get(5)?,
                content,
                sha256: row.get(7)?,
                visibility: parse_vis(row.get(8)?)?,
            },
        });
    }
    Ok(EvidencePage {
        items,
        next_after: if more { last } else { None },
    })
}

/// Case-insensitive search across assertions by ID, subject, predicate, literal text, or epistemic kind.
pub fn search_assertions(
    db: &Connection,
    query: &str,
    kind: Option<EpistemicKind>,
) -> Result<Vec<Assertion>> {
    let kind_str = kind.map(EpistemicKind::as_str);
    let mut stmt = db.prepare(
        "SELECT id FROM assertion \
         WHERE (?1 = '' OR instr(realms_lower(id || ' ' || subject || ' ' || predicate || ' ' || COALESCE(literal,'') || ' ' || COALESCE(object,'')), realms_lower(?1)) > 0) \
           AND (?2 IS NULL OR epistemic_kind = ?2) \
         ORDER BY id LIMIT 200",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![query, kind_str], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::with_capacity(ids.len());
    for key in ids {
        out.push(read_assertion(db, &key)?);
    }
    Ok(out)
}
