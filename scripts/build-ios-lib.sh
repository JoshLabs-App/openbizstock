#!/bin/bash
# Build the Rust embedded server as a static library for the iOS shell
# and stage it (plus the C header) into ios/Frameworks/.
# Run by the Xcode "Build Rust static library" phase; also runnable by
# hand on the Mac: scripts/build-ios-lib.sh [iphonesimulator|iphoneos]
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PLATFORM_NAME="${1:-${PLATFORM_NAME:-iphonesimulator}}"
if [ "$PLATFORM_NAME" = "iphonesimulator" ]; then
  TARGET="aarch64-apple-ios-sim"
else
  TARGET="aarch64-apple-ios"
fi
cd "$ROOT"
# C dependencies (aws-lc, sqlite) must target the same iOS floor as the app.
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-15.0}"
cargo build --release -p stock-ios-bridge --target "$TARGET"
mkdir -p ios/Frameworks
cp "target/$TARGET/release/libstock_ios_bridge.a" ios/Frameworks/
cp crates/stock-ios-bridge/include/stock_ios_bridge.h ios/Frameworks/
echo "staged ios/Frameworks/libstock_ios_bridge.a ($TARGET)"
