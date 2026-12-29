{
  lib,
  rustPlatform,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  gtk4-layer-shell,
  librsvg,
  runCommand,
  python3,
  unicode-emoji,
  cldr-annotations,
  cliphist,
  wl-clipboard,
}: let
  emoji = runCommand "wayland-shell-emoji.tsv" {nativeBuildInputs = [python3];} ''
    cldr=${cldr-annotations}/share/unicode/cldr/common
    python3 ${./emoji.py} ${unicode-emoji}/share/unicode/emoji/emoji-test.txt $cldr/annotations/en.xml $cldr/annotationsDerived/en.xml >$out
  '';
in
  rustPlatform.buildRustPackage {
    pname = "wayland-shell";
    version = "0.1.0";
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [../protocol ../cli ../daemon ../demo ../Cargo.toml ../Cargo.lock ../docs/PROTOCOL.md];
    };
    cargoLock.lockFile = ../Cargo.lock;
    nativeBuildInputs = [pkg-config wrapGAppsHook4];
    buildInputs = [gtk4 gtk4-layer-shell librsvg];
    env.WAYLAND_SHELL_EMOJI = emoji;
    cargoTestFlags = ["--features" "wayland-shell-protocol/strict"];
    # The client must stay a plain binary: a wrapper is a bash that starts first, for each key press
    dontWrapGApps = true;
    postInstall = "rm $out/bin/menu-bluetooth-demo";
    preFixup = ''
      wrapGApp $out/bin/wayland-shell-daemon --suffix PATH : ${lib.makeBinPath [cliphist wl-clipboard]}
    '';
    passthru = {inherit emoji;};
    meta = {
      description = "Material 3 Expressive shell for Hyprland";
      homepage = "https://github.com/m4r1vs/marius-wayland-shell";
      # The names of the emoji are data of Unicode
      license = with lib.licenses; [mit unicode-30];
      mainProgram = "wayland-shell";
      platforms = lib.platforms.linux;
    };
  }
