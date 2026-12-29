#!/usr/bin/env bash
# A back end that also sends things the shell does not know
printf '%s\n' nonsense '{"unknown":{}}' '{"row":{"id":"x","title":"X","new":1}}'
while IFS= read -r event; do case $event in '{"pick"'*) printf '%s\n' "$event" >/tmp/sbx/event; echo '{"close":{}}' ;; esac; done
