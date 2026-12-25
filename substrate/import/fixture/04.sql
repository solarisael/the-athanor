-- The legacy INSERT trigger creates a pending pointer for 02's boat.
UPDATE crane_outbox SET state='published',attempts=3,published_at='2026-03-01 01:00:30Z',
       created_at='2026-03-01 01:00Z',available_at='2026-03-01 01:00:15Z'
WHERE idempotency_key='boat.ready:memory:403';

INSERT INTO memories(id,room,type,title,source_path,body,scope,created_at,archived_at)
VALUES (4004,'study','paper-boat','Last watch','db-only/paper-boats/watch.md','Tide falling.','private',
        '2026-01-11 12:00Z','2026-01-12 12:00Z');

-- Legacy room handoffs were company-scoped and carried no authoring operator.
INSERT INTO memories(id,room,operator,type,title,source_path,body,scope,created_at)
VALUES (411,'study',NULL,'paper-boat','Day watch','db-only/paper-boats/day.md',
        'Relieve the watch.','company','2026-01-10 12:00Z');

-- Older boats can predate installation of that trigger.
DELETE FROM crane_outbox WHERE idempotency_key IN ('boat.ready:memory:4004','boat.ready:memory:411');

INSERT INTO hallway_channels(id,hallway_key,created_by_room,created_by_spirit,created_by_session,
                             create_idempotency_key,create_digest,next_sequence)
VALUES (4100,'crossing','study','owl','watch','east','eastern pier',4),
       (4200,'harbor','study','owl','watch','west','western pier',2);

INSERT INTO hallway_allowed_rooms(hallway_id,room)
VALUES (4100,'study'),(4100,'garden'),(4200,'study'),(4200,'garden');

INSERT INTO hallway_presences(hallway_id,room,spirit,session_id,join_idempotency_key,join_digest)
VALUES (4100,'study','owl','watch','join-east','eastern watch'),
       (4200,'study','owl','watch','join-west','western watch');

INSERT INTO hallway_threads(id,hallway_id,thread_key) VALUES (4101,4100,'night-watch');

INSERT INTO hallway_messages(id,hallway_id,sequence,room,spirit,session_id,idempotency_key,body,body_digest,thread_id,to_rooms)
SELECT id,hallway_id,seq,'study','owl','watch',token,body,encode(sha256(convert_to(body,'UTF8')),'hex'),thread_id,'{garden}'
FROM (VALUES (4111,4100,1,'first','Raise the sail.',4101),
             (4112,4100,2,'second','Light the beacon.',4101),
             (4113,4100,3,'third','Lower the anchor.',4101),
             (4211,4200,1,'first','Check the moorings.',NULL)) AS m(id,hallway_id,seq,token,body,thread_id);

-- Read positions count within one channel. The garden has not read the anchor order yet.
INSERT INTO hallway_room_state(hallway_id,room,read_sequence)
VALUES (4100,'garden',2),(4200,'garden',1),(4100,'study',0);

INSERT INTO hallway_knock_policies(id,hallway_id,room,spirit,session_id,idempotency_key,request_digest,
                                   mode,allowed_rooms,revision,superseded_at)
VALUES (4301,4100,'garden','fox','dawn','allow','east dawn','allow_list','{study}',1,NULL),
       (4302,4200,'garden','fox','dawn','allow','west dawn','allow_list','{study}',1,NULL),
       (4303,4100,'study','owl','watch','allow','east night','allow_list','{garden}',1,NULL),
       (4304,4200,'study','owl','watch','allow','west night','allow_list','{garden}',1,'2026-03-01 08:00Z'),
       (4305,4200,'study','owl','watch','refuse','west closed','manual','{}',2,NULL);

INSERT INTO hallway_knocks(knock_id,hallway_id,message_id,from_room,from_spirit,request_session,
    idempotency_key,request_digest,recipient_room,root_knock_id,turn_index,max_turns,status,
    claimed_by_room,claimed_by_spirit,claimed_by_session,lease_expires_at,created_at,expires_at,started_at,settled_at)
SELECT id,4100,message_id,'study','owl','watch',status,status,'garden',id,1,4,status,
       CASE WHEN claimed THEN 'garden' END,CASE WHEN claimed THEN 'fox' END,CASE WHEN claimed THEN 'dawn' END,
       CASE WHEN claimed THEN '2026-03-01 06:00:30Z'::timestamptz END,
       '2026-03-01 06:00Z','2026-03-01 06:02Z',
       CASE WHEN status='completed' THEN '2026-03-01 06:00:02Z'::timestamptz END,
       CASE WHEN status='expired' THEN '2026-03-01 06:02Z'::timestamptz ELSE '2026-03-01 06:00:10Z'::timestamptz END
FROM (VALUES ('40000000-0000-4000-8000-000000004111'::uuid,4111,'completed',true),
             ('40000000-0000-4000-8000-000000004112'::uuid,4112,'failed',true),
             ('40000000-0000-4000-8000-000000004113'::uuid,4113,'expired',false)) AS k(id,message_id,status,claimed);
