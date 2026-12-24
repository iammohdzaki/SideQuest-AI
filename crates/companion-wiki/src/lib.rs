use std::collections::HashSet;
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WikiError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Invalid wiki URL: {0}")]
    InvalidUrl(String),
}

/// Verified excerpt retrieved from a game wiki (Fandom, Wiki.gg, or official MediaWiki).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiSnippet {
    pub title: String,
    pub url: String,
    pub source_label: String,
    pub excerpt: String,
}

#[derive(Clone)]
pub struct WikiClient {
    client: Client,
}

impl Default for WikiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl WikiClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_millis(1800))
            .timeout(Duration::from_millis(3500))
            .user_agent("SideQuestGameCompanion/0.1 (MediaWiki Lookup)")
            .build()
            .expect("failed to build wiki reqwest client");
        Self { client }
    }

    /// Searches candidate wikis for the detected game + query and returns up to `limit` clean excerpts.
    pub async fn search_game_wiki(
        &self,
        game_name: Option<&str>,
        custom_wiki_url: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Vec<WikiSnippet> {
        let endpoints = resolve_wiki_endpoints(game_name, custom_wiki_url);
        if endpoints.is_empty() {
            return Vec::new();
        }

        let keywords = extract_search_keywords(query, game_name);
        if keywords.is_empty() {
            return Vec::new();
        }

        for endpoint in endpoints {
            if let Ok(hits) = self.query_mediawiki(&endpoint, &keywords, limit).await
                && !hits.is_empty()
            {
                return hits;
            }
        }

        Vec::new()
    }

    async fn query_mediawiki(
        &self,
        endpoint: &WikiEndpoint,
        keywords: &str,
        limit: usize,
    ) -> Result<Vec<WikiSnippet>, WikiError> {
        let api_url = format!("{}/api.php", endpoint.base_url.trim_end_matches('/'));
        let limit_str = limit.clamp(1, 5).to_string();

        let search_resp: MediaWikiSearchResponse = self
            .client
            .get(&api_url)
            .query(&[
                ("action", "query"),
                ("list", "search"),
                ("srsearch", keywords),
                ("srlimit", &limit_str),
                ("srnamespace", "0"),
                ("format", "json"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let hits = search_resp.query.and_then(|q| q.search).unwrap_or_default();
        if hits.is_empty() {
            return Ok(Vec::new());
        }

        let page_ids: Vec<String> = hits.iter().map(|h| h.pageid.to_string()).collect();
        let ids_param = page_ids.join("|");

        let extracts_map = self
            .fetch_extracts(&api_url, &ids_param)
            .await
            .unwrap_or_default();

        let mut snippets = Vec::new();
        for hit in hits {
            let excerpt = extracts_map
                .iter()
                .find(|(id, _)| *id == hit.pageid)
                .map(|(_, text)| text.clone())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| strip_html_tags(&hit.snippet));

            if excerpt.trim().is_empty() {
                continue;
            }

            let slug = hit.title.replace(' ', "_");
            let page_url = format!("{}/wiki/{slug}", endpoint.base_url.trim_end_matches('/'));

            snippets.push(WikiSnippet {
                title: hit.title,
                url: page_url,
                source_label: endpoint.label.clone(),
                excerpt: truncate_chars(&excerpt, 1800),
            });
        }

        Ok(snippets)
    }

    async fn fetch_extracts(
        &self,
        api_url: &str,
        page_ids: &str,
    ) -> Result<Vec<(u64, String)>, WikiError> {
        let resp: MediaWikiExtractsResponse = self
            .client
            .get(api_url)
            .query(&[
                ("action", "query"),
                ("prop", "extracts"),
                ("explaintext", "1"),
                ("exchars", "1800"),
                ("exlimit", "3"),
                ("pageids", page_ids),
                ("format", "json"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let mut out = Vec::new();
        if let Some(pages) = resp.query.and_then(|q| q.pages) {
            for (_key, page) in pages {
                if let (Some(id), Some(extract)) = (page.pageid, page.extract) {
                    out.push((id, extract));
                }
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiEndpoint {
    pub label: String,
    pub base_url: String,
}

/// Resolves known or heuristic MediaWiki endpoints for a game (custom URL takes precedence).
pub fn resolve_wiki_endpoints(
    game_name: Option<&str>,
    custom_wiki_url: Option<&str>,
) -> Vec<WikiEndpoint> {
    let mut endpoints = Vec::new();

    if let Some(custom) = custom_wiki_url.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = normalize_wiki_base_url(custom);
        endpoints.push(WikiEndpoint {
            label: host_label(&normalized),
            base_url: normalized,
        });
    }

    let Some(game) = game_name.map(str::trim).filter(|g| !g.is_empty()) else {
        return endpoints;
    };

    let lower = game.to_ascii_lowercase();
    for (needle, label, url) in KNOWN_GAME_WIKIS {
        if lower.contains(needle) {
            push_unique(
                &mut endpoints,
                WikiEndpoint {
                    label: (*label).to_string(),
                    base_url: (*url).to_string(),
                },
            );
        }
    }

    // Heuristic fallback for any unlisted game: try `<slug>.wiki.gg` and `<slug>.fandom.com`.
    let slug = game_to_slug(game);
    if !slug.is_empty() && endpoints.is_empty() {
        push_unique(
            &mut endpoints,
            WikiEndpoint {
                label: format!("{slug}.wiki.gg"),
                base_url: format!("https://{slug}.wiki.gg"),
            },
        );
        push_unique(
            &mut endpoints,
            WikiEndpoint {
                label: format!("{slug}.fandom.com"),
                base_url: format!("https://{slug}.fandom.com"),
            },
        );
    }

    endpoints
}

fn push_unique(list: &mut Vec<WikiEndpoint>, ep: WikiEndpoint) {
    if !list.iter().any(|existing| existing.base_url == ep.base_url) {
        list.push(ep);
    }
}

fn normalize_wiki_base_url(raw: &str) -> String {
    let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    if let Some((scheme, rest)) = with_scheme.split_once("://") {
        let host = rest.split('/').next().unwrap_or(rest);
        format!("{scheme}://{host}")
    } else {
        with_scheme.trim_end_matches('/').to_string()
    }
}

fn host_label(url: &str) -> String {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("Wiki")
        .to_string()
}

fn game_to_slug(game: &str) -> String {
    let lower = game.to_ascii_lowercase();
    let cleaned: String = lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    cleaned
}

/// Extracts high-signal keywords from a conversational question for MediaWiki search.
pub fn extract_search_keywords(query: &str, game_name: Option<&str>) -> String {
    const STOP_WORDS: &[&str] = &[
        "a", "an", "and", "are", "as", "at", "be", "best", "beat", "can", "do", "does", "explain",
        "find", "for", "from", "game", "get", "guide", "here", "hint", "how", "i", "in", "into",
        "is", "it", "looking", "me", "my", "next", "of", "on", "or", "should", "tell", "that",
        "the", "this", "tip", "to", "what", "where", "which", "who", "why", "with", "you",
    ];

    let stop: HashSet<&str> = STOP_WORDS.iter().copied().collect();
    let game_tokens: HashSet<String> = game_name
        .unwrap_or_default()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect();

    let mut selected = Vec::new();
    for raw in query.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-') {
        let trimmed = raw.trim_matches(|c: char| !c.is_alphanumeric());
        if trimmed.len() < 2 {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if stop.contains(lower.as_str()) || game_tokens.contains(&lower) {
            continue;
        }
        selected.push(trimmed);
        if selected.len() >= 6 {
            break;
        }
    }

    if selected.is_empty() {
        query.trim().chars().take(64).collect()
    } else {
        selected.join(" ")
    }
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

const KNOWN_GAME_WIKIS: &[(&str, &str, &str)] = &[
    (
        "elden ring",
        "Elden Ring Fandom",
        "https://eldenring.fandom.com",
    ),
    (
        "helldivers",
        "Helldivers Wiki.gg",
        "https://helldivers.wiki.gg",
    ),
    ("baldur", "BG3 Wiki", "https://bg3.wiki"),
    ("minecraft", "Minecraft Wiki", "https://minecraft.wiki"),
    ("terraria", "Terraria Wiki.gg", "https://terraria.wiki.gg"),
    (
        "stardew",
        "Stardew Valley Wiki",
        "https://stardewvalleywiki.com",
    ),
    (
        "hollow knight",
        "Hollow Knight Wiki",
        "https://hollowknight.wiki",
    ),
    ("path of exile", "PoE Wiki", "https://www.poewiki.net"),
    ("warframe", "Warframe Wiki", "https://wiki.warframe.com"),
    (
        "cyberpunk",
        "Cyberpunk Fandom",
        "https://cyberpunk.fandom.com",
    ),
    ("witcher", "Witcher Fandom", "https://witcher.fandom.com"),
    (
        "don't starve",
        "Don't Starve Fandom",
        "https://dontstarve.fandom.com",
    ),
    (
        "dont starve",
        "Don't Starve Fandom",
        "https://dontstarve.fandom.com",
    ),
    (
        "civilization",
        "Civilization Fandom",
        "https://civilization.fandom.com",
    ),
    (
        "genshin",
        "Genshin Impact Fandom",
        "https://genshin-impact.fandom.com",
    ),
    ("hades", "Hades Fandom", "https://hades.fandom.com"),
    ("valorant", "VALORANT Fandom", "https://valorant.fandom.com"),
    (
        "counter-strike",
        "Counter-Strike Fandom",
        "https://counterstrike.fandom.com",
    ),
    (
        "monster hunter",
        "Monster Hunter Fandom",
        "https://monsterhunter.fandom.com",
    ),
    (
        "subnautica",
        "Subnautica Fandom",
        "https://subnautica.fandom.com",
    ),
    ("factorio", "Factorio Wiki", "https://wiki.factorio.com"),
    ("palworld", "Palworld Wiki.gg", "https://palworld.wiki.gg"),
    ("diablo", "Diablo Fandom", "https://diablo.fandom.com"),
    (
        "skyrim",
        "Elder Scrolls Fandom",
        "https://elderscrolls.fandom.com",
    ),
    (
        "elder scrolls",
        "Elder Scrolls Fandom",
        "https://elderscrolls.fandom.com",
    ),
    ("fallout", "Fallout Fandom", "https://fallout.fandom.com"),
    (
        "dark souls",
        "Dark Souls Fandom",
        "https://darksouls.fandom.com",
    ),
    ("sekiro", "Sekiro Fandom", "https://sekiro.fandom.com"),
    ("destiny", "Destinypedia", "https://www.destinypedia.com"),
    (
        "apex legends",
        "Apex Legends Wiki",
        "https://apexlegends.wiki.gg",
    ),
    (
        "league of legends",
        "League Wiki",
        "https://wiki.leagueoflegends.com",
    ),
    (
        "world of warcraft",
        "Warcraft Wiki.gg",
        "https://warcraft.wiki.gg",
    ),
    (
        "satisfactory",
        "Satisfactory Wiki.gg",
        "https://satisfactory.wiki.gg",
    ),
    (
        "deep rock",
        "Deep Rock Wiki.gg",
        "https://deeprockgalactic.wiki.gg",
    ),
    ("rimworld", "RimWorld Wiki", "https://rimworldwiki.com"),
    (
        "slay the spire",
        "Slay the Spire Fandom",
        "https://slay-the-spire.fandom.com",
    ),
    (
        "no man's sky",
        "No Man's Sky Fandom",
        "https://nomanssky.fandom.com",
    ),
    ("valheim", "Valheim Fandom", "https://valheim.fandom.com"),
    (
        "black myth",
        "Black Myth Fandom",
        "https://blackmythwukong.fandom.com",
    ),
];

#[derive(Deserialize)]
struct MediaWikiSearchResponse {
    query: Option<MediaWikiSearchQuery>,
}

#[derive(Deserialize)]
struct MediaWikiSearchQuery {
    search: Option<Vec<MediaWikiSearchHit>>,
}

#[derive(Deserialize)]
struct MediaWikiSearchHit {
    title: String,
    pageid: u64,
    #[serde(default)]
    snippet: String,
}

#[derive(Deserialize)]
struct MediaWikiExtractsResponse {
    query: Option<MediaWikiExtractsQuery>,
}

#[derive(Deserialize)]
struct MediaWikiExtractsQuery {
    pages: Option<std::collections::HashMap<String, MediaWikiPageExtract>>,
}

#[derive(Deserialize)]
struct MediaWikiPageExtract {
    pageid: Option<u64>,
    extract: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_known_and_custom_wikis() {
        let eps = resolve_wiki_endpoints(
            Some("ELDEN RING"),
            Some("https://eldenring.wiki.fextralife.com/Malenia"),
        );
        assert_eq!(eps[0].base_url, "https://eldenring.wiki.fextralife.com");
        assert!(
            eps.iter()
                .any(|e| e.base_url == "https://eldenring.fandom.com")
        );
    }

    #[test]
    fn extracts_clean_keywords_without_stop_words() {
        let kw = extract_search_keywords(
            "How do I beat Malenia Blade of Miquella in Elden Ring?",
            Some("Elden Ring"),
        );
        assert_eq!(kw, "Malenia Blade Miquella");
    }

    #[test]
    fn strips_html_from_search_snippets() {
        let clean = strip_html_tags(
            "The <span class=\"searchmatch\">Moonveil</span> is a Katana &amp; weapon.",
        );
        assert_eq!(clean, "The Moonveil is a Katana & weapon.");
    }
}
