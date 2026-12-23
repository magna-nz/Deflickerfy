#!/bin/sh
# Downloads the sample videos into samples/data and checks that they arrived whole.
# usage: samples/fetch.sh
set -eu
cd "$(dirname "$0")"
base=${DEFLICKERFY_SAMPLES_URL:-https://github.com/magna-nz/Deflickerfy/releases/download/samples-v1}
mkdir -p data
check() { if command -v sha256sum >/dev/null; then sha256sum -c -; else shasum -a 256 -c -; fi; }
while read -r sum name; do
  if [ -f "data/$name" ] && echo "$sum  data/$name" | check >/dev/null 2>&1; then continue; fi
  echo "getting $name"
  curl -fsSL --retry 3 -o "data/$name.partial" "$base/$name"
  mv "data/$name.partial" "data/$name"
  echo "$sum  data/$name" | check >/dev/null || { echo "$name did not arrive whole" >&2; rm "data/$name"; exit 1; }
done < SHA256SUMS
echo "samples are in samples/data"
