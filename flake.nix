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
          # The integration tests build throwaway repositories with git.
          nativeCheckInputs = [pkgs.gitMinimal];
          doCheck = true;
          meta = {
            description = "Advisory maintainability scorecard for a git repository";
            mainProgram = "maint-scorecard";
            license = with pkgs.lib.licenses; [mit asl20];
          };
        };
        # The tool reads a repository through git, so the package carries the
        # git it calls rather than trusting whatever is on PATH.
        maint-scorecard = pkgs.symlinkJoin {
          name = "maint-scorecard";
          paths = [unwrapped];
          nativeBuildInputs = [pkgs.makeWrapper];
          postBuild = ''
            wrapProgram $out/bin/maint-scorecard \
              --prefix PATH : ${pkgs.lib.makeBinPath [pkgs.gitMinimal]}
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
