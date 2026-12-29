# marius-wayland-shell

A shell for Hyprland in the style of Material 3 Expressive. One daemon, `wayland-shell`, draws everything, and any program can fill its menus with lines of JSON. Rust and GTK 4.

So far there are the menus: a launcher, the clipboard history, an emoji picker, and a replacement for `rofi -dmenu`. Notifications, OSD, bar and a lock screen are planned. This is early, and the protocol can still change.

## Try it

`test/try.sh` builds it and opens a window with a Hyprland of its own that cannot reach your session: F5 launcher, F6 clipboard, F7 a made up Bluetooth menu, F9 emoji. `test/try.sh stop` ends it. `MODE=dark` and `MOTION=expressive` before it change the look. It needs Nix and a running Wayland session.

## Install

```nix
inputs.marius-wayland-shell.url = "github:m4r1vs/marius-wayland-shell";
# In Home Manager
imports = [inputs.marius-wayland-shell.homeManagerModules.default];
programs.wayland-shell = {
  enable = true;
  font = ''"Inter", sans-serif''; # Icons need Symbols Nerd Font, unless the font has them
};
```

Then bind keys to `wayland-shell menu search`, `wayland-shell menu clipboard` and `wayland-shell menu emoji`. The clipboard history is that of `cliphist`, which has to be set up. All options are in [nix/home-manager.nix](nix/home-manager.nix).

- **Colors:** `theme` is a JSON file with the color roles of Material 3 for `dark` and `light`, like [daemon/src/theme.json](daemon/src/theme.json). The shell follows changes of the file and the dark mode of the system.
- **Order of the launcher:** what you start often and lately comes first, also among the matches while typing. It begins with the counts of rofi, if there are any. Which program was started how often on which day is in `~/.local/state/wayland-shell/launches.json` and nowhere else; days are dropped after three months.
- **Own menus:** `… | wayland-shell pick` for a script, [docs/PLUGINS.md](docs/PLUGINS.md) for everything else.

## Work on it

`nix develop -c cargo build --release`, then `test/check.sh` presses real keys in five sandboxes at once, which takes under a minute. `nix flake check` also checks the examples of [docs/PROTOCOL.md](docs/PROTOCOL.md) and the module. `test/rep.sh` and `test/soak.sh` measure openings and memory in a sandbox that `test/restart.sh NAME` has started.

| | |
|---|---|
| `protocol/` | the messages as Rust types, for plugins too |
| `cli/` | the command, without GTK as it runs for each key press |
| `daemon/` | the shell |
| `sandbox/` | an invisible Hyprland for tests |

## License

MIT. The names and keywords of the emoji come from Unicode when it is built (Unicode License v3).
