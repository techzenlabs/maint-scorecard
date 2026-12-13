//! What a configuration file may and may not say.

use maint_scorecard::config::Config;
use maint_scorecard::metric::Metric;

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
fn an_invalid_glob_is_refused() {
    assert!(refusal("[paths]\nproduct = [\"src/[\"]\n").contains("maint-scorecard.toml"));
}
