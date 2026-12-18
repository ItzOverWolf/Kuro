//! Understands anime release names, for example
//! `[SubsPlease] Sousou no Frieren - 12 (1080p) [ABCD1234]` or
//! `Rascal Does Not Dream of Bunny Girl Senpai (2018) - S01E03 - The World Without You`.
//!
//! The same parser handles folder names (`[DUB S1] Show`, `Show 2nd Season`) and
//! file names (pass the file stem, without extension).

use crate::model::{Audio, Kind};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    /// Show / season / movie title with release tags removed.
    pub title: String,
    pub episode: Option<f32>,
    pub season: Option<u32>,
    pub episode_title: Option<String>,
    /// Movie or Special when the name says so (`Movie 1`, `OVA`, `OADs`, ...).
    pub kind: Option<Kind>,
    /// Creditless OP/ED, menus, previews: not real episodes.
    pub extra: bool,
    pub group: Option<String>,
    pub year: Option<u32>,
    pub audio: Audio,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid regex")
}

macro_rules! regex {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($pattern));
    };
}

regex!(GROUPS, r"\[([^\]]*)\]|\(([^)]*)\)|\{([^}]*)\}");
regex!(YEAR, r"^\s*((?:19[5-9]|20\d)\d)\s*$");
regex!(CRC, r"^\s*[0-9A-Fa-f]{8}\s*$");
regex!(RESOLUTION, r"(?i)\b(?:\d{3,4}p|4k|uhd)\b");
regex!(DUAL, r"(?i)\b(?:dual|multi)[\s._-]?audio\b");
regex!(DUB, r"(?i)\b(?:dub|dubbed)\b");
regex!(SUB, r"(?i)\b(?:subs?|subbed|softsubs?)\b");
regex!(TAG_SEASON, r"(?i)\bS(\d{1,2})\b");
regex!(
    TECH,
    r"(?i)\b(?:bd|bdrip|blu-?ray|web|web-?dl|webrip|hevc|avc|x26[45]|h\.?26[45]|10-?bit|8-?bit|hi10p?|aac|ac3|e?ac-?3|flac|opus|dts|ddp?|batch|complete|uncensored|remux|hdr|eng)\b"
);
regex!(SXXEXX, r"(?i)\bS(\d{1,2})\s?E(\d{1,4}(?:\.\d)?)(?:v\d+)?\b");
regex!(EXTRA_NC, r"(?i)\bNC\s?(?:OP|ED)\s*\d*\b");
regex!(
    EXTRA_DASH,
    r"(?i)\s-\s(?:OP|ED|opening|ending|menu|preview|pv|trailer|cm|teaser|bonus|extras?|creditless|clean|commentary)\b(?:\s*\d+)?"
);
// Files named just `OP 01` / `ED 02v3` / `Menu 1` (usually inside an `NC` folder).
regex!(
    EXTRA_START,
    r"(?i)^(?:NC\s?)?(?:OP|ED|opening|ending|menu|preview|pv|trailer|cm|teaser|creditless|clean\s+(?:opening|ending|closing))\b"
);
regex!(
    EXTRAS_FOLDER,
    r"(?i)^(?:ncs?|ncop|nced|nc\s*op\s*&?\s*ed|op\s*&?\s*ed|creditless.*|extras?|bonus(?:es)?|menus?|openings?|endings?|trailers?|pvs?|cms?|previews?|featurettes?)$"
);
regex!(QUERY_NOISE, r"(?i)\b(?:movie|film|gekijouban)\s*\d*\b|\b(?:OVAs?|OADs?|ONAs?|specials?)\b");
regex!(WORDS, r"[\p{L}\p{N}]+");
regex!(EP_DASH, r"\s-\s(\d{1,4}(?:\.\d)?)(?:v\d+)?(?:\s|$)");
regex!(EP_WORD, r"(?i)\b(?:ep(?:isode)?\.?\s?(\d{1,4})|e(\d{2,4}))(?:v\d+)?\b");
regex!(EP_TRAILING, r"\s(\d{1,3})(?:v\d+)?$");
regex!(MOVIE, r"(?i)\b(?:movies?|film|gekijouban)\b");
regex!(SPECIAL, r"(?i)\b(?:OVAs?|OADs?|ONAs?|specials?|SP)\b");
regex!(SEASON_ORDINAL, r"(?i)\b(\d{1,2})(?:st|nd|rd|th)\s+season\b");
regex!(SEASON_WORD, r"(?i)\bseason\s*(\d{1,2})\b");
regex!(SEASON_SUFFIX, r"(?i)\bS(\d{1,2})$");
regex!(
    SEASON_SPELLED,
    r"(?i)\b(first|second|third|fourth|fifth|sixth|seventh|eighth)\s+season\b"
);
regex!(
    GENERIC_FOLDER,
    r"(?i)^(?:season\s*\d+|s\d+|\d+(?:st|nd|rd|th)\s+season|specials?|extras?|movies?|ovas?|oads?|bonus|featurettes?)?$"
);
regex!(SPACES, r"\s+");

fn is_release_tag(content: &str) -> bool {
    let c = content.trim();
    c.is_empty()
        || YEAR.is_match(c)
        || CRC.is_match(c)
        || RESOLUTION.is_match(c)
        || DUAL.is_match(c)
        || DUB.is_match(c)
        || SUB.is_match(c)
        || TAG_SEASON.is_match(c)
        || TECH.is_match(c)
}

fn collapse(s: &str) -> String {
    SPACES.replace_all(s, " ").trim().to_string()
}

/// Collapse whitespace and trim separator junk from both ends.
fn clean(s: &str) -> String {
    collapse(s)
        .trim_matches(|c: char| c.is_whitespace() || "-_~|,:".contains(c))
        .trim()
        .to_string()
}

/// Clean an episode title; `None` if nothing meaningful is left once tags are removed.
fn clean_episode_title(s: &str) -> Option<String> {
    let s = RESOLUTION.replace_all(s, " ");
    let s = TECH.replace_all(&s, " ");
    let s = clean(&s);
    (!s.is_empty()).then_some(s)
}

/// Parse a folder name or a file stem.
///
/// `is_file` enables the looser "trailing number is the episode" rule (`Show 05`),
/// which would misfire on folder names such as `Mob Psycho 100`.
pub fn parse_name(name: &str, is_file: bool) -> Parsed {
    let mut p = Parsed::default();

    // `Show.Name.S01E01.1080p` style names use dots or underscores as spaces.
    let name = if !name.contains(' ') && (name.contains('.') || name.contains('_')) {
        name.replace(['.', '_'], " ")
    } else {
        name.replace('_', " ")
    };

    let (mut dual, mut dub, mut sub) = (false, false, false);
    let mut tag_season = None;

    // 1. Bracketed groups: release group, year, resolution, audio, CRC...
    let mut stripped = String::with_capacity(name.len());
    let mut last = 0;
    for cap in GROUPS.captures_iter(&name) {
        let whole = cap.get(0).expect("match");
        let content = cap
            .get(1)
            .or_else(|| cap.get(2))
            .or_else(|| cap.get(3))
            .map_or("", |m| m.as_str());
        stripped.push_str(&name[last..whole.start()]);
        stripped.push(' ');
        last = whole.end();

        if let Some(y) = YEAR.captures(content) {
            p.year = y[1].parse().ok();
            continue;
        }
        dual |= DUAL.is_match(content);
        dub |= DUB.is_match(content);
        sub |= SUB.is_match(content);
        if let Some(s) = TAG_SEASON.captures(content) {
            tag_season = tag_season.or(s[1].parse().ok());
        }
        // The release group is the first [bracket] that only other brackets precede.
        let at_start = stripped.trim().is_empty();
        if p.group.is_none() && at_start && whole.as_str().starts_with('[') && !is_release_tag(content) {
            p.group = Some(content.trim().to_string());
        }
    }
    stripped.push_str(&name[last..]);

    // Audio words and release noise outside brackets ("Show Dual Audio 1080p").
    let mut s = collapse(&stripped);
    if DUAL.is_match(&s) {
        dual = true;
        s = DUAL.replace_all(&s, " ").into_owned();
    }
    if DUB.is_match(&s) {
        dub = true;
        s = DUB.replace_all(&s, " ").into_owned();
    }
    s = RESOLUTION.replace_all(&s, " ").into_owned();
    s = TECH.replace_all(&s, " ").into_owned();
    let mut s = collapse(&s);

    // 2. Episode markers, most specific first.
    if let Some(c) = SXXEXX.captures(&s) {
        let m = c.get(0).expect("match");
        p.season = c[1].parse().ok();
        p.episode = c[2].parse().ok();
        p.episode_title = clean_episode_title(&s[m.end()..]);
        s.truncate(m.start());
    } else if let Some(m) = EXTRA_NC
        .find(&s)
        .or_else(|| EXTRA_DASH.find(&s))
        .or_else(|| EXTRA_START.find(&s))
    {
        p.extra = true;
        p.episode_title = clean_episode_title(&s[m.start()..]);
        s.truncate(m.start());
    } else if let Some(c) = EP_DASH.captures(&s) {
        let m = c.get(0).expect("match");
        p.episode = c[1].parse().ok();
        p.episode_title = clean_episode_title(&s[m.end()..]);
        s.truncate(m.start());
    } else if let Some(c) = EP_WORD.captures(&s) {
        let m = c.get(0).expect("match");
        p.episode = c.get(1).or_else(|| c.get(2)).and_then(|n| n.as_str().parse().ok());
        p.episode_title = clean_episode_title(&s[m.end()..]);
        s.truncate(m.start());
    }

    // 3. Movies and specials.
    if MOVIE.is_match(&s) {
        p.kind = Some(Kind::Movie);
    } else if SPECIAL.is_match(&s) {
        p.kind = Some(Kind::Special);
    }

    // 4. `Show 05` (files only, and only when nothing else matched).
    if is_file && p.episode.is_none() && p.kind.is_none() && !p.extra {
        if let Some(c) = EP_TRAILING.captures(&s) {
            p.episode = c[1].parse().ok();
            s.truncate(c.get(0).expect("match").start());
        }
    }

    // 5. Season number from the title itself.
    if p.season.is_none() {
        p.season = SEASON_ORDINAL
            .captures(&s)
            .or_else(|| SEASON_WORD.captures(&s))
            .or_else(|| SEASON_SUFFIX.captures(&s))
            .and_then(|c| c[1].parse().ok())
            .or_else(|| {
                SEASON_SPELLED.captures(&s).map(|c| {
                    match c[1].to_ascii_lowercase().as_str() {
                        "first" => 1,
                        "second" => 2,
                        "third" => 3,
                        "fourth" => 4,
                        "fifth" => 5,
                        "sixth" => 6,
                        "seventh" => 7,
                        _ => 8,
                    }
                })
            })
            .or(tag_season);
    }

    p.audio = if dual {
        Audio::Dual
    } else if dub {
        Audio::Dub
    } else if sub {
        Audio::Sub
    } else {
        Audio::Unknown
    };

    p.title = clean(&s);
    if p.title.is_empty() {
        p.title = clean(&name);
    }
    p
}

/// Folder names like `Season 2` or `Specials` that only make sense next to the show title.
pub fn is_generic_folder(title: &str) -> bool {
    GENERIC_FOLDER.is_match(title.trim())
}

/// Folders like `NC`, `Extras` or `Menus` that hold bonus videos for the season next to them.
pub fn is_extras_folder(name: &str) -> bool {
    let p = parse_name(name, false);
    EXTRAS_FOLDER.is_match(p.title.trim())
}

/// AniList searches to try for a title, most specific first: the title itself, the title
/// without "Movie 1" / "OVA" noise (AniList often files movies under their Japanese
/// name, e.g. "Gekijouban Haikyuu!! Owari to Hajimari"), then shorter and shorter prefixes.
pub fn query_variants(title: &str) -> Vec<String> {
    let mut out = vec![clean(title)];
    let denoised = clean(&QUERY_NOISE.replace_all(title, " "));
    out.push(denoised.clone());
    let words: Vec<&str> = denoised.split(' ').collect();
    for n in (2..words.len()).rev() {
        out.push(words[..n].join(" "));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|q| !q.is_empty() && seen.insert(q.to_lowercase()));
    out.truncate(5);
    out
}

/// Words that tell one entry of a franchise from another (not the franchise name itself,
/// not filler). A fallback search result must contain at least one of them.
pub fn distinctive_words(title: &str) -> Vec<String> {
    const FILLER: &[&str] = &[
        "the", "and", "of", "no", "to", "wa", "ga", "vs", "season", "movie", "film", "part", "special",
        "specials", "ova", "oad", "ona", "gekijouban", "high", "school",
    ];
    WORDS
        .find_iter(&title.to_lowercase())
        .map(|m| m.as_str().to_string())
        .skip(1)
        .filter(|w| w.chars().count() >= 3 && !FILLER.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
        .collect()
}

/// Lowercase words of a title, for comparing against [`distinctive_words`].
pub fn words(title: &str) -> Vec<String> {
    WORDS.find_iter(&title.to_lowercase()).map(|m| m.as_str().to_string()).collect()
}

/// The query we send to AniList for an entry title.
pub fn search_title(title: &str, kind: Kind) -> String {
    let t = if kind == Kind::Special {
        SPECIAL.replace_all(title, " ").into_owned()
    } else {
        title.to_string()
    };
    clean(&t.replace(" - ", " "))
}

/// Lowercase alphanumerics only, for loose title comparison.
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonarr_style_with_episode_title() {
        let p = parse_name(
            "Rascal Does Not Dream of Bunny Girl Senpai (2018) - S01E03 - The World Without You",
            true,
        );
        assert_eq!(p.title, "Rascal Does Not Dream of Bunny Girl Senpai");
        assert_eq!(p.season, Some(1));
        assert_eq!(p.episode, Some(3.0));
        assert_eq!(p.year, Some(2018));
        assert_eq!(p.episode_title.as_deref(), Some("The World Without You"));
    }

    #[test]
    fn fansub_style_dual_audio() {
        let p = parse_name(
            "[RUBaDUB][1080p] Rascal Does Not Dream of Santa Claus - 01 [BD x265 10bit Dual Audio AC3][42CCC529]",
            true,
        );
        assert_eq!(p.group.as_deref(), Some("RUBaDUB"));
        assert_eq!(p.title, "Rascal Does Not Dream of Santa Claus");
        assert_eq!(p.episode, Some(1.0));
        assert_eq!(p.audio, Audio::Dual);
        assert_eq!(p.episode_title, None);
    }

    #[test]
    fn menus_are_extras() {
        let p = parse_name(
            "[RUBaDUB][1080p] Rascal Does Not Dream of Santa Claus - Menu 3 [BD x265 10bit AC3][8A8CFB0D]",
            true,
        );
        assert!(p.extra);
        assert_eq!(p.episode, None);
        assert_eq!(p.title, "Rascal Does Not Dream of Santa Claus");
        let nc = parse_name("[Group] Show - NCOP1 [1080p]", true);
        assert!(nc.extra);
        for name in ["ED 01", "OP 02", "ED 02v11", "Clean Opening"] {
            assert!(parse_name(name, true).extra, "{name}");
        }
        assert!(parse_name(
            "[RUBaDUB][1080p] Rascal Does Not Dream of Santa Claus - Clean Closing V1 [BD x265 10bit SUB AC3][94B45682]",
            true
        )
        .extra);
        assert!(is_extras_folder("NC"));
        assert!(is_extras_folder("[Group] Extras"));
        assert!(!is_extras_folder("Specials"));
        assert!(!is_extras_folder("Haikyuu!! OVA"));
    }

    #[test]
    fn search_fallbacks() {
        let v = query_variants("Haikyuu!! Movie 1 Owari to Hajimari");
        assert_eq!(v[0], "Haikyuu!! Movie 1 Owari to Hajimari");
        assert_eq!(v[1], "Haikyuu!! Owari to Hajimari");
        assert!(v.len() <= 5);
        assert_eq!(
            distinctive_words("Haikyuu!! Karasuno High VS Shiratorizawa Academy"),
            ["karasuno", "shiratorizawa", "academy"]
        );
        assert_eq!(distinctive_words("Haikyuu!! Lev Appears!"), ["lev", "appears"]);
    }

    #[test]
    fn ordinal_season_in_title() {
        let p = parse_name("[Anime Time] Haikyu!! 2nd Season - 01", true);
        assert_eq!(p.group.as_deref(), Some("Anime Time"));
        assert_eq!(p.title, "Haikyu!! 2nd Season");
        assert_eq!(p.season, Some(2));
        assert_eq!(p.episode, Some(1.0));
    }

    #[test]
    fn movies_and_specials() {
        let m = parse_name("[Anime Time] Haikyuu!! Movie 1 - Owari to Hajimari", true);
        assert_eq!(m.kind, Some(Kind::Movie));
        assert_eq!(m.episode, None);
        assert_eq!(m.title, "Haikyuu!! Movie 1 - Owari to Hajimari");

        let oad = parse_name("[Anime Time] Haikyuu!! OAD - Lev Appears!", true);
        assert_eq!(oad.kind, Some(Kind::Special));
        assert_eq!(oad.episode, None);
        assert_eq!(search_title(&oad.title, Kind::Special), "Haikyuu!! Lev Appears!");

        let ova = parse_name(
            "[Anime Time] Haikyuu!! Tokushuu! Haru Kou Volley ni Kaketa Seishun - OVA",
            true,
        );
        assert_eq!(ova.kind, Some(Kind::Special));
        assert_eq!(
            search_title(&ova.title, Kind::Special),
            "Haikyuu!! Tokushuu! Haru Kou Volley ni Kaketa Seishun"
        );
    }

    #[test]
    fn folder_names() {
        let f = parse_name("[DUB S1] Rascal Does Not Dream of Bunny Girl Senpai", false);
        assert_eq!(f.audio, Audio::Dub);
        assert_eq!(f.season, Some(1));
        assert_eq!(f.title, "Rascal Does Not Dream of Bunny Girl Senpai");
        assert_eq!(f.group, None);

        let big = parse_name(
            "[Anime Time] Haikyuu!! (S01+02+03+04+Movies+OVAs+OADs) [BD] [Dual Audio][1080p][HEVC 10bit x265][AAC][Eng Sub]",
            false,
        );
        assert_eq!(big.title, "Haikyuu!!");
        assert_eq!(big.audio, Audio::Dual);
        assert_eq!(big.kind, None);

        assert_eq!(parse_name("[Anime Time] Haikyuu!! Movies", false).kind, Some(Kind::Movie));
        assert_eq!(parse_name("[Anime Time] Haikyuu!! OADs", false).kind, Some(Kind::Special));
        assert_eq!(parse_name("Mob Psycho 100", false).episode, None);
        assert!(is_generic_folder("Season 2"));
        assert!(is_generic_folder("Specials"));
        assert!(!is_generic_folder("Haikyuu!! To The Top"));
    }

    #[test]
    fn common_release_formats() {
        let a = parse_name("[SubsPlease] Sousou no Frieren - 12 (1080p) [ABCD1234]", true);
        assert_eq!(a.group.as_deref(), Some("SubsPlease"));
        assert_eq!(a.title, "Sousou no Frieren");
        assert_eq!(a.episode, Some(12.0));
        assert_eq!(a.audio, Audio::Unknown);

        let b = parse_name("Show.Name.S02E05.1080p.WEB", true);
        assert_eq!(b.title, "Show Name");
        assert_eq!((b.season, b.episode), (Some(2), Some(5.0)));
        assert_eq!(b.episode_title, None);

        let c = parse_name("Some Show Episode 7", true);
        assert_eq!((c.title.as_str(), c.episode), ("Some Show", Some(7.0)));

        let d = parse_name("[Group] Show - 05v2 [720p]", true);
        assert_eq!(d.episode, Some(5.0));

        let e = parse_name("[DUB] Rascal Does Not Dream of a Dreaming Girl", true);
        assert_eq!(e.audio, Audio::Dub);
        assert_eq!(e.episode, None);
        assert_eq!(e.title, "Rascal Does Not Dream of a Dreaming Girl");
    }
}
