{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      forEachSystem =
        function:
        nixpkgs.lib.genAttrs [ "aarch64-darwin" "x86_64-linux" ] (
          system: function nixpkgs.legacyPackages.${system}
        );
    in
    {
      packages = forEachSystem (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage (
          let
            helperPrograms = [
              pkgs.typst
              pkgs.mupdf-headless.bin
            ];
          in
          {
            pname = "remarkable-mcp-server";
            version = "0.1.0";
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./clippy.toml
                ./src
                ./tests
              ];
            };
            cargoLock = {
              lockFile = ./Cargo.lock;
              allowBuiltinFetchGit = true;
            };
            nativeBuildInputs = [ pkgs.makeWrapper ];
            nativeCheckInputs = helperPrograms;
            postInstall = ''
              wrapProgram $out/bin/remarkable-mcp-server \
                --prefix PATH : ${pkgs.lib.makeBinPath helperPrograms}
            '';
            meta.mainProgram = "remarkable-mcp-server";
          }
        );
      });

      devShells = forEachSystem (pkgs: {
        default = pkgs.mkShell {
          env.TYPST_FONT_PATHS = "${
            pkgs.google-fonts.override {
              fonts = [
                "Andika"
                "BadScript"
                "PlaywriteGBJ"
              ];
            }
          }/share/fonts/truetype";
          packages = [
            pkgs.cargo
            pkgs.clippy
            pkgs.rust-analyzer
            pkgs.rustc
            pkgs.rustfmt
            pkgs.typst
            pkgs.mupdf-headless.bin
          ];
          env.RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
