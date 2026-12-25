ALTER TABLE giga_events
    ADD COLUMN IF NOT EXISTS capture_session TEXT,
    ADD COLUMN IF NOT EXISTS capture_key TEXT,
    ADD COLUMN IF NOT EXISTS lease_nonce UUID,
    ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;
CREATE UNIQUE INDEX IF NOT EXISTS giga_event_capture ON giga_events (room, capture_session, capture_key);
CREATE UNIQUE INDEX IF NOT EXISTS giga_event_room_binding ON giga_events (event_id, room);
ALTER TABLE giga_candidates ADD COLUMN IF NOT EXISTS proof_ids TEXT[] NOT NULL DEFAULT '{}';
DO $$ BEGIN
    IF NOT EXISTS (SELECT FROM pg_constraint
                   WHERE conname = 'giga_candidate_event_room' AND conrelid = 'giga_candidates'::regclass) THEN
        ALTER TABLE giga_candidates ADD CONSTRAINT giga_candidate_event_room
            FOREIGN KEY (event_id, room) REFERENCES giga_events (event_id, room)
            DEFERRABLE INITIALLY DEFERRED;
    END IF;
END $$;
CREATE TABLE IF NOT EXISTS giga_promotion_targets (
    review_id BIGINT PRIMARY KEY REFERENCES giga_reviews (review_id),
    memory_id BIGINT REFERENCES memories (id),
    lesson_id BIGINT REFERENCES lessons (id),
    CHECK (num_nonnulls(memory_id, lesson_id) = 1)
);
