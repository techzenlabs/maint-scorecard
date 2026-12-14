# maint-scorecard

An advisory maintainability scorecard for a git repository. `maint-scorecard measure` reads one
commit's tree and the history before it, scores each metric between a green and a red value,
and writes `measure.json`. Run it daily or per release and watch the trend: `maint-scorecard
report` draws the stored runs as one HTML page.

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
| `token_clones` | % of in-scope Rust and Python lines inside a copy of 120 tokens or more, exact token for token | 1 / 6 | 8 | code copied instead of shared |
| `window_clones` | % of lines, per language family (SQL, templates, HCL, CI YAML), inside a whitespace-normalized 10-line window that repeats | 5 / 25 | 5 | copies outside the code |
| `complex_functions` | % of code function lines (lizard's NLOC) in functions with a cyclomatic complexity above 10 | 10 / 50 | 7 | branching too deep to test or follow |
| `large_files` | % of nonblank code lines in files over 1,500 nonblank lines | 15 / 70 | 6 | files too big to hold in your head |
| `hotspots` | code files changed by 50 or more of the last 90 days' commits whose functions sum to a cyclomatic complexity of 500 or more | 0 / 20 | 7 | complexity where the changes are |
| `issue_citations` | % of code comment lines citing an issue number (`#` and one to five digits, standing alone) | 2 / 20 | 5 | comments narrating history |
| `config_comments` | comment lines per other nonblank line in build configuration | 0.3 / 2.5 | 4 | configuration buried in prose |
| `doc_words` | words in current-state documentation | 60k / 400k | 3 | prose nobody can keep true |
| `agent_file_words` | words in `AGENTS.md` and `CLAUDE.md`, which every agent session loads | 1,000 / 5,000 | 2 | per-session reading cost |
| `stale_doc_paths` | % of backticked repository paths in current-state documentation that do not exist | 1 / 10 | 3 | documentation rot |
| `tooling_ratio` | nonblank tooling lines (`scripts/`, `xtask/`, `tools/`) per product line | 0.25 / 1.25 | 5 | tooling outgrowing the product |
| `flake_checks` | attributes of the flake's `checks.<system>`, through `nix eval` | 60 / 250 | 3 | gates piling up faster than they retire |
| `process_commits` | % of the last 90 days' commits that touch no product path | 15 / 50 | 4 | effort spent on process |
| `ci_minutes` | median wall minutes of the configured workflow's last 100 green pull request runs finished by the commit time, through `gh` | 10 / 45 | 3 | a slower wait for every change |
| `orphans` | unused crates (cargo-machete), vulture findings at 80% confidence, and just recipes and scripts nothing references | 0 / 20 | 1 | code and tooling nobody calls |
| `suppressions` | `#[allow(`, `# noqa` and `type: ignore` per 10,000 nonblank code lines | 3 / 15 | 1 | findings silenced, not fixed |

`token_clones` tokenizes each file natively: Rust through tree-sitter-rust, Python as CPython
3.14's `tokenize` module splits it. Every run of `tokens` tokens is fingerprinted, winnowing keeps
the least fingerprint of each `window` consecutive ones as an anchor, and the places an anchor
occurs whose tokens are equal form a clone group. A copy of `tokens + window - 1` tokens always
shares an anchor; a shorter one may. Every line from a member's first token to its last counts
once. Test code (a fixture path, a Rust item under `#[cfg(test)]` or a test attribute, a Python
`def` or `class` with a fixture name) is compared apart from production code, so no copy spans
the two, though a group can hold members of both. The whole is every line of the in-scope files.
`measure.json` records the number of groups as `token_clone_groups`.

The reading is missing, not zero, when a file does not parse as Rust or tokenize as Python, when
a file sits under a directory named `vendor`, `vendored` or `generated` or has a generated-code
header in its first ten lines, or when the inventory passes its bounds: 5,000 files, 64 MiB in
all, 4 MiB in one file, 8 million tokens, 20,000 groups or 100,000 members. An unread file would
make the share a guess. Name the file in `token_clones.exclusions` with a reason, or in
`paths.exclude`.

A product line is a nonblank line of a product file that `product_rust` names (by default any
Rust file under a `src/` directory), up to its first `#[cfg(test)]` line, or of a product file
that `product_lines` names (by default HTML, CSS, JS, TS and SQL). A commit is product work when
it touches a product path that is not excluded.

`complex_functions` and `hotspots` read [lizard](https://github.com/terryyin/lizard), run once
per measurement over the code files of the commit's tree, exported to a temporary directory.
The export ignores the tree's own `.gitattributes` and the user's global attributes file, so an
`export-ignore` or `export-subst` there does not change what is measured; an `export-ignore` in
the repository's `.git/info/attributes` still applies, and a code file it drops leaves both metrics
with no reading, as does a code path holding a line break or a double quote, which lizard's file
list and CSV cannot carry, or a code file name that is not valid UTF-8. Only code files can be
hotspots, however low the thresholds. The package carries lizard 1.24.1 on its `PATH`. Run
outside the package without lizard installed, both metrics have no reading and the run has no
`score`; a lizard that fails, or prints output that is not its CSV, refuses the run, and so does
one that runs past `lizard_timeout_seconds`, counted until its output closes, so a worker it
leaves holding that output is stopped too. `measure.json` records the version under
`external_tools.lizard`, the hotspots' paths under `hotspot_files`, and each `files` entry as
`[path, nonblank lines, commits in the window, summed complexity]`, the fourth element only when
lizard read the tree.

Three metrics read the outside world, and each is optional. `flake_checks` is measured when the
commit holds `flake.nix`, `ci_minutes` when `[ci] workflow` names a workflow, and `orphans`
always; an override's `enabled` decides over either rule. A program that is not installed leaves
its metric without a reading, as does a flake evaluation that exits nonzero or prints no count.
A program that runs and fails refuses the run: `gh` answering 404 for an account that cannot
read the repository is no measurement, not a quiet one. The package carries cargo-machete,
vulture, just and, last on `PATH`, gh; `flake_checks` uses the `nix` already on `PATH`.

- `flake_checks` evaluates `git+file://REPO?rev=SHA#checks.SYSTEM`, so it counts the measured
  commit's checks, not the working tree's.
- `ci_minutes` asks `gh run list` in the repository for at most 300 green `pull_request` runs
  created by the commit time, keeps those whose last update is no later than it, and takes the
  median of the latest-created 100: a run that finishes later cannot move an old commit's
  number, though a rerun moves its own run's finish. The value is rounded to one decimal; the
  numerator is how many runs the median was taken over.
- `orphans` sums three parts, recorded as `orphan_parts` in `measure.json`. cargo-machete's
  unused dependencies, when the commit has a root `Cargo.toml`. vulture's findings at 80%
  confidence over the paths in `[orphans] python` that the commit holds, when it holds any. And
  each recipe of a root `justfile` that no other recipe and no file in `[orphans] references`
  names, plus each script in `[orphans] scripts` that no file but its own names: no file in
  those references and not the justfile, each searched on its own. A script is named by its
  file name anywhere, or by `import STEM` or `from STEM` standing as words of their own. A
  recipe is named only with no word character or `-` beside it. cargo-machete must exit 1
  exactly when it lists a crate and vulture 3 exactly when it reports a finding; an exit that
  disagrees with the output refuses.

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
hotspot_commits = 30  # a hotspot also needs hotspot_ccn (500) summed complexity

[ci]
workflow = "ci.yml"   # turns ci_minutes on

[flake]
system = "aarch64-darwin"   # default x86_64-linux

[orphans]
python = ["scripts"]                     # vulture's paths, each read where the commit has it; empty, the default, skips it
python_exclude = ["scripts/partial.py"]  # vulture's --exclude patterns
scripts = ["scripts/**/*.{py,js,sh}"]    # the default
scripts_exclude = ["**/lib/**"]          # the default
references = [".github/**", "nix/**", "scripts/**", "flake.nix", "**/*.md"]  # the default

[metrics.doc_words]
red = 900000          # move a band
[metrics.agent_file_words]
enabled = false       # or drop a metric from the score
```

The token-clone inventory has a table of its own. Every line of an excluded file the tree holds
counts as copied, so an exclusion records debt rather than hiding it; this holds even for a file
`paths.exclude` keeps out of the whole, as it did in the scorecard this was ported from.

```toml
[token_clones]
scope = ["**/*.rs", "**/*.py"]       # the default; paths.exclude still applies
tokens = 120                         # 40 to 500
window = 20                          # 1 to 100
fixture_paths = ["**/tests/**", "**/fixtures/**", "**/tests.*", "**/*_tests.*", "**/test_*"]
fixture_names = ["test_*", "Test*"]  # Python def and class names

[token_clones.exclusions]
"src/schema.rs" = "Written by the schema generator; regenerated, never edited."
```

The thresholds are `large_file_lines` (1500), `history_days` (90), `window_lines` (10),
`max_tree_bytes` (1 GiB), `complex_function_ccn` (10), `hotspot_commits` (50), `hotspot_ccn`
(500) and `lizard_timeout_seconds` (1800). `lizard_timeout_seconds` must be at least 1.

Paths are globs: `*` stays inside one directory and `**` crosses them. An unknown key or an
override naming no metric is refused, so a typo cannot fall back to a default. So are a band
whose ends are not finite numbers a finite nonzero distance apart, a weight above 1,000,
`history_days` outside 1 to 3,650, `window_lines` outside 1 to 200, a token-clone exclusion that
is not one `.rs` or `.py` file inside the token-clone scope or that gives no reason, a
configuration file that is not UTF-8 or is over 1 MiB, and an outside setting that cannot run: a
`[flake] system` that is not letters, digits, `_` and `-`, an empty workflow, `ci_minutes`
enabled with no workflow, a vulture path that leaves the tree, or an exclude pattern holding the
comma vulture splits on. An exclusion still counts toward the inventory's file and byte bounds.
The file in the commit is read before the tree, so its `max_tree_bytes` (default 1 GiB) bounds
the tree read. Changing a band, weight or path set starts a new series; `measure.json` records
the configuration it ran under.

## Report

`maint-scorecard report --runs DIR --out report.html` writes one HTML page over stored runs.
`DIR` holds one directory per run, each with the `measure.json` that `measure` wrote:

```
runs/
  2026-03-01/measure.json
  2026-03-08/measure.json
```

`measure --out runs/2026-03-08` adds a run. A directory may take any UTF-8 name: runs are ordered
by commit time, then by name. An entry whose name starts with `.` is skipped; any other entry that
is not a directory with a UTF-8 name holding a `measure.json` is refused, and so is a
`measure.json` that is not a regular file, a link included.

The page has, in order: the score history; one small chart per metric, scaled between its
green and red bounds; the newest run's metrics with their change since the previous run of the
same series; a treemap of the newest run's sized files, where a rectangle's area is its
nonblank lines at one scale across the whole map and its colour is its commits in the history
window, which ends with the measured commit and includes it; a log-log scatter of lines
against commits; the biggest and most-changed files; and each series' configuration. Metrics are
read by id, so a metric this build does not know is still listed, without a definition. Every
chart has an `aria-label` describing it, led by the commit dates or the history window it covers,
and is followed by a table of the numbers it draws; each metric's table lists every run, with
the green and red bounds it used, or says the metric is absent from it. Values and bounds are
written exactly, as the shortest decimal that reads back as the stored number.

A run whose recorded configuration differs from the run before starts a new series, and no line
joins two series; a dashed rule marks where each one starts. Configurations compare as parsed
TOML, so key order does not matter, but a build that records a new configuration key starts a new
series too. The change shown for the latest run is against the run before only when both are in
one series.

The page is self-contained: inline CSS and inline SVG, no script, nothing loaded from anywhere. It
follows the reader's light or dark preference. In both schemes every text colour pair holds a
contrast of at least 4.5:1 (body and secondary text on the page and on the score box, and each
treemap label on its fill) and every data mark at least 3:1 (lines and points on the page and
the score box, the chart guides that place them, among them each metric chart's green and red
rules, dashed rules, and the outline drawn around every treemap rectangle and legend chip, so
that the palest fills still stand apart from the page). A test computes the WCAG ratios
from the palette the CSS is generated from.

The input is bounded. `--max-runs` (default 1000) refuses a runs directory holding more runs,
`--max-measure-bytes` (default 33554432) refuses a larger `measure.json`, and a `measure.json`
whose `format` this build does not read (it reads `1`) is refused. These are flags, not keys in
`maint-scorecard.toml`, because that file is read from a measured commit and recorded in every run.

## Develop

`nix develop`, then `just test` for rustfmt, Clippy and the tests, or `just check` for
`nix flake check`, which is what CI runs. [docs/plan.md](docs/plan.md) has what is ported, what
is next, and why.

## License

MIT or Apache-2.0, at your option.
