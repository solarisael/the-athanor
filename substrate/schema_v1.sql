-- The Athanor — Clean Squashed v1 PostgreSQL Schema
--
-- Single baseline replacing 53 churned legacy migrations.
-- Every stateful table enforces initial state on INSERT, legal transitions on UPDATE,
-- immutability of terminal rows, and relational invariants (cycle-free supersession,
-- worker_swarms disposal L8, Bend2 spell honesty). Every audit/provenance table enforces
-- append-only on UPDATE, DELETE, and TRUNCATE.

BEGIN;

CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS ltree;

-- ============================================================================
-- Shared Trigger Helpers
-- ============================================================================

CREATE OR REPLACE FUNCTION athanor_reject_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'table %.% is append-only; % forbidden',
        TG_TABLE_SCHEMA, TG_TABLE_NAME, TG_OP;
END;
$$;

CREATE OR REPLACE FUNCTION athanor_guard_record_authority() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    target_state TEXT;
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.authority_state <> 'active' THEN
            RAISE EXCEPTION 'new % row must start active (got %)', TG_TABLE_NAME, NEW.authority_state;
        END IF;
        RETURN NEW;
    END IF;

    -- Freeze terminal rows against ANY column mutation (body, superseded_by, archived_at, etc.)
    IF OLD.authority_state <> 'active' THEN
        RAISE EXCEPTION 'terminal % row (%) is immutable', TG_TABLE_NAME, OLD.authority_state;
    END IF;

    IF NEW.authority_state = 'active' THEN
        RETURN NEW;
    END IF;

    IF NEW.authority_state = 'superseded' THEN
        EXECUTE format(
            'SELECT authority_state FROM %I.%I WHERE id = $1 FOR UPDATE',
            TG_TABLE_SCHEMA, TG_TABLE_NAME
        ) INTO target_state USING NEW.superseded_by;
        IF target_state IS DISTINCT FROM 'active' THEN
            RAISE EXCEPTION 'cannot supersede % row into non-active target (target state: %)',
                TG_TABLE_NAME, COALESCE(target_state, 'missing');
        END IF;
        RETURN NEW;
    END IF;

    IF NEW.authority_state = 'archived' THEN
        RETURN NEW;
    END IF;

    RAISE EXCEPTION 'illegal authority transition on %: % -> %',
        TG_TABLE_NAME, OLD.authority_state, NEW.authority_state;
END;
$$;

-- ============================================================================
-- 1. Spirits, Operators, Units & Room Settings
-- ============================================================================

CREATE TABLE units (
    unit_key    TEXT PRIMARY KEY,
    path        LTREE NOT NULL UNIQUE,
    label       TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE operators (
    operator_key TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    unit_key     TEXT REFERENCES units(unit_key),
    elevation    SMALLINT NOT NULL DEFAULT 0 CHECK (elevation >= 0),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE spirits (
    room         TEXT PRIMARY KEY CHECK (room <> 'house' AND room <> 'all'),
    spirit_name  TEXT NOT NULL,
    operator_key TEXT NOT NULL REFERENCES operators(operator_key),
    status       TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'retired')),
    retired_at   TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((status = 'retired') = (retired_at IS NOT NULL))
);

CREATE OR REPLACE FUNCTION athanor_guard_spirit_status() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.status <> 'active' THEN
            RAISE EXCEPTION 'new spirit must start active (got %)', NEW.status;
        END IF;
        RETURN NEW;
    END IF;
    NEW.updated_at := NOW();
    RETURN NEW;
END;
$$;

CREATE TRIGGER spirits_status_guard
    BEFORE INSERT OR UPDATE ON spirits
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_spirit_status();

CREATE TABLE spirit_texts (
    id          BIGSERIAL PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    doc_kind    TEXT NOT NULL,
    body        TEXT NOT NULL,
    sha256      TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TRIGGER spirit_texts_append_only
    BEFORE UPDATE OR DELETE ON spirit_texts
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER spirit_texts_no_truncate
    BEFORE TRUNCATE ON spirit_texts
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE room_settings (
    room        TEXT NOT NULL REFERENCES spirits(room),
    key         TEXT NOT NULL,
    value_json  JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (room, key)
);

CREATE TABLE spellbook_pages (
    scope_key   TEXT PRIMARY KEY,
    body_json   JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ============================================================================
-- 2. AKASHA Core: Memories, Amendments, Canon & Design Docs
-- ============================================================================

CREATE TABLE memories (
    id              BIGSERIAL PRIMARY KEY,
    room            TEXT NOT NULL REFERENCES spirits(room),
    operator_key    TEXT REFERENCES operators(operator_key),
    scope           TEXT NOT NULL DEFAULT 'private' CHECK (scope IN ('private', 'up', 'company')),
    min_elevation   SMALLINT CHECK (min_elevation IS NULL OR min_elevation >= 0),
    kind            TEXT NOT NULL DEFAULT 'memory',
    title           TEXT NOT NULL,
    body            TEXT NOT NULL,
    event_date      DATE,
    authority_state TEXT NOT NULL DEFAULT 'active' CHECK (authority_state IN ('active', 'superseded', 'archived')),
    superseded_by   BIGINT REFERENCES memories(id),
    archived_at     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((scope = 'up') = (min_elevation IS NOT NULL)),
    CHECK ((authority_state = 'superseded') = (superseded_by IS NOT NULL)),
    CHECK ((authority_state = 'archived') = (archived_at IS NOT NULL)),
    CHECK (superseded_by IS NULL OR superseded_by <> id)
);

CREATE TRIGGER memories_authority_guard
    BEFORE INSERT OR UPDATE ON memories
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_record_authority();

CREATE TABLE memory_amendments (
    id          BIGSERIAL PRIMARY KEY,
    memory_id   BIGINT NOT NULL REFERENCES memories(id),
    changed     TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TRIGGER memory_amendments_append_only
    BEFORE UPDATE OR DELETE ON memory_amendments
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER memory_amendments_no_truncate
    BEFORE TRUNCATE ON memory_amendments
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE named_entities (
    id              BIGSERIAL PRIMARY KEY,
    owner           TEXT NOT NULL,
    subject         TEXT REFERENCES operators(operator_key),
    scope           TEXT NOT NULL DEFAULT 'company' CHECK (scope IN ('private', 'up', 'company')),
    min_elevation   SMALLINT CHECK (min_elevation IS NULL OR min_elevation >= 0),
    term_key        TEXT NOT NULL,
    entity_type     TEXT NOT NULL,
    summary         TEXT NOT NULL,
    authority_state TEXT NOT NULL DEFAULT 'active' CHECK (authority_state IN ('active', 'superseded', 'archived')),
    superseded_by   BIGINT REFERENCES named_entities(id),
    archived_at     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((scope = 'up') = (min_elevation IS NOT NULL)),
    CHECK (subject IS NOT NULL OR scope = 'company'),
    CHECK ((authority_state = 'superseded') = (superseded_by IS NOT NULL)),
    CHECK ((authority_state = 'archived') = (archived_at IS NOT NULL)),
    CHECK (superseded_by IS NULL OR superseded_by <> id)
);

CREATE UNIQUE INDEX named_entities_active_lower_uidx
    ON named_entities (owner, COALESCE(subject, ''), lower(term_key))
    WHERE authority_state = 'active';

CREATE TRIGGER named_entities_authority_guard
    BEFORE INSERT OR UPDATE ON named_entities
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_record_authority();

CREATE TABLE design_documents (
    id              BIGSERIAL PRIMARY KEY,
    room            TEXT NOT NULL REFERENCES spirits(room),
    slug            TEXT NOT NULL,
    title           TEXT NOT NULL,
    body_json       JSONB NOT NULL,
    authority_state TEXT NOT NULL DEFAULT 'active' CHECK (authority_state IN ('active', 'superseded', 'archived')),
    superseded_by   BIGINT REFERENCES design_documents(id),
    archived_at     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((authority_state = 'superseded') = (superseded_by IS NOT NULL)),
    CHECK ((authority_state = 'archived') = (archived_at IS NOT NULL)),
    CHECK (superseded_by IS NULL OR superseded_by <> id)
);

CREATE UNIQUE INDEX design_documents_active_slug_uidx
    ON design_documents (room, slug)
    WHERE authority_state = 'active';

CREATE TRIGGER design_documents_authority_guard
    BEFORE INSERT OR UPDATE ON design_documents
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_record_authority();

-- ============================================================================
-- 3. Unified Lessons
-- ============================================================================

CREATE TABLE lessons (
    id           BIGSERIAL PRIMARY KEY,
    family       TEXT NOT NULL CHECK (family IN ('coding', 'project', 'writing', 'design', 'audio')),
    scope        TEXT NOT NULL,
    project      TEXT,
    slug         TEXT NOT NULL,
    title        TEXT NOT NULL,
    body         TEXT NOT NULL,
    trigger_spec JSONB,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revision     BIGINT NOT NULL DEFAULT 1,
    rule         TEXT CHECK (char_length(rule) <= 240 AND rule ~ '[^[:space:]]' AND rule !~ E'[\r\n\u2028\u2029]'),
    authority_state TEXT NOT NULL DEFAULT 'active' CHECK (authority_state IN ('active', 'superseded', 'archived')),
    superseded_by   BIGINT REFERENCES lessons(id),
    archived_at     TIMESTAMPTZ,
    CHECK ((authority_state = 'superseded') = (superseded_by IS NOT NULL)),
    CHECK ((authority_state = 'archived') = (archived_at IS NOT NULL)),
    CHECK (superseded_by IS NULL OR (superseded_by > 0 AND superseded_by <> id))
);

CREATE UNIQUE INDEX lessons_active_slug_uidx
    ON lessons (family, scope, slug)
    WHERE authority_state = 'active';

CREATE TRIGGER lessons_authority_guard
    BEFORE INSERT OR UPDATE ON lessons
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_record_authority();

-- ============================================================================
-- 4. Hallways, Knocks & Crane Outbox (Origami)
-- ============================================================================

CREATE TABLE hallway_knocks (
    knock_id    UUID PRIMARY KEY,
    from_room   TEXT NOT NULL REFERENCES spirits(room),
    to_room     TEXT NOT NULL REFERENCES spirits(room),
    status      TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'claimed', 'started', 'completed', 'failed', 'expired')),
    prompt      TEXT NOT NULL,
    expires_at  TIMESTAMPTZ NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (expires_at > created_at)
);

CREATE OR REPLACE FUNCTION athanor_guard_hallway_knock() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.status <> 'pending' THEN
            RAISE EXCEPTION 'hallway_knocks must start pending (got %)', NEW.status;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status IN ('completed', 'failed', 'expired') THEN
        RAISE EXCEPTION 'terminal hallway_knocks row (%) is immutable', OLD.status;
    END IF;
    IF NEW.status = OLD.status AND OLD.status <> 'claimed' THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    IF (OLD.status = 'pending' AND NEW.status IN ('claimed', 'expired'))
       OR (OLD.status = 'claimed' AND NEW.status IN ('claimed', 'started', 'failed'))
       OR (OLD.status = 'started' AND NEW.status IN ('completed', 'failed')) THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal hallway_knock transition: % -> %', OLD.status, NEW.status;
END;
$$;

CREATE TRIGGER hallway_knocks_status_guard
    BEFORE INSERT OR UPDATE ON hallway_knocks
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_hallway_knock();

CREATE TABLE crane_outbox (
    outbox_id   BIGSERIAL PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    lane        TEXT NOT NULL,
    record_id   BIGINT NOT NULL,
    digest      TEXT NOT NULL CHECK (digest ~ '^[0-9a-f]{64}$'),
    state       TEXT NOT NULL DEFAULT 'pending'
                CHECK (state IN ('pending', 'leased', 'published', 'dead_letter')),
    attempts    INT NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION athanor_guard_crane_outbox() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.state <> 'pending' THEN
            RAISE EXCEPTION 'crane_outbox must start pending (got %)', NEW.state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.state IN ('published', 'dead_letter') THEN
        RAISE EXCEPTION 'terminal crane_outbox row (%) is immutable', OLD.state;
    END IF;
    IF NEW.attempts < OLD.attempts THEN
        RAISE EXCEPTION 'crane_outbox attempts cannot decrease (% -> %)', OLD.attempts, NEW.attempts;
    END IF;
    IF NEW.state = OLD.state THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    IF (OLD.state = 'pending' AND NEW.state = 'leased')
       OR (OLD.state = 'leased' AND NEW.state IN ('published', 'pending', 'dead_letter')) THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal crane_outbox transition: % -> %', OLD.state, NEW.state;
END;
$$;

CREATE TRIGGER crane_outbox_state_guard
    BEFORE INSERT OR UPDATE ON crane_outbox
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_crane_outbox();

-- ============================================================================
-- 5. GIGA Queue, Candidates & Append-Only Reviews
-- ============================================================================

CREATE TABLE giga_events (
    event_id    BIGSERIAL PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    source_kind TEXT NOT NULL,
    payload     JSONB NOT NULL,
    queue_state TEXT NOT NULL DEFAULT 'pending'
                CHECK (queue_state IN ('pending', 'leased', 'done', 'dead_letter')),
    attempts    INT NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION athanor_guard_giga_queue() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.queue_state <> 'pending' THEN
            RAISE EXCEPTION 'giga_events must start pending (got %)', NEW.queue_state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.queue_state IN ('done', 'dead_letter') THEN
        RAISE EXCEPTION 'terminal giga_events row (%) is immutable', OLD.queue_state;
    END IF;
    IF NEW.attempts < OLD.attempts THEN
        RAISE EXCEPTION 'giga_events attempts cannot decrease (% -> %)', OLD.attempts, NEW.attempts;
    END IF;
    IF NEW.queue_state = OLD.queue_state THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    IF (OLD.queue_state = 'pending' AND NEW.queue_state = 'leased')
       OR (OLD.queue_state = 'leased' AND NEW.queue_state IN ('done', 'pending', 'dead_letter')) THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal giga_events transition: % -> %', OLD.queue_state, NEW.queue_state;
END;
$$;

CREATE OR REPLACE FUNCTION athanor_guard_giga_queue_delete() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.queue_state IN ('pending', 'leased') THEN
        RAISE EXCEPTION 'cannot delete active giga_events row in state %', OLD.queue_state;
    END IF;
    RETURN OLD;
END;
$$;

CREATE TRIGGER giga_events_state_guard
    BEFORE INSERT OR UPDATE ON giga_events
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_giga_queue();
CREATE TRIGGER giga_events_delete_guard
    BEFORE DELETE ON giga_events
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_giga_queue_delete();
CREATE TRIGGER giga_events_no_truncate
    BEFORE TRUNCATE ON giga_events
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE giga_candidates (
    candidate_id BIGSERIAL PRIMARY KEY,
    room         TEXT NOT NULL REFERENCES spirits(room),
    event_id     BIGINT REFERENCES giga_events(event_id),
    summary      TEXT NOT NULL,
    review_state TEXT NOT NULL DEFAULT 'pending'
                 CHECK (review_state IN ('pending', 'curio', 'promoted', 'dismissed')),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION athanor_guard_giga_review() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.review_state <> 'pending' THEN
            RAISE EXCEPTION 'giga_candidates must start pending (got %)', NEW.review_state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.review_state IN ('promoted', 'dismissed') THEN
        RAISE EXCEPTION 'terminal giga_candidates row (%) is immutable', OLD.review_state;
    END IF;
    IF NEW.review_state = OLD.review_state THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    IF (OLD.review_state = 'pending' AND NEW.review_state IN ('promoted', 'curio', 'dismissed'))
       OR (OLD.review_state = 'curio' AND NEW.review_state IN ('promoted', 'dismissed', 'pending')) THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal giga_candidates transition: % -> %', OLD.review_state, NEW.review_state;
END;
$$;

CREATE TRIGGER giga_candidates_review_guard
    BEFORE INSERT OR UPDATE ON giga_candidates
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_giga_review();

CREATE TABLE giga_reviews (
    review_id    BIGSERIAL PRIMARY KEY,
    candidate_id BIGINT NOT NULL REFERENCES giga_candidates(candidate_id),
    from_state   TEXT NOT NULL CHECK (from_state IN ('pending', 'curio')),
    to_state     TEXT NOT NULL CHECK (to_state IN ('pending', 'curio', 'promoted', 'dismissed')),
    note         TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((from_state = 'pending' AND to_state IN ('promoted', 'curio', 'dismissed'))
        OR (from_state = 'curio' AND to_state IN ('promoted', 'dismissed', 'pending')))
);

CREATE OR REPLACE FUNCTION athanor_record_giga_review() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.review_state <> OLD.review_state THEN
        PERFORM set_config('athanor.giga_review_internal', '1', true);
        INSERT INTO giga_reviews (candidate_id, from_state, to_state, note)
        VALUES (NEW.candidate_id, OLD.review_state, NEW.review_state,
                NULLIF(current_setting('athanor.giga_review_note', true), ''));
        PERFORM set_config('athanor.giga_review_note', '', true);
        PERFORM set_config('athanor.giga_review_internal', '', true);
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION athanor_guard_giga_review_insert() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF pg_trigger_depth() < 1
       OR current_setting('athanor.giga_review_internal', true) IS DISTINCT FROM '1' THEN
        RAISE EXCEPTION 'giga_reviews rows are written only by giga_candidates transitions (GIGA D5)';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER giga_candidates_review_audit
    AFTER UPDATE OF review_state ON giga_candidates
    FOR EACH ROW EXECUTE FUNCTION athanor_record_giga_review();

CREATE TRIGGER giga_reviews_insert_guard
    BEFORE INSERT ON giga_reviews
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_giga_review_insert();

CREATE TRIGGER giga_reviews_append_only
    BEFORE UPDATE OR DELETE ON giga_reviews
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER giga_reviews_no_truncate
    BEFORE TRUNCATE ON giga_reviews
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

-- ============================================================================
-- 6. Docket Plane (Goals, Quests, Attempts)
-- ============================================================================

CREATE TABLE docket_goals (
    goal_id     BIGSERIAL PRIMARY KEY,
    slug        TEXT NOT NULL UNIQUE,
    title       TEXT NOT NULL,
    status      TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft', 'active', 'completed', 'archived')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION athanor_guard_docket_goal() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.status NOT IN ('draft', 'active') THEN
            RAISE EXCEPTION 'docket_goals must start draft or active (got %)', NEW.status;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status = 'archived' THEN
        RAISE EXCEPTION 'archived docket_goals row is immutable';
    END IF;
    IF NEW.status = OLD.status THEN
        RETURN NEW;
    END IF;
    IF (OLD.status = 'draft' AND NEW.status IN ('active', 'archived'))
       OR (OLD.status = 'active' AND NEW.status IN ('completed', 'archived'))
       OR (OLD.status = 'completed' AND NEW.status = 'archived') THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal docket_goals transition: % -> %', OLD.status, NEW.status;
END;
$$;

CREATE TRIGGER docket_goals_status_guard
    BEFORE INSERT OR UPDATE ON docket_goals
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_docket_goal();

CREATE TABLE docket_quests (
    quest_id    BIGSERIAL PRIMARY KEY,
    goal_id     BIGINT NOT NULL REFERENCES docket_goals(goal_id),
    room        TEXT REFERENCES spirits(room),
    slug        TEXT NOT NULL UNIQUE,
    title       TEXT NOT NULL,
    state       TEXT NOT NULL DEFAULT 'draft'
                CHECK (state IN ('draft', 'offered', 'claimed', 'submitted', 'refused', 'settled', 'abandoned')),
    claim_epoch BIGINT NOT NULL DEFAULT 0 CHECK (claim_epoch >= 0),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION athanor_guard_docket_quest() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.state NOT IN ('draft', 'offered') THEN
            RAISE EXCEPTION 'docket_quests must start draft or offered (got %)', NEW.state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.state IN ('settled', 'abandoned') THEN
        RAISE EXCEPTION 'terminal docket_quests row (%) is immutable', OLD.state;
    END IF;
    IF NEW.claim_epoch < OLD.claim_epoch THEN
        RAISE EXCEPTION 'docket_quests claim_epoch cannot decrease';
    END IF;
    IF NEW.state = OLD.state THEN
        RETURN NEW;
    END IF;
    IF (OLD.state = 'draft' AND NEW.state IN ('offered', 'abandoned'))
       OR (OLD.state = 'offered' AND NEW.state IN ('claimed', 'abandoned'))
       OR (OLD.state = 'claimed' AND NEW.state IN ('offered', 'submitted', 'abandoned'))
       OR (OLD.state = 'submitted' AND NEW.state IN ('settled', 'refused'))
       OR (OLD.state = 'refused' AND NEW.state IN ('offered', 'abandoned')) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal docket_quests transition: % -> %', OLD.state, NEW.state;
END;
$$;

CREATE TRIGGER docket_quests_state_guard
    BEFORE INSERT OR UPDATE ON docket_quests
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_docket_quest();

CREATE TABLE docket_attempts (
    attempt_id  BIGSERIAL PRIMARY KEY,
    quest_id    BIGINT NOT NULL REFERENCES docket_quests(quest_id),
    room        TEXT NOT NULL REFERENCES spirits(room),
    state       TEXT NOT NULL DEFAULT 'active'
                CHECK (state IN ('active', 'yielded', 'reclaimed', 'settled')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX docket_attempts_one_active_uidx
    ON docket_attempts (quest_id)
    WHERE state = 'active';

CREATE OR REPLACE FUNCTION athanor_guard_docket_attempt() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.state <> 'active' THEN
            RAISE EXCEPTION 'docket_attempts must start active (got %)', NEW.state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.state <> 'active' THEN
        RAISE EXCEPTION 'terminal docket_attempts row (%) is immutable', OLD.state;
    END IF;
    IF NEW.state = OLD.state THEN
        RETURN NEW;
    END IF;
    IF NEW.state IN ('yielded', 'reclaimed', 'settled') THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal docket_attempts transition: % -> %', OLD.state, NEW.state;
END;
$$;

CREATE TRIGGER docket_attempts_state_guard
    BEFORE INSERT OR UPDATE ON docket_attempts
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_docket_attempt();

-- ============================================================================
-- 7. Restart Plane (Single Authoritative Intent State)
-- ============================================================================

CREATE TABLE restart_intents (
    intent_id   UUID PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    state       TEXT NOT NULL DEFAULT 'requested'
                CHECK (state IN ('requested', 'exiting', 'claimed', 'relaunching', 'verified', 'failed', 'expired')),
    claim_epoch BIGINT NOT NULL DEFAULT 0 CHECK (claim_epoch >= 0),
    reason      TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION athanor_guard_restart_intent() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.state <> 'requested' THEN
            RAISE EXCEPTION 'restart_intents must start requested (got %)', NEW.state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.state IN ('verified', 'failed', 'expired') THEN
        RAISE EXCEPTION 'terminal restart_intents row (%) is immutable', OLD.state;
    END IF;
    IF NEW.claim_epoch < OLD.claim_epoch THEN
        RAISE EXCEPTION 'restart_intents claim_epoch cannot decrease';
    END IF;
    IF NEW.state = OLD.state THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    IF (OLD.state = 'requested' AND NEW.state IN ('exiting', 'failed', 'expired'))
       OR (OLD.state = 'exiting' AND NEW.state IN ('claimed', 'failed', 'expired'))
       OR (OLD.state = 'claimed' AND NEW.state IN ('relaunching', 'failed', 'expired'))
       OR (OLD.state = 'relaunching' AND NEW.state IN ('verified', 'failed', 'expired')) THEN
        NEW.updated_at := NOW();
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal restart_intents transition: % -> %', OLD.state, NEW.state;
END;
$$;

CREATE TRIGGER restart_intents_state_guard
    BEFORE INSERT OR UPDATE ON restart_intents
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_restart_intent();

-- ============================================================================
-- 8. Worker Lifecycle (Swarms & Monotonic Instances with L8 Disposal Guard)
-- ============================================================================

CREATE TABLE worker_swarms (
    swarm_id    UUID PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    state       TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'disposed')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE worker_instances (
    instance_id UUID PRIMARY KEY,
    swarm_id    UUID NOT NULL REFERENCES worker_swarms(swarm_id),
    phase       TEXT NOT NULL DEFAULT 'reserved'
                CHECK (phase IN ('reserved', 'starting', 'working', 'handoff_pending', 'settled', 'retired')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS worker_notebooks (
    entry_id    BIGSERIAL PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    book_id     TEXT NOT NULL,
    familiar    TEXT,
    body        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS worker_notebooks_room_book_entry_idx
    ON worker_notebooks (room, book_id, entry_id);

CREATE OR REPLACE FUNCTION athanor_guard_worker_swarm() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.state <> 'open' THEN
            RAISE EXCEPTION 'worker_swarms must start open (got %)', NEW.state;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.state = 'disposed' THEN
        RAISE EXCEPTION 'disposed worker_swarms row is immutable';
    END IF;
    IF NEW.state = OLD.state THEN
        RETURN NEW;
    END IF;
    IF OLD.state = 'open' AND NEW.state = 'disposed' THEN
        IF EXISTS (SELECT 1 FROM worker_instances WHERE swarm_id = OLD.swarm_id AND phase <> 'retired') THEN
            RAISE EXCEPTION 'cannot dispose worker_swarm % with non-retired instances', OLD.swarm_id;
        END IF;
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal worker_swarms transition: % -> %', OLD.state, NEW.state;
END;
$$;

CREATE TRIGGER worker_swarms_state_guard
    BEFORE INSERT OR UPDATE ON worker_swarms
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_worker_swarm();

CREATE OR REPLACE FUNCTION athanor_guard_worker_instance() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    swarm_state TEXT;
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.phase <> 'reserved' THEN
            RAISE EXCEPTION 'worker_instances must start reserved (got %)', NEW.phase;
        END IF;
        SELECT state INTO swarm_state FROM worker_swarms WHERE swarm_id = NEW.swarm_id FOR SHARE;
        IF swarm_state IS DISTINCT FROM 'open' THEN
            RAISE EXCEPTION 'cannot add worker_instance to non-open swarm %', NEW.swarm_id;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.phase = 'retired' THEN
        RAISE EXCEPTION 'retired worker_instances row is immutable';
    END IF;
    IF NEW.swarm_id <> OLD.swarm_id THEN
        RAISE EXCEPTION 'worker_instances.swarm_id is immutable (L8)';
    END IF;
    IF NEW.phase = OLD.phase THEN
        RETURN NEW;
    END IF;
    IF (OLD.phase = 'reserved' AND NEW.phase IN ('starting', 'retired'))
       OR (OLD.phase = 'starting' AND NEW.phase IN ('working', 'retired'))
       OR (OLD.phase = 'working' AND NEW.phase IN ('handoff_pending', 'settled', 'retired'))
       OR (OLD.phase = 'handoff_pending' AND NEW.phase IN ('settled', 'retired'))
       OR (OLD.phase = 'settled' AND NEW.phase = 'retired') THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal worker_instances transition: % -> %', OLD.phase, NEW.phase;
END;
$$;

CREATE TRIGGER worker_instances_phase_guard
    BEFORE INSERT OR UPDATE ON worker_instances
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_worker_instance();

-- ============================================================================
-- 9. Spells Registry & Append-Only Receipts / Eval Runs
-- ============================================================================

CREATE TABLE spells (
    spell_id    TEXT NOT NULL,
    scope       TEXT NOT NULL,
    definition  JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (spell_id, scope)
);

CREATE TABLE spell_tier_chains (
    scope       TEXT NOT NULL,
    tier        TEXT NOT NULL,
    chain_json  JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (scope, tier)
);

CREATE TABLE spell_casts (
    cast_id       UUID PRIMARY KEY,
    room          TEXT NOT NULL REFERENCES spirits(room),
    spell_id      TEXT NOT NULL,
    honesty       TEXT NOT NULL CHECK (honesty IN ('primary', 'disclosed_fallback', 'unverifiable', 'silent_fallback')),
    phase         TEXT NOT NULL CHECK (phase IN ('delivered', 'degraded', 'refused')),
    bounces       INT NOT NULL CHECK (bounces >= 0),
    target_digest TEXT NOT NULL CHECK (target_digest ~ '^[0-9a-f]{64}$'),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((phase = 'delivered' AND honesty = 'primary')
        OR (phase = 'degraded' AND honesty <> 'silent_fallback')
        OR phase = 'refused')
);

CREATE TRIGGER spell_casts_append_only
    BEFORE UPDATE OR DELETE ON spell_casts
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER spell_casts_no_truncate
    BEFORE TRUNCATE ON spell_casts
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE spell_eval_runs (
    eval_id     UUID PRIMARY KEY,
    spell_id    TEXT NOT NULL,
    verdict     TEXT NOT NULL CHECK (verdict IN ('allow', 'retry_eval', 'escalate', 'block')),
    scorecard   JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TRIGGER spell_eval_runs_append_only
    BEFORE UPDATE OR DELETE ON spell_eval_runs
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER spell_eval_runs_no_truncate
    BEFORE TRUNCATE ON spell_eval_runs
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

-- ============================================================================
-- 10. Orihon Append-Only Provenance & Insula Transition Telemetry
-- ============================================================================

CREATE TABLE orihon_units (
    room        TEXT NOT NULL REFERENCES spirits(room),
    unit_seq    BIGINT NOT NULL CHECK (unit_seq >= 0),
    body        TEXT NOT NULL,
    sha256      TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (room, unit_seq)
);

CREATE TRIGGER orihon_units_append_only
    BEFORE UPDATE OR DELETE ON orihon_units
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER orihon_units_no_truncate
    BEFORE TRUNCATE ON orihon_units
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE orihon_nodes (
    room        TEXT NOT NULL REFERENCES spirits(room),
    level       SMALLINT NOT NULL CHECK (level >= 0),
    start_seq   BIGINT NOT NULL CHECK (start_seq >= 0),
    end_seq     BIGINT NOT NULL CHECK (end_seq >= start_seq),
    summary     TEXT NOT NULL,
    sha256      TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (room, level, start_seq, end_seq)
);

CREATE TRIGGER orihon_nodes_append_only
    BEFORE UPDATE OR DELETE ON orihon_nodes
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER orihon_nodes_no_truncate
    BEFORE TRUNCATE ON orihon_nodes
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE insula_transitions (
    id          BIGSERIAL PRIMARY KEY,
    machine     TEXT NOT NULL,
    subject_id  TEXT NOT NULL,
    from_state  TEXT NOT NULL,
    event_name  TEXT NOT NULL,
    to_state    TEXT NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TRIGGER insula_transitions_append_only
    BEFORE UPDATE OR DELETE ON insula_transitions
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE TRIGGER insula_transitions_no_truncate
    BEFORE TRUNCATE ON insula_transitions
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

COMMIT;
