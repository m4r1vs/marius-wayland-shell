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

`wayland-shell menu ask` opens it. `view` is what the window shows before the program has answered, and `env` lists the variables that it gets from whoever opens the menu. Everything else is the environment of the service, which has less in it than a terminal.

A plugin with the name of a built in menu replaces it.
