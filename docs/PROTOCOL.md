# Protocol, draft 3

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
```

| | |
|---|---|
| `menu` | the daemon opens a registered menu and runs its back end. The connection only gets `opened` and `closed` |
| `open` | the program on this connection is the back end, for a list from a script |
| `get`, `watch` | one `states`, or one for each change |
| `refresh` | an item of the bar has something new |
| `dnd` | do not disturb is on while anyone wants it. Each one only takes back its own wish |
| `lock` | there is no message to unlock, on purpose |

```json
{"opened": {"v": 1, "features": ["list", "grid", "tiles", "prompt", "secret", "multi"]}}
{"closed": {"reason": "picked"}}
{"states": {"locked": false, "dnd": true, "menu": "bluetooth"}}
{"ok": {}}
{"error": {"text": "there is no menu blutooth"}}
```

- `closed` comes two frames after the window gave up the keyboard, so a paste arrives in the window below. Reasons: `picked`, `cancelled`, `replaced`, `locked`, `unsupported`, `error`.
- No menu opens while the session is locked, or if the compositor does not say. `states` has no `locked` then, and callers have to treat that and a failed `get` as locked.
- A request that the daemon does not know gets an `error`.
- Opening the menu that is open closes it. Any other one replaces it.

## Menus

`search`, `clipboard` and `emoji` are built in. Others are programs in `~/.config/wayland-shell/menus.json`, which is read at each opening and written by the Home Manager module, see PLUGINS.md:

```text
{"ask": {"run": ["/nix/store/…/menu-ask"], "env": ["HEY_COMPUTER_*"], "view": {"id": "main", "placeholder": "Ask Computer…"}}}
```

- The socket can only start what is registered here. A menu with the name of a built in one replaces it.
- `env` names the variables a menu gets from the caller. All others stay out.
- `view` is there before the program has started. With `busy` the window opens at once, otherwise it waits up to 40 ms for the first rows.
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
{"clear": {}}
{"done": {}}
{"error": {"text": "Could not connect to MX Keys"}}
{"close": {}}
```

**A view** with a new `id` is a new page. The same `id` changes the page in place and keeps rows, text and selection. Going back to a page brings its text and selection back.

| Field | |
|---|---|
| `layout` | `list`, `grid`, `tiles`, `text`, `prompt`; `columns` for the first three. A `grid` only shows the `icon` of its rows, such as an emoji, and has 10 columns if nothing else is said |
| `lines` | how many lines a title may have. Rows are then as high as their text |
| `accent` | `primary`, `secondary`, `tertiary`, or `off` for something that is turned off |
| `input` | `filter`: the shell searches. `query`: the back end does. `text`, `secret`: to submit. `none` |
| `sort` | `match` or `none`, while searching |
| `other` | an action for text that matches no row, such as a web search |
| `parent` | Backspace in an empty field sends `back` |
| `multi` | Tab marks rows |
| `select`, `busy`, `actions` | row to select, progress, actions for all rows without their own |
| `status` | something worth knowing on the right of the search field, such as `2 connected`. Nothing if it is not set |
| `title`, `text`, `placeholder`, `empty`, `icon` | content |

**A row** has `id` (required), `title`, `subtitle`, `hint`, `keywords` (searched, not shown), `icon`, `image`, `state` (`active`, `urgent`, `disabled`), `section`, `actions` and `weight`. All text is plain. A row with a known `id` replaces it. An `icon` is a `name` from our own table (a glyph here, an SF Symbol on macOS), an `app` icon, a `path`, a `text` such as an emoji, or a `color`.

`weight` says how much a row is used, from 0 (or not set) to 1. While searching with `sort` `match`, it decides between rows that match at the start of a word, and a row with a high one can come before a better match without one, but never before a row whose whole title was typed. Without a text, rows stay in the order in which they were sent.

**The first action is Enter.** Others have a key. `confirm` asks on the first press and runs on the second.

## To the back end

```json
{"pick": {"view": "main", "id": "device:AA", "action": "open", "query": "head"}}
{"pick": {"view": "emoji", "id": "😀", "ids": ["😀", "🎉"], "action": "open"}}
{"query": {"view": "calc", "text": "12 * 7"}}
{"submit": {"view": "password", "text": "correct horse"}}
{"back": {"view": "password"}}
```

The window stays open until `close`. `query` comes at most every 50 ms and always has the last text. Secrets only travel through the pipe, never through arguments or logs.

## The command

```text
wayland-shell menu NAME [ARG]…      pick [OPTION]…      run PROGRAM [ARG]…
wayland-shell get | watch | refresh ITEM | dnd NAME on|off | lock | daemon
```

`pick` replaces `rofi -dmenu`: plain lines or messages on the input, the choice on the output, 1 if cancelled.

## Not final

`section`, the layout `text`, Markdown in `text`, `refresh` and `lock` are in the types, but the test shell does not do them yet. Notifications and the bar get their messages when they are built; notifications themselves stay on D-Bus, where all programs send them.
