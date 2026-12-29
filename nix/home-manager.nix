self: {
  config,
  lib,
  pkgs,
  ...
}: let
  inherit (lib) mkEnableOption mkIf mkOption types;
  cfg = config.programs.wayland-shell;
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
