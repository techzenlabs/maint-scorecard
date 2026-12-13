{
  description = "maint-scorecard: an advisory maintainability scorecard for a git repository";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
  };

  outputs = inputs @ {
    self,
    nixpkgs,
    flake-parts,
  }:
    flake-parts.lib.mkFlake {inherit inputs;} {
      systems = ["x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin"];

      perSystem = {pkgs, ...}: let
        # lizard 1.24.1, not the 1.24.3 nixpkgs carries: 1.24.3 reads JavaScript
        # differently (it counts a call in a conditional expression as a
        # function, and stops with an IndexError on some valid files), so the
        # same tree reads different complexity. 1.24.1 is the version the
        # original scorecard's stored series was measured with.
        lizard = pkgs.python3Packages.lizard.overridePythonAttrs (_: rec {
          version = "1.24.1";
          src = pkgs.fetchFromGitHub {
            owner = "terryyin";
            repo = "lizard";
            tag = version;
            hash = "sha256-vVnk/GMPiLwnFiRD8IA08u5zS2f85cTcbQTPUnc58f4=";
          };
        });
        unwrapped = pkgs.rustPlatform.buildRustPackage {
          pname = "maint-scorecard";
          version = "0.1.0";
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter = path: _type: let
              base = baseNameOf path;
            in
              base != "result" && base != ".git" && base != "target";
          };
          cargoLock.lockFile = ./Cargo.lock;
          # The integration tests build throwaway repositories with git and run
          # the real lizard over them.
          nativeCheckInputs = [pkgs.gitMinimal lizard];
          doCheck = true;
          meta = {
            description = "Advisory maintainability scorecard for a git repository";
            mainProgram = "maint-scorecard";
            license = with pkgs.lib.licenses; [mit asl20];
          };
        };
        # The tool reads a repository through git and complexity through
        # lizard, so the package carries both rather than trusting PATH.
        maint-scorecard = pkgs.symlinkJoin {
          name = "maint-scorecard";
          paths = [unwrapped];
          nativeBuildInputs = [pkgs.makeWrapper];
          postBuild = ''
            wrapProgram $out/bin/maint-scorecard \
              --prefix PATH : ${pkgs.lib.makeBinPath [pkgs.gitMinimal lizard]}
          '';
          inherit (unwrapped) meta;
        };
        # The release build's tests plus the two source gates that do not
        # belong in it: rustfmt and Clippy with every warning an error.
        quality = unwrapped.overrideAttrs (old: {
          nativeCheckInputs = (old.nativeCheckInputs or []) ++ [pkgs.rustfmt pkgs.clippy];
          postCheck =
            (old.postCheck or "")
            + ''
              cargo fmt --all -- --check
              cargo clippy --all-targets --all-features -- -D warnings
            '';
        });
      in {
        packages.maint-scorecard = maint-scorecard;
        packages.default = maint-scorecard;

        devShells.default = pkgs.mkShell {
          packages = [
            pkgs.cargo
            pkgs.rustc
            pkgs.rustfmt
            pkgs.clippy
            pkgs.rust-analyzer
            pkgs.gitMinimal
            lizard
            pkgs.just
            pkgs.alejandra
          ];
        };

        checks = {
          maint-scorecard = quality;
          nix-format = pkgs.runCommand "nix-format" {nativeBuildInputs = [pkgs.alejandra];} ''
            alejandra --check ${./flake.nix}
            touch $out
          '';
        };

        formatter = pkgs.alejandra;
      };
    };
}
