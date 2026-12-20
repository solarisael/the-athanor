-- 0052: Verified project admission bound to a worker lifecycle reservation.
--
-- Stored in a companion relation keyed by instance_id so migration 0034's
-- column-contract check on worker_lifecycle.instances stays intact. Absent row:
-- a reservation prepared without project admission (refused by the staged
-- worker gate at open).
--
-- Re-applicable against fresh state. A pre-existing relation must match the
-- column contract or this migration refuses loudly.

BEGIN;

DO $$
DECLARE
    expected_columns TEXT[] := ARRAY[
        'instance_id:text:required',
        'admission:jsonb:required'
    ];
    actual_columns TEXT[];
BEGIN
    IF to_regclass('worker_lifecycle.instances') IS NULL THEN
        RAISE EXCEPTION 'worker_lifecycle.instances is missing; apply 0034 first';
    END IF;

    IF to_regclass('worker_lifecycle.instance_admissions') IS NOT NULL THEN
        SELECT array_agg(
            format(
                '%s:%s:%s',
                a.attname,
                format_type(a.atttypid, a.atttypmod),
                CASE WHEN a.attnotnull THEN 'required' ELSE 'nullable' END
            )
            ORDER BY a.attnum
        )
        INTO actual_columns
        FROM pg_attribute a
        WHERE a.attrelid = 'worker_lifecycle.instance_admissions'::regclass
          AND a.attnum > 0
          AND NOT a.attisdropped;

        IF actual_columns IS DISTINCT FROM expected_columns THEN
            RAISE EXCEPTION
                'worker_lifecycle.instance_admissions exists with a different contract; expected %, found %',
                expected_columns,
                actual_columns;
        END IF;
    END IF;
END $$;

CREATE TABLE IF NOT EXISTS worker_lifecycle.instance_admissions (
    instance_id TEXT PRIMARY KEY
        REFERENCES worker_lifecycle.instances (instance_id) ON DELETE CASCADE,
    admission   JSONB NOT NULL
);

COMMIT;
