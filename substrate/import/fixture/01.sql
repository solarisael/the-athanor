INSERT INTO units (path, display_name, created_at) VALUES
    ('library', 'Library', '2024-01-01T00:00Z'),
    ('library.east', 'East wing', '2024-01-02T00:00Z');

INSERT INTO operators (key, display_name, unit, rank, created_at) VALUES
    ('reader', 'Reader', 'library.east', 3, '2024-01-03T00:00Z'),
    ('legacy-unassigned-1', 'Archivist', 'library', 1, '2024-01-03T00:00Z');

INSERT INTO spirits (room, spirit, operator, summoned_by, summoned_at, retired_at) VALUES
    ('study', 'Keeper', 'reader', 'reader', '2024-02-01T00:00Z', NULL),
    ('garden', 'Gardener', 'former', 'reader', '2024-02-02T00:00Z', '2024-03-01T00:00Z');

INSERT INTO spirit_texts (room, spirit, kind, revision, body, sha256, written_by, created_at)
SELECT 'study', occupant, 'identity', revision, body, encode(sha256(convert_to(body, 'UTF8')), 'hex'), 'reader', written::timestamptz
FROM (VALUES
    ('Keeper', 10, 'Current identity', '2024-02-05T00:00Z'),
    ('Keeper', 2, 'Earlier identity', '2024-02-06T00:00Z'),
    ('Prior', 11, 'Different occupant', '2024-02-07T00:00Z')
) AS texts(occupant, revision, body, written);

INSERT INTO room_settings (room_key, key, value, updated_at) VALUES
    ('study', 'recall', '{"enabled":false,"limit":4}', '2024-02-07T00:00Z'),
    ('house', 'archive', '"commons"', '2024-02-08T00:00Z'),
    ('legacy-house-1', 'archive', 'null', '2024-02-09T00:00Z'),
    ('legacy-room-1', 'archive', 'false', '2024-02-10T00:00Z');

INSERT INTO spellbook_pages (scope, page, updated_at) VALUES
    ('house', '{"spells":["light","wind"]}', '2024-02-10T00:00Z'),
    ('study', '{"spells":[]}', '2024-02-11T00:00Z');
