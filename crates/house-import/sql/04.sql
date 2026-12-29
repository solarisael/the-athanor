-- 0017 renamed boat_ready_outbox to crane_outbox. The legacy UUID is
-- not a bigint; assign stable ordinals before replaying guarded transitions.
CREATE TEMP TABLE import_cranes ON COMMIT DROP AS
WITH pointers AS (
    SELECT rel, doc, (doc->>'aggregate_id')::bigint AS record_id,
           doc->>'event_kind' AS lane, pg_temp.import_room(doc->>'room') AS room
    FROM legacy WHERE rel IN ('crane_outbox', 'boat_ready_outbox')
), boats AS (
    SELECT m.id, m.room, m.created_at, encode(sha256(b.body), 'hex') AS digest,
           l.doc AS memory, l.doc->>'archived_at' IS NULL AND l.doc->>'superseded_by' IS NULL AS active,
           -- Room::wake checks the path against the mapped room, author and UTF-8 body.
           'db-only/paper-boats/sha256-' || encode(sha256(CASE WHEN b.author IS NULL THEN
               'paper-boat'::bytea || '\x00'::bytea || b.room || '\x00'::bytea || b.body
           ELSE
               'operator-authored-paper-boat'::bytea || '\x00'::bytea
               || int8send(octet_length(b.room)::bigint) || b.room
               || int8send(octet_length(b.author)::bigint) || b.author
               || int8send(octet_length(b.body)::bigint) || b.body
           END), 'hex') || '.md' AS source_path
    FROM memories m
    JOIN legacy l ON l.rel='memories' AND (l.doc->>'id')::bigint=m.id
    CROSS JOIN LATERAL (SELECT convert_to(m.room,'UTF8') AS room,
        convert_to(m.operator_key,'UTF8') AS author, convert_to(m.body,'UTF8') AS body) b
    WHERE m.kind='paper-boat'
), deliveries AS (
    SELECT p.rel, p.doc, b.memory, b.source_path, b.active,
           coalesce(p.record_id,b.id) AS record_id, coalesce(p.room,b.room) AS room,
           coalesce(p.lane,'boat.ready') AS lane, coalesce(p.doc->>'integrity_sha256',b.digest) AS digest,
           coalesce((p.doc->>'created_at')::timestamptz,b.created_at) AS created_at,
           -- A pre-outbox boat needs a receipt, not a claim of publication or a fresh delivery.
           coalesce(p.doc->>'state','dead_letter') AS state,
           p.lane='boat.ready' AND (b.id IS NULL OR b.room<>p.room OR b.digest<>p.doc->>'integrity_sha256') AS invalid
    FROM pointers p FULL JOIN boats b ON p.lane='boat.ready' AND p.record_id=b.id
)
SELECT *, row_number() OVER (ORDER BY created_at,record_id,doc->>'event_id') AS outbox_id,
       row_number() OVER (PARTITION BY source_path ORDER BY invalid IS TRUE,active DESC,record_id DESC,doc->>'event_id') AS path_rank
FROM deliveries;

INSERT INTO import_archive(rel,doc,reason)
SELECT rel,doc,CASE WHEN invalid THEN 'boat pointer does not match a paper boat in the same room with the recorded digest'
    ELSE 'duplicate boat identity; cannot deliver a pointer without a unique receipt' END
FROM import_cranes WHERE invalid OR (doc IS NOT NULL AND source_path IS NOT NULL AND path_rank>1);

INSERT INTO import_archive(rel,doc,reason)
SELECT 'memories',memory,CASE WHEN path_rank>1 THEN 'duplicate boat identity; only one receipt can reserve the canonical path'
    ELSE 'no legacy outbox; backfilled inert dead_letter receipt without replay' END
FROM import_cranes WHERE memory IS NOT NULL AND (doc IS NULL OR path_rank>1);

INSERT INTO crane_outbox(outbox_id,room,lane,record_id,digest,attempts,created_at,updated_at,available_at)
SELECT outbox_id,room,lane,record_id,digest,coalesce((doc->>'attempts')::int,0),created_at,
       coalesce((doc->>'updated_at')::timestamptz,created_at),coalesce((doc->>'available_at')::timestamptz,created_at)
FROM import_cranes WHERE invalid IS NOT TRUE AND (source_path IS NULL OR path_rank=1);

UPDATE crane_outbox c SET state='leased'
FROM import_cranes i WHERE c.outbox_id=i.outbox_id AND i.state<>'pending';

UPDATE crane_outbox c SET state=i.state
FROM import_cranes i WHERE c.outbox_id=i.outbox_id AND i.state IN ('published','dead_letter');

-- Reserve while active; the authority transitions release archived paths.
INSERT INTO paper_boats(memory_id,outbox_id,source_path)
SELECT record_id,outbox_id,source_path FROM import_cranes
WHERE source_path IS NOT NULL AND invalid IS NOT TRUE AND path_rank=1;

SELECT pg_temp.finish_memories();

CREATE TEMP TABLE import_channels ON COMMIT DROP AS
SELECT (doc->>'id')::bigint AS id, doc->>'hallway_key' AS hallway
FROM legacy WHERE rel='hallway_channels';

INSERT INTO hallway_channels(hallway) SELECT hallway FROM import_channels;

INSERT INTO hallway_members(hallway,room)
SELECT c.hallway,pg_temp.import_room(l.doc->>'room')
FROM legacy l JOIN import_channels c ON c.id=(l.doc->>'hallway_id')::bigint
WHERE l.rel='hallway_allowed_rooms';

-- Legacy sequence is local to a channel. Only id was a global cursor.
-- Scope the retry UUID to the complete old key, not just its session-local token.
INSERT INTO hallway_messages(sequence,hallway,from_room,request_id,thread,body) OVERRIDING SYSTEM VALUE
SELECT (m.doc->>'id')::bigint,c.hallway,pg_temp.import_room(m.doc->>'room'),
       md5(jsonb_build_array('hallway_post',c.id,m.doc->>'room',m.doc->>'session_id',m.doc->>'idempotency_key')::text)::uuid,
       t.doc->>'thread_key',m.doc->>'body'
FROM legacy m JOIN import_channels c ON c.id=(m.doc->>'hallway_id')::bigint
LEFT JOIN legacy t ON t.rel='hallway_threads' AND t.doc->>'id'=m.doc->>'thread_id' AND t.doc->>'hallway_id'=c.id::text
WHERE m.rel='hallway_messages';

-- A room read each channel up to one local sequence. V1 keeps that position per thread, as a message id.
INSERT INTO hallway_read_positions(hallway,room,thread,sequence)
SELECT v.hallway,pg_temp.import_room(s.doc->>'room'),coalesce(v.thread,''),max(v.sequence)
FROM legacy s
JOIN legacy m ON m.rel='hallway_messages' AND m.doc->>'hallway_id'=s.doc->>'hallway_id'
    AND (m.doc->>'sequence')::bigint<=(s.doc->>'read_sequence')::bigint
JOIN hallway_messages v ON v.sequence=(m.doc->>'id')::bigint
WHERE s.rel='hallway_room_state'
GROUP BY 1,2,3;

-- V1 grants are room-wide. A missing, manual or dissenting policy on even
-- one shared channel must not become a grant through another channel.
WITH members AS (
    SELECT doc->>'hallway_id' AS channel,doc->>'room' AS room FROM legacy WHERE rel='hallway_allowed_rooms'
), current_policy AS (
    SELECT doc->>'hallway_id' AS channel,doc->>'room' AS room,doc->'allowed_rooms' AS allowed
    FROM legacy WHERE rel='hallway_knock_policies' AND doc->>'superseded_at' IS NULL AND doc->>'mode'='allow_list'
)
INSERT INTO hallway_knock_admission(to_room,from_room)
SELECT pg_temp.import_room(r.room),pg_temp.import_room(s.room)
FROM members r JOIN members s ON r.channel=s.channel AND r.room<>s.room
LEFT JOIN current_policy p ON p.channel=r.channel AND p.room=r.room
GROUP BY r.room,s.room HAVING bool_and((p.allowed ? s.room) IS TRUE);

INSERT INTO import_archive(rel,doc,reason)
SELECT rel,doc,'channel-specific policy and revisions; only unanimous current grants apply room-wide'
FROM legacy WHERE rel='hallway_knock_policies';

CREATE TEMP TABLE import_knocks ON COMMIT DROP AS
SELECT k.doc,(k.doc->>'knock_id')::uuid AS knock_id,k.doc->>'status' AS status,
       (k.doc->>'created_at')::timestamptz AS created_at,(k.doc->>'expires_at')::timestamptz AS expires_at,
       m.doc->>'body' AS prompt
FROM legacy k LEFT JOIN legacy m ON m.rel='hallway_messages' AND m.doc->>'id'=k.doc->>'message_id'
    AND m.doc->>'hallway_id'=k.doc->>'hallway_id' AND m.doc->>'room'=k.doc->>'from_room'
    AND m.doc->>'spirit'=k.doc->>'from_spirit' AND m.doc->>'session_id'=k.doc->>'request_session'
    AND (m.doc->'to_rooms') ? (k.doc->>'recipient_room')
WHERE k.rel='hallway_knocks';

INSERT INTO import_archive(rel,doc,reason)
SELECT 'hallway_knocks',doc,'invalid lifetime or missing matching authored, addressed prompt'
FROM import_knocks WHERE expires_at<=created_at OR prompt IS NULL;

INSERT INTO hallway_knocks(knock_id,from_room,to_room,prompt,created_at,expires_at,updated_at,message_sequence)
SELECT knock_id,pg_temp.import_room(doc->>'from_room'),pg_temp.import_room(doc->>'recipient_room'),
       prompt,created_at,expires_at,created_at,(doc->>'message_id')::bigint
FROM import_knocks WHERE expires_at>created_at AND prompt IS NOT NULL;

-- A legacy session is not a v1 bearer capability. Fence it with a fresh,
-- undistributed token; claim recovery still observes the original lease.
UPDATE hallway_knocks k SET status='claimed',claim_token=gen_random_uuid(),
       claim_until=(i.doc->>'lease_expires_at')::timestamptz
FROM import_knocks i WHERE k.knock_id=i.knock_id AND i.status NOT IN ('pending','expired');

UPDATE hallway_knocks k SET status='started'
FROM import_knocks i WHERE k.knock_id=i.knock_id AND i.doc->>'started_at' IS NOT NULL;

UPDATE hallway_knocks k SET status=i.status
FROM import_knocks i WHERE k.knock_id=i.knock_id AND i.status IN ('completed','failed','expired');
