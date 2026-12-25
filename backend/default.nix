{
  lib,
  rustPlatform,
  makeWrapper,
  nix,
  coreutils,
  nixos-rebuild,
}:

rustPlatform.buildRustPackage {
  pname = "webb-backend";
  version = "0.1.0";

  src = lib.cleanSourceWith {
    src = ./.;

    filter =
      path: type:
      let
        name = baseNameOf path;
      in
      !(builtins.elem name [
        "target"
        ".git"
        "result"
      ]);
  };

  cargoLock = {
    lockFile = ./Cargo.lock;
  };

  nativeBuildInputs = [
    makeWrapper
  ];

  postInstall = ''
    wrapProgram "$out/bin/webb-backend" \
      --prefix PATH : ${lib.makeBinPath [
        nix
        coreutils
        nixos-rebuild
      ]}

    wrapProgram "$out/bin/webb-admin" \
      --prefix PATH : ${lib.makeBinPath [
        nix
        coreutils
        nixos-rebuild
      ]}

    install -Dm644 ${./policies/org.webbshell.Packages.policy} \
      "$out/share/polkit-1/actions/org.webbshell.Packages.policy"

    install -Dm644 ${./policies/org.webbshell.PackagesAdmin.conf} \
      "$out/share/dbus-1/system.d/org.webbshell.PackagesAdmin.conf"
  '';

  doCheck = true;

  meta = {
    description = "Rust D-Bus backend for Webb-shell";
    mainProgram = "webb-backend";
    platforms = lib.platforms.linux;
  };
}
