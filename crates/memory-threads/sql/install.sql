CREATE TABLE IF NOT EXISTS memory_threads (
    id          bigserial PRIMARY KEY,
    room        text NOT NULL REFERENCES spirits(room),
    thread_key  text NOT NULL CHECK (btrim(thread_key) <> ''),
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (room, thread_key)
);

CREATE TABLE IF NOT EXISTS memory_thread_members (
    id          bigserial PRIMARY KEY,
    thread_id   bigint NOT NULL REFERENCES memory_threads(id),
    memory_id   bigint NOT NULL REFERENCES memories(id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (thread_id, memory_id),
    UNIQUE (thread_id, id)
);
CREATE INDEX IF NOT EXISTS memory_thread_members_memory_idx ON memory_thread_members (memory_id);

-- Where in the source text a membership was observed. A member may have many or none.
CREATE TABLE IF NOT EXISTS memory_thread_refs (
    id          bigserial PRIMARY KEY,
    member_id   bigint NOT NULL REFERENCES memory_thread_members(id) ON DELETE CASCADE,
    lines_start integer,
    lines_end   integer,
    context     text,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS memory_thread_refs_member_idx ON memory_thread_refs (member_id);

-- One predecessor per member, any number of successors.
CREATE TABLE IF NOT EXISTS memory_thread_links (
    thread_id          bigint NOT NULL,
    previous_member_id bigint NOT NULL,
    next_member_id     bigint NOT NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (thread_id, next_member_id),
    FOREIGN KEY (thread_id, previous_member_id)
        REFERENCES memory_thread_members (thread_id, id) ON DELETE CASCADE,
    FOREIGN KEY (thread_id, next_member_id)
        REFERENCES memory_thread_members (thread_id, id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS memory_thread_links_previous_idx
    ON memory_thread_links (thread_id, previous_member_id);

-- member_id is the departed membership's own ID, so its sequence must stay ahead of this table too.
-- archived_by has no foreign key: imported departures can name operators who were never registered.
CREATE TABLE IF NOT EXISTS memory_thread_archive (
    member_id          bigint PRIMARY KEY,
    thread_id          bigint NOT NULL REFERENCES memory_threads(id),
    memory_id          bigint NOT NULL REFERENCES memories(id),
    joined_at          timestamptz NOT NULL,
    previous_memory_id bigint,
    next_memory_ids    bigint[] NOT NULL DEFAULT '{}',
    refs               jsonb NOT NULL DEFAULT '[]',
    archived_at        timestamptz NOT NULL DEFAULT now(),
    archived_by        text,
    reason             text NOT NULL CHECK (reason = btrim(reason) AND char_length(reason) BETWEEN 1 AND 500)
);
CREATE INDEX IF NOT EXISTS memory_thread_archive_membership_idx
    ON memory_thread_archive (thread_id, memory_id);

CREATE OR REPLACE TRIGGER memory_thread_archive_append_only
    BEFORE UPDATE OR DELETE ON memory_thread_archive
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER memory_thread_archive_no_truncate
    BEFORE TRUNCATE ON memory_thread_archive
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE OR REPLACE FUNCTION guard_memory_thread_room() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT FROM memory_threads thread JOIN memories memory USING (room)
        WHERE thread.id = NEW.thread_id AND memory.id = NEW.memory_id
    ) THEN
        RAISE EXCEPTION 'thread and memory must share one room' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
CREATE OR REPLACE TRIGGER memory_thread_members_room
    BEFORE INSERT OR UPDATE ON memory_thread_members
    FOR EACH ROW EXECUTE FUNCTION guard_memory_thread_room();

-- The member itself and everything that continues from it.
CREATE OR REPLACE FUNCTION memory_thread_descendants(in_thread bigint, from_member bigint)
RETURNS SETOF bigint LANGUAGE sql STABLE AS $$
    WITH RECURSIVE reached(member_id) AS (
        SELECT from_member
        UNION
        SELECT link.next_member_id
        FROM memory_thread_links link JOIN reached ON reached.member_id = link.previous_member_id
        WHERE link.thread_id = in_thread
    )
    SELECT member_id FROM reached
$$;

CREATE OR REPLACE FUNCTION guard_memory_thread_cycle() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    -- Without this lock, two transactions could each add half of a cycle.
    PERFORM 1 FROM memory_threads WHERE id = NEW.thread_id FOR NO KEY UPDATE;
    IF NEW.previous_member_id IN (
        SELECT memory_thread_descendants(NEW.thread_id, NEW.next_member_id)
    ) THEN
        RAISE EXCEPTION 'thread link would create a cycle' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;
CREATE OR REPLACE TRIGGER memory_thread_links_acyclic
    BEFORE INSERT OR UPDATE ON memory_thread_links
    FOR EACH ROW EXECUTE FUNCTION guard_memory_thread_cycle();
