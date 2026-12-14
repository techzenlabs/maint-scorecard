//! Colour tables for the light and dark schemes, and the foreground/background pairs that must
//! stay legible.
//!
//! The stylesheet's custom properties are generated from [`SCHEMES`]; a test walks the same
//! tables and requires 4.5:1 for each pair in [`TEXT_PAIRS`] and 3:1 for each pair in
//! [`MARK_PAIRS`], in either scheme.

/// A colour scheme: custom property names mapped to `#rrggbb` values.
#[derive(Debug)]
pub struct Scheme {
    pub name: &'static str,
    pub colours: &'static [(&'static str, &'static str)],
}

impl Scheme {
    #[must_use]
    pub fn colour(&self, key: &str) -> Option<&'static str> {
        self.colours
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| *value)
    }
}

/// Property roles: `surface` is the page background and `raised` the summary box behind the
/// score; `ink` is body text and `ink2` secondary text, axis labels and the outline around
/// every treemap rectangle and legend chip; `rule` draws table borders and heading rules; `grid`
/// draws the chart guides, the score's gridlines and each metric panel's green and red rules;
/// `s1` draws the trend lines and points. `heat0` (fewest commits) to `heat4` (most) fill treemap
/// rectangles, and `on0` to `on4` are the label colours used on top of each.
pub const SCHEMES: [Scheme; 2] = [
    Scheme {
        name: "light",
        colours: &[
            ("surface", "#ffffff"),
            ("raised", "#f2f4f7"),
            ("ink", "#1b1f24"),
            ("ink2", "#4f5661"),
            ("rule", "#c9ced6"),
            ("grid", "#858c96"),
            ("s1", "#1f6fbf"),
            ("heat0", "#e8eef4"),
            ("heat1", "#b3cde6"),
            ("heat2", "#6a9fd1"),
            ("heat3", "#2f6ca8"),
            ("heat4", "#173e66"),
            ("on0", "#1b1f24"),
            ("on1", "#1b1f24"),
            ("on2", "#1b1f24"),
            ("on3", "#ffffff"),
            ("on4", "#ffffff"),
        ],
    },
    Scheme {
        name: "dark",
        colours: &[
            ("surface", "#16181c"),
            ("raised", "#22262c"),
            ("ink", "#eceff3"),
            ("ink2", "#b0b7c1"),
            ("rule", "#3b414a"),
            ("grid", "#666e7a"),
            ("s1", "#5ea3e6"),
            ("heat0", "#2a2f36"),
            ("heat1", "#1d3f63"),
            ("heat2", "#275f96"),
            ("heat3", "#6aa6dd"),
            ("heat4", "#b9d6f1"),
            ("on0", "#eceff3"),
            ("on1", "#ffffff"),
            ("on2", "#ffffff"),
            ("on3", "#16181c"),
            ("on4", "#16181c"),
        ],
    },
];

/// (foreground, background) for every place the page sets text.
pub const TEXT_PAIRS: [(&str, &str); 9] = [
    ("ink", "surface"),
    ("ink2", "surface"),
    ("ink", "raised"),
    ("ink2", "raised"),
    ("on0", "heat0"),
    ("on1", "heat1"),
    ("on2", "heat2"),
    ("on3", "heat3"),
    ("on4", "heat4"),
];

/// (mark, background) for every non-text element that carries data: trend lines and points, the
/// chart guides that place them (gridlines and the green and red rules), the dashed series and
/// threshold rules, and the outline that separates a pale treemap rectangle or legend chip from
/// the page.
pub const MARK_PAIRS: [(&str, &str); 5] = [
    ("s1", "surface"),
    ("s1", "raised"),
    ("ink", "surface"),
    ("ink2", "surface"),
    ("grid", "surface"),
];

/// Custom property declarations: the light scheme on `:root`, the dark one inside a
/// `prefers-color-scheme: dark` media query.
#[must_use]
pub fn css() -> String {
    let declare = |scheme: &Scheme| {
        let mut out = format!("color-scheme:{};", scheme.name);
        for (name, value) in scheme.colours {
            put!(out, "--{name}:{value};");
        }
        out
    };
    let [light, dark] = &SCHEMES;
    format!(
        ":root{{{}}}\n@media (prefers-color-scheme:dark){{:root{{{}}}}}\n",
        declare(light),
        declare(dark)
    )
}
