CREATE TABLE assertion_provenance (
    assertion_id TEXT PRIMARY KEY REFERENCES assertion(id),
    value TEXT NOT NULL
) STRICT;
CREATE TABLE edition_provenance (
    monograph_id TEXT NOT NULL,
    edition_id TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY(monograph_id, edition_id),
    FOREIGN KEY(monograph_id, edition_id) REFERENCES edition(monograph_id, id)
) STRICT;
CREATE TABLE edition_evidence_index (
    monograph_id TEXT NOT NULL,
    edition_id TEXT NOT NULL,
    evidence_id TEXT NOT NULL REFERENCES evidence(id),
    source_id TEXT NOT NULL,
    PRIMARY KEY(monograph_id,edition_id,evidence_id),
    FOREIGN KEY(monograph_id,edition_id) REFERENCES edition(monograph_id,id)
) STRICT;
CREATE INDEX edition_evidence_source ON edition_evidence_index(monograph_id,edition_id,source_id,evidence_id);
CREATE TABLE edition_source_count (
    monograph_id TEXT NOT NULL,
    edition_id TEXT NOT NULL,
    source_id TEXT NOT NULL,
    count INTEGER NOT NULL CHECK(count > 0),
    PRIMARY KEY(monograph_id,edition_id,source_id),
    FOREIGN KEY(monograph_id,edition_id) REFERENCES edition(monograph_id,id)
) STRICT;
CREATE TRIGGER count_edition_evidence AFTER INSERT ON edition_evidence_index BEGIN
    INSERT INTO edition_source_count VALUES(NEW.monograph_id,NEW.edition_id,NEW.source_id,1)
    ON CONFLICT(monograph_id,edition_id,source_id) DO UPDATE SET count=count+1;
END;
INSERT OR IGNORE INTO edition_evidence_index
SELECT s.monograph_id,s.edition_id,e.id,e.source_id FROM selection s
JOIN citation c ON c.assertion_id=s.assertion_id JOIN evidence e ON e.id=c.evidence_id;
CREATE TRIGGER index_edition_evidence AFTER INSERT ON selection BEGIN
    INSERT OR IGNORE INTO edition_evidence_index
    SELECT NEW.monograph_id,NEW.edition_id,e.id,e.source_id FROM citation c
    JOIN evidence e ON e.id=c.evidence_id WHERE c.assertion_id=NEW.assertion_id;
END;
CREATE TRIGGER assertion_provenance_immutable_update BEFORE UPDATE ON assertion_provenance BEGIN SELECT RAISE(ABORT,'immutable provenance'); END;
CREATE TRIGGER assertion_provenance_immutable_delete BEFORE DELETE ON assertion_provenance BEGIN SELECT RAISE(ABORT,'immutable provenance'); END;
CREATE TRIGGER edition_provenance_immutable_update BEFORE UPDATE ON edition_provenance BEGIN SELECT RAISE(ABORT,'immutable provenance'); END;
CREATE TRIGGER edition_provenance_immutable_delete BEFORE DELETE ON edition_provenance BEGIN SELECT RAISE(ABORT,'immutable provenance'); END;
PRAGMA user_version=3;
