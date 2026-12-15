use reqwest::Client;
use serde::Serialize;
use serde_json::Value;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_DATE: &str = "15 décembre 2026";
pub const APP_YEAR: &str = "2026";
pub const APP_AUTHOR: &str = "Philippe BAQUÉ";
pub const APP_EMAIL: &str = "philippe@baque.fr";
pub const GITHUB_REPO: &str = "philippebaque/SAPS-ALBERT";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/philippebaque/SAPS-ALBERT/releases";

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub version: String,
    pub date: String,
    pub year: String,
    pub author: String,
    pub email: String,
    pub copyright: String,
    pub repo_url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub download_url: String,
    pub release_notes: String,
    pub message: String,
}

pub fn get_app_info() -> AppInfo {
    AppInfo {
        version: APP_VERSION.to_string(),
        date: APP_DATE.to_string(),
        year: APP_YEAR.to_string(),
        author: APP_AUTHOR.to_string(),
        email: APP_EMAIL.to_string(),
        copyright: format!("© {} {} — {}", APP_YEAR, APP_AUTHOR, APP_EMAIL),
        repo_url: format!("https://github.com/{}", GITHUB_REPO),
    }
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// Vérifie sur GitHub Releases s'il existe une version plus récente que `APP_VERSION`.
pub async fn check_latest_release(client: &Client) -> UpdateCheckResult {
    let api_url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        GITHUB_REPO
    );
    let current = APP_VERSION.to_string();

    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await;

    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResult {
                current_version: current,
                latest_version: None,
                update_available: false,
                download_url: GITHUB_RELEASES_URL.to_string(),
                release_notes: String::new(),
                message: format!("Impossible de contacter GitHub : {}", e),
            };
        }
    };

    if resp.status().as_u16() == 404 {
        return UpdateCheckResult {
            current_version: current.clone(),
            latest_version: Some(current),
            update_available: false,
            download_url: GITHUB_RELEASES_URL.to_string(),
            release_notes: String::new(),
            message: "Aucune nouvelle version publiée pour le moment.".to_string(),
        };
    }

    if !resp.status().is_success() {
        return UpdateCheckResult {
            current_version: current,
            latest_version: None,
            update_available: false,
            download_url: GITHUB_RELEASES_URL.to_string(),
            release_notes: String::new(),
            message: format!("Réponse GitHub inattendue (HTTP {}).", resp.status()),
        };
    }

    let Ok(json) = resp.json::<Value>().await else {
        return UpdateCheckResult {
            current_version: current,
            latest_version: None,
            update_available: false,
            download_url: GITHUB_RELEASES_URL.to_string(),
            release_notes: String::new(),
            message: "Réponse JSON GitHub invalide.".to_string(),
        };
    };

    let tag = json["tag_name"].as_str().unwrap_or("").trim().to_string();
    let html_url = json["html_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(GITHUB_RELEASES_URL)
        .to_string();
    let notes = json["body"].as_str().unwrap_or("").trim().to_string();

    let cur_ver = parse_semver(&current);
    let lat_ver = parse_semver(&tag);
    let update_available = matches!((cur_ver, lat_ver), (Some(c), Some(l)) if l > c);

    let message = if update_available {
        format!("Nouvelle version disponible : {} (actuelle : v{}).", tag, current)
    } else {
        format!("Votre application est à jour (v{}).", current)
    };

    UpdateCheckResult {
        current_version: current,
        latest_version: if tag.is_empty() { None } else { Some(tag) },
        update_available,
        download_url: html_url,
        release_notes: notes,
        message,
    }
}
