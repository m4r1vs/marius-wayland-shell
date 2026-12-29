# Two modules that do not know each other add a menu each, as other flakes would
{
  self,
  pkgs,
  home-manager,
}: let
  # As in docs/PLUGINS.md
  assistant = {
    lib,
    options,
    ...
  }: {
    config = lib.optionalAttrs (options.programs ? wayland-shell) {
      programs.wayland-shell.menus.ask = {
        run = ["/bin/menu-ask"];
        env = ["ASK_*"];
        view = {
          id = "main";
          placeholder = "Ask…";
        };
      };
    };
  };
  home = home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [
      self.homeManagerModules.default
      {
        home = {
          username = "someone";
          homeDirectory = "/home/someone";
          stateVersion = "26.11";
        };
        programs.wayland-shell = {
          enable = true;
          font = ''"Inter", sans-serif'';
          menus.lights.run = ["/bin/menu-lights" "--all"];
        };
      }
      assistant
    ];
  };
  # Without the shell, the same module must not be an error
  without = home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [
      assistant
      {
        home = {
          username = "someone";
          homeDirectory = "/home/someone";
          stateVersion = "26.11";
        };
      }
    ];
  };
in
  pkgs.runCommand "wayland-shell-module-check" {nativeBuildInputs = [pkgs.jq];} ''
    files=${home.activationPackage}/home-files/.config
    jq -e '. == {ask: {run: ["/bin/menu-ask"], env: ["ASK_*"], view: {id: "main", placeholder: "Ask…"}},
      lights: {run: ["/bin/menu-lights", "--all"], env: []}}' $files/wayland-shell/menus.json
    [ ! -e ${without.activationPackage}/home-files/.config/wayland-shell ]
    unit=$files/systemd/user/wayland-shell.service
    grep -F 'Environment="WAYLAND_SHELL_FONT=\"Inter\", sans-serif"' $unit
    export XDG_RUNTIME_DIR=$TMPDIR HOME=$TMPDIR
    ${pkgs.systemd}/bin/systemd-analyze verify --user --man=no --recursive-errors=no $unit 2>&1 | tee verify
    ! grep -i 'wayland-shell.service:.*\(invalid\|ignoring\|unknown\)' verify
    touch $out
  ''
