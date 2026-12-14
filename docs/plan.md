# Plan: porting the maintainability scorecard

This tool is a Rust port of a Python maintainability scorecard that one application repository
ran daily: 18 deterministic metrics, an LLM-graded sample, a daily driver that published to an
orphan branch, and an HTML report. The port makes the deterministic half usable in any
repository, with that repository's paths in a configuration file instead of in the code.

## Decisions

- **Rust, with a flake.** Packaged like `techzenlabs/okf-tools`, so a consumer pins it as a
  flake input.
- **Paths are configuration.** Every path set is a glob list in `maint-scorecard.toml`, read from
  the measured commit. The defaults fit a Cargo workspace with `src/`, `crates/` or `apps/`.
- **Metrics have names, not numbers.** Each keeps its original number in `origin` (`D2`, `D4`,
  and so on), so a series recorded by the Python can be read against this one.
- **Same definitions, same counts.** Lines split where Python's `str.splitlines` splits, so a
  file holding a form feed or `U+2028` counts the same lines in both. With the original
  repository's paths in a configuration file, the first slice reproduced a stored run's
  numerator and denominator for all ten metrics it ports, exactly. The outside readings matched
  too: the flake check count, the orphan count with each of its three parts, and the CI minutes
  from a fresh `gh` reading.
- **The series is the enabled set.** A metric not yet ported or disabled by configuration is
  not part of the score. A metric that is enabled but cannot be read leaves no `score`, only a
  `partial_score`.
- **Empty is not missing.** A share over an empty whole reads 0. The Python divided and crashed
  there, which in its one repository never happened; in an arbitrary one it would.
- **Token words are the original's, byte for byte.** A clone group is decided by equal words,
  and the anchors by the words' hashes, so a word spelled differently moves both. Rust is read
  through the tree-sitter crate at 0.25 and tree-sitter-rust pinned at 0.24.0, the versions the
  original ran, and a leaf's word is its node kind and its text. Python is tokenized natively,
  following CPython 3.14's `tokenize` down to how it splits f-strings, and over the parity
  commit's Python files it gave the same words, lines and test flags as the original. Each
  word's code is its BLAKE2b digest at eight bytes, as `hashlib` gave it, and the rolling
  hash and winnowing are the original's, mod 2^64.
- **An unreadable source leaves the metric unread.** A file that does not parse or tokenize,
  one that looks vendored or generated, or an inventory past its bounds gives `token_clones` no
  reading, with the reason. The original refused the whole report; here the other metrics are
  still read, and the score is withheld as for any missing metric. Python is tokenized, not
  parsed, so text that tokenizes but would not parse is read where the original refused it. A
  Rust grammar that does not load is a defect in this tool's build, not in the repository, so
  it refuses the run instead.
- **Exclusions are the original's.** Each names one `.rs` or `.py` file inside
  `token_clones.scope`, with a reason, and anything else is refused: the share's whole is only
  the scope's Rust and Python files, so an excluded file of another kind would add lines to the
  part that the whole never holds, and could put the share above 100%. An excluded file is not
  read, but it still counts toward the inventory's file and byte bounds, as it did there.
- **Test code is configuration.** Which paths are tests throughout, and which Python `def` and
  `class` names mark a test, are `token_clones.fixture_paths` and `fixture_names`. The defaults
  are common conventions; the original repository's own naming markers live in the parity
  configuration, outside this repository. Rust's `#[cfg(test)]` and test attributes are the
  language's, so they are code.
- **Two of the original's edges are kept, for the series.** An excluded file counts all its
  lines as copied even when `paths.exclude` keeps it out of the whole, and a Python copy that
  ends at the end of a file counts the line after it, where `tokenize` puts the closing
  `DEDENT`. Both are a handful of lines in a real repository, and the original counted both.
- **No CPU-time bound.** The original bounded each phase's CPU seconds; here the token bound
  bounds the work.
- **An outside metric is on only where it can be read.** `flake_checks` is part of the series
  when the commit holds `flake.nix`, `ci_minutes` when a workflow is configured; a repository
  without either never carries a missing reading for them. `orphans` is always on, and each of
  its parts runs only when the commit has what it reads: a root `Cargo.toml`, a root
  `justfile`, and for vulture the configured Python paths the commit holds, as a file or as a
  directory with a file under it. vulture exits 1 on a path that does not exist, so passing it
  every configured path would refuse every commit from before a configured directory was
  added, and one configuration is meant to measure a whole history. With none held, vulture
  does not run and its part is 0.
- **Absent is no reading; failed is a refusal; `nix eval` is the exception.** A program that will
  not start because it is not installed leaves the metric missing. One that runs and fails
  refuses the run, with its error. An evaluation that exits nonzero or prints no count is
  missing, not refused, as the original read it: an old commit whose flake no longer evaluates
  is a fact about that commit. The original read a count from a failed evaluation when its
  output held one; here only an exit of 0 vouches for a count.
- **`ci_minutes`' numerator is the run count.** The original stored the median itself as the
  numerator, as it did for every count; a numerator here is an integer, and how many runs the
  median stands on is the number worth keeping beside it. The value matches.
- **Recipes are searched as the original searched them; scripts are not.** Recipe records are
  searched as Python's `json.dumps` writes them, so an escaped character borders a name the same
  way. The original joined the references and the justfile with no separator, so a script name
  could form across the end of one file and the start of the next. It took a script's own text
  out with a global replace, which also took the same text, and any reference in it, out of
  every other file. Here each file is searched on its own, and a script's own file is skipped by
  its path. The original's import pattern matched `import STEM` inside a longer word and let a
  `.` in a stem match any character; here the pattern needs a word boundary in front and the
  stem is escaped. At the parity commit the orphan parts are the same either way.
- **gh is the caller's.** The dev shell does not carry gh and the package puts its own last on
  `PATH`: a gh already on `PATH` knows which account can read the repository, and one carried
  here signed in to the active account answered 404 for a private repository the caller's could
  read.
- **The tree is read through git, in memory.** `git ls-tree` sizes it against a bound before
  `git cat-file --batch` reads it, and every git call has a deadline and an output cap.
- **No caller setting moves a number.** Every call runs at the work tree's top level, the tree
  is listed with `--full-tree`, and history comes from `git rev-list` and `git diff-tree -z`,
  plumbing that no user configuration reshapes and that never quotes a name. The window ends
  at the commit's own time as well as starting 90 days before it; the original only bounded
  the start, which an ancestor dated after its child could pass.
- **The configuration is a checked type.** Deserializing goes through the same checks as
  parsing, and the commit's file is read, strictly as UTF-8, before the tree it bounds.
- **Complexity comes from lizard, not a native count.** lizard already counts cyclomatic
  complexity for Rust, Python, JavaScript and TypeScript, and calling it is what reproduces the
  stored series; a native count would need a parser per language and would start a new series.
  It runs once per measurement, over the commit's tree exported to disk, and only when an
  enabled metric reads it.
- **lizard is pinned to 1.24.1.** nixpkgs carries 1.24.3, which stops with an `IndexError` on a
  valid JavaScript file in the original repository's tree at the parity commit, and on a small
  synthetic file reports a call inside a conditional expression as a function and a different
  complexity for its caller. 1.24.1 is the version the stored series was measured with.
- **lizard's counts are kept as printed.** 1.24.1 prints an NLOC of -1 for one Python function in
  the original repository; the Python summed it, and summing it reproduces the stored share
  exactly. Only a sum below zero, which no share can be read from, refuses.
- **A file lizard cannot be given leaves no reading.** lizard reads its file list one path per
  line, skips a listed file it cannot open without a word, and prints each path in its CSV inside
  quotes without escaping a quote in it. A code path holding a line break would read as a file
  with no functions, and one holding a double quote would come back as a path it was not given,
  so both leave the two metrics with no reading rather than refuse the whole run. So does a code
  file name git printed as invalid UTF-8, which has no path to give and can decode to another
  file's name, and a code file missing from the export, which an `export-ignore` in the
  repository's `.git/info/attributes` dropped. Each path goes in the list as `./path`, because
  lizard strips a byte-order mark from the start of the list, which would cut the first character
  off a first path beginning with U+FEFF.
- **A deadline covers what a program starts.** An external program runs in a process group of its
  own, and its deadline runs until its output closes, not only until it exits. A worker it leaves
  holding that output would otherwise keep the run waiting past the deadline; at the deadline the
  whole group is killed.
- **The export ignores the tree's attributes.** `git archive` obeys the archived tree's own
  `.gitattributes`, so a common `tests/** export-ignore` would drop code from the export and an
  `export-subst` would rewrite a file. The export runs with `--worktree-attributes` and
  `--git-dir` from its own empty directory, which git 2.56 reads attributes from instead, and with
  `core.attributesFile=/dev/null`. Only `.git/info/attributes` still applies, and the guard above
  catches what it drops.
- **Hotspot candidates are the code files lizard was given.** The window's history names
  documents, configuration and deleted files too; taking candidates from it let a zero
  `hotspot_ccn` count them. With candidates from the tree's code files, every threshold has a
  meaning at zero, so neither hotspot threshold is refused there.
- **A series is a stretch of consecutive runs under one configuration.** The report compares
  each run's recorded configuration, parsed as TOML, with the run before. A return to an earlier
  configuration starts a new series rather than rejoining the old one, since a line between them
  would cross the runs in between; the page says which earlier series it matches.
- **The report's bounds are flags.** A run count and a `measure.json` size cap bound what the
  report reads. They are not keys in `maint-scorecard.toml`, because that file is recorded in
  every run and a report setting there would split a series.
- **The report reads the formats it names.** `READABLE_FORMATS` lists the `measure.json` formats
  the report reads, and a test fails when it lacks the one `measure` writes, so bumping the
  format means deciding whether older runs still read.
- **The pictures are bounded, not the runs.** The treemap draws the 60 largest files as cells
  of their own and folds the rest of each two-level directory into one cell; the scatter plots
  at most 300 files by lines times commits. The original folded every file under its large-file
  threshold, which in a small repository leaves one cell per directory.
- **The no-fetch check is a test.** The original refused to write a page that would load
  anything. Here a test parses the page with an HTML5 parser (`scraper`, a dev-dependency) and
  finds no fetch and no script; the finder is checked against a corpus of pages that fetch and
  pages that only link.
- **Contrast is a test over the palette the CSS is built from.** Text pairs, at 4.5:1 or more:
  `ink` and `ink2` on `surface` and `raised`, and each treemap label `on0` to `on4` on its fill
  `heat0` to `heat4`. Mark pairs, at 3:1 or more: `s1` on `surface` and `raised`, `ink` on
  `surface` (the dashed rules), `ink2` on `surface` and `grid` on `surface` (the gridlines and
  each metric chart's green and red rules). A second test reads the page's stylesheet and fails
  when a line, point or rectangle in a chart draws in a colour no mark pair holds. The palest
  fills are deliberately close to the page (`heat0` is about 1.2:1 in light), so every treemap
  rectangle and legend chip is outlined in `ink2`; the outline, not the fill, is what separates
  a cell from the page. Ratios
  at this commit, light then dark: `ink`/`surface` 16.6 and 15.4, `ink2`/`surface` 7.4 and 8.8,
  `ink2`/`raised` 6.7 and 7.5, the lowest label pair 5.5 and 6.6, `s1`/`raised` 4.7 and 5.7,
  `grid`/`surface` 3.4 and 3.5.
- **The page's wording and styles are written for this tool.** The Python page was the
  reference for what to show, not for how to say it: the explanatory prose, labels, tooltips
  and stylesheet were written afresh rather than translated.
- **The report holds one `files` list.** Runs are read one at a time; each `measure.json` is
  parsed straight into its typed form (a first pass reads only `format`), and of the runs read
  so far only the newest keeps its `files`, the list the page draws. Peak memory is one file's
  bytes and parse plus every run's metric rows and configuration text.
- **A `measure.json` is read only when what was opened is a regular file.** It is opened
  without following a link and without waiting for a writer, which opening a named pipe would
  otherwise do, and the opened file's own type is checked before a byte is read. A check of the
  name followed by a second open could be fooled by swapping the entry between the two.
- **A run directory's name must be UTF-8.** The name is shown on the page and breaks ties in
  the run order; a lossy conversion could give two directories one name.
- **Each metric chart carries its own table.** The table lists every run's value with the green
  and red bounds it was drawn against, since a point's height means nothing without them, and
  names the runs the metric is absent from.
- **Numbers are read and written exactly.** `serde_json` parses with `float_roundtrip`, so two
  bounds one bit apart stay two bounds, and the page writes a value or bound as the shortest
  decimal that reads back as it. A band's position is a fraction of its width, taken on halves
  when a difference overflows.
- **The treemap has one scale.** Every box's title and inset take a different share of its
  area, so all cells are drawn at the scale of the most crowded box, leaving blank room in the
  others, and no cell has a minimum size. A smaller file never draws larger than a bigger one.

## Slices

1. **Done: the tool-free metrics.** `window_clones` (D2), `large_files` (D4),
   `issue_citations` (D6), `config_comments` (D7), `doc_words` (D8), `agent_file_words` (D9),
   `stale_doc_paths` (D10), `tooling_ratio` (D11), `process_commits` (D14), `suppressions`
   (D17), the score, `measure.json` and the configuration.
2. **Done: token clones (D1), #1.** `token_clones`: exact-token winnowing over Rust and Python,
   120-token anchors from windows of 20 fingerprints, every line of every member counted once,
   and the group count in `measure.json` as `token_clone_groups`. With the original
   repository's paths and exclusions in a configuration file, it reproduced the stored run's
   value, numerator, denominator and group count exactly.
3. **Done: complexity and hotspots (D3, D5), #2.** `complex_functions`, function NLOC in functions
   with CCN above 10, and `hotspots`, files with 50 or more commits in the window and a summed CCN
   of 500 or more, all three thresholds configurable. Both read lizard; `measure.json` gains each
   file's summed CCN, the hotspots' paths and lizard's version. With the original
   repository's paths in a configuration file, it reproduced the stored run's D3 value, numerator
   and denominator, the same D5 files, and every sized file's summed CCN exactly.
4. **Done: readings that need the outside world, each optional (D13, D15, D16), #3.**
   `flake_checks` through `nix eval`, `ci_minutes` through `gh` for a configured workflow, and
   `orphans`: cargo-machete's unused crates, vulture at 80% confidence over configured Python
   paths, and `just` recipes and scripts nothing references. A tool that is absent leaves the
   metric unread; a tool that fails refuses.
5. **Done: the report, #4.** `maint-scorecard report` writes one self-contained HTML page from
   the stored runs: the score's history, each metric's trend on its band, the change since the
   run before, a treemap and a size-against-churn scatter of the latest run's files, and the
   largest and busiest files. The LLM grading, suggestions, issues and payoff the original page
   carried are not ported.

## Not ported

- **D12, the self-test share of Python function NLOC.** It measured one repository's habit of
  self-testing Python checkers.
- **D18, module references against a declared layer flow.** It counted the rows of a file that
  repository's own checker kept. A generic form would be a configured command that prints a
  count; not planned until a second repository wants it.
- **The LLM half.** Sampling, two-model grading and the daily driver that pushed to a data
  branch. A later slice can bring them over, once the deterministic half has a consumer.
