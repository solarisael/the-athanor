#!/usr/bin/env bash
# Invoked only inside sandbox-house.sh --exec. No credentials on argv or in test output.
set -euo pipefail
work=${SANDBOX_DIR:?}
export ATHANOR_URL=${SANDBOX_URL:?} ATHANOR_TOKEN=${SANDBOX_TOKEN:?}
export ATHANOR_ROOM=study ATHANOR_OPERATOR=reader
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

# Do not forward even failing test logs until checked for the actual credential.
status=0
{
    "$proxy_test" &&
    bun --no-env-file test --isolate --timeout 15000 ./adapters/core/tests ./adapters/house-mcp/tests \
        ./adapters/antigravity/tests ./adapters/omp/tests ./pulse/tests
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
