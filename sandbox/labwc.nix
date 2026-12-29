# labwc without Xwayland. The one of nixpkgs listens on the abstract socket @/tmp/.X11-unix/X0,
# which belongs to the network namespace: X clients of the live session could end up in a sandbox
{pkgs}:
pkgs.labwc.overrideAttrs (old: {
  pname = "labwc-no-xwayland";
  mesonFlags = builtins.filter (f: f != "-Dxwayland=enabled") old.mesonFlags ++ ["-Dxwayland=disabled"];
})
