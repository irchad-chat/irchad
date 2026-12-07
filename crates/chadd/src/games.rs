//! Discord's detectable games, downloaded by chadd (`discord_games`) so clients
//! can name the game behind a Rich Presence update without asking Discord.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use chad_proto::{
    MAX_GAMES_BYTES,
    chadd::{Game, executable},
    one_line,
};
use serde::Deserialize;

use crate::api::{self, fail};
use crate::routes::AppState;
use crate::{fetch, lock};

const URL: &str = "https://discord.com/api/v9/applications/detectable";
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY: Duration = Duration::from_secs(60 * 60);
/// The upstream list is a few MB; this leaves room to grow without trusting it.
const MAX_BYTES: usize = 64 << 20;
const MAX_GAMES: usize = 200_000;
const MAX_NAME: usize = 100;
const MAX_EXECUTABLES: usize = 16;

/// The trimmed list as JSON, ready to serve, and its ETag.
#[derive(Default)]
pub struct Games(Mutex<Option<(Bytes, String)>>);

/// Downloads the list now and daily after, keeping the last good copy.
pub async fn refresh(state: Arc<AppState>) {
    loop {
        let wait = match download(&state.http).await {
            Ok(json) => {
                let tag = etag(&json);
                *lock(&state.games.0) = Some((json, tag));
                EVERY
            }
            Err(e) => {
                tracing::warn!("discord games: {e:#}");
                RETRY
            }
        };
        tokio::time::sleep(wait).await;
    }
}

async fn download(http: &reqwest::Client) -> anyhow::Result<Bytes> {
    let mut res = http
        .get(URL)
        .timeout(Duration::from_secs(120))
        .send()
        .await?
        .error_for_status()?;
    let body = fetch::capped(&mut res, MAX_BYTES + 1).await?;
    anyhow::ensure!(body.len() <= MAX_BYTES, "list is over {MAX_BYTES} bytes");
    let games = trim(&body)?;
    tracing::info!(games = games.len(), "discord games downloaded");
    Ok(fit(games)?.into())
}

/// Same list, same tag, so clients skip the download after a daily refresh
/// that changed nothing. shortcut: `DefaultHasher` may change across Rust
/// releases, costing each client one extra download after a chadd rebuild.
fn etag(json: &[u8]) -> String {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    h.write(json);
    format!("\"{:016x}-{:x}\"", h.finish(), json.len())
}

/// The list as JSON, cut down until clients will take it: executables go
/// first (spotting games), then whole games (naming them). About 2 MB in 2026.
fn fit(mut games: Vec<Game>) -> serde_json::Result<Vec<u8>> {
    loop {
        let json = serde_json::to_vec(&games)?;
        if json.len() <= MAX_GAMES_BYTES {
            return Ok(json);
        }
        tracing::warn!(
            bytes = json.len(),
            "discord games: list too big, cutting it"
        );
        if games.iter().any(|g| !g.executables.is_empty()) {
            games.iter_mut().for_each(|g| g.executables.clear());
        } else {
            games.truncate(games.len() * 9 / 10);
        }
    }
}

/// Keeps `id`, `name` and the Windows and Linux non-launcher executables of
/// each well-formed entry, its Steam app id first as `steam:<id>` (many games
/// list no executables, only store ids).
fn trim(body: &[u8]) -> anyhow::Result<Vec<Game>> {
    #[derive(Deserialize)]
    struct Raw {
        id: serde_json::Value,
        name: serde_json::Value,
        #[serde(default)]
        executables: serde_json::Value,
        #[serde(default)]
        third_party_skus: serde_json::Value,
    }
    let raw: Vec<Raw> = serde_json::from_slice(body)?;
    Ok(raw
        .into_iter()
        .filter_map(|r| {
            let id = r.id.as_str()?;
            let name = one_line(r.name.as_str()?, MAX_NAME);
            let ok = (1..=20).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_digit())
                && !name.is_empty();
            let steam = r
                .third_party_skus
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["distributor"] == "steam")
                .find_map(|s| s["id"].as_str()?.parse::<u32>().ok())
                .map(|id| format!("steam:{id}"));
            let exes = r
                .executables
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| matches!(e["os"].as_str(), Some("win32" | "linux")))
                .filter(|e| e["is_launcher"] != true)
                .filter_map(|e| executable(e["name"].as_str()?));
            let executables = steam
                .into_iter()
                .chain(exes)
                .take(MAX_EXECUTABLES)
                .collect();
            ok.then(|| Game {
                id: id.to_owned(),
                name,
                executables,
            })
        })
        .take(MAX_GAMES)
        .collect())
}

pub async fn list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let account = match api::session_account(&state, &headers) {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    if !state.games_throttle.allow(account.to_ascii_lowercase()) {
        return fail(StatusCode::TOO_MANY_REQUESTS, "Slow down a little.").into_response();
    }
    let Some((json, tag)) = lock(&state.games.0).clone() else {
        return fail(StatusCode::NOT_FOUND, "No game list here.").into_response();
    };
    let etag = (header::ETAG, tag.clone());
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == tag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, [etag]).into_response();
    }
    let kind = (header::CONTENT_TYPE, "application/json".to_owned());
    ([kind, etag], json).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_sane_entries() {
        let body = br#"[
            {"id": "123", "name": " Celeste ", "executables": [
                {"name": "Celeste.exe", "os": "win32"},
                {"name": "celeste.app", "os": "darwin"},
                {"name": "launcher.exe", "os": "win32", "is_launcher": true}
            ], "third_party_skus": [
                {"distributor": "epic", "id": "E1"},
                {"distributor": "steam", "id": "504230"}
            ]},
            {"id": 5, "name": "numeric id"},
            {"id": "12a", "name": "bad id"},
            {"id": "9", "name": "\u0007"},
            {"id": "10", "name": "Tab\there"}
        ]"#;
        let games = trim(body).unwrap();
        assert_eq!(
            games,
            [
                Game {
                    id: "123".into(),
                    name: "Celeste".into(),
                    executables: vec!["steam:504230".into(), "celeste.exe".into()],
                },
                Game {
                    id: "10".into(),
                    name: "Tabhere".into(),
                    executables: Vec::new(),
                },
            ]
        );
        assert!(trim(b"{}").is_err());
    }

    #[test]
    fn etag_follows_content() {
        assert_eq!(etag(b"[]"), etag(b"[]"));
        assert_ne!(etag(b"[]"), etag(b"[{}]"));
        assert!(etag(b"[]").starts_with('"') && etag(b"[]").ends_with('"'));
    }

    #[test]
    fn fits_the_client_cap() {
        let name = "x".repeat(MAX_NAME);
        let game = |i: usize, executables: Vec<String>| Game {
            id: i.to_string(),
            name: name.clone(),
            executables,
        };
        let too_many: Vec<Game> = (0..MAX_GAMES_BYTES / MAX_NAME + 10)
            .map(|i| game(i, Vec::new()))
            .collect();
        let json = fit(too_many).unwrap();
        assert!(json.len() <= MAX_GAMES_BYTES);
        assert!(serde_json::from_slice::<Vec<Game>>(&json).unwrap().len() > 1000);

        // Executables push it over: they go, every game stays.
        let n = MAX_GAMES_BYTES / (MAX_NAME + 40);
        let exes = vec!["x".repeat(100); 4];
        let games: Vec<Game> = (0..n).map(|i| game(i, exes.clone())).collect();
        let kept: Vec<Game> = serde_json::from_slice(&fit(games).unwrap()).unwrap();
        assert_eq!(kept.len(), n);
        assert!(kept.iter().all(|g| g.executables.is_empty()));
    }
}
