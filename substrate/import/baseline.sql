-- Same pre-install reference set as verify_organs.sh, before any organ adds tables.
CREATE SCHEMA proof;
CREATE TABLE proof.v1_tables AS
    SELECT oid AS id FROM pg_class WHERE relnamespace='public'::regnamespace AND relkind='r';
CREATE VIEW proof.current_guards AS
    SELECT t.tgrelid::regclass::text AS relation, pg_get_triggerdef(t.oid) AS definition,
           pg_get_functiondef(t.tgfoid) AS implementation
    FROM pg_trigger t JOIN proof.v1_tables v ON t.tgrelid=v.id
    WHERE NOT t.tgisinternal AND t.tgenabled='O'
    UNION ALL
    SELECT c.conrelid::regclass::text, pg_get_constraintdef(c.oid), NULL
    FROM pg_constraint c JOIN proof.v1_tables v ON c.conrelid=v.id
    WHERE c.convalidated;
CREATE TABLE proof.baseline AS TABLE proof.current_guards;
