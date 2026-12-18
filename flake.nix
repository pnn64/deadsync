{
  description = "DeadSync dev environment";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    crane.url = "github:ipetkov/crane";
    rust-overlay.url = "github:oxalica/rust-overlay";
    self.submodules = true;
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      crane,
      rust-overlay,
    }:
    with flake-utils.lib;
    eachSystem allSystems (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system}.extend (import rust-overlay);
        rustToolchain = pkgs.rust-bin.nightly.latest.default;
        craneLib = (crane.mkLib pkgs).overrideToolchain rustToolchain;
      in
      {
        packages = rec {
          deadsync = craneLib.buildPackage rec {
            src = ./.;
            strictDeps = true;

            nativeBuildInputs = with pkgs; [
              pkg-config
              makeWrapper
              llvmPackages.libclang
            ];
            buildInputs = with pkgs; [
              alsa-lib
              dbus
              pipewire
              libGL
              libxcursor
              libxi
              libxkbcommon
              udev
              vulkan-loader
              wayland
              xorg.libX11
              xorg.libxcb
            ];

            doCheck = false;

            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath buildInputs;
            LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
            VK_LAYER_PATH = "${pkgs.vulkan-validation-layers}/share/vulkan/explicit_layer.d";
            postInstall = ''
              # craneLib's source filter drops non-Rust files, so bundle assets
              # from the flake source next to the binary (exe_dir is a search root).
              cp -r ${./assets} $out/bin/assets

              wrapProgram \
                "$out/bin/deadsync" \
                --set LD_LIBRARY_PATH ${LD_LIBRARY_PATH} \
                --set VK_LAYER_PATH ${VK_LAYER_PATH}
            '';
          };
          default = deadsync;
        };

        apps = rec {
          deadsync = flake-utils.lib.mkApp {
            drv = self.packages.${system}.deadsync;
          };
          default = deadsync;
        };

        devShells.default =
          let
            inherit (self.packages.${system}) deadsync;
          in
          craneLib.devShell {
            inputsFrom = [ deadsync ];
            inherit (deadsync) LD_LIBRARY_PATH VK_LAYER_PATH;
          };

        formatter = pkgs.nixfmt;
      }
    );
}
