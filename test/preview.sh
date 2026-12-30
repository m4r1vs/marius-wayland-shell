# Preview pane beside the list, pipeline steps, entries, and Alt+D/Alt+U scrolling, for check.sh
part() {
  selects() { in_box 'cat /tmp/sbx/events' | jq -r '.select // empty | .id'; }
  in_box '$1 menu pages preview'; sleep 0.7; shot preview
  ok "preview: initial row triggers select" "$(selects | head -1)" "mr:1"
  combo down 0.6; shot preview-next
  ok "preview: moving selection updates preview" "$(selects | tail -1)" "mr:2"
  combo alt+d 0.3; combo alt+u 0.3
  combo esc
}
