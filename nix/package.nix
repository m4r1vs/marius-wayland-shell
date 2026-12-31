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
  dbus,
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
      fileset = lib.fileset.unions [../protocol ../cli ../daemon ../demo ../Cargo.toml ../Cargo.lock ../docs/PROTOCOL.md ../test/fake-bin (lib.fileset.maybeMissing ../test/fixtures)];
    };
    cargoLock = {
      lockFile = ../Cargo.lock;
      outputHashes = {
        "markdown-reformed-0.1.0" = "sha256-iGamUqu3ktAGnG/hiiDSSmAAwIwSHnmeV036jSZKuk4=";
        "markdown-reformed-gtk4-0.1.0" = "sha256-iGamUqu3ktAGnG/hiiDSSmAAwIwSHnmeV036jSZKuk4=";
      };
    };
    nativeBuildInputs = [pkg-config wrapGAppsHook4];
    buildInputs = [gtk4 gtk4-layer-shell librsvg];
    env.WAYLAND_SHELL_EMOJI = emoji;
    cargoTestFlags = ["--features" "wayland-shell-protocol/strict"];
    nativeCheckInputs = [dbus];
    # Tests of the menus only run where they cannot reach anything real, which is here, see test/isolated.sh. The buses
    # know no services that they could start
    preCheck = ''
      export ISOLATED=1 HOME=$TMPDIR/home XDG_RUNTIME_DIR=$TMPDIR/run
      mkdir -p -m 700 $HOME $XDG_RUNTIME_DIR
      patchShebangs test/fake-bin
      export PATH=$PWD/test/fake-bin:$PATH
      sed -n '/^<!DOCTYPE/,/<.busconfig>$/p' ${../test/isolated.sh} >$TMPDIR/bus.conf
      dbus-daemon --config-file=$TMPDIR/bus.conf --fork --print-address=3 --print-pid=4 3>$TMPDIR/address 4>$TMPDIR/pid
      export DBUS_SESSION_BUS_ADDRESS=$(<$TMPDIR/address)
      export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
    '';
    postCheck = "kill $(<$TMPDIR/pid)";
    # The client must stay a plain binary: a wrapper is a bash that starts first, for each key press
    dontWrapGApps = true;
    postInstall = "rm $out/bin/menu-*-demo";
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
