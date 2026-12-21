#!/bin/bash
# Prepare the same local Parakeet engine as Haste Dev for arm64 Simulator.
# No model or native library goes into a device build.
set -euo pipefail
cd "$(dirname "$0")/.."
model=${1:-target/haste-dev/data/models/parakeet-unified-en-0.6b-Q8_0.gguf}
if [[ ! -f "$model" ]]; then
    echo 'Download Haste Voice in Haste Dev, or pass the path to the Q8_0 GGUF.' >&2
    exit 1
fi
out="$PWD/target/ios-voice"
mkdir -p "$out"
cp -c "$model" "$out/model.tmp" || cp "$model" "$out/model.tmp"
if [[ $(shasum -a 256 "$out/model.tmp" | cut -d' ' -f1) != 4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795 ]]; then
    rm "$out/model.tmp"
    echo 'Expected Parakeet Unified English Q8_0 from Haste Voice.' >&2
    exit 1
fi
mv "$out/model.tmp" "$out/model.gguf"
manifest=$(cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin | jq -er '.packages[] | select(.name == "transcribe-cpp-sys") | .manifest_path')
src=$(dirname "$manifest")
build="$out/build-$(basename "$src")"
cmake -S "$src" -B "$build" -DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_SYSROOT=iphonesimulator \
    -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=27.1 -DCMAKE_BUILD_TYPE=Release \
    -DTRANSCRIBE_BUILD_TESTS=OFF -DTRANSCRIBE_BUILD_EXAMPLES=OFF -DTRANSCRIBE_INSTALL=OFF \
    -DTRANSCRIBE_METAL=OFF -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF
cmake --build "$build" --target transcribe --parallel "$(sysctl -n hw.ncpu)"
# Keep the archives separate: ggml and the model families reuse object names.
while IFS= read -r archive; do
    ln -sf "$archive" "$out/$(basename "$archive")"
done < <(find "$build" \( -name 'libtranscribe.a' -o -name 'libggml*.a' \))
ln -sfn "$src/include" "$out/include"
printf '#include "include/transcribe.h"\n#define HASTE_SIM_MODEL %s\n' "$(jq -Rn --arg path "$out/model.gguf" '$path')" > "$out/HasteVoice.h"
cat > "$out/module.modulemap" <<'EOF'
module HasteVoice {
    header "HasteVoice.h"
    link "transcribe"
    link "ggml"
    link "ggml-base"
    link "ggml-cpu"
    link "c++"
    link "z"
    link framework "Accelerate"
    export *
}
EOF
