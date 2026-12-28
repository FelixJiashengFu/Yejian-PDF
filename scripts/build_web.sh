#!/usr/bin/env bash
# Build the 页间 PDF web reader (iPad / browser) into an installable static site.
#
#   scripts/build_web.sh [out_dir]     (default: target/web)
#
# Needs the wasm32-unknown-unknown target and wasm-bindgen-cli matching the wasm-bindgen
# version in crates/yejian-web/Cargo.lock. Runs wasm-opt when it is installed.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/target/web}"
CRATE="$ROOT/crates/yejian-web"
VERSION="$(grep -m1 '^version' "$CRATE/Cargo.toml" | cut -d'"' -f2)"

cargo build --manifest-path "$CRATE/Cargo.toml" --release --locked --target wasm32-unknown-unknown ${YEJIAN_WEB_CARGO_FLAGS:-}
WASM="${CARGO_TARGET_DIR:-$CRATE/target}/wasm32-unknown-unknown/release/yejian-web.wasm"

rm -rf "$OUT" && mkdir -p "$OUT/icons"
wasm-bindgen --target web --no-typescript --out-dir "$OUT" "$WASM"
if command -v wasm-opt >/dev/null; then
  # Rust enables these wasm features by default; Safari 15+ supports all of them.
  wasm-opt -O2 --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals --enable-reference-types --enable-multivalue \
    "$OUT/yejian-web_bg.wasm" -o "$OUT/yejian-web_bg.opt.wasm" \
    && mv "$OUT/yejian-web_bg.opt.wasm" "$OUT/yejian-web_bg.wasm" \
    || echo "wasm-opt failed; keeping the unoptimised module"
fi

cp "$CRATE/web/index.html" "$CRATE/web/manifest.webmanifest" "$OUT/"
sed "s/__VERSION__/${VERSION}-$(date +%s)/" "$CRATE/web/sw.js" > "$OUT/sw.js"
cp "$ROOT/media/demo/nahan-luxun.pdf" "$OUT/"
mkdir -p "$OUT/pet"
cp "$ROOT"/crates/yejian-desktop/assets/pet/*.glb "$OUT/pet/"
python3 - "$ROOT/crates/yejian-desktop/assets/icon-1024.png" "$OUT/icons" <<'PY'
import sys
from PIL import Image
import json
import hashlib
from pathlib import Path
# wasm-bindgen emits hashed JavaScript modules for the browser controls.
# Cache them with the main module so the reader and pet work offline.
site = Path(sys.argv[2]).parent
worker = site / "sw.js"
modules = sorted(p.relative_to(site).as_posix() for p in (site / "snippets").rglob("*.js"))
models = sorted(p.relative_to(site).as_posix() for p in (site / "pet").glob("*.glb"))
revision = hashlib.sha256()
for name in ["nahan-luxun.pdf", *models]:
    revision.update(name.encode())
    revision.update((site / name).read_bytes())
source = worker.read_text().replace("__ASSET_REVISION__", revision.hexdigest()[:16])
for marker, entries in [("__BUNDLED_MODULES__", modules), ("__LAZY_MODELS__", models)]:
    source = source.replace(f"// {marker}", "\n  ".join(json.dumps(name) + "," for name in entries))
worker.write_text(source)
src, out = sys.argv[1], sys.argv[2]
im = Image.open(src).convert("RGBA")
for name, size in [("icon-192.png", 192), ("icon-512.png", 512)]:
    im.resize((size, size), Image.LANCZOS).save(f"{out}/{name}")
# iOS and Android maskable icons are full-bleed squares that the system rounds itself:
# crop to the tile and fill the transparent corners with the tile colour.
tile = im.crop((64, 64, 960, 960))
bg = Image.new("RGBA", tile.size, (244, 235, 218, 255))
bg.alpha_composite(tile)
full = bg.convert("RGB")
full.resize((180, 180), Image.LANCZOS).save(f"{out}/apple-touch-icon.png")
full.resize((512, 512), Image.LANCZOS).save(f"{out}/icon-maskable-512.png")
PY
cp "$ROOT/crates/yejian-desktop/assets/pet/LICENSE" "$OUT/MolAstria-LICENSE.txt"
cp "$ROOT/crates/yejian-desktop/assets/pet/TRADEMARKS.md" "$OUT/MolAstria-TRADEMARKS.md"
mkdir -p "$OUT/licenses"
cp "$ROOT"/crates/yejian-desktop/assets/fonts/Yejian*.txt "$OUT/licenses/"
touch "$OUT/.nojekyll"
echo "web reader ${VERSION} -> $OUT"
ls -la "$OUT"
