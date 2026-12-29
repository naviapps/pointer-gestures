#!/bin/sh
set -eu

revision=${1:?Provide a full committed SDK revision}
case "$revision" in
  *[!0-9a-f]* | '') exit 2 ;;
esac
[ "${#revision}" -eq 40 ]
[ "$(git rev-parse --verify "$revision^{commit}")" = "$revision" ]

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repository=https://github.com/naviapps/pointer-gestures.git
client="$work/client"
mkdir -p "$client"
git archive --format=tar "$revision:fixtures/consumers/rust" > "$work/client.tar"
tar -xf "$work/client.tar" -C "$client"
# Use the normal client with an immutable Git source in an external project.
sed "s|path = \"../../../crates/[^\"]*\"|git = \"$repository\", rev = \"$revision\"|g" "$client/Cargo.toml" > "$client/Cargo.toml.new"
mv "$client/Cargo.toml.new" "$client/Cargo.toml"
cargo generate-lockfile --manifest-path "$client/Cargo.toml"
grep -F "source = \"git+$repository?rev=$revision#$revision\"" "$client/Cargo.lock" >/dev/null
cargo run --manifest-path "$client/Cargo.toml" --locked -p pointer-gestures-consumer
cargo run --manifest-path "$client/Cargo.toml" --locked -p pointer-gestures-consumer --features raster
cargo run --manifest-path "$client/Cargo.toml" --locked -p pointer-gestures-rendering-consumer
case "$(uname -s)" in
  Darwin) cargo run --manifest-path "$client/Cargo.toml" --locked -p pointer-gestures-macos-consumer ;;
esac
