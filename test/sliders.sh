# Values that are moved, for check.sh: what the back end hears while keys and the mouse do it
part() {
  slides() { in_box 'cat /tmp/sbx/events' | jq -r '.slide // empty | "\(.id) \(.value | floor) \(.done // false)"'; }
  in_box '$1 menu pages sliders'; sleep 0.5; shot sliders
  combo right 0.05; combo right 0.05; combo right 0.6
  ok "slider: the keys go from step to step" "$(slides | tail -1)" "desk 75 true"
  ok "slider: it says once where it stays" "$(slides | grep true | sort | uniq -d | wc -l)" 0
  combo down 0.05; combo right 0.6; ok "slider: the next one has its own value" "$(slides | tail -1)" "shelf 35 true"; combo up
  combo shift+left; combo esc; sleep 0.3; ok "slider: the last value comes before the end" "$(slides | tail -1)" "desk 70 true"
  in_box '$1 menu pages sliders'; sleep 0.5; key au; combo right; ok "slider: a row without one leaves the arrows to the text" "$(slides | wc -l)" 0; combo esc
  in_box '$1 menu pages room-cards'; sleep 0.5; shot room-cards
  combo shift+right 0.6; ok "slider card: shift+right dims room" "$(slides | tail -1)" "r1 50 true"; combo esc
}
