# maint-scorecard

An advisory maintainability scorecard for a git repository. `maint-scorecard measure` reads one
commit's tree and the history before it, scores each metric between a green and a red value,
and writes `measure.json`. Run it daily or per release and watch the trend.

It is not a gate. Nothing here fails a build because a number moved: a scorecard that blocks
merges becomes one more thing to satisfy instead of a measurement.

## Use

```sh
nix run github:techzenlabs/maint-scorecard -- measure --repo . --out target/scorecard
```

or, in a flake, take `packages.default` as an input. From a checkout, `just measure ../repo`.

It prints one line per metric (its id, value, score and weight) and a final line with the
score, the partial score, the weight measured and the commit's short sha.

`--rev` names the commit (default `HEAD`), and `--repo` may be any directory inside the work
tree. The numbers come from that commit's whole tree, never the working tree, so the same commit
always measures the same. The history is the commit's ancestors whose committer time falls in
the 90 days up to its own, so an ancestor dated after it is outside the window. Run it in a full
clone: a shallow history that cuts the window is refused, because a cut window would read as a
quiet one. The caller's git configuration does not move any number.

## Metrics

Each metric scores `100 × clamp((red − value) / (red − green), 0, 1)`, and the score is the
weighted mean. The bands are judgment. Read the trend and never compare the absolute score with
another repository.

| id | value | green / red | weight | a rise means |
|---|---|---|---|---|
| `window_clones` | % of lines, per language family (SQL, templates, HCL, CI YAML), inside a whitespace-normalized 10-line window that repeats | 5 / 25 | 5 | copies outside the code |
| `large_files` | % of nonblank code lines in files over 1,500 nonblank lines | 15 / 70 | 6 | files too big to hold in your head |
| `issue_citations` | % of code comment lines citing an issue number (`#` and one to five digits, standing alone) | 2 / 20 | 5 | comments narrating history |
| `config_comments` | comment lines per other nonblank line in build configuration | 0.3 / 2.5 | 4 | configuration buried in prose |
| `doc_words` | words in current-state documentation | 60k / 400k | 3 | prose nobody can keep true |
| `agent_file_words` | words in `AGENTS.md` and `CLAUDE.md`, which every agent session loads | 1,000 / 5,000 | 2 | per-session reading cost |
| `stale_doc_paths` | % of backticked repository paths in current-state documentation that do not exist | 1 / 10 | 3 | documentation rot |
| `tooling_ratio` | nonblank tooling lines (`scripts/`, `xtask/`, `tools/`) per product line | 0.25 / 1.25 | 5 | tooling outgrowing the product |
| `process_commits` | % of the last 90 days' commits that touch no product path | 15 / 50 | 4 | effort spent on process |
| `suppressions` | `#[allow(`, `# noqa` and `type: ignore` per 10,000 nonblank code lines | 3 / 15 | 1 | findings silenced, not fixed |

A product line is a nonblank line of a product file that `product_rust` names (by default any
Rust file under a `src/` directory), up to its first `#[cfg(test)]` line, or of a product file
that `product_lines` names (by default HTML, CSS, JS, TS and SQL). A commit is product work when
it touches a product path that is not excluded.

A metric with nothing to read, such as a share of comment lines in a repository with no comments,
reads 0. A ratio whose denominator is empty while its numerator is not, such as tooling with no
product, has no reading; the run then publishes no `score`, only `partial_score`, rather than
spread the missing weight over the rest.

## Configure

Put a `maint-scorecard.toml` at the repository root. It is read from the commit being measured,
so each commit is measured under the configuration it carried; `--config FILE` uses a file on
disk instead. `maint-scorecard defaults` prints every default as a starting file.

```toml
[paths]
product = ["crates/**", "migrations/**"]
docs_exclude = ["docs/adr/**", "**/CHANGELOG.md"]

[thresholds]
large_file_lines = 1000

[metrics.doc_words]
red = 900000          # move a band
[metrics.agent_file_words]
enabled = false       # or drop a metric from the score
```

Paths are globs: `*` stays inside one directory and `**` crosses them. An unknown key or an
override naming no metric is refused, so a typo cannot fall back to a default. So are a band
whose ends are not finite numbers a finite nonzero distance apart, a weight above 1,000,
`history_days` outside 1 to 3,650, `window_lines` outside 1 to 200, and a configuration file
that is not UTF-8 or is over 1 MiB. The file in the commit is read before the tree, so its
`max_tree_bytes` (default 1 GiB) bounds the tree read. Changing a band,
weight or path set starts a new series; `measure.json` records the configuration it ran under.

## Develop

`nix develop`, then `just test` for rustfmt, Clippy and the tests, or `just check` for
`nix flake check`, which is what CI runs. [docs/plan.md](docs/plan.md) has what is ported, what
is next, and why.

## License

MIT or Apache-2.0, at your option.
