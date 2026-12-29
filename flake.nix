{
  description = "A Material 3 Expressive shell for Hyprland: one daemon, menus that any program can fill";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixos-26.11";
    # Only for checks.module. The module itself does not use it
    home-manager = {
      url = "github:nix-community/home-manager/release-26.11";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    home-manager,
  }: let
    forAllSystems = f: nixpkgs.lib.genAttrs ["x86_64-linux" "aarch64-linux"] (system: f nixpkgs.legacyPackages.${system});
  in {
    packages = forAllSystems (pkgs: {default = pkgs.callPackage ./nix/package.nix {};});
    overlays.default = final: _: {wayland-shell = final.callPackage ./nix/package.nix {};};
    homeManagerModules.default = import ./nix/home-manager.nix self;

    checks = forAllSystems (pkgs: {
      package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      module = import ./nix/module-check.nix {inherit self pkgs home-manager;};
    });

    devShells = forAllSystems (pkgs: {
      default = pkgs.mkShell {
        inputsFrom = [self.packages.${pkgs.stdenv.hostPlatform.system}.default];
        # The programs that test/ needs
        packages = with pkgs; [
          clippy
          rustfmt
          cliphist
          wl-clipboard
          wtype
          imagemagick
          foot
          netcat
          jq
          # Bluetooth, networks and logind that are made up
          (python3.withPackages (p: [p.python-dbusmock p.dbus-python p.pygobject3]))
          dbus
          bubblewrap
        ];
        WAYLAND_SHELL_EMOJI = self.packages.${pkgs.stdenv.hostPlatform.system}.default.emoji;
      };
    });

    formatter = forAllSystems (pkgs: pkgs.alejandra);
  };
}
