#!/bin/bash
# Runs the finished app without its window on the sample videos. usage: app/mac/test.sh   (after build.sh and samples/fetch.sh; needs ffmpeg)
set -euo pipefail
cd "$(dirname "$0")/../.."
run() { dist/Deflickerfy.app/Contents/MacOS/Deflickerfy --export "$@"; }
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }
about() { ffprobe -v error -select_streams "$2" -show_entries "stream=$3" -of csv=p=0 "$1" | tr -d '\n' | sed 's/,$//'; }
# how close to the clean version: SSIM over a small copy, 1 is the same
near() { ffmpeg -hide_banner -i "$1" -i "$2" -lavfi "[0]scale=160:90[a];[1]scale=160:90[b];[a][b]ssim" -f null - 2>&1 | sed -n 's/.*All:\([0-9.]*\).*/\1/p'; }
s=samples/data

[ "$(run $s/pan.mp4 "$tmp/pan.mp4")" = "75 of 75 frames corrected" ] || fail "pan was not corrected"
was=$(near $s/pan.mp4 $s/pan.clean.mp4); is=$(near "$tmp/pan.mp4" $s/pan.clean.mp4)
echo "pan: likeness to the clean version $was before, $is after"
awk "BEGIN { exit !($is > 0.97 && $is > $was) }" || fail "pan is not close enough to its clean version"

[ "$(run $s/pan.clean.mp4 "$tmp/clean.mov" hevc)" = "0 of 75 frames corrected" ] || fail "clean video was changed"
[ "$(about "$tmp/clean.mov" v:0 codec_name)" = hevc ] || fail "not hevc"

ffmpeg -v error -display_rotation 90 -i $s/grow-light.mp4 -c copy "$tmp/turned.mov"
run "$tmp/turned.mov" "$tmp/out.mov" prores --protect
[ "$(about "$tmp/out.mov" v:0 codec_name,width,height,nb_frames)" = prores,768,1024,120 ] || fail "wrong size, length or format"
[ "$(about "$tmp/out.mov" a:0 codec_name)" = aac ] || fail "the sound is gone"
ffprobe -v error -show_streams "$tmp/out.mov" | grep -q "rotation=90" || fail "it is not upright any more"

# HDR: ordinary white (75% of the HLG signal) must come out nearly white, not grey
ffmpeg -v error -f lavfi -i "color=gray:s=320x180:r=25:d=0.4,format=yuv420p10le,geq=lum=721:cb=512:cr=512,setparams=range=tv:colorspace=bt2020nc:color_primaries=bt2020:color_trc=arib-std-b67" \
  -c:v libx265 -x265-params log-level=error -tag:v hvc1 "$tmp/hdr.mov"
run "$tmp/hdr.mov" "$tmp/plain.mov"
level=$(ffmpeg -v error -i "$tmp/plain.mov" -frames:v 1 -vf scale=1:1 -pix_fmt gray -f rawvideo - | od -An -tu1 | tr -d ' ')
echo "hdr: white is $level of 255"
[ "$level" -gt 225 ] || fail "HDR video came out too dark"

echo no > "$tmp/notes.mp4"
if run "$tmp/notes.mp4" "$tmp/x.mp4" 2> "$tmp/said"; then fail "a text file was taken for a video"; fi
grep -q "could not be opened" "$tmp/said" || fail "it does not say what is wrong"
[ -z "$(ls "$tmp" | grep partial || true)" ] || fail "something was left behind"
echo "all good"
