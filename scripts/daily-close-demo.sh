#!/usr/bin/env bash
# Daily close demo (local only, fictional data): Mart slip in -> daily
# close built -> pushed to a local mock OpenBizBooks receiver.
#   tenant + FB SKUs -> POST /inbound/orders (real Mart slip fixture)
#   -> POST /api/integrations/books (mock endpoint, demo key)
#   -> POST /api/daily-closes {date: today UTC}
#   -> POST /api/daily-closes/{close_no}/send (mock returns a receipt)
#   -> re-send returns duplicate without a second HTTP push
# Outputs land in docs/verification/daily-close-20261230/ (override with
# OUTDIR). Usage: scripts/daily-close-demo.sh   (cargo + python3 required)
set -u
cd "$(dirname "$0")/.."
PORT="${PORT:-18790}"
MOCK_PORT="${MOCK_PORT:-18791}"
BASE="http://127.0.0.1:$PORT"
MOCK="http://127.0.0.1:$MOCK_PORT"
DB="$(mktemp -u /tmp/obs-daily-close-XXXX.db)"
SLIP="crates/stock-server/tests/fixtures/mart-slip-maple-bridge.json"
OUTDIR="${OUTDIR:-docs/verification/daily-close-20261230}"
mkdir -p "$OUTDIR"
LOG="$OUTDIR/transcript.log"
: > "$LOG"
STEP=0
FAIL=0
check() { # name condition
  STEP=$((STEP+1))
  if [ "$2" = "0" ]; then echo "PASS  $STEP. $1" | tee -a "$LOG"; else echo "FAIL  $STEP. $1" | tee -a "$LOG"; FAIL=1; fi
}
jqget() { python3 -c "import sys,json;d=json.load(sys.stdin);print(eval(sys.argv[1]))" "$1"; }

cargo build -p stock-server --bin openbizstock >/dev/null 2>&1 || { echo "build failed"; exit 1; }

# --- mock OpenBizBooks receiver: confirms receipt, dedups by key ---
MOCK_PY="$(mktemp /tmp/obs-mock-books-XXXX.py)"
cat > "$MOCK_PY" <<'PY'
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

seen = {}

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(n).decode()
        if self.path != "/api/inbound/daily-close":
            self.send_response(404); self.end_headers(); return
        payload = json.loads(body)
        key = payload["idempotency_key"]
        dup = key in seen
        if not dup:
            seen[key] = "mock-books-rcpt-0001"
        out = json.dumps({"ok": True, "receipt_id": seen[key], "duplicate": dup}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
PY
python3 "$MOCK_PY" "$MOCK_PORT" >/dev/null 2>&1 &
MOCK_PID=$!
OBS_DB="$DB" PORT=$PORT ./target/debug/openbizstock serve >/tmp/obs-daily-close-server.log 2>&1 &
SRV=$!
trap 'kill $SRV $MOCK_PID 2>/dev/null; rm -f "$DB" "$DB-wal" "$DB-shm" "$MOCK_PY"' EXIT
for i in $(seq 1 30); do curl -s "$BASE/health" >/dev/null 2>&1 && break; sleep 0.3; done
for i in $(seq 1 30); do curl -s "$MOCK/health" >/dev/null 2>&1 || break; sleep 0.2; done

DATE="$(date -u +%F)"
echo "== daily close demo, date (UTC) = $DATE ==" | tee -a "$LOG"

# --- provision tenant, warehouse, SKUs, opening stock (admin API) ---
TENANT=$(curl -s -X POST "$BASE/api/tenants" -H 'content-type: application/json' \
  -d '{"name":"Maple Bridge Market","adminName":"Admin"}')
ADMIN_KEY=$(echo "$TENANT" | jqget "d['apiKey']")
AUTH="authorization: Bearer $ADMIN_KEY"
curl -s -X POST "$BASE/api/config-profile" -H "$AUTH" -H 'content-type: application/json' \
  -d '{"region":"加拿大","currency":"CAD","taxName":"GST/HST"}' >/dev/null
WH=$(curl -s -X POST "$BASE/api/warehouses" -H "$AUTH" -H 'content-type: application/json' -d '{"name":"Main Warehouse"}' | jqget "d['id']")
for spec in "FB-3005:80" "FB-3002:10" "FB-3001:10"; do
  CODE="${spec%%:*}"; QTY="${spec##*:}"
  PID=$(curl -s -X POST "$BASE/api/products" -H "$AUTH" -H 'content-type: application/json' -d "{\"name\":\"$CODE\"}" | jqget "d['id']")
  SID=$(curl -s -X POST "$BASE/api/skus" -H "$AUTH" -H 'content-type: application/json' -d "{\"productId\":\"$PID\",\"code\":\"$CODE\"}" | jqget "d['id']")
  curl -s -X POST "$BASE/api/stock/adjust" -H "$AUTH" -H 'content-type: application/json' \
    -d "{\"skuId\":\"$SID\",\"warehouseId\":\"$WH\",\"delta\":$QTY,\"reason\":\"opening stock\"}" >/dev/null
done

# --- connect OpenBizBooks (mock). The demo key is write-only: the status
#     read-back must show apiKeyConfigured without the key itself. ---
CFG=$(curl -s -X POST "$BASE/api/integrations/books" -H "$AUTH" -H 'content-type: application/json' \
  -d "{\"endpoint\":\"$MOCK\",\"apiKey\":\"demo-books-key\"}")
echo "books config response: $CFG" | tee -a "$LOG"
[ "$(echo "$CFG" | jqget "d['apiKeyConfigured']")" = "True" ] && ! echo "$CFG" | grep -q "demo-books-key"
check "books config saved, key write-only (not echoed)" $?
STATUS=$(curl -s "$BASE/api/integrations/books" -H "$AUTH")
[ "$(echo "$STATUS" | jqget "d['apiKeyConfigured']")" = "True" ] && ! echo "$STATUS" | grep -q "demo-books-key"
check "books config status reads back without the key" $?

# --- feed one Mart slip (linked-run order: 4356 / 599 / 99 / 5054) ---
RESP=$(curl -s -X POST "$BASE/inbound/orders" -H 'content-type: application/json' -H "x-store-credential: $ADMIN_KEY" -d @"$SLIP")
echo "inbound response: $RESP" | tee -a "$LOG"
[ "$(echo "$RESP" | jqget "d['ok']")" = "True" ] && [ "$(echo "$RESP" | jqget "d['status']")" = "completed" ]
check "mart slip received as completed sales order" $?

# --- build the daily close ---
CLOSE=$(curl -s -X POST "$BASE/api/daily-closes" -H "$AUTH" -H 'content-type: application/json' -d "{\"date\":\"$DATE\"}")
echo "$CLOSE" | python3 -m json.tool > "$OUTDIR/daily-close.json"
CLOSE_NO=$(echo "$CLOSE" | jqget "d['close_no']")
echo "close_no: $CLOSE_NO" | tee -a "$LOG"
[ "$(echo "$CLOSE" | jqget "d['payload']['amounts']['goods_subtotal_cents']")" = "4356" ] \
  && [ "$(echo "$CLOSE" | jqget "d['payload']['amounts']['delivery_fee_cents']")" = "599" ] \
  && [ "$(echo "$CLOSE" | jqget "d['payload']['amounts']['tax_cents']")" = "99" ] \
  && [ "$(echo "$CLOSE" | jqget "d['payload']['amounts']['total_cents']")" = "5054" ]
check "daily close amounts: goods 4356 + delivery 599 + tax 99 = total 5054" $?

# --- push to the mock Books endpoint ---
SEND=$(curl -s -X POST "$BASE/api/daily-closes/$CLOSE_NO/send" -H "$AUTH")
echo "$SEND" | python3 -m json.tool > "$OUTDIR/send-result.json"
echo "send response: $SEND" | tee -a "$LOG"
[ "$(echo "$SEND" | jqget "d['ok']")" = "True" ] && [ "$(echo "$SEND" | jqget "d['receipt_id']")" = "mock-books-rcpt-0001" ]
check "push delivered, receipt mock-books-rcpt-0001" $?
DETAIL=$(curl -s "$BASE/api/daily-closes/$CLOSE_NO" -H "$AUTH")
[ "$(echo "$DETAIL" | jqget "d['status']")" = "sent" ]
check "close marked sent with receipt stored" $?

# --- re-send: already sent locally, no second push, duplicate reported ---
SEND2=$(curl -s -X POST "$BASE/api/daily-closes/$CLOSE_NO/send" -H "$AUTH")
echo "re-send response: $SEND2" | tee -a "$LOG"
[ "$(echo "$SEND2" | jqget "d['duplicate']")" = "True" ]
check "re-send reports duplicate without pushing again" $?

echo "daily close payload (docs/verification/daily-close-20261230/daily-close.json):" | tee -a "$LOG"
cat "$OUTDIR/daily-close.json" | tee -a "$LOG" >/dev/null
python3 -c "import json;d=json.load(open('$OUTDIR/daily-close.json'));print(json.dumps(d['payload'],ensure_ascii=False,indent=2))" | tee -a "$LOG"

[ "$FAIL" = "0" ] && echo "DEMO RESULT: ALL PASS" | tee -a "$LOG" || echo "DEMO RESULT: FAILURES" | tee -a "$LOG"
exit $FAIL
