DO $$
BEGIN
    IF NOT EXISTS (
        SELECT FROM operators o JOIN units u USING (unit_key)
        JOIN units root ON root.path @> u.path AND root.path = 'library'::ltree
        WHERE o.operator_key = 'reader' AND o.display_name = 'Reader' AND o.elevation = 3
          AND o.created_at = '2024-01-03T00:00Z' AND u.path = 'library.east'::ltree
          AND u.label = 'East wing' AND u.created_at = '2024-01-02T00:00Z'
    ) THEN RAISE EXCEPTION 'reader lost unit hierarchy or rank'; END IF;

    IF NOT EXISTS (
        SELECT FROM spirits WHERE room = 'study' AND spirit_name = 'Keeper' AND operator_key = 'reader'
          AND status = 'active' AND retired_at IS NULL AND created_at = '2024-02-01T00:00Z'
    ) OR NOT EXISTS (
        SELECT FROM spirits JOIN operators USING (operator_key)
        WHERE room = 'garden' AND spirit_name = 'Gardener' AND status = 'retired'
          AND spirits.created_at = '2024-02-02T00:00Z' AND retired_at = '2024-03-01T00:00Z'
          AND operator_key = 'former' AND unit_key IS NULL AND elevation = 0
    ) THEN RAISE EXCEPTION 'spirit ownership or retirement changed'; END IF;

    IF (SELECT array_agg(body ORDER BY id) FROM spirit_texts WHERE room = 'study' AND doc_kind = 'identity')
          IS DISTINCT FROM ARRAY['Earlier identity', 'Current identity']
       OR NOT EXISTS (SELECT FROM spirit_texts WHERE room = 'study' AND doc_kind <> 'identity' AND body = 'Different occupant')
       OR EXISTS (SELECT FROM spirit_texts WHERE sha256 <> encode(sha256(convert_to(body, 'UTF8')), 'hex'))
       OR NOT EXISTS (SELECT FROM spirit_texts WHERE body = 'Current identity' AND created_at = '2024-02-05T00:00Z')
    THEN RAISE EXCEPTION 'spirit text history, ownership or digest changed'; END IF;

    IF NOT EXISTS (
        SELECT FROM room_settings JOIN spirits USING (room) JOIN operators USING (operator_key)
        WHERE key = 'archive' AND value_json = '"commons"' AND room_settings.updated_at = '2024-02-08T00:00Z'
          AND room NOT IN ('house', 'all', 'legacy-house-1') AND status = 'retired'
          AND unit_key IS NULL AND elevation = 0 AND operator_key <> 'former'
    ) OR NOT EXISTS (
        SELECT FROM room_settings WHERE room = 'legacy-house-1' AND key = 'archive' AND value_json = 'null'::jsonb
    ) OR NOT EXISTS (
        SELECT FROM room_settings WHERE room = 'legacy-room-1' AND key = 'archive' AND value_json = 'false'::jsonb
    ) OR NOT EXISTS (
        SELECT FROM room_settings WHERE room = 'study' AND key = 'recall' AND updated_at = '2024-02-07T00:00Z'
          AND value_json = '{"enabled":false,"limit":4}'
    ) THEN RAISE EXCEPTION 'room settings lost JSON types or reserved bridge collided'; END IF;

    IF NOT EXISTS (
        SELECT FROM spellbook_pages WHERE scope_key = 'house' AND body_json = '{"spells":["light","wind"]}'
          AND updated_at = '2024-02-10T00:00Z'
    ) OR NOT EXISTS (
        SELECT FROM spellbook_pages WHERE scope_key = 'study' AND body_json = '{"spells":[]}'
    ) THEN RAISE EXCEPTION 'spellbook scope or page changed'; END IF;
END $$;
