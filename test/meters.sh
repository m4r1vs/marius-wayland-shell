# Rings, signals, linked body parts, scan waves, and progress bars, for check.sh
part() {
  in_box '$1 menu pages meters'; sleep 0.5; shot meters
  ok "meters: menu opened with scan, parts, rings, signals, and progress" "$(state menu)" pages
  combo down; combo enter; sleep 0.3
  ok "meters: picking a row closes the demo" "$(state menu)" ""
}
