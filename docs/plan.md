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
  numerator and denominator for all ten metrics it ports, exactly.
- **The series is the enabled set.** A metric not yet ported or disabled by configuration is
  not part of the score. A metric that is enabled but cannot be read leaves no `score`, only a
  `partial_score`.
- **Empty is not missing.** A share over an empty whole reads 0. The Python divided and crashed
  there, which in its one repository never happened; in an arbitrary one it would.
- **The tree is read through git, in memory.** `git ls-tree` sizes it against a bound before
  `git cat-file --batch` reads it, and every git call has a deadline and an output cap.
- **No caller setting moves a number.** Every call runs at the work tree's top level, the tree
  is listed with `--full-tree`, and history comes from `git rev-list` and `git diff-tree -z`,
  plumbing that no user configuration reshapes and that never quotes a name. The window ends
  at the commit's own time as well as starting 90 days before it; the original only bounded
  the start, which an ancestor dated after its child could pass.
- **The configuration is a checked type.** Deserializing goes through the same checks as
  parsing, and the commit's file is read, strictly as UTF-8, before the tree it bounds.

## Slices

1. **Done: the tool-free metrics.** `window_clones` (D2), `large_files` (D4),
   `issue_citations` (D6), `config_comments` (D7), `doc_words` (D8), `agent_file_words` (D9),
   `stale_doc_paths` (D10), `tooling_ratio` (D11), `process_commits` (D14), `suppressions`
   (D17), the score, `measure.json` and the configuration.
2. **Token clones (D1), #1.** Exact-token winnowing over Rust and Python: 120-token anchors from
   windows of 20 fingerprints, members' lines counted as duplicated. A native tokenizer for
   each language, no Python.
3. **Complexity and hotspots (D3, D5), #2.** Function NLOC in functions with CCN above 10, and files
   with 50 or more commits in the window and a summed CCN of 500 or more. The Python ran
   `lizard`; whether to call it or compute CCN natively for Rust is this slice's first call.
   Either way `measure.json` gains each file's summed CCN.
4. **Readings that need the outside world, each optional (D13, D15, D16), #3.** Flake check count
   through `nix eval`, CI wall time through `gh` for a configured workflow, and orphans:
   cargo-machete's unused crates plus `just` recipes nothing references. A tool that is absent
   leaves the metric unread; a tool that fails refuses.
5. **The report, #4.** One self-contained HTML page from the stored runs: the score's history, each
   metric's trend, the largest and busiest files. No fetches, no CDN.

## Not ported

- **D12, the self-test share of Python function NLOC.** It measured one repository's habit of
  self-testing Python checkers.
- **D18, module references against a declared layer flow.** It counted the rows of a file that
  repository's own checker kept. A generic form would be a configured command that prints a
  count; not planned until a second repository wants it.
- **The LLM half.** Sampling, two-model grading and the daily driver that pushed to a data
  branch. A later slice can bring them over, once the deterministic half has a consumer.
