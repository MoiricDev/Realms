-- Split-custody visibility lattice (Private default, Public explicitly promoted),
-- structured epistemic kinds, transactional non-interference triggers, and promotion receipts.
ALTER TABLE entity ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private' CHECK(visibility IN ('private','public'));
ALTER TABLE evidence ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private' CHECK(visibility IN ('private','public'));
ALTER TABLE assertion ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private' CHECK(visibility IN ('private','public'));
ALTER TABLE assertion ADD COLUMN epistemic_kind TEXT CHECK(epistemic_kind IS NULL OR epistemic_kind IN ('ConfirmedLaw','FalsifiedHypothesis','HardwareConstraint','ExternalSynthesis'));
ALTER TABLE monograph ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private' CHECK(visibility IN ('private','public'));
ALTER TABLE edition ADD COLUMN visibility TEXT NOT NULL DEFAULT 'private' CHECK(visibility IN ('private','public'));

CREATE TRIGGER assertion_visibility_guard BEFORE INSERT ON assertion
WHEN NEW.visibility = 'public' BEGIN
    SELECT CASE
        WHEN (SELECT visibility FROM entity WHERE id = NEW.subject) <> 'public'
        THEN RAISE(ABORT, 'visibility violation: public assertion cannot cite private subject entity')
    END;
    SELECT CASE
        WHEN NEW.object IS NOT NULL AND (SELECT visibility FROM entity WHERE id = NEW.object) <> 'public'
        THEN RAISE(ABORT, 'visibility violation: public assertion cannot cite private object entity')
    END;
END;

CREATE TRIGGER citation_visibility_guard BEFORE INSERT ON citation
WHEN (SELECT visibility FROM assertion WHERE id = NEW.assertion_id) = 'public' BEGIN
    SELECT CASE
        WHEN (SELECT visibility FROM evidence WHERE id = NEW.evidence_id) <> 'public'
        THEN RAISE(ABORT, 'visibility violation: public assertion cannot cite private evidence')
    END;
END;

CREATE TRIGGER edition_visibility_guard BEFORE INSERT ON edition
WHEN NEW.visibility = 'public' BEGIN
    SELECT CASE
        WHEN (SELECT visibility FROM monograph WHERE id = NEW.monograph_id) <> 'public'
        THEN RAISE(ABORT, 'visibility violation: public edition cannot belong to private monograph')
    END;
END;

CREATE TRIGGER selection_visibility_guard BEFORE INSERT ON selection
WHEN (SELECT visibility FROM edition WHERE monograph_id = NEW.monograph_id AND id = NEW.edition_id) = 'public' BEGIN
    SELECT CASE
        WHEN (SELECT visibility FROM assertion WHERE id = NEW.assertion_id) <> 'public'
        THEN RAISE(ABORT, 'visibility violation: public edition cannot cite private assertion')
    END;
END;

CREATE TABLE promotion_receipt (
    monograph_id TEXT NOT NULL,
    edition_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('full','commitment-only')),
    commitment_sha256 TEXT NOT NULL,
    scrubbed_findings INTEGER NOT NULL CHECK(scrubbed_findings >= 0),
    PRIMARY KEY(monograph_id, edition_id)
) STRICT;

PRAGMA user_version=4;
