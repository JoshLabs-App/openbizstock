#!/usr/bin/env bash
# OpenBizMart -> OpenBizStock inbound e2e (local only).
# Boots the real openbizstock binary on a throwaway DB, provisions a
# tenant + the sample store's SKUs, then pushes the real Mart outbound
# slip (tests/fixtures/mart-slip-maple-bridge.json, produced by Mart's
# own toOutboundSlip) through POST /inbound/orders and checks:
#   auth (401 no/wrong credential, 403 read-only key), first receive,
#   on-hand deduction 80 -> 78 with zero reservation, idempotent replay,
#   and GET /stock in the flat shape Mart's pullStock consumes.
# Usage: scripts/mart-inbound-e2e.sh   (cargo required on PATH)
set -u
cd "$(dirname "$0")/.."
PORT="${PORT:-18789}"
BASE="http://127.0.0.1:$PORT"
DB="$(mktemp -u /tmp/obs-mart-e2e-XXXX.db)"
SLIP="crates/stock-server/tests/fixtures/mart-slip-maple-bridge.json"
STEP=0
FAIL=0
check() { # name condition
  STEP=$((STEP+1))
  if [ "$2" = "0" ]; then echo "PASS  $STEP. $1"; else echo "FAIL  $STEP. $1"; FAIL=1; fi
}
jqget() { python3 -c "import sys,json;d=json.load(sys.stdin);print(eval(sys.argv[1]))" "$1"; }

cargo build -p stock-server --bin openbizstock >/dev/null 2>&1 || { echo "build failed"; exit 1; }
OBS_DB="$DB" PORT=$PORT ./target/debug/openbizstock serve >/tmp/obs-mart-e2e-server.log 2>&1 &
SRV=$!
trap 'kill $SRV 2>/dev/null; rm -f "$DB" "$DB-wal" "$DB-shm"' EXIT
for i in $(seq 1 30); do curl -s "$BASE/health" >/dev/null 2>&1 && break; sleep 0.3; done

# --- provision tenant, warehouse, SKUs, opening stock (admin API) ---
TENANT=$(curl -s -X POST "$BASE/api/tenants" -H 'content-type: application/json' \
  -d '{"name":"Maple Bridge Market","adminName":"Admin"}')
ADMIN_KEY=$(echo "$TENANT" | jqget "d['apiKey']")
AUTH="authorization: Bearer $ADMIN_KEY"
WH=$(curl -s -X POST "$BASE/api/warehouses" -H "$AUTH" -H 'content-type: application/json' -d '{"name":"Main Warehouse"}' | jqget "d['id']")
for spec in "FB-3005:80" "FB-3002:10" "FB-3001:10"; do
  CODE="${spec%%:*}"; QTY="${spec##*:}"
  PID=$(curl -s -X POST "$BASE/api/products" -H "$AUTH" -H 'content-type: application/json' -d "{\"name\":\"$CODE\"}" | jqget "d['id']")
  SID=$(curl -s -X POST "$BASE/api/skus" -H "$AUTH" -H 'content-type: application/json' -d "{\"productId\":\"$PID\",\"code\":\"$CODE\"}" | jqget "d['id']")
  curl -s -X POST "$BASE/api/stock/adjust" -H "$AUTH" -H 'content-type: application/json' \
    -d "{\"skuId\":\"$SID\",\"warehouseId\":\"$WH\",\"delta\":$QTY,\"reason\":\"opening stock\"}" >/dev/null
  [ "$CODE" = "FB-3005" ] && SKU3005="$SID"
done
RO_KEY=$(curl -s -X POST "$BASE/api/api-keys" -H "$AUTH" -H 'content-type: application/json' \
  -d '{"name":"mart-readonly","scopes":["read"]}' | jqget "d['apiKey']")

stock3005() { curl -s "$BASE/api/stock?skuId=$SKU3005" -H "$AUTH" | jqget "str(d[0]['on_hand'])+'/'+str(d[0]['reserved'])"; }
[ "$(stock3005)" = "80.0/0.0" ]; check "opening stock FB-3005 = 80, reserved 0" $?

# --- auth gates on the inbound surface ---
CODE=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$BASE/inbound/orders" -H 'content-type: application/json' -d @"$SLIP")
[ "$CODE" = "401" ]; check "no credential -> 401" $?
CODE=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$BASE/inbound/orders" -H 'content-type: application/json' -H 'x-store-credential: wrong-key' -d @"$SLIP")
[ "$CODE" = "401" ]; check "wrong credential -> 401" $?
CODE=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$BASE/inbound/orders" -H 'content-type: application/json' -H "x-store-credential: $RO_KEY" -d @"$SLIP")
[ "$CODE" = "403" ]; check "read-only credential -> 403 (write scope required)" $?

# --- first receive ---
RESP=$(curl -s -X POST "$BASE/inbound/orders" -H 'content-type: application/json' -H "x-store-credential: $ADMIN_KEY" -d @"$SLIP")
echo "  receive response: $RESP"
[ "$(echo "$RESP" | jqget "d['ok']")" = "True" ] && [ "$(echo "$RESP" | jqget "d['dedup']")" = "False" ] \
  && [ "$(echo "$RESP" | jqget "d['status']")" = "completed" ] && [ "$(echo "$RESP" | jqget "d['orderNo']")" = "OBM-20261229-E2EMB1" ]
check "first receive: ok, dedup=false, status=completed" $?
[ "$(stock3005)" = "78.0/0.0" ]; check "FB-3005 on_hand 80 -> 78, reserved stays 0" $?

# --- replay: same slip again, must dedup and deduct nothing ---
RESP2=$(curl -s -X POST "$BASE/inbound/orders" -H 'content-type: application/json' -H "x-store-credential: $ADMIN_KEY" -d @"$SLIP")
echo "  replay response: $RESP2"
[ "$(echo "$RESP2" | jqget "d['dedup']")" = "True" ] && [ "$(echo "$RESP2" | jqget "d['orderId']")" = "$(echo "$RESP" | jqget "d['orderId']")" ]
check "replay: dedup=true, same order id" $?
[ "$(stock3005)" = "78.0/0.0" ]; check "replay: stock unchanged (78)" $?
N=$(curl -s "$BASE/api/orders?type=sales" -H "$AUTH" | jqget "len(d)")
[ "$N" = "1" ]; check "exactly one sales order in store system" $?

# --- GET /stock in Mart pullStock shape ---
LEVELS=$(curl -s "$BASE/stock" -H "x-store-credential: $ADMIN_KEY")
echo "  /stock response: $LEVELS"
[ "$(echo "$LEVELS" | jqget "[r['qty'] for r in d if r['sku']=='FB-3005'][0]")" = "78.0" ]
check "GET /stock returns FB-3005 qty 78 for Mart pullStock" $?

[ "$FAIL" = "0" ] && echo "E2E RESULT: ALL PASS" || echo "E2E RESULT: FAILURES"
exit $FAIL
