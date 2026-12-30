# Shared editorial GTK4 Markdown renderer (preview pane + text body), for check.sh
part() {
  local d=$W/sandbox/run/$box/rt/pictures; mkdir -p "$d"
  magick -size 256x160 xc:'#d9774b' -fill '#fffcf0' -draw 'circle 128,80 128,28' "$d/face.png"
  in_box '$1 menu pages markdown-preview'; sleep 0.8; shot markdown-preview
  ok "markdown-preview: opened with preview" "$(state menu)" pages
  combo alt+d 0.4; shot markdown-preview-scrolled
  combo down 0.6; shot markdown-preview-de
  combo esc
  in_box '$1 menu pages markdown-text'; sleep 0.7; shot markdown-text
  ok "markdown-text: opened wide text body" "$(state menu)" pages
  combo esc
}
