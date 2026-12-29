#!/usr/bin/env bash
# A back end in bash. Shows what it was given
env | jq -Rc --arg cwd "$PWD" --arg args "$*" -n '{rows: ([inputs | select(startswith("SHELL_TEST") or startswith("SECRET")) | {id: ., title: .}] + [{id: "cwd", title: $cwd}, {id: "args", title: $args}])}'
while IFS= read -r event; do printf '%s\n' "$event" >>/tmp/events; case $event in '{"pick"'*) echo '{"close":{}}' ;; esac; done
