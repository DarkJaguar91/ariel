{
  description = "ariel: a Wayland desktop shell for umbriel, built with iced";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});

      # Loaded with dlopen at runtime by winit/wgpu, so they must be on the rpath.
      runtimeLibs =
        pkgs: with pkgs; [
          wayland
          libxkbcommon
          vulkan-loader
          libGL
        ];

      # Linked normally (found via pkg-config), so Nix sets their rpath itself.
      linkedLibs = pkgs: [
        pkgs.libpulseaudio
        pkgs.linux-pam
      ];

      # Run as child processes: video wallpapers and their still frames
      # (lock screen, wallpaper selector); recording (wf-recorder, slurp
      # to pick an area); copying screenshots (wl-copy);
      # album covers from the web (curl).
      runtimePrograms = pkgs: [
        pkgs.mpvpaper
        pkgs.mpv
        pkgs.wf-recorder
        pkgs.slurp
        pkgs.wl-clipboard
        pkgs.curl
      ];
    in
    {
      packages = forAll (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "ariel";
          version = "0.1.0";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # bindgenHook: pam-sys generates its bindings with libclang.
          nativeBuildInputs = [
            pkgs.pkg-config
            pkgs.rustPlatform.bindgenHook
            pkgs.makeWrapper
          ];
          buildInputs = runtimeLibs pkgs ++ linkedLibs pkgs;
          # Programs ariel runs. A systemd user service's PATH has none of
          # them, so the package brings its own (after the user's, if any).
          postFixup = ''
            patchelf --add-rpath ${pkgs.lib.makeLibraryPath (runtimeLibs pkgs)} $out/bin/ariel
            wrapProgram $out/bin/ariel --suffix PATH : ${pkgs.lib.makeBinPath (runtimePrograms pkgs)}
          '';
          meta = {
            mainProgram = "ariel";
            license = pkgs.lib.licenses.mit;
          };
        };
      });

      # `nix flake check path:.`: formatting and lints, plus the package build.
      checks = forAll (pkgs: {
        package = self.packages.${pkgs.system}.default;
        fmt = pkgs.runCommand "ariel-fmt" { nativeBuildInputs = [ pkgs.cargo pkgs.rustfmt ]; } ''
          cd ${./.}
          cargo fmt --check
          touch $out
        '';
        clippy = self.packages.${pkgs.system}.default.overrideAttrs (old: {
          pname = "ariel-clippy";
          nativeBuildInputs = old.nativeBuildInputs ++ [ pkgs.clippy ];
          buildPhase = "cargo clippy --offline --all-targets -- -D warnings";
          doCheck = false;
          installPhase = "touch $out";
          postFixup = "";
        });
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rust-analyzer
            clippy
            rustfmt
            pkg-config
            rustPlatform.bindgenHook
          ];
          buildInputs = runtimeLibs pkgs ++ linkedLibs pkgs;
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (runtimeLibs pkgs);
        };
      });
    };
}
