#!/usr/bin/env bash
# Invoked only inside sandbox-house.sh --exec. No credentials on argv or in test output.
set -euo pipefail
work=${SANDBOX_DIR:?}
export ATHANOR_URL=${SANDBOX_URL:?} ATHANOR_TOKEN=${SANDBOX_TOKEN:?}
export ATHANOR_ROOM=study ATHANOR_OPERATOR=reader
unset ATHANOR_PROJECT
# Goals, acceptance items and GIGA evidence have no door of their own. Settle the evidence
# in one transaction so the classifier cannot claim it first.
if [[ $SANDBOX_MODE == postgres ]]; then
    psql -Xq1 -v ON_ERROR_STOP=1 "${SANDBOX_PG_URL:?}" <<'SQL'
INSERT INTO docket_goals(slug,title,owner_room,status) VALUES ('door-shore','Light the shore','garden','active');
INSERT INTO docket_quests(goal_id,slug,title)
    SELECT goal_id,'door-lamp','Check the lamp' FROM docket_goals WHERE slug='door-shore';
INSERT INTO docket_items(quest_id,criterion) SELECT quest_id,'lit' FROM docket_quests WHERE slug='door-lamp';
UPDATE docket_quests SET state='offered', acceptance_digest=docket_policy_digest(quest_id) WHERE slug='door-lamp';
INSERT INTO giga_events(room,source_kind,capture_session,capture_key,payload)
VALUES ('study','conversation_window','doors','window',jsonb_build_array(jsonb_build_object(
    'id','turn-a','role','user','text','Blue sails','sha256',encode(digest('Blue sails','sha256'),'hex'))));
UPDATE giga_events SET queue_state='leased', attempts=1, lease_nonce=gen_random_uuid(),
    lease_until=now()+interval '1 minute' WHERE capture_session='doors';
UPDATE giga_events SET queue_state='done', lease_nonce=NULL, lease_until=NULL WHERE capture_session='doors';
INSERT INTO giga_candidates(room,event_id,summary,proof_ids)
    SELECT room,event_id,summary,ARRAY['turn-a'] FROM giga_events, unnest(ARRAY['first','second','third']) summary
    WHERE capture_session='doors';
SQL
fi
# Not exported: the tests reach the House only through its doors.
pg_url=$SANDBOX_PG_URL
unset DATABASE_URL NATS_URL SANDBOX_PG_URL SANDBOX_NATS_URL
export PULSE_ROOMS=study,garden PULSE_ASSETS=pulse PULSE_PORT=0
mkfifo "$work/listen"
"$CARGO_TARGET_DIR/debug/pulse-proxy" >"$work/listen" 2>"$work/proxy.log" &
proxy=$!
cleanup() {
    kill "$proxy" 2>/dev/null || true
    wait "$proxy" || true
}
trap cleanup EXIT
exec 5<"$work/listen"
IFS= read -rt 10 ready <&5
[[ $ready =~ ^PULSE_LISTEN=(127\.0\.0\.1:[0-9]+)$ ]]
export SANDBOX_PROXY_URL=http://${BASH_REMATCH[1]}

# No door returns lesson firing events, so compare the ledger with what live-ttsr.test.ts did
# across OMP executions. A blocked repeat inside the cooldown adds no row.
check_firing_ledger() {
    local first second main kitten_a kitten_b rows
    { read -r first && read -r second; } <"$work/live-ttsr-sessions" || return
    { read -r main && read -r kitten_a && read -r kitten_b; } <"$work/live-ttsr-turns" || return
    rows=$(psql -XqAt -v ON_ERROR_STOP=1 -v first="$first" -v second="$second" \
        -v main="$main" -v a="$kitten_a" -v b="$kitten_b" "$pg_url" <<'SQL'
SELECT l.slug, CASE e.session_id WHEN :'first' THEN 'first' WHEN :'second' THEN 'second'
       WHEN :'main' THEN 'main' WHEN :'a' THEN 'a' WHEN :'b' THEN 'b' END AS session,
       e.room, e.surface, e.tool_name, substring(e.path from '[^/]+$'), e.pattern_kind, e.matched_pattern, e.urgency, e.turn_seq
FROM lesson_trigger_events e JOIN lessons l ON l.id = e.lesson_id
WHERE l.slug LIKE 'live-ttsr-%' ORDER BY l.slug, session, e.id;
SQL
    ) || return
    diff -u --label expected --label ledger - <(printf '%s\n' "$rows") <<'ROWS'
live-ttsr-clock|a|study|tool|write|tidal-clock.sql|regex|tidal_epoch|remind|1
live-ttsr-clock|a|study|tool|write|tidal-clock.sql|regex|tidal_epoch|remind|4
live-ttsr-clock|b|study|tool|write|tidal-clock.sql|regex|tidal_epoch|remind|1
live-ttsr-clock|b|study|tool|write|tidal-clock.sql|regex|tidal_epoch|remind|4
live-ttsr-clock|main|study|tool|write|tidal-clock.sql|regex|tidal_epoch|remind|1
live-ttsr-clock|main|study|tool|write|tidal-clock.sql|regex|tidal_epoch|remind|4
live-ttsr-foam|first|study|tool|write|foam.wgsl|regex|\bfoam_passes\b|remind|1
live-ttsr-foam|second|study|tool|edit|depth.wgsl|regex|\bfoam_passes\b|remind|1
live-ttsr-lantern|first|study|tool|write|lantern.wgsl|regex|\bdoor_lantern_raw\b|block|1
live-ttsr-reef|first|study|tool|edit|reef.wgsl|regex|\bdiscard\s*;|block|1
live-ttsr-shoal|first|study|tool|edit|depth.wgsl|regex|\bdiscard\s*;|block|1
live-ttsr-shoal|second|study|tool|edit|depth.wgsl|regex|\bdiscard\s*;|block|1
live-ttsr-tables|a|study|tool|write|tidal-clock.sql|surface|sql|remind|1
live-ttsr-tables|b|study|tool|write|tidal-clock.sql|surface|sql|remind|1
live-ttsr-tables|main|study|tool|write|tidal-clock.sql|surface|sql|remind|1
ROWS
}

# Do not forward even failing test logs until checked for the actual credential.
status=0
{
    "$proxy_test" &&
    bash substrate/gate-proof.sh &&
    bun --no-env-file test --isolate --timeout 15000 ./adapters/core/tests ./adapters/house-mcp/tests \
        ./adapters/antigravity/tests ./adapters/omp/tests ./pulse/tests &&
    if [[ $SANDBOX_MODE == postgres ]]; then check_firing_ledger; fi
} >"$work/tests.log" 2>&1 || status=$?
cleanup
trap - EXIT
cat <&5 >>"$work/proxy.log"
if grep -Fq -f <(printf '%s\n' "$SANDBOX_TOKEN") "$work/proxy.log" "$work/tests.log"; then
    echo 'credential in proxy or door diagnostics' >&2
    exit 1
fi
cat "$work/proxy.log" "$work/tests.log"
exit "$status"
