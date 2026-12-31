#!/usr/bin/env bash
# 发布后自动检查（发布标准第 4 条，docs/PUBLISH-STANDARD.md）：
# 探真实线上官网通道，错了退出码非零并给修复指引，发布者当场修根因、
# 重新发布、再检查，循环到干净；修不好回滚上一版报用户。
#
# 用法：
#   scripts/post-deploy-check.sh                        # 查当前线上
#   scripts/post-deploy-check.sh --expect-version 0.1.24
#   OBS_SITE_BASE=https://… 换探针基址（自测假线上用）
#
# 零依赖（bash + curl）。登记册逐条探针见 docs/POST-DEPLOY-CHECKS.md。
set -uo pipefail

BASE="${OBS_SITE_BASE:-https://openbizstock.com}"
EXPECT_VERSION=""
while [ $# -gt 0 ]; do
  case "$1" in
    --expect-version) EXPECT_VERSION="${2:-}"; shift 2 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

fail=0
check() { # name, url, fix-hint
  local name="$1" url="$2" fix="$3" code
  code="$(curl -sL -o /dev/null -w '%{http_code}' --max-time 30 "$url" || echo 000)"
  if [ "$code" = "200" ]; then
    echo "[绿] $name  $url -> 200"
  else
    echo "[红] $name  $url -> $code" >&2
    echo "     修复指引：$fix" >&2
    fail=1
  fi
}

check "官网首页" "$BASE/" "官网 Worker 未部署或刚部署未生效：看 Cloudflare 部署输出，修根因后重发 site 通道"
check "官网中文页" "$BASE/zh/" "中文页缺失或路由坏了：查 site/ 部署内容与 Worker 路由"

# version.json：应用内更新通道的真相源
VJSON="$(curl -sL --max-time 30 "$BASE/version.json" || true)"
LIVE_VERSION="$(printf '%s' "$VJSON" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -1)"
if [ -n "$LIVE_VERSION" ]; then
  echo "[绿] version.json 可达，线上版本 = $LIVE_VERSION"
  if [ -n "$EXPECT_VERSION" ] && [ "$LIVE_VERSION" != "$EXPECT_VERSION" ]; then
    echo "[红] version.json 版本不符：期望 $EXPECT_VERSION，线上 $LIVE_VERSION" >&2
    echo "     修复指引：更新通道还指着旧版（或误指新版）：核对 site/ 的 version.json 与待发版本后重发 site 通道" >&2
    fail=1
  fi
else
  echo "[红] version.json 不可达或无 version 字段：$BASE/version.json" >&2
  echo "     修复指引：应用内更新通道断了，用户会停在旧版：查 Worker 的 /version.json 路由与返回体" >&2
  fail=1
fi

for p in windows mac android linux; do
  check "下载直链-$p" "$BASE/download/$p" "下载直链坏了：查 Worker 下载路由与最新 GitHub Release 资产是否齐全（四平台）"
done

if [ "$fail" -eq 0 ]; then
  echo "发后探活全绿（官网通道）。登记册逐条探针请继续按 docs/POST-DEPLOY-CHECKS.md 第二节跑完。"
else
  echo "发后探活有红项：修根因重发再查；修不好回滚上一版并报用户。" >&2
fi
exit "$fail"
