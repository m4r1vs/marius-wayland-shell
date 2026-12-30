# Chart, follow/select, diff marks, side-by-side before, and shortcut filtering, for check.sh
part() {
  selects() { in_box 'cat /tmp/sbx/events' | jq -r '.select // empty | .id'; }
  in_box '$1 menu pages chart'; sleep 0.5; shot chart
  ok "chart: initial selection is reported via select" "$(selects | head -1)" auto
  combo down 0.5; shot chart-warm
  ok "chart: moving selection updates follow" "$(selects | tail -1)" warm
  combo esc
  in_box '$1 menu pages diff'; sleep 0.5; shot diff
  combo enter 0.5; shot diff-compare
  combo esc
  in_box '$1 menu pages shortcut'; sleep 0.4
  combo enter; sleep 0.3
  ok "shortcut: first row is shortcut when empty" "$(in_box 'cat /tmp/sbx/events' | jq -r '.pick // empty | .id' | tail -1)" "recent:alpha"
  in_box '$1 menu pages shortcut'; sleep 0.4; key alp; combo enter; sleep 0.3
  ok "shortcut: hidden while searching" "$(in_box 'cat /tmp/sbx/events' | jq -r '.pick // empty | .id' | tail -1)" "alpha"
}
