{
  description = "Desktop app that maps your Discord friends: who knows whom, how they cluster, and which servers you share";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      inherit (nixpkgs) lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forEachSystem =
        build:
        lib.genAttrs systems (
          system:
          build (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
      toolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      linuxLibrariesFor =
        pkgs:
        lib.optionals pkgs.stdenv.hostPlatform.isLinux (
          with pkgs;
          [
            fontconfig
            freetype
            libGL
            libx11
            libxcb
            libxcursor
            libxi
            libxkbcommon
            libxrandr
            vulkan-loader
            wayland
          ]
        );
      manifest = (lib.importTOML ./Cargo.toml).package;
    in
    {
      packages = forEachSystem (
        pkgs:
        let
          toolchain = toolchainFor pkgs;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = toolchain;
            rustc = toolchain;
          };
          linuxLibraries = linuxLibrariesFor pkgs;
          vencord = pkgs.vencord.overrideAttrs (previous: {
            pname = "vencord-dischound";
            postPatch = (previous.postPatch or "") + ''
              mkdir -p src/userplugins
              cp -r --no-preserve=mode ${./plugin/dischound} src/userplugins/dischound
            '';
          });
        in
        {
          default = self.packages.${pkgs.stdenv.hostPlatform.system}.dischound;
          dischound = rustPlatform.buildRustPackage {
            pname = manifest.name;
            inherit (manifest) version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./src
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.aws-lc ] ++ linuxLibraries;
            doCheck = false;
            postFixup = lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              patchelf --add-rpath ${lib.makeLibraryPath linuxLibraries} $out/bin/${manifest.name}
            '';
            meta = {
              inherit (manifest) description;
              homepage = "https://github.com/Mewski/dischound";
              license = lib.licenses.mit;
              mainProgram = manifest.name;
              platforms = systems;
            };
          };
          inherit vencord;
          vesktop = pkgs.vesktop.override {
            withSystemVencord = true;
            inherit vencord;
          };
        }
      );

      devShells = forEachSystem (
        pkgs:
        let
          linuxLibraries = linuxLibrariesFor pkgs;
        in
        {
          default = pkgs.mkShell {
            packages = [
              (toolchainFor pkgs)
              pkgs.pkg-config
              pkgs.bun
              pkgs.nodejs
              pkgs.pnpm
            ]
            ++ linuxLibraries;
            LD_LIBRARY_PATH = lib.makeLibraryPath linuxLibraries;
          };
        }
      );
    };
}
