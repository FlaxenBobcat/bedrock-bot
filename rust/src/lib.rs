/// Whether a text (mostly the name of a block or an item) matches a pattern.
#[macro_export]
macro_rules! name_is {
    ($text:expr, $pattern:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($pattern).expect("a valid pattern"));
        PATTERN.is_match($text)
    }};
}

pub mod bot;
pub mod game;
pub mod net;
pub mod path;
pub mod proto;
