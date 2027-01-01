# Protocol, draft 4

One daemon on one end, everything else on the other. The library `wayland-shell-protocol` in `protocol/` has the same messages as Rust types, and its test reads every example below.

- **Lines of JSON**, UTF-8, on the socket and on the pipes of back ends. A message is an object with one key, its name. At most 1 MiB for each.
- **Socket** `$XDG_RUNTIME_DIR/wayland-shell.sock`, only for its user.
- **Unknown messages and fields are skipped**, and an unknown word such as a new `layout` becomes the default, so a daemon from before a rebuild works with newer programs. `v` only goes up when that is not enough.
- **Paths, never pictures.** 30 pictures of 200 KiB took 11 ms as base64 and 0.1 ms as files.
- **Scripts write JSON with `jq`**, never with `printf`: one call for all rows is as fast as today's rows and escapes everything.

## The first line of a connection says what it wants

```json
{"menu": {"v": 1, "name": "ask", "args": ["42"], "env": {"HEY_COMPUTER_PROJECT": "nix"}, "cwd": "/home/me", "pid": 123}}
{"open": {"v": 1, "view": {"id": "pick", "placeholder": "SSH"}}}
{"get": {}}
{"watch": {}}
{"refresh": {"item": "caffeinate"}}
{"dnd": {"by": "game-mode", "on": true}}
{"lock": {}}
{"close": {}}
```

| | |
|---|---|
| `menu` | the daemon opens a registered menu and runs its back end. The connection only gets `opened` and `closed` |
| `open` | the program on this connection is the back end, for a list from a script |
| `get`, `watch` | one `states`, or one for each change |
| `refresh` | an item of the bar has something new |
| `dnd` | do not disturb is on while anyone wants it. Each one only takes back its own wish |
| `lock` | there is no message to unlock, on purpose |
| `close` | close the menu that is open, for a program that needs the keyboard itself. The answer is `ok`, two frames after the window gave it up, or at once if no menu is open. The menu gets `cancelled` |

```json
{"opened": {"v": 1, "features": ["list", "grid", "tiles", "prompt", "secret", "multi", "search", "query", "hint", "body", "other-when", "set", "section", "pictures", "wide", "value", "states", "note", "buttons", "level", "parts", "scan", "slider", "progress", "colors", "follow", "chart", "marks", "before", "shortcut", "preview", "steps", "markdown"]}}
{"closed": {"reason": "picked"}}
{"states": {"locked": false, "dnd": true, "menu": "bluetooth"}}
{"ok": {}}
{"error": {"text": "there is no menu blutooth"}}
```

- `closed` comes two frames after the window gave up the keyboard, so a paste arrives in the window below. Reasons: `picked`, `cancelled`, `replaced`, `locked`, `unsupported`, `error`.
- No menu opens while the session is locked, or if the compositor does not say. One that is open closes when it gets locked. `states` has no `locked` then, and callers have to treat that and a failed `get` as locked.
- A request that the daemon does not know gets an `error`.
- `features` says what this shell can do beyond draft 1, so that a back end can choose another way with an older one: a word for each addition below.
- `closed` is about the window, not about the program behind it, which may still work on something.
- Opening the menu that is open closes it, as a second press of its key does. With arguments or variables of the caller it replaces the open one, unless they are the same. Any other menu replaces it too.

## Menus

`search`, `clipboard`, `emoji`, `power`, `ssh`, `bluetooth` and `wifi` are built in. Others are programs in `~/.config/wayland-shell/menus.json`, which is read at each opening and written by the Home Manager module, see PLUGINS.md:

```text
{"ask": {"run": ["/nix/store/…/menu-ask"], "env": ["HEY_COMPUTER_*"], "view": {"id": "main", "placeholder": "Ask Computer…"}}}
```

- The socket can only start what is registered here. A menu with the name of a built in one replaces it.
- `env` names the variables a menu gets from the caller. All others stay out.
- `view` is there before the program has started. With `busy` the window opens at once, otherwise it waits up to 40 ms for the first rows, also if the program first sends a view with the same `id`. One that has no rows sends `done`, so the window does not wait for them.
- A back end writes to its output and reads events from its input. When the window closes it gets `closed` and its input ends; it may still finish its work. When it ends, the window closes.

## From the back end

```json
{"view": {"id": "main", "columns": 2, "placeholder": "Device or Action…", "status": "2 connected", "busy": true, "select": "device:AA", "icon": {"name": "bluetooth"}}}
{"view": {"id": "password", "layout": "prompt", "parent": "main", "input": "secret", "placeholder": "Password for Café"}}
{"view": {"id": "clipboard", "lines": 8, "accent": "tertiary", "sort": "none", "empty": "Nothing was copied yet", "actions": [{"id": "paste", "label": "Paste"}, {"id": "delete", "label": "Delete", "key": "alt+x", "confirm": "Delete?", "danger": true}]}}
{"row": {"id": "device:AA", "title": "Headphones", "hint": "Connected · 80%", "icon": {"name": "headphones"}, "state": ["active"]}}
{"row": {"id": "notes.desktop", "title": "Notes", "icon": {"app": "notes"}, "weight": 0.8}}
{"rows": [{"id": "c1", "title": "#DBE99B", "icon": {"color": "#DBE99B"}}, {"id": "p1", "title": "3 MiB png", "image": "/run/user/1000/thumb.png"}]}
{"update": {"id": "device:AA", "hint": "Connected · 79%"}}
{"remove": ["device:BB"]}
{"set": [{"id": "device:AA", "title": "Headphones", "hint": "Connected", "state": ["active"], "section": "Devices"}, {"id": "power", "title": "Power", "section": "Switches"}]}
{"clear": {}}
{"done": {}}
{"error": {"text": "Could not connect to MX Keys"}}
{"note": {"text": "Connected"}}
{"close": {}}
```

**A view** with a new `id` is a new page. The same `id` changes the page in place and keeps rows, text and selection. Going back to a page brings its text and selection back.

| Field | |
|---|---|
| `layout` | `list`, `grid`, `tiles`, `buttons`, `text`, `prompt`; `columns` for the first four. A `grid` only shows the `icon` of its rows, such as an emoji, and has 10 columns if nothing else is said. `text` shows no rows, `text` is for a page to read |
| `lines` | how many lines a title may have. Rows are then as high as their text. Tiles stay as high as they are and have room for two |
| `width` | `normal` or `wide`, for pictures or several columns with long titles. A text never changes the width of the window: `status`, `hint`, `error` and the like wrap or are cut |
| `accent` | `primary`, `secondary`, `tertiary`, or `off` for something that is turned off |
| `input` | `filter`: the shell searches, and the back end only gets the text with a `pick`. `query`: the back end searches and gets each change of the text, also what was typed before if the page with this `id` had another `input` until now. `text`, `secret`: to submit. `none`: nothing can be typed, Backspace always goes back |
| `search` | what the shell searches: `all`, or `title` for only titles and `keywords`, see below |
| `sort` | `match` or `none`, while searching |
| `query` | puts this text into the field, `""` empties it. Without it the text stays |
| `hint` | a quiet second line in the field |
| `other` | an action for text that is no row, see below |
| `parent` | the page before this one. Esc, and Backspace in an empty field, send `back`, see below |
| `multi` | Tab marks rows. Everywhere it goes to the next one, and Shift+Tab to the one before |
| `empty` | shown if the page has no rows at all. Nothing is shown if there are some and none of them matches |
| `select` | the row to select. If it is not there yet, as soon as it comes, unless the user has moved meanwhile |
| `busy`, `scan`, `follow`, `preview`, `actions` | progress, scanning waves around the search icon, send `select` as selection moves, preview pane beside the list (implies `follow` with throttling), actions for all rows without their own |
| `status` | something worth knowing on the right of the search field, such as `2 connected`. Nothing if it is not set |
| `body` | a block to read above the rows, see below |
| `title`, `text`, `placeholder`, `icon` | content. `icon` is in the field, a `path` in its full height |

A page that is left loses its rows. After `back`, send its view and rows again.

**Esc is one step back.** It first takes back a question (`confirm`), then sends `back` on a page with a `parent`, also if there is text in the field, and otherwise closes the window. It also closes it on the page that the menu has opened with, even if that has a `parent`: whoever opens a page directly does not come from there. That is the page that is there when the user first picks or submits something. If the back end does not show another page after `back`, the next Esc closes the window, so nobody is held up.

**A row** has `id` (required), `title`, `subtitle`, `hint`, `keywords` (searched, not shown), `icon`, `image`, `state` (`active`, `urgent`, `disabled`), `value`, `section`, `actions` and `weight`. All text is plain. A row with a known `id` replaces it in its place, which is also how `keywords` and `section` change, as `update` does not have them. An `icon` is a `name` from our own table (a glyph here, an SF Symbol on macOS), an `app` icon, a `path`, a `text` such as an emoji, or a `color`.

`weight` says how much a row is used, from 0 (or not set) to 1. While searching with `sort` `match`, it decides between rows that match at the start of a word, and a row with a high one can come before a better match without one, but never before a row whose whole title was typed. Without a text, rows stay in the order in which they were sent.

**Left and Right** move the cursor in the text. At its ends they move the selection, if there are several columns, and also after another key has moved that.

**The first action is Enter.** Others have a key, and the shell shows those of the selected row at the bottom with their keys. `confirm` asks on the first press or click and runs on the second, `danger` puts both in the color of errors. The question goes away when another row is selected, also if that happens because its row is gone. Holding a key counts as one press, so it never answers itself.

**What is searched** is the title, subtitle, hint and `keywords` of a row. If hints are values or states, typing `on` or `45` would find the wrong row. `search` `title` leaves them out. Each word then also has to be there as it was typed, while `all` with `sort` `match` takes letters that are only somewhere in a title (`ffx`) as well, after all others:

```json
{"view":{"id":"main","placeholder":"Night Light…","search":"title"}}
```

**Text in the field.** `query` sets it, without an event `query` for it, and the shell searches with it at once. `hint` is one line under the text. It says what the field understands or what the question is about:

```json
{"view":{"id":"q7","parent":"q6","input":"query","query":"42 "}}
{"view":{"id":"main","input":"query","placeholder":"Ask a Question…","hint":"Wolfram|Alpha first, then Computer · start with . to ask Computer directly"}}
```

**A `body`** has a `caption` above, the `text`, a `detail` below, an `icon` on the left, whose tile is `active`, `urgent` or neither (`state`), optional `parts` (several items side by side, each with an `icon`, `title`, `text`, `state` and `link` to the previous one: `none`, `open`, `busy`, `done`, `failed`), an optional `progress` line (`0..=1`, or negative while indeterminate), an optional `chart` (a `line` of `0..=1` points over time, `now` in `0..=1`, and labeled `marks`), optional diff `marks` (`added`, `removed` byte ranges in `text`), an optional `before` body shown beside `text` for side-by-side comparison, and optional `markdown: true` (rendered with the shared native GTK4 editorial Markdown renderer, with optional allowlisted `images` map for local files). The `size` of the text depends on its length (`auto`), or is `small` or `large`; `mono` is for the output of a program. Plain text that is too long scrolls, and of more than 1000 lines or 20 000 characters only the first are drawn:

```json
{"view":{"id":"q3","parent":"main","input":"query","body":{"caption":"distance to the moon","text":"384 400 km","detail":"Wolfram|Alpha"}}}
{"view":{"id":"s:42","parent":"main","search":"title","body":{"icon":{"name":"schedule"},"state":"active","text":"Morning brief","caption":"Schedule","detail":"Every weekday at 07:30 · next in 9 h"}}}
{"view":{"id":"doctor","parent":"main","layout":"text","input":"none","body":{"caption":"Radio doctor","text":"awdl0: up\nchannel 6","mono":true}}}
{"view":{"id":"net","parent":"main","scan":true,"body":{"parts":[{"icon":{"name":"laptop"},"title":"This PC","state":"active"},{"icon":{"name":"wifi-4","level":{"value":0.8,"form":"signal"}},"title":"Home","text":"Strong","state":"active","link":"done"},{"icon":{"name":"web"},"title":"Internet","state":"active","link":"busy"}]}}}
{"view":{"id":"send","parent":"main","body":{"caption":"Sending","text":"report.pdf","progress":0.45}}}
{"view":{"id":"night","follow":true,"body":{"caption":"Night Light","text":"4200 K","chart":{"line":[0.2,0.5,1.0,1.0,0.6,0.2],"now":0.6,"marks":[{"at":0.2,"text":"06:00"},{"at":0.6,"text":"Now","strong":true},{"at":0.9,"text":"22:00"}]}}}}
{"view":{"id":"diff","body":{"caption":"Polished","text":"we didnt saw did not see any errors","marks":[{"from":3,"to":12,"mark":"removed"},{"from":13,"to":24,"mark":"added"}]}}}
{"view":{"id":"compare","body":{"caption":"German","text":"Hallo Welt","before":{"caption":"Original","text":"Hello world"}}}}
```

**Levels, sliders, progress and multi-color icons.** An `icon` may carry a `level` (`value` in `0..=1`, `form` `ring` around the icon or `signal` in its place, `low` for error color) or `colors` (a palette gradient on the icon shape). A row may also carry `level` at its end, `progress` below its title, or a `slider` (`value`, `min`, `max`, `step`, `unit`, `least`, `label`) moved with arrows (or Shift+arrows on multi-column cards) and pointer dragging, emitting `slide` events:

```json
{"row":{"id":"buds","title":"Headphones","icon":{"name":"headphones","level":{"value":0.18,"low":true}},"level":{"value":0.7,"form":"signal"}}}
{"row":{"id":"desk","title":"Desk Lamp","icon":{"name":"light-on","colors":["#ffd27d","#ff8a4c"]},"slider":{"value":60.0,"unit":"%","least":"Off","label":"Brightness"}}}
{"row":{"id":"file:1","title":"notes.pdf","progress":0.6}}
{"slide":{"view":"room","id":"desk","value":75.0,"done":true}}
```

**Preview pane and pipeline steps.** With `preview: true` on a `view`, the shell widens to show a pane beside the list (when the monitor has room) and sends `select` events as the selection changes, throttled while a key is held. The back end replies with `preview` (`caption`, `title`, `facts`, `image`, `entries`, `text`, `markdown`, `mono`, `find`, `images`). `images` is an explicit allowlist mapping Markdown image references to local file paths; the shell never reads unlisted paths or fetches network URLs. `Alt+D` and `Alt+U` scroll the preview pane. A row may also carry `steps` (small status shapes for pipeline stages) and `entries` in a preview show live job status and elapsed time:

```json
{"view":{"id":"mrs","preview":true,"placeholder":"Merge Requests…"}}
{"row":{"id":"mr:1","title":"Fix build","subtitle":"app · !12","steps":[{"state":"done","label":"build"},{"state":"running","label":"test"},{"state":"failed","label":"lint"}]}}
{"preview":{"id":"mr:1","caption":"Pipeline #42","title":"Fix build","facts":[{"label":"Branch","value":"fix-build"}],"entries":[{"title":"build","state":"done","hint":"0:32","section":"Build"},{"title":"lint","state":"failed","hint":"0:14","section":"Test"}],"text":"error: unused variable","mono":true,"find":["unused"]}}
{"view":{"id":"answer","layout":"text","input":"none","body":{"caption":"Answer","text":"# Hello\n\nWith **Markdown** and `code`.","markdown":true}}}
```

**Text that is no row.** Without `when`, `other` runs if nothing matches. With `always` the text is a row of its own after those that match, with `label` as its hint, and Ctrl+Enter picks it whatever is selected. With `number` that row comes first if the text is a number such as `10`, `-3`, `2.5` or `45 %`; other text is as without `when`. The `pick` has an empty `id`, the action's `id` and the text in `query`:

```json
{"view":{"id":"folder","search":"title","placeholder":"Select Folder…","other":{"id":"path","label":"Use this path","when":"always","icon":{"name":"folder"}}}}
{"view":{"id":"room:1","search":"title","other":{"id":"level","label":"Set brightness","when":"number"}}}
```

**All rows at once.** `rows` adds at the end. `set` makes these the rows of the page, in this order and in one frame. The selection stays on its row, or next to where it was if that is gone. Typed text is only selected if nothing else matches or the user has gone there, and in the first case it makes way for a row that does match.

```json
{"set":[{"id":"aa","title":"Headphones","hint":"Connected","state":["active"],"section":"Paired"},{"id":"bb","title":"Keyboard","section":"Paired"}]}
```

**The best match comes first.** New text selects the first row again. On a page with `input` `query` the selection waits for the rows of that text, but no longer than a quarter of a second and not if a key needs it. On a page with `input` `query` it also stays on the first one with each `set`, until the user moves the selection or uses a row, so rows in their order are enough and `select` is not needed.

**Sections.** Where the `section` of a row is another one than that of the row before, its name is a heading. The shell does not sort by it, and while searching with `sort` `match` there are no headings.

**Tiles.** With an `image` a tile is the picture, 16:9, with the title under it. Send small files, about 688 × 388, not the originals. A row can come without one and get it with `update`. With a `value` a tile shows that large, with the icon in the corner, title and subtitle below. In a list, `value` takes the place of the hint if there is none.

```json
{"view":{"id":"main","layout":"tiles","columns":3,"width":"wide","search":"title","placeholder":"Select a Wallpaper…"}}
{"row":{"id":"dunes.jpg","title":"dunes","image":"/tmp/example/thumbs/dunes.jpg"}}
{"row":{"id":"room:2","title":"Kitchen","subtitle":"Relax","value":"45 %","icon":{"name":"light-on"},"state":["active"]}}
```

**Buttons** are for a few large things to do, such as those of a power menu: squares with a large `icon` and the title below. The selected one becomes a cookie, and those that are `active` have another color. With one or two `columns` they are lower and as wide as the window, for the answers to a question.

**States.** `active`, `urgent` and `disabled`; `busy` has a spinner and ignores Enter; `quiet` stands back behind the others; `pinned` has a pin after its title; `shortcut` is a second copy of a row (such as recently used items) and is hidden while searching.

**Errors and notes.** An `error` stays until the user tries something again (`pick`, `submit`), another page, a `note`, or an empty one. A `note` is a success. It goes away after 2.5 s or with the next key. Of both, 12 lines or 1200 characters are shown at most.

```json
{"note":{"text":"Pinned"}}
{"error":{"text":""}}
```

## To the back end

```json
{"pick": {"view": "main", "id": "device:AA", "action": "open", "query": "head"}}
{"pick": {"view": "emoji", "id": "😀", "ids": ["😀", "🎉"], "action": "open"}}
{"query": {"view": "calc", "text": "12 * 7"}}
{"select": {"view": "night", "id": "warm"}}
{"submit": {"view": "password", "text": "correct horse"}}
{"back": {"view": "password"}}
```

The window stays open until `close`. `query` comes at most every 50 ms and always has the last text. Secrets only travel through the pipe, never through arguments or logs.

## The command

```text
wayland-shell menu NAME [ARG]…      pick [OPTION]…      run PROGRAM [ARG]…
wayland-shell get | watch | refresh ITEM | dnd NAME on|off | lock | daemon
```

`menu` ends as soon as the window is open, with 0. With `--wait` it ends when the window is closed: 0 if something was picked, 1 if not. The back end may still be working then. 2 if it could not open, for example because the session is locked or there is no such menu.

`pick` replaces `rofi -dmenu`: plain lines or messages on the input, the choice on the output. 0 if something was chosen, 1 if cancelled, 2 if it could not open, which is not the same as nothing chosen.

```bash
printf '%s\n' HDMI Headphones | wayland-shell pick --placeholder 'Sound Output…' --icon volume
printf '%s\n' ~/Documents | wayland-shell pick --other 'Use this path' --json
```

With `--other LABEL` typed text can be chosen too. `--json` prints one line, `{"id":"…"}` for a row, `{"text":"…"}` for typed text and `{"ids":["…"]}` with `--multi`; without it, a row and a text look the same.

## Not final

`title`, `refresh` and `lock` are in the types, but the shell does not do them yet. Notifications and the bar get their messages when they are built; notifications themselves stay on D-Bus, where all programs send them.
