#!/usr/bin/env bash
# Dependency direction gate: domain stays pure, cabinet pack never
# touches the store, app never depends on server/pack.
set -euo pipefail
fail=0
check() { # crate, forbidden patterns
  local crate="$1"; shift
  for pat in "$@"; do
    if grep -Eq "^$pat[[:space:]]*=" "crates/$crate/Cargo.toml"; then
      echo "FAIL: $crate must not depend on $pat" >&2; fail=1
    fi
  done
}
check stock-domain axum rusqlite rmcp tokio stock-app stock-store-sqlite stock-pack-cabinet stock-server
check stock-app axum rmcp tokio stock-store-sqlite stock-pack-cabinet stock-server
check stock-pack-cabinet rusqlite axum rmcp stock-store-sqlite stock-server
check stock-store-sqlite axum rmcp stock-pack-cabinet stock-server
[ "$fail" -eq 0 ] && echo "dependency direction ok"
exit "$fail"
