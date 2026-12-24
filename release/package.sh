#!/usr/bin/env bash
# This script builds the program and writes `dist/rattle-analyzer-TARGET.tar.gz` with its notices.
# Its argument is the target, for example `release/package.sh x86_64-unknown-linux-gnu`.
# It must have `cargo about` in `PATH`.
set -euo pipefail
cd "$(dirname "$0")/.."
target="${1:?give a target}"
name="rattle-analyzer-$target"
output="${CARGO_TARGET_DIR:-target}"
folder="$output/package/$name"

cargo build --locked --release --target "$target"

rm -rf "$folder"
mkdir -p "$folder/licenses/antt" "$folder/licenses/rust" dist
cp "$output/$target/release/rattle-analyzer" README.md CHANGELOG.md LICENSE-MIT LICENSE-APACHE "$folder"

# The crates of crates.io. The crates of AnTT have no license in their manifests, thus the
# subsequent step adds their notices. A message about a different crate is an error.
cargo about generate --locked --target "$target" -c release/about.toml \
  -o "$folder/licenses/crates.txt" release/about.hbs 2> "$output/package/about.log" ||
  { cat "$output/package/about.log" >&2; exit 1; }
if grep -E "WARN|ERROR" "$output/package/about.log" | grep -vE "(crate|for) 'antt-"; then
  echo "package.sh: a crate has no correct license" >&2
  exit 1
fi

# The license of AnTT, its notices and the licenses that these notices use.
manifest="$(cargo metadata --locked --format-version 1 |
  python3 -Ic 'import json, sys; print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"] == "antt-cli"))')"
antt="${manifest%/crates/*}"
cp "$antt/LICENSE" "$antt/NOTICE.md" "$folder/licenses/antt"
cp "$antt/../NOTICE" "$folder/licenses/antt/NOTICE-RATTLE"
(cd "$antt" && find third_party -maxdepth 2 -type f \
  \( -name 'LICENSE*' -o -name 'LICENCE*' -o -name 'NOTICE*' -o -name 'COPYRIGHT*' \) -print0 |
  tar -cf - --null -T -) | tar -xf - -C "$folder/licenses/antt"

# The standard library of Rust is a part of each program.
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$folder/licenses/rust"

tar -czf "dist/$name.tar.gz" -C "$output/package" "$name"
echo "dist/$name.tar.gz"
