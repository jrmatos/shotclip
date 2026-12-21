#!/bin/sh
# Install shotclip from the latest GitHub release:
#   curl -fsSL https://raw.githubusercontent.com/jrmatos/shotclip/main/install.sh | sh
set -eu
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  *) echo "shotclip: no prebuilt binary for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
url="https://github.com/jrmatos/shotclip/releases/latest/download/shotclip-$target"
echo "downloading $url"
curl -fsSL -o "$tmp/shotclip" "$url"
chmod +x "$tmp/shotclip"
"$tmp/shotclip" install
