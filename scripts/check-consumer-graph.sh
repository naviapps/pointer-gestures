#!/bin/sh
set -eu

# Cargo resolves each fixture separately so optional features cannot hide leaks.
manifest=fixtures/consumers/rust/Cargo.toml
check_graph() {
  package=$1
  expected=$2
  raster=$3
  shift 3
  graph=$(cargo tree --manifest-path "$manifest" --package "$package" --target host-tuple --locked --offline --edges normal --prefix none --format '{p}|{f}' "$@")
  actual=$(printf '%s\n' "$graph" | awk '$1 ~ /^pointer-gesture-/ || $1 == "tiny-skia" || $1 == "objc2" || $1 == "windows-sys" {print $1}' | LC_ALL=C sort -u)
  expected=$(printf '%s\n' "$expected" | tr ' ' '\n' | LC_ALL=C sort)
  if [ "$actual" != "$expected" ]; then
    printf 'Unexpected %s dependency graph:\n%s\n' "$package" "$graph" >&2
    exit 1
  fi
  actual_raster=$(printf '%s\n' "$graph" | awk -F '|' '$1 ~ /^pointer-gesture-rendering v/ && $2 ~ /(^|,)raster(,|$)/ {print "raster"; exit}')
  if [ "$actual_raster" != "$raster" ]; then
    printf 'Unexpected rendering features in %s\n' "$package" >&2
    exit 1
  fi
}

case "$1" in
  portable)
    check_graph pointer-gestures-consumer 'pointer-gesture-recognition' ''
    check_graph pointer-gestures-consumer 'pointer-gesture-recognition pointer-gesture-rendering tiny-skia' raster --features raster
    check_graph pointer-gestures-rendering-consumer 'pointer-gesture-recognition pointer-gesture-rendering' ''
    ;;
  macos)
    check_graph pointer-gestures-macos-consumer 'pointer-gesture-macos-run-loop pointer-gesture-recognition pointer-gesture-recognition-macos pointer-gesture-rendering pointer-gesture-rendering-macos objc2' ''
    ;;
  *) exit 1 ;;
esac
