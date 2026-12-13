set shell := ["bash", "-euo", "pipefail", "-c"]

# Every gate: the package and its tests, rustfmt, Clippy, the flake's format.
check:
    nix flake check

# The fast loop inside the dev shell.
test:
    cargo fmt --all -- --check
    cargo clippy --all-targets --all-features -- -D warnings
    cargo test

# Measure a repository: `just measure ../some-repo HEAD target/scorecard`.
measure repo="." rev="HEAD" out="target/scorecard":
    cargo run --quiet -- measure --repo {{quote(repo)}} --rev {{quote(rev)}} --out {{quote(out)}}
