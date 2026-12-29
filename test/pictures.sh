#!/usr/bin/env bash
# Made up clipboard history with pictures like those that people copy, between text: a window, a chart, a photo, a
# logo, and shapes that are hard to fit. CLIP=test/pictures.sh test/try.sh uses it
[ ! -e "$CLIPHIST_DB_PATH" ] || exit 0
d=$(mktemp -d); cd "$d" || exit; trap 'rm -r "$d"' EXIT
font=$(fc-match -f '%{file}' sans-serif); m() { magick -font "$font" "$@"; }
lines() { # X Y COUNT STEP COLOR WIDTHS…: lines of text, as bars
  local x=$1 y=$2 n=$3 step=$4 color=$5 i; shift 5; local w=("$@"); printf -- "fill %s " "$color"
  for ((i = 0; i < n; i++)); do printf 'roundrectangle %d,%d %d,%d 5,5 ' "$x" $((y + i * step)) $((x + w[i % ${#w[@]}])) $((y + i * step + 13)); done; }
# A window of an editor, 1600x1000
m -size 1600x1000 xc:'#1e2030' -draw "fill #181926 rectangle 0,0 1600,56 rectangle 0,56 330,1000 fill #ed8796 circle 36,28 46,28 fill #eed49f circle 70,28 80,28 fill #a6da95 circle 104,28 114,28 fill #363a4f roundrectangle 16,150 314,190 10,10" \
  -draw "$(lines 40 100 16 44 '#6e738d' 180 220 140 200 160)" -draw "$(lines 380 100 20 42 '#494d64' 30)" \
  -draw "$(lines 440 100 20 42 '#c6a0f6' 90 130 70 110)" -draw "$(lines 590 100 20 42 '#8aadf4' 240 180 320 150 280)" -draw "$(lines 950 100 20 42 '#a6da95' 210 90 330 0 160)" editor.png
# A chart, 1400x800
m -size 1400x800 xc:white -draw "stroke #e3e3e8 stroke-width 3 line 110,170 1340,170 line 110,310 1340,310 line 110,450 1340,450 line 110,590 1340,590" \
  -fill '#24242c' -pointsize 46 -annotate +110+90 'Requests per day' -fill '#4c6ef5' \
  -draw "$(x=150; for h in 180 240 210 320 300 390 360 450 520 480; do printf 'roundrectangle %d,%d %d,720 12,12 ' $x $((720 - h)) $((x + 76)); x=$((x + 120)); done)" \
  -fill none -stroke '#f76707' -strokewidth 9 -draw "polyline 188,600 308,560 428,570 548,470 668,480 788,400 908,410 1028,310 1148,250 1268,220" chart.png
# A photo of hills in the evening, 3000x2000
m -size 750x500 gradient:'#33467c'-'#ffb27a' -fill '#fff1c9' -draw 'circle 520,265 520,225' -blur 0x3 \
  -fill '#8a5a78' -draw "path 'M 0,340 C 120,250 210,300 300,330 S 480,250 750,350 L 750,500 L 0,500 Z'" -fill '#553f63' -draw "path 'M 0,400 C 160,320 260,400 400,390 S 640,330 750,410 L 750,500 L 0,500 Z'" \
  -fill '#2a2440' -draw "path 'M 0,450 C 200,400 350,470 500,440 S 700,430 750,460 L 750,500 L 0,500 Z'" -blur 0x0.8 -resize 400% -attenuate 0.15 +noise Gaussian -quality 90 photo.jpg
# A dark logo without a background, 1200x400
m -size 1200x400 xc:none -fill '#1b1b2f' -draw 'roundrectangle 60,80 300,320 70,70' -fill '#ff6b4a' -draw 'circle 180,200 180,140' -fill '#1b1b2f' -pointsize 170 -annotate +360+260 'acme labs' logo.png
# A light one, 512x512
m -size 512x512 xc:none -fill none -stroke white -strokewidth 40 -draw 'circle 256,256 256,60' -draw 'polyline 160,262 232,334 360,184' light.png
m -size 2900x200 xc:'#fbfbfd' -fill '#24242c' -pointsize 84 -annotate +60+130 'error: could not find `libexample` in the search path, did you mean `libsample`? Run with --verbose for more' wide.png
m -size 300x2400 xc:'#f4f4f8' -draw "$(for i in {0..11}; do printf 'fill hsl(%d,65%%,62%%) roundrectangle 24,%d 276,%d 18,18 ' $((i * 30)) $((24 + i * 198)) $((132 + i * 198)); done)" -draw "$(lines 24 150 24 99 '#b9b9c6' 200 0 150 0)" tall.png
m -size 24x24 xc:none -fill '#e03131' -draw 'circle 12,12 12,2' -fill white -draw 'rectangle 11,6 13,13 rectangle 11,16 13,18' tiny.png
m -size 160x90 xc:'#0ca678' -fill white -pointsize 34 -gravity center -annotate 0 'Save' small.png
put() { cliphist store <"$1"; }; say() { printf '%s' "$1" | cliphist store; }
# The last one is on top
put small.png; put light.png; say 'cargo build --release && test/check.sh'; put tiny.png; put tall.png
say 'https://m3.material.io/components/lists/specs'; put wide.png; put logo.png
say $'Dear all,\nthe room is booked for Thursday at ten. Bring the numbers of last month, please.\nSee you there'; put photo.jpg
put chart.png
say 'nix flake update hey && git commit -am "flake: update"'; put editor.png
