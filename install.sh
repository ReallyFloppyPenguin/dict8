#!/bin/sh
# Builds dict8, fetches the speech model and installs both for the current user.
#   ./install.sh              install
#   ./install.sh --autostart  also start dict8 when you log in
set -eu
cd "$(dirname "$0")"

for t in cargo curl tar bzip2 sha256sum parecord; do
    command -v "$t" >/dev/null || { echo "missing: $t" >&2; exit 1; }
done

bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}/dict8"
name=sherpa-onnx-moonshine-base-en-quantized-2026-02-27
url="https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/$name.tar.bz2"

if [ ! -d "$data/model" ]; then
    echo "Downloading speech model (111 MB)..."
    mkdir -p "$data"
    tmp=$(mktemp -d "$data/.download.XXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    curl -fL --progress-bar "$url" -o "$tmp/model.tar.bz2"
    mkdir "$tmp/model"
    tar xjf "$tmp/model.tar.bz2" -C "$tmp/model" --strip-components=1
    (cd "$tmp/model" && sha256sum --quiet -c -) <<'SUMS'
d9d7b333af34bc552580576ddcf248a1c6c839e0d3b43b09afb9376ed009899d  decoder_model_merged.ort
7c66495948d0d08ec1af454cd4b5514862ae6511e94712a60e6d83eaec8dc8cf  encoder_model.ort
2870d843e14c1e187bf1913a521562a63b53933814bd7f2145120468f494a049  tokens.txt
SUMS
    mv "$tmp/model" "$data/model"
fi

cargo build --release --locked
mkdir -p "$bin"
install -m755 target/release/dict8 "$bin/dict8"

if [ "${1:-}" = "--autostart" ]; then
    auto="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
    mkdir -p "$auto"
    printf '[Desktop Entry]\nType=Application\nName=dict8\nExec="%s"\n' "$bin/dict8" > "$auto/dict8.desktop"
fi
echo "Installed $bin/dict8"
