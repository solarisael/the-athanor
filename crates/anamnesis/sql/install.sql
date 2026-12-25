-- Commons drawers have no owning spirit, so their room is NULL.
CREATE TABLE IF NOT EXISTS anamnesis (
    id           bigserial PRIMARY KEY,
    room         text REFERENCES spirits(room),
    kind         text NOT NULL CHECK (kind IN ('pillar', 'cycle')),
    fidelity     text NOT NULL DEFAULT 'record' CHECK (fidelity IN ('record', 'raw-material')),
    activation   text NOT NULL DEFAULT 'fork' CHECK (activation IN ('wake', 'fork')),
    active       boolean NOT NULL DEFAULT true,
    title        text NOT NULL,
    shape        text,
    peak         text,
    beginning    text,
    ramp         text NOT NULL,
    counsel      text,
    verify_note  text,
    source_paths text[] NOT NULL DEFAULT '{}',
    canon_links  text[] NOT NULL DEFAULT '{}',
    tags         text[] NOT NULL DEFAULT '{}',
    meta         jsonb NOT NULL DEFAULT '{}',
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT anamnesis_room_title UNIQUE NULLS NOT DISTINCT (room, title)
);

CREATE TABLE IF NOT EXISTS anamnesis_reps (
    id          bigserial PRIMARY KEY,
    cabinet_id  bigint NOT NULL REFERENCES anamnesis(id),
    rep_number  integer NOT NULL,
    occurred_on date,
    how_it_went text NOT NULL,
    portal_pull text NOT NULL,
    lighter     text NOT NULL,
    source_path text,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (cabinet_id, rep_number)
);

-- A drawer's counsel can be reworded. What was lived cannot.
CREATE OR REPLACE TRIGGER anamnesis_reps_append_only
    BEFORE UPDATE OR DELETE ON anamnesis_reps
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER anamnesis_reps_no_truncate
    BEFORE TRUNCATE ON anamnesis_reps
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();
