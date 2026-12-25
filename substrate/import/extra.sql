-- Other programs share a real House database. The importer may count these tables, never read or refuse them.
CREATE TABLE discord_messages (id bigserial PRIMARY KEY, body text NOT NULL);
INSERT INTO discord_messages(body) VALUES ('hello'), ('hello'), ('goodbye');
CREATE TABLE gym_walk_ledger (day date);
CREATE TABLE "Bot State; DROP TABLE memories" (value text);
INSERT INTO "Bot State; DROP TABLE memories" VALUES ('idle');

-- One name also belongs to the House, in its own schema.
CREATE SCHEMA extra_schema;
CREATE TABLE extra_schema.notes (body text);
INSERT INTO extra_schema.notes VALUES ('milk'), ('rope');
CREATE TABLE extra_schema.memories (body text);
INSERT INTO extra_schema.memories VALUES ('not a House memory');

-- An ordinary SELECT on the parent would silently absorb unrelated rows.
CREATE TABLE extra_schema.experiment () INHERITS (public.threads);
INSERT INTO extra_schema.experiment (id,room,thread_key) VALUES (12001,'study','not a House thread');

-- Reading either relation raises an error, so neither has a count.
CREATE MATERIALIZED VIEW extra_schema.unbuilt AS TABLE extra_schema.notes WITH NO DATA;
CREATE FOREIGN DATA WRAPPER inert;
CREATE SERVER elsewhere FOREIGN DATA WRAPPER inert;
CREATE FOREIGN TABLE remote_feed (body text) SERVER elsewhere;
