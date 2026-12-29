#!/usr/bin/env bash
# Made up clipboard history: 300 entries with text of all kinds, colors and pictures
[ ! -e "$CLIPHIST_DB_PATH" ] || exit 0
words=(lorem ipsum dolor "\"quoted\"" 'back\slash' größe 日本語 "https://example.org/a?b=c&d=%20" '{"json":1}' '<b>tag</b>' '$HOME' "it's" 🎉)
for i in {1..288}; do
  text=""; for ((j = 0; j < 2 + i * 7 % 60; j++)); do text+="${words[(i * 3 + j * j) % ${#words[@]}]}"; ((j % 9 == 8 && i % 3 == 0)) && text+=$'\n' || text+=" "; done
  printf '%s %s' "$i" "$text" | cliphist store
  case $i in 285) printf '#DBE99B' ;; 280) printf '#81913f' ;; 270) printf '[[ binary data that is text' ;; *) false ;; esac | cliphist store || true
  ((i % 24 != 0)) || magick -size "$((800 + i / 24 % 4 * 700))x900" "plasma:hsl($((i * 9)),60%,50%)-hsl($((i * 9 + 90)),60%,70%)" png:- | cliphist store
done
