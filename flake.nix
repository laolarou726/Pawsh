{
  description = "Pawsh — High-performance GPU terminal emulator and pure-Rust SSH workstation";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      supportedSystems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];

      forAllSystems = f:
        nixpkgs.lib.genAttrs supportedSystems (system:
          f {
            inherit system;
            pkgs = import nixpkgs { inherit system; };
          });

      cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
      version = cargoToml.workspace.package.version;
    in
    {
      packages = forAllSystems ({ pkgs, ... }:
        let
          isLinux = pkgs.stdenv.isLinux;
          isDarwin = pkgs.stdenv.isDarwin;

          # Pure-Rust workspace: zero OpenSSL / libssh2 / CMake build dependencies.
          # Only system windowing / GPU / font libraries dynamically loaded by GPUI 0.3 are needed.
          linuxRuntimeLibs = with pkgs; [
            fontconfig
            freetype
            libGL
            libxkbcommon
            vulkan-loader
            wayland
            xorg.libX11
            xorg.libxcb
            xorg.libXcursor
            xorg.libXi
            xorg.libXrandr
          ];

          linuxBuildInputs = with pkgs; [
            fontconfig
            freetype
            libxkbcommon
            vulkan-headers
            vulkan-loader
            wayland
            xorg.libX11
            xorg.libxcb
          ];

          darwinBuildInputs = with pkgs; [
            apple-sdk_15
          ];

          pawsh = pkgs.rustPlatform.buildRustPackage {
            pname = "pawsh";
            inherit version;
            src = self;

            cargoLock = {
              lockFile = ./Cargo.lock;
            };

            cargoBuildFlags = [
              "-p"
              "pawsh-app"
              "--bin"
              "pawsh"
            ];

            # GPUI headless tests require a display/metal/vulkan context; unit tests are run via CI.
            doCheck = false;

            nativeBuildInputs =
              with pkgs;
              [
                pkg-config
              ]
              ++ pkgs.lib.optionals isLinux [
                makeWrapper
              ];

            buildInputs =
              pkgs.lib.optionals isLinux linuxBuildInputs
              ++ pkgs.lib.optionals isDarwin darwinBuildInputs;

            postInstall = pkgs.lib.optionalString isLinux ''
              install -Dm644 assets/icons/linux/pawsh.desktop \
                $out/share/applications/pawsh.desktop
              install -Dm644 assets/icons/linux/hicolor/scalable/apps/pawsh.svg \
                $out/share/icons/hicolor/scalable/apps/pawsh.svg
              for size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do
                install -Dm644 "assets/icons/linux/hicolor/$size/apps/pawsh.png" \
                  "$out/share/icons/hicolor/$size/apps/pawsh.png"
              done
              install -Dm644 LICENSE $out/share/licenses/pawsh/LICENSE

              wrapProgram $out/bin/pawsh \
                --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath linuxRuntimeLibs}"
            '';

            meta = with pkgs.lib; {
              description = "High-performance GPU terminal emulator and pure-Rust SSH workstation";
              homepage = "https://pawsh.larou.io";
              changelog = "https://github.com/laolarou726/Pawsh/blob/main/CHANGELOG.md";
              license = licenses.mit;
              mainProgram = "pawsh";
              platforms = supportedSystems;
            };
          };
        in
        {
          inherit pawsh;
          default = pawsh;
        });

      apps = forAllSystems ({ system, ... }: {
        pawsh = {
          type = "app";
          program = "${self.packages.${system}.pawsh}/bin/pawsh";
        };
        default = self.apps.${system}.pawsh;
      });

      devShells = forAllSystems ({ pkgs, ... }:
        let
          isLinux = pkgs.stdenv.isLinux;
          isDarwin = pkgs.stdenv.isDarwin;

          linuxLibs = with pkgs; [
            fontconfig
            freetype
            libGL
            libxkbcommon
            vulkan-headers
            vulkan-loader
            wayland
            xorg.libX11
            xorg.libxcb
            xorg.libXcursor
            xorg.libXi
            xorg.libXrandr
          ];
        in
        {
          default = pkgs.mkShell {
            packages =
              with pkgs;
              [
                cargo
                clippy
                pkg-config
                python3
                rustc
                rustfmt
              ]
              ++ pkgs.lib.optionals isLinux linuxLibs
              ++ pkgs.lib.optionals isDarwin [
                apple-sdk_15
              ];

            LD_LIBRARY_PATH = pkgs.lib.optionalString isLinux (
              pkgs.lib.makeLibraryPath linuxLibs
            );
          };
        });
    };
}
