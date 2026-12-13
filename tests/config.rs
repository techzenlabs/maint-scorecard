//! What a configuration file may and may not say.

use maint_scorecard::config::Config;
use maint_scorecard::metric::Metric;
use maint_scorecard::tree::Tree;

fn refusal(text: &str) -> String {
    match Config::parse(text, "maint-scorecard.toml") {
        Ok(_) => String::from("accepted"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn every_default_pattern_compiles_and_survives_a_round_trip() {
    let defaults = Config::default();
    for set in [
        &defaults.paths().exclude,
        &defaults.paths().code,
        &defaults.paths().product,
        &defaults.paths().tooling,
    ] {
        assert_ne!(set.patterns().len(), 0);
    }
    assert!(
        defaults.paths().tooling.is_match("scripts/x.py")
            && defaults.paths().product.is_match("src/a/b.rs")
    );
    let text = defaults.to_toml().map_err(|e| e.to_string());
    let again = text.and_then(|t| Config::parse(&t, "round trip").map_err(|e| e.to_string()));
    let again = again.map(|c| {
        (
            c.paths().code.patterns().to_vec(),
            c.window_families().len(),
        )
    });
    assert_eq!(again, Ok((defaults.paths().code.patterns().to_vec(), 4)));
}

#[test]
fn an_empty_file_is_every_default() {
    let config = Config::parse("", "empty").map_err(|e| e.to_string());
    let families = config.map(|c| (c.window_families().len(), c.band(Metric::LargeFiles)));
    assert_eq!(families, Ok((4, Metric::LargeFiles.default_band())));
}

#[test]
fn an_override_moves_only_what_it_names() {
    let config =
        Config::parse("[metrics.doc_words]\nred = 900000\n", "t").map_err(|e| e.to_string());
    let band = config.map(|c| c.band(Metric::DocWords));
    let base = Metric::DocWords.default_band();
    assert_eq!(
        band.map(|b| (b.green, b.red, b.weight)),
        Ok((base.green, 900_000.0, base.weight))
    );
}

#[test]
fn an_unknown_key_is_refused_not_ignored() {
    assert!(refusal("[paths]\nprodcut = [\"src/**\"]\n").contains("unknown field `prodcut`"));
    assert!(refusal("[thresholds]\nhistory = 30\n").contains("unknown field `history`"));
}

#[test]
fn an_override_for_no_metric_is_refused_and_the_metrics_are_named() {
    let got = refusal("[metrics.doc_word]\nweight = 1\n");
    assert!(
        got.contains("no metric is called doc_word") && got.contains("doc_words"),
        "{got}"
    );
}

#[test]
fn a_band_with_no_width_is_refused() {
    let got = refusal("[metrics.large_files]\ngreen = 70\n");
    assert!(
        got.contains("large_files: green and red must be finite numbers"),
        "{got}"
    );
}

#[test]
fn a_band_whose_width_overflows_is_refused() {
    let got = refusal("[metrics.doc_words]\ngreen = -1e308\nred = 1e308\n");
    assert!(
        got.contains("doc_words: green and red must be finite numbers"),
        "{got}"
    );
}

#[test]
fn a_weight_above_the_bound_is_refused() {
    let got = refusal("[metrics.doc_words]\nweight = 4294967295\n");
    assert!(got.contains("the weight at most 1000"), "{got}");
}

#[test]
fn thresholds_outside_their_range_are_refused() {
    let got = refusal("[thresholds]\nhistory_days = 22000\n");
    assert!(got.contains("history_days must be 1 to 3650"), "{got}");
    let got = refusal("[thresholds]\nwindow_lines = 50000\n");
    assert!(got.contains("window_lines must be 1 to 200"), "{got}");
}

#[test]
fn deserializing_directly_runs_the_same_checks() {
    let got = toml::from_str::<Config>("[metrics.doc_words]\ngreen = 0\nred = 0\n");
    let got = got.map_err(|e| e.to_string());
    assert!(
        got.as_ref()
            .is_err_and(|e| e.contains("doc_words: green and red must be finite numbers")),
        "{:?}",
        got.map(|_| ())
    );
}

#[test]
fn deserializing_directly_checks_the_token_clone_settings() {
    for (text, said) in [
        (
            "[token_clones]\ntokens = 39\n",
            "token_clones.tokens must be in 40..=500, not 39",
        ),
        (
            "[token_clones.exclusions]\n\"src/a.rs\" = \" \"\n",
            "src/a.rs needs a reason",
        ),
    ] {
        let got = toml::from_str::<Config>(text).map(|_| ());
        assert!(
            got.as_ref().is_err_and(|e| e.to_string().contains(said)),
            "{text}: {got:?}"
        );
    }
}

#[test]
fn an_invalid_glob_is_refused() {
    assert!(refusal("[paths]\nproduct = [\"src/[\"]\n").contains("maint-scorecard.toml"));
}

#[test]
fn token_clone_settings_outside_their_bounds_are_refused() {
    for (text, said) in [
        (
            "tokens = 39",
            "token_clones.tokens must be in 40..=500, not 39",
        ),
        (
            "tokens = 501",
            "token_clones.tokens must be in 40..=500, not 501",
        ),
        (
            "window = 0",
            "token_clones.window must be in 1..=100, not 0",
        ),
        (
            "window = 101",
            "token_clones.window must be in 1..=100, not 101",
        ),
    ] {
        let got = refusal(&format!("[token_clones]\n{text}\n"));
        assert!(got.contains(said), "{text}: {got}");
    }
    assert_eq!(
        refusal("[token_clones]\ntokens = 40\nwindow = 100\n"),
        "accepted"
    );
}

#[test]
fn a_token_clone_exclusion_names_one_file_in_the_scope() {
    for path in [
        "src/*.rs",
        "src/../a.rs",
        "src//a.rs",
        "src/{a,b}.rs",
        "src/a.js",
    ] {
        let got = refusal(&format!(
            "[token_clones.exclusions]\n\"{path}\" = \"why\"\n"
        ));
        assert!(
            got.contains(&format!(
                "{path} is not one .rs or .py file inside token_clones.scope"
            )),
            "{path}: {got}"
        );
    }
    assert_eq!(
        refusal("[token_clones.exclusions]\n\"src/a.rs\" = \"why\"\n"),
        "accepted"
    );
}

/// The share's whole is the scope's Rust and Python files only, so an exclusion of any other
/// file, even one a broad scope matches, would count lines the whole never holds.
#[test]
fn a_token_clone_exclusion_is_a_rust_or_python_file_even_in_a_broad_scope() {
    let broad = "[token_clones]\nscope = [\"src/**\"]\n[token_clones.exclusions]\n";
    let got = refusal(&format!("{broad}\"src/data.json\" = \"generated data\"\n"));
    assert!(
        got.contains("src/data.json is not one .rs or .py file inside token_clones.scope"),
        "{got}"
    );
    for path in ["src/a.rs", "src/a.py"] {
        assert_eq!(
            refusal(&format!("{broad}\"{path}\" = \"why\"\n")),
            "accepted",
            "{path}"
        );
    }
}

#[test]
fn a_token_clone_exclusion_gives_its_reason() {
    let got = refusal("[token_clones.exclusions]\n\"src/a.rs\" = \"  \"\n");
    assert!(got.contains("src/a.rs needs a reason"), "{got}");
}

#[test]
fn a_zero_lizard_timeout_is_refused_and_zero_hotspot_thresholds_are_not() {
    let got = refusal("[thresholds]\nlizard_timeout_seconds = 0\n");
    assert!(
        got.contains("thresholds.lizard_timeout_seconds must be at least 1"),
        "{got}"
    );
    assert_eq!(
        refusal("[thresholds]\nhotspot_commits = 0\nhotspot_ccn = 0\n"),
        "accepted"
    );
}

#[test]
fn deserializing_directly_checks_the_lizard_timeout() {
    let text = "[thresholds]\nlizard_timeout_seconds = 0\n";
    let got = toml::from_str::<Config>(text).map(|_| ());
    assert!(
        got.as_ref().is_err_and(|e| e
            .to_string()
            .contains("thresholds.lizard_timeout_seconds must be at least 1")),
        "{got:?}"
    );
}

#[test]
fn the_outside_readings_refuse_settings_they_cannot_run() {
    for (text, expected) in [
        (
            "[flake]\nsystem = \"x86_64-linux#x\"\n",
            "flake.system must be",
        ),
        ("[flake]\nsystem = \"\"\n", "flake.system must be"),
        ("[ci]\nworkflow = \"\"\n", "ci.workflow is empty"),
        (
            "[metrics.ci_minutes]\nenabled = true\n",
            "ci_minutes is enabled but ci.workflow names no workflow",
        ),
        (
            "[orphans]\npython = [\"../elsewhere\"]\n",
            "orphans.python must name paths inside",
        ),
        (
            "[orphans]\npython = [\"/abs\"]\n",
            "orphans.python must name paths inside",
        ),
        (
            "[orphans]\npython = [\"\"]\n",
            "orphans.python must name paths inside",
        ),
        ("[orphans]\npython_exclude = [\"a,b\"]\n", "holds a comma"),
        ("[orphans]\nscript = []\n", "unknown field `script`"),
    ] {
        let got = refusal(text);
        assert!(got.contains(expected), "{text}: {got}");
    }
    assert_eq!(
        refusal("[ci]\nworkflow = \"ci.yml\"\n[metrics.ci_minutes]\nenabled = true\n"),
        "accepted"
    );
}

#[test]
fn flake_checks_and_ci_minutes_are_on_only_where_they_can_be_read() {
    let bare = Tree::from_texts("0", 0, &[("src/lib.rs", "")]);
    let flake = Tree::from_texts("0", 0, &[("flake.nix", "")]);
    let defaults = Config::default();
    assert!(!defaults.enabled(Metric::FlakeChecks, &bare));
    assert!(defaults.enabled(Metric::FlakeChecks, &flake));
    assert!(!defaults.enabled(Metric::CiMinutes, &flake));
    assert!(defaults.enabled(Metric::Orphans, &bare));
    let configured = Config::parse(
        "[ci]\nworkflow = \"ci.yml\"\n[metrics.flake_checks]\nenabled = false\n",
        "t",
    )
    .map_err(|e| e.to_string());
    let on = configured.map(|c| {
        (
            c.enabled(Metric::CiMinutes, &bare),
            c.enabled(Metric::FlakeChecks, &flake),
        )
    });
    assert_eq!(on, Ok((true, false)));
}

#[test]
fn deserializing_directly_checks_the_outside_settings() {
    let text = "[ci]\nworkflow = \"\"\n";
    let got = toml::from_str::<Config>(text).map(|_| ());
    assert!(
        got.as_ref()
            .is_err_and(|e| e.to_string().contains("ci.workflow is empty")),
        "{got:?}"
    );
}
