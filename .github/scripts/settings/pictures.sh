#!/usr/bin/env bash
# Opens the settings app of Linux or macOS with two made-up distributions, and takes pictures of
# its window. It fails when the app ends or shows no window.
#
#   pictures.sh <folder with the app, which gets a stand-in for dsl> <folder of the pictures>
#
# On Linux it needs a display, as xvfb-run gives one, and a session bus.
set -euo pipefail

folder="$(cd "$1" && pwd)"
mkdir -p "$2"
pictures="$(cd "$2" && pwd)"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

printf '#!/bin/sh\ncat "%s"\ncat >/dev/null\n' "$here/two.json" > "$folder/dsl"
chmod +x "$folder/dsl"

if [ "$(uname)" = Darwin ]; then
  "$folder/DSX Settings.app/Contents/MacOS/DsxSettings" &
  app=$!
  sleep 10
  kill -0 "$app"
  screencapture -x "$pictures/page.png"
else
  "$folder/dsx-settings" &
  app=$!
  timeout 60 xdotool search --sync --onlyvisible --name "DSX Settings"
  sleep 3
  import -window root "$pictures/list.png"
  # The first system in the list.
  xdotool mousemove 380 115 click 1
  sleep 3
  import -window root "$pictures/page.png"
  kill -0 "$app"
fi
kill "$app"
