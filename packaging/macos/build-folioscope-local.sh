#!/usr/bin/env bash
# Build Folioscope.app on your own Mac (Apple silicon or Intel) and open it.
#
#   packaging/macos/build-folioscope-local.sh            # this Mac's architecture
#   packaging/macos/build-folioscope-local.sh universal  # both architectures (slower)
#
# Needs: Xcode Command Line Tools (`xcode-select --install`) and Rust 1.95 or later
# (https://rustup.rs). The result is ad-hoc signed (fine on the Mac that built it; other Macs
# need the Gatekeeper "Open Anyway" step). Output: dist/release/folioscope-<version>-macos-<arch>.dmg
# and target/macos-package/Folioscope.app.
set -euo pipefail
cd "$(dirname "$0")/../.."
command -v cargo >/dev/null || { echo "Install Rust first: https://rustup.rs" >&2; exit 1; }
xcode-select -p >/dev/null 2>&1 || { echo "Install the Xcode Command Line Tools first: xcode-select --install" >&2; exit 1; }
case "${1:-native}" in
  universal) ARCH=universal; rustup target add aarch64-apple-darwin x86_64-apple-darwin ;;
  native) if [[ "$(uname -m)" == "arm64" ]]; then ARCH=aarch64; T=aarch64-apple-darwin; else ARCH=x86_64; T=x86_64-apple-darwin; fi; rustup target add "$T" ;;
  *) echo "usage: $0 [universal]" >&2; exit 2 ;;
esac
packaging/macos/package.sh --arch "$ARCH"
echo
echo "Built: target/macos-package/Folioscope.app and dist/release/"
open target/macos-package/Folioscope.app || true
