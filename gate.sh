#!/usr/bin/env bash
# P3a joined green gate (spec §11 / T-12): Rust + frontend in one verdict.
set -euo pipefail
cd "$(dirname "$0")"

echo "== drover: tests ==";        cargo test --features telemetry --quiet
echo "== drover: clippy ==";       cargo clippy --all-targets --features telemetry -- -D warnings
echo "== drover: fmt ==";          cargo fmt --check
echo "== drover: lean build ==";   cargo build --no-default-features --features cli,tui --quiet
echo "== drover: lib-alone build =="; cargo build --no-default-features --quiet
echo "== gui crate: tests ==";     (cd gui/src-tauri && cargo test --quiet)
echo "== gui crate: clippy ==";    (cd gui/src-tauri && cargo clippy --all-targets -- -D warnings)
echo "== gui crate: fmt ==";       (cd gui/src-tauri && cargo fmt --check)
echo "== ui: vitest ==";           (cd gui/ui && npm test)
echo "== ui: vite build ==";       (cd gui/ui && npm run build)
echo "GATE GREEN"
