#!/usr/bin/env bash
# OpenBizStock 用户流程剧本（本机版，对应 CabinetX 的 test:flows 入口）：
# 自己起本机服务（临时库 + 演示种子数据），用真实 HTTP 像真人一样走完
# 「查库存 → AI 提议 → 真人确认落账」全链，并验权限红线。不连线上。
#
# 用法：
#   scripts/test-flows.sh            # 缺二进制时先 cargo build --release
#   OBS_BIN=/path/openbizstock scripts/test-flows.sh
#   OBS_FLOW_PORT=18787 scripts/test-flows.sh
#
# 核心不变式（单测层）由 cargo test --workspace 覆盖，见 docs/check-system.md；
# 本脚本只管端到端流程与通道权限，红了退出码非零并指明哪一步。
set -uo pipefail
cd "$(dirname "$0")/.."

BIN="${OBS_BIN:-target/release/openbizstock}"
if [ ! -x "$BIN" ]; then
  echo "未找到二进制，正在构建（cargo build --release -p stock-server）…"
  cargo build --release -p stock-server || { echo "[红] 构建失败"; exit 1; }
fi
BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")"

PORT="${OBS_FLOW_PORT:-18787}"
BASE="http://127.0.0.1:$PORT"
TMP="$(mktemp -d)"
DB="$TMP/flow.db"
SRV_PID=""
cleanup() {
  [ -n "$SRV_PID" ] && kill "$SRV_PID" 2>/dev/null
  rm -rf "$TMP"
}
trap cleanup EXIT

fail=0
step() { # name, ok(0/1), detail
  if [ "$2" -eq 0 ]; then echo "[绿] $1"; else echo "[红] $1  $3" >&2; fail=1; fi
}
jget() { python3 -c "import sys,json;d=json.load(sys.stdin);print(eval(sys.argv[1]))" "$1"; }
req() { # method, path, key, [json-body] -> body in $TMP/resp.json, code in $CODE
  local method="$1" path="$2" key="$3" body="${4:-}"
  local args=(-s -o "$TMP/resp.json" -w '%{http_code}' --max-time 15 -X "$method"
              -H "Authorization: Bearer $key" -H 'Content-Type: application/json')
  [ -n "$body" ] && args+=(-d "$body")
  CODE="$(curl "${args[@]}" "$BASE$path" || echo 000)"
}

# 1) 种子：临时库装演示数据，拿到管理员钥匙与 AI 钥匙
OBS_DB="$DB" "$BIN" seed > "$TMP/seed.json" 2> "$TMP/seed.err"
[ -s "$TMP/seed.json" ] && step "种子装入演示数据" 0 || step "种子装入演示数据" 1 "$(cat "$TMP/seed.err")"
ADMIN_KEY="$(jget "d['apiKey']" < "$TMP/seed.json")"
AI_KEY="$(jget "d['aiApiKey']" < "$TMP/seed.json")"
ORDER_ID="$(jget "d['demoOrderId']" < "$TMP/seed.json")"
PROPOSAL_ID="$(jget "d['demoProposalId']" < "$TMP/seed.json")"
WAREHOUSE_ID="$(jget "d['warehouseId']" < "$TMP/seed.json")"

# 2) 起服务并等健康检查
OBS_DB="$DB" PORT="$PORT" "$BIN" serve > "$TMP/serve.log" 2>&1 &
SRV_PID=$!
ok=1
for _ in $(seq 1 50); do
  if curl -s --max-time 2 "$BASE/health" | grep -q '"ok":true'; then ok=0; break; fi
  sleep 0.2
done
step "服务启动 /health" $ok "$(tail -3 "$TMP/serve.log")"

# 3) 管理员查库存：200 且有可承诺量字段
req GET /api/stock "$ADMIN_KEY"; OUT="$(cat "$TMP/resp.json")"
[ "$CODE" = "200" ] && printf '%s' "$OUT" | grep -q 'committable'
step "管理员查库存（含可承诺量）" $? "code=$CODE"

# 4) 演示订单可读且状态合法
req GET "/api/orders/$ORDER_ID" "$ADMIN_KEY"; OUT="$(cat "$TMP/resp.json")"
STATUS="$(printf '%s' "$OUT" | jget "d.get('status','')" 2>/dev/null)"
case "$STATUS" in draft|confirmed|shipped|received|completed) step "演示订单状态可读（$STATUS）" 0 ;; *) step "演示订单状态可读" 1 "status=$STATUS code=$CODE" ;; esac

# 5) 权限红线：坏钥匙 401；AI 钥匙直写库存 403；AI 钥匙确认提议 403
req GET /api/stock "bad-key-for-flow-test" > /dev/null
[ "$CODE" = "401" ]; step "坏钥匙被拒（401）" $?
req GET /api/skus "$ADMIN_KEY"; SKU_ID="$(jget "d[0]['id']" < "$TMP/resp.json")"
req POST /api/stock/adjust "$AI_KEY" "{\"skuId\":\"$SKU_ID\",\"warehouseId\":\"$WAREHOUSE_ID\",\"delta\":1,\"reason\":\"flow-test\"}" > /dev/null
[ "$CODE" = "403" ]; step "AI 钥匙直写库存被拒（403）" $? "code=$CODE"

# 6) AI 提议 → AI 不能自确认 → 管理员确认落账
req POST /api/proposals "$AI_KEY" "{\"type\":\"adjust_stock\",\"payload\":{\"skuId\":\"$SKU_ID\",\"warehouseId\":\"$WAREHOUSE_ID\",\"delta\":-1,\"reason\":\"flow-test proposal\"},\"idempotencyKey\":\"flow-test-001\"}"; OUT="$(cat "$TMP/resp.json")"
NEW_PID="$(printf '%s' "$OUT" | jget "d.get('id','')" 2>/dev/null)"
[ -n "$NEW_PID" ]; step "AI 提交提议（只提议）" $? "code=$CODE"
req POST "/api/proposals/$NEW_PID/approve" "$AI_KEY" > /dev/null
[ "$CODE" = "403" ]; step "AI 钥匙确认自己的提议被拒（403）" $? "code=$CODE"
req GET "/api/stock?skuId=$SKU_ID&warehouseId=$WAREHOUSE_ID" "$ADMIN_KEY"; BEFORE="$(jget "d[0]['on_hand']" < "$TMP/resp.json" 2>/dev/null)"
req POST "/api/proposals/$NEW_PID/approve" "$ADMIN_KEY" > /dev/null
[ "$CODE" = "200" ] || [ "$CODE" = "201" ]; step "管理员确认提议" $? "code=$CODE"
req GET "/api/stock?skuId=$SKU_ID&warehouseId=$WAREHOUSE_ID" "$ADMIN_KEY"; AFTER="$(jget "d[0]['on_hand']" < "$TMP/resp.json" 2>/dev/null)"
python3 -c "import sys; sys.exit(0 if abs((float('$BEFORE') - float('$AFTER')) - 1.0) < 1e-9 else 1)" 2>/dev/null
step "确认后库存按提议变动（$BEFORE → $AFTER）" $?

# 7) 种子自带的待确认提议仍在列表里（未被误确认）
req GET /api/proposals "$ADMIN_KEY"; OUT="$(cat "$TMP/resp.json")"
printf '%s' "$OUT" | grep -q "$PROPOSAL_ID"; step "演示待确认提议仍待确认" $?

if [ "$fail" -eq 0 ]; then echo "流程剧本全绿。"; else echo "流程剧本有红项，见上。" >&2; fi
exit "$fail"
