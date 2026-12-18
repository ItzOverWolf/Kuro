//! Your MyAnimeList anime list, read from the JSON behind the public list page
//! (`myanimelist.net/animelist/<name>`): no login or API key, but the list must be public.
//! The last copy is kept in the database so the tab still works offline.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// MyAnimeList sends at most this many entries per request.
const PAGE: usize = 300;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MalList {
    pub username: String,
    /// When this copy was downloaded (unix seconds).
    pub fetched_at: i64,
    pub entries: Vec<MalEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MalEntry {
    /// MyAnimeList anime id.
    pub id: i64,
    pub title: String,
    pub title_english: Option<String>,
    /// 1 watching, 2 completed, 3 on hold, 4 dropped, 6 plan to watch.
    pub status: u8,
    /// Your score, 0 when not scored.
    pub score: u8,
    pub watched: u32,
    /// 0 when not known yet (still airing).
    pub episodes: u32,
    /// "TV", "Movie", "OVA", …
    pub format: String,
    /// 1 airing, 2 finished, 3 not yet aired.
    pub airing: u8,
    pub year: Option<u32>,
    pub rewatching: bool,
    pub updated_at: i64,
    pub cover_url: Option<String>,
    /// Downloaded copy of the cover, when there is one.
    #[serde(default)]
    pub cover_path: Option<String>,
}

/// Accepts a username, `@username`, or a link to a MyAnimeList profile or list.
pub fn username(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    let name = match s.find("myanimelist.net/") {
        Some(i) => {
            let mut parts = s[i + "myanimelist.net/".len()..].split(['/', '?', '#']);
            match parts.next()? {
                "animelist" | "profile" => parts.next()?,
                _ => return None,
            }
        }
        None => s.trim_start_matches('@'),
    };
    let ok = (2..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    ok.then(|| name.to_string())
}

/// Download the whole list. Fails for a username that doesn't exist or a private list.
pub async fn fetch(http: &reqwest::Client, username: &str) -> Result<Vec<MalEntry>> {
    let mut out = Vec::new();
    for page in 0..50 {
        let url = format!(
            "https://myanimelist.net/animelist/{username}/load.json?status=7&offset={}",
            page * PAGE
        );
        let resp = http.get(&url).send().await?;
        let status = resp.status();
        if status == reqwest::StatusCode::BAD_REQUEST || status == reqwest::StatusCode::NOT_FOUND {
            bail!(
                "MyAnimeList has no public list for \u{201c}{username}\u{201d}. Check the username, and that your \
                 list is public in your MyAnimeList settings."
            );
        }
        if !status.is_success() {
            bail!("MyAnimeList returned {status}");
        }
        let items: Vec<Value> = resp.json().await?;
        out.extend(items.iter().filter_map(entry));
        if items.len() < PAGE {
            break;
        }
    }
    Ok(out)
}

/// One row of `load.json`. Titles can arrive as numbers ("86"), so fields are read loosely.
fn entry(v: &Value) -> Option<MalEntry> {
    let text = |v: &Value| match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let num = |v: &Value| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()).unwrap_or(0).max(0);
    Some(MalEntry {
        id: v["anime_id"].as_i64()?,
        title: text(&v["anime_title"])?,
        title_english: text(&v["anime_title_eng"]),
        status: num(&v["status"]) as u8,
        score: num(&v["score"]) as u8,
        watched: num(&v["num_watched_episodes"]) as u32,
        episodes: num(&v["anime_num_episodes"]) as u32,
        format: text(&v["anime_media_type_string"]).unwrap_or_default(),
        airing: num(&v["anime_airing_status"]) as u8,
        year: v["anime_start_date_string"].as_str().and_then(year),
        rewatching: num(&v["is_rewatching"]) != 0,
        updated_at: num(&v["updated_at"]),
        cover_url: v["anime_image_path"].as_str().map(full_size_cover),
        cover_path: None,
    })
}

/// "09-13-22" (month-day-year) → 2022.
fn year(s: &str) -> Option<u32> {
    let yy: u32 = s.rsplit('-').next()?.trim().parse().ok()?;
    match yy {
        0..=40 => Some(2000 + yy),
        41..=99 => Some(1900 + yy),
        _ => Some(yy),
    }
}

/// The list sends small 192×272 thumbnails; ask the CDN for the large cover instead.
fn full_size_cover(url: &str) -> String {
    let base = url.split('?').next().unwrap_or(url);
    let Some(i) = base.find("/r/") else { return url.to_string() };
    let Some(j) = base[i + 3..].find('/') else { return url.to_string() };
    let path = format!("{}{}", &base[..i], &base[i + 3 + j..]);
    match path.strip_suffix(".jpg") {
        Some(stem) => format!("{stem}l.jpg"),
        None => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usernames_and_links() {
        assert_eq!(username(" ExampleUser ").as_deref(), Some("ExampleUser"));
        assert_eq!(username("@some_user").as_deref(), Some("some_user"));
        assert_eq!(username("https://myanimelist.net/animelist/ExampleUser").as_deref(), Some("ExampleUser"));
        assert_eq!(username("https://myanimelist.net/animelist/Name-1?status=2").as_deref(), Some("Name-1"));
        assert_eq!(username("myanimelist.net/profile/Name/").as_deref(), Some("Name"));
        assert_eq!(username("https://myanimelist.net/anime/21"), None);
        assert_eq!(username("two words"), None);
        assert_eq!(username("a"), None);
    }

    #[test]
    fn reads_a_list_row() {
        let row = json!({
            "status": 1, "score": 0, "is_rewatching": 0, "num_watched_episodes": 9,
            "updated_at": 1797338538, "anime_title": 86, "anime_title_eng": "",
            "anime_num_episodes": 0, "anime_airing_status": 1, "anime_id": 41457,
            "anime_image_path": "https://cdn.myanimelist.net/r/192x272/images/anime/1987/117507.jpg?s=abc",
            "anime_media_type_string": "TV", "anime_start_date_string": "04-11-21"
        });
        let e = entry(&row).unwrap();
        assert_eq!(e.title, "86");
        assert_eq!(e.title_english, None);
        assert_eq!((e.status, e.watched, e.episodes, e.year), (1, 9, 0, Some(2021)));
        assert_eq!(e.cover_url.as_deref(), Some("https://cdn.myanimelist.net/images/anime/1987/117507l.jpg"));
        assert_eq!(year("10-20-99"), Some(1999));
    }
}
