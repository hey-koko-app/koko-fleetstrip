#!/bin/bash
# Draws docs/images/backgrounds-dark.webp and -light.webp, the four seasons
# moving behind a few widgets, for the READMEs.
#
# Needs ffmpeg and img2webp (brew install ffmpeg webp), and a release build:
#
#   cargo build --release && scripts/seasons-pictures.sh
set -euo pipefail
cd "$(dirname "$0")/.."

fleetstrip=${CARGO_TARGET_DIR:-target}/release/fleetstrip
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

# Eight seconds at the pace FleetStrip shows them, eight pictures a second, and
# one second more, which fades into the first so that the end meets the beginning.
last=71
for look in dark light; do
  for season in spring summer autumn winter; do
    for i in $(seq 0 $last); do
      at=$(awk "BEGIN { print 40 + $i / 8 }")
      printf '%s\0' "$out/$look-$season-$(printf %03d "$i").png" demo-seasons --lang en --appearance $look --background $season --at "$at" --scale 0.375
    done
  done
done | xargs -0 -n 12 -P "$(getconf _NPROCESSORS_ONLN)" "$fleetstrip" snapshot > /dev/null

join() {
  local look=$1
  # The four, one under the other, with a little room between them.
  ffmpeg -v error $(for s in spring summer autumn winter; do echo -framerate 8 -i "$out/$look-$s-%03d.png"; done) -filter_complex "
    [0]format=rgba,pad=iw:ih+6:0:0:black@0[a];[1]format=rgba,pad=iw:ih+6:0:0:black@0[b];[2]format=rgba,pad=iw:ih+6:0:0:black@0[c];[3]format=rgba[d];
    [a][b][c][d]vstack=inputs=4,split=3[x][y][z];
    [x]trim=start_frame=64:end_frame=72,setpts=PTS-STARTPTS[end];
    [y]trim=start_frame=0:end_frame=8,setpts=PTS-STARTPTS[start];
    [z]trim=start_frame=8:end_frame=64,setpts=PTS-STARTPTS[rest];
    [end][start]blend=all_expr='A+(B-A)*(N+1)/9'[met];
    [met][rest]concat" "$out/$look-all-%03d.png"
  img2webp -loop 0 -lossy -q 70 -m 4 -d 125 "$out/$look"-all-*.png -o "docs/images/backgrounds-$look.webp" > /dev/null
}
join dark & dark=$!
join light
wait $dark
ls -l docs/images/backgrounds-*.webp
