//! The page's colours, light and dark, and the pairs its text and marks are drawn in.
//!
//! The CSS is built from these tables, and a test reads the same tables to hold every text pair
//! at 4.5:1 or more and every mark pair at 3:1 or more, in both schemes.

/// One colour scheme: each CSS custom property's name and its `#rrggbb` value.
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

/// `surface` is the page, `raised` a tile, `ink` and `ink2` the two text inks, `rule` a grid
/// line, `s1` the series' line and dots. `q0` to `q4` shade a treemap cell by its commits, and
/// `t0` to `t4` are the label inks drawn on them.
pub const SCHEMES: [Scheme; 2] = [
    Scheme {
        name: "light",
        colours: &[
            ("surface", "#ffffff"),
            ("raised", "#f4f4f3"),
            ("ink", "#191919"),
            ("ink2", "#575757"),
            ("rule", "#d9d9d6"),
            ("s1", "#2370cd"),
            ("q0", "#ebebe8"),
            ("q1", "#9dc8f7"),
            ("q2", "#519ced"),
            ("q3", "#1b64be"),
            ("q4", "#0e3d7e"),
            ("t0", "#191919"),
            ("t1", "#191919"),
            ("t2", "#191919"),
            ("t3", "#ffffff"),
            ("t4", "#ffffff"),
        ],
    },
    Scheme {
        name: "dark",
        colours: &[
            ("surface", "#191919"),
            ("raised", "#252525"),
            ("ink", "#efefef"),
            ("ink2", "#b4b4b0"),
            ("rule", "#3d3d3b"),
            ("s1", "#519ced"),
            ("q0", "#2e2e2d"),
            ("q1", "#0e3d7e"),
            ("q2", "#1757ac"),
            ("q3", "#6aabf1"),
            ("q4", "#b6d5f8"),
            ("t0", "#efefef"),
            ("t1", "#ffffff"),
            ("t2", "#ffffff"),
            ("t3", "#191919"),
            ("t4", "#191919"),
        ],
    },
];

/// Every (text, background) pair the page draws text in.
pub const TEXT_PAIRS: [(&str, &str); 9] = [
    ("ink", "surface"),
    ("ink2", "surface"),
    ("ink", "raised"),
    ("ink2", "raised"),
    ("t0", "q0"),
    ("t1", "q1"),
    ("t2", "q2"),
    ("t3", "q3"),
    ("t4", "q4"),
];

/// Every (mark, background) pair a chart's data is drawn in.
pub const MARK_PAIRS: [(&str, &str); 2] = [("s1", "surface"), ("ink", "surface")];

/// The CSS custom properties of every scheme, light first and dark under `prefers-color-scheme`.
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
