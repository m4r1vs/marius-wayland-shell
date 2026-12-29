self: {
  config,
  lib,
  pkgs,
  ...
}: let
  inherit (lib) mkEnableOption mkIf mkOption types;
  cfg = config.programs.wayland-shell;
  argv = default: description:
    mkOption {
      type = types.nonEmptyListOf types.str;
      inherit default description;
    };
in {
  options.programs.wayland-shell = {
    enable = mkEnableOption "the shell as a service of the session";
    package = mkOption {
      type = types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalMD "the package of this flake";
    };
    menus = mkOption {
      default = {};
      description = ''
        Plugins: menus that are programs of their own, see docs/PLUGINS.md. Any module can add some, also one from
        another flake. One with the name of a built in menu replaces it.
      '';
      example = lib.literalExpression ''
        {
          lights = {
            run = ["''${my-lights}/bin/menu-lights"];
            view = {id = "main"; placeholder = "Room…"; icon.name = "lights";};
          };
        }
      '';
      type = types.attrsOf (types.submodule {
        options = {
          run = mkOption {
            type = types.nonEmptyListOf types.str;
            description = "The program and its arguments. Those of `wayland-shell menu NAME …` come after them.";
          };
          env = mkOption {
            type = types.listOf types.str;
            default = [];
            description = "Variables that it gets from whoever opens the menu, with `*` at the end for all that start like this.";
          };
          view = mkOption {
            type = types.nullOr (types.attrsOf types.anything);
            default = null;
            description = "The first `view` of docs/PROTOCOL.md, so the window does not have to wait for the program.";
          };
        };
      });
    };
    power = {
      lock = argv ["loginctl" "lock-session"] "Program and arguments that lock the session.";
      suspend = argv ["systemctl" "suspend"] "Program and arguments that suspend.";
      hibernate = argv ["systemctl" "hibernate"] "Program and arguments that hibernate. Only offered if logind can.";
      shutdown = argv ["systemctl" "poweroff"] "Program and arguments that shut down.";
      reboot = argv ["systemctl" "reboot"] "Program and arguments that reboot.";
      firmware = argv ["systemctl" "reboot" "--firmware-setup"] "Program and arguments that reboot into the firmware. Only offered if logind can.";
      wrap = mkOption {
        type = types.listOf types.str;
        default = [];
        example = ["/bin/close-windows-then"];
        description = "Comes before `shutdown`, `reboot`, `firmware` and entries with `wrap`, which follow as further arguments.";
      };
      entries = mkOption {
        default = [];
        description = ''
          More rows for the power menu, after the others. One with the `id` of a row that is there (`shutdown`, `reboot`,
          `suspend`, `hibernate`, `lockscreen`, `bios`) takes its place. It keeps the icon of that row, that it asks first,
          `danger` and `wrap`, unless it says something else.
        '';
        example = lib.literalExpression ''[{id = "exit"; title = "Log out"; icon = "close"; run = ["hyprctl" "dispatch" "exit"];}]'';
        type = types.listOf (types.submodule {
          options = {
            id = mkOption {type = types.str;};
            title = mkOption {type = types.str;};
            icon = mkOption {
              type = types.str;
              description = "A name in daemon/src/icons.json.";
            };
            keywords = mkOption {
              type = types.str;
              default = "";
              description = "Found by the search, but not shown.";
            };
            confirm = mkOption {
              type = types.nullOr types.str;
              default = null;
              description = "Asked before it runs. `\"\"` is no question, also in the place of a row that has one.";
            };
            danger = mkEnableOption "the colors of an error for the question";
            keepsSession = mkEnableOption "the look of rows that do not end the session";
            wrap = mkEnableOption "`power.wrap` before the program";
            run = mkOption {
              type = types.nonEmptyListOf types.str;
              description = "The program and its arguments.";
            };
          };
        });
      };
    };
    ssh = {
      terminal = argv ["xdg-terminal-exec"] "Terminal that runs what follows as further arguments, which is ssh. `{host}` becomes the name of the host.";
      remote = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "tmux new -A -s main || exec $SHELL -l";
        description = "What runs on the host. With `null` it is a plain login.";
      };
      plainHosts = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Hosts that always get a plain login, as they have no POSIX shell.";
      };
      configFile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "The configuration of ssh with the hosts. With `null` it is `~/.ssh/config`.";
      };
    };
    font = mkOption {
      type = types.str;
      default = "sans-serif";
      description = "Font families as in CSS. Icons come from it if it has them, otherwise from Symbols Nerd Font.";
    };
    motion = mkOption {
      type = types.enum ["standard" "expressive" "none"];
      default = "standard";
      description = "Motion scheme of Material 3. `expressive` bounces.";
    };
    theme = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "/home/me/.theme/theme.json";
      description = "File with the color roles for `dark` and `light`. The shell follows its changes.";
    };
    pasteCommand = mkOption {
      type = types.nullOr types.str;
      default = "${lib.getExe pkgs.wtype} -M ctrl v -m ctrl";
      defaultText = lib.literalExpression ''"''${lib.getExe pkgs.wtype} -M ctrl v -m ctrl"'';
      description = "Pastes what was picked in the clipboard and emoji menus. With `null` it is only copied.";
    };
  };

  config = mkIf cfg.enable {
    home.packages = [cfg.package];
    # Read at each opening, so a new plugin needs no restart
    xdg.configFile."wayland-shell/menus.json".text =
      builtins.toJSON (lib.mapAttrs (_: lib.filterAttrs (_: value: value != null)) cfg.menus);
    # For the built in menus, read like that as well. Everybody can read it, so no secrets
    xdg.configFile."wayland-shell/settings.json".text = builtins.toJSON {inherit (cfg) power ssh;};
    systemd.user.services.wayland-shell = {
      Unit = {
        Description = "Menus of the desktop";
        PartOf = ["graphical-session.target"];
        After = ["graphical-session.target"];
        ConditionEnvironment = "WAYLAND_DISPLAY";
      };
      Service = {
        ExecStart = "${cfg.package}/bin/wayland-shell-daemon";
        # Quoted, as systemd would end them at the first space
        Environment = map (value: builtins.toJSON (lib.replaceStrings ["%"] ["%%"] value)) (
          ["WAYLAND_SHELL_FONT=${cfg.font}" "WAYLAND_SHELL_MOTION=${cfg.motion}"]
          ++ lib.optional (cfg.theme != null) "WAYLAND_SHELL_THEME=${cfg.theme}"
          ++ lib.optional (cfg.pasteCommand != null) "WAYLAND_SHELL_PASTE=${cfg.pasteCommand}"
        );
        Restart = "on-failure";
        # Programs from the launcher have a scope of their own. This is for what a plugin has started
        KillMode = "process";
      };
      Install.WantedBy = ["graphical-session.target"];
    };
  };
}
