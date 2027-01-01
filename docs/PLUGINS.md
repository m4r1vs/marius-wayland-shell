# Plugins

A menu that is not useful to everyone is a program of its own. The shell starts it when the menu opens, it writes rows to its output and reads from its input what was picked, see [PROTOCOL.md](PROTOCOL.md). It can be in any language and in any repository. If it crashes, only its menu closes, and a new version needs no new build of the shell.

```bash
#!/usr/bin/env bash
jq -nc '{rows: [{id: "on", title: "Lights on", icon: {name: "lights"}}, {id: "off", title: "Lights off"}]}'
while IFS= read -r event; do
  id=$(jq -r '.pick.id // empty' <<<"$event")
  [ -z "$id" ] || { my-lights "$id"; echo '{"close": {}}'; }
done
```

`wayland-shell run ./menu-lights` tries it without an installation. In Rust, `wayland-shell-protocol` of this repository has the types, `send` and `events`:

```toml
wayland-shell-protocol = { git = "https://github.com/m4r1vs/marius-wayland-shell" }
```

## With Nix

A plugin is an entry in `programs.wayland-shell.menus`. Modules that do not know each other can all add some, so each plugin can live next to the program that it is for:

```nix
# In your configuration
programs.wayland-shell.menus.lights.run = ["${menu-lights}"];
```

```nix
# In the Home Manager module of another flake. That flake does not need this one as an input:
# without the shell, the option does not exist and nothing is added
{config, lib, options, ...}: {
  config = lib.optionalAttrs (options.programs ? wayland-shell) {
    programs.wayland-shell.menus.ask = {
      run = ["${config.programs.my-assistant.package}/bin/menu-ask"];
      env = ["ASK_*"];
      view = {id = "main"; placeholder = "Ask…"; icon.name = "ask";};
    };
  };
}
```

`wayland-shell menu ask` opens it. `view` is what the window shows before the program has answered. Give it the `id` and `input` of the first page of the program: then what is typed in that time stays, while another `id` begins with an empty field. `env` lists the variables that it gets from whoever opens the menu. Everything else is the environment of the service, which has less in it than a terminal: do not count on `PATH`, `XDG_CONFIG_HOME` or a locale, give the program what it needs as arguments.

A plugin with the name of a built in menu replaces it. Those are `search`, `clipboard`, `emoji`, `power`, `ssh`, `bluetooth` and `wifi`.

## A window of its own

What no menu can show is a program that draws its own window. If that should look like the shell, the crate `wayland-shell-daemon` is also a library: the field and the panel of the menus, the theme with its colors and type, the shapes and the springs. It has a style sheet that leaves the rest of the program alone. [daemon/examples/overlay.rs](../daemon/examples/overlay.rs) is such a window, and the comments of [lib.rs](../daemon/src/lib.rs) and [theme.rs](../daemon/src/theme.rs) say how it works. They need GTK 4.20.

```toml
wayland-shell-daemon = { git = "https://github.com/m4r1vs/marius-wayland-shell", rev = "…", default-features = false }
```

Only one window can have the keyboard, so it sends `{"close": {}}` to the shell before it opens, and closes itself when `watch` says that a menu is open. It needs the same `WAYLAND_SHELL_FONT`, `WAYLAND_SHELL_MOTION` and `WAYLAND_SHELL_THEME` in its environment as the service of the shell.

## Leave the menu and come back

A menu that needs another window for a moment, like a file manager to choose a file, sends `close` and keeps running, as it is only told that its window is gone. When it is done, it opens itself again with what it has to remember:

1. Write the state to `$XDG_RUNTIME_DIR/<name>/<random>.json` with mode 0600.
2. Run `wayland-shell menu NAME resume FILE`. That is a second process of the same program, and the first one can end.
3. The second one reads the file, deletes it, and shows the page.

