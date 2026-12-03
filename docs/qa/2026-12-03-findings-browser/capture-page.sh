#!/bin/bash
set -euo pipefail
cd /home/sprite/diskloom-findings-qa-20261203
export DISPLAY=:100
name="$1"
w=$(cat native-window.id)
import -window "$w" "$name.png"
magick "$name.png" -resize 900x650 -quality 48 "/tmp/diskloom-findings-$name.jpg"
identify -format '%f %wx%h\n' "$name.png"
wc -c "/tmp/diskloom-findings-$name.jpg"
