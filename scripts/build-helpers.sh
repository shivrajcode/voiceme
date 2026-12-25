#!/bin/sh
# Builds the two helper programs that ship inside the app.
set -e
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"
arch=$(uname -m); [ "$arch" = arm64 ] && arch=aarch64
target="$arch-apple-darwin"
out=src-tauri/binaries
mkdir -p "$out"
media="$out/voiceme-media-$target"
if [ ! -e "$media" ] || [ helpers/media.swift -nt "$media" ]; then
  swiftc -O -swift-version 5 -target "$(uname -m)-apple-macos15.0" helpers/media.swift -o "$media"
fi
cargo build --release -q -p voiceme-mp3
cp target/release/voiceme-mp3 "$out/voiceme-mp3-$target"
