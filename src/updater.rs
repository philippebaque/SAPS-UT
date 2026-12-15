use reqwest::Client;
use serde::Serialize;
use serde_json::Value;
use std::env;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_DATE: &str = "15 décembre 2026";
pub const APP_YEAR: &str = "2026";
pub const APP_AUTHOR: &str = "Philippe BAQUÉ";
pub const APP_EMAIL: &str = "philippe@baque.fr";
pub const GITHUB_REPO: &str = "philippebaque/SAPS-UT";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/philippebaque/SAPS-UT/releases";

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
    pub status: String, // "update_available" | "up_to_date" | "error"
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

fn parse_git_ls_remote_latest_tag(stdout: &str) -> Option<String> {
    let mut best: Option<((u64, u64, u64), String)> = None;
    for line in stdout.lines() {
        let Some((_, ref_part)) = line.trim().split_once('\t') else {
            continue;
        };
        let tag = ref_part.trim().trim_start_matches("refs/tags/");
        if tag.is_empty() || tag.ends_with("^{}") {
            continue;
        }
        let Some(ver) = parse_semver(tag) else {
            continue;
        };
        if best.as_ref().map_or(true, |(b, _)| ver > *b) {
            best = Some((ver, tag.to_string()));
        }
    }
    best.map(|(_, tag)| tag)
}

async fn find_github_token() -> Option<String> {
    for var in ["GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(val) = env::var(var) {
            let t = val.trim().to_string();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    for bin in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "gh"] {
        let mut cmd = Command::new(bin);
        cmd.args(["auth", "token"]);
        if let Ok(Ok(out)) = timeout(Duration::from_secs(2), cmd.output()).await {
            if out.status.success() {
                let tok = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !tok.is_empty() {
                    return Some(tok);
                }
            }
        }
    }
    None
}

async fn check_latest_tag_via_git(current: &str) -> Option<UpdateCheckResult> {
    let repo_url = format!("https://github.com/{}.git", GITHUB_REPO);
    for bin in ["/usr/bin/git", "git"] {
        let mut cmd = Command::new(bin);
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .args(["ls-remote", "--tags", "--refs", &repo_url]);
        if let Ok(Ok(out)) = timeout(Duration::from_secs(5), cmd.output()).await {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if let Some(tag) = parse_git_ls_remote_latest_tag(&stdout) {
                    let cur_ver = parse_semver(current);
                    let lat_ver = parse_semver(&tag);
                    let update_available =
                        matches!((cur_ver, lat_ver), (Some(c), Some(l)) if l > c);
                    let (status, download_url, message) = if update_available {
                        (
                            "update_available".to_string(),
                            format!("{}/tag/{}", GITHUB_RELEASES_URL, tag),
                            format!(
                                "Nouvelle version disponible : {} (actuelle : v{}).",
                                tag, current
                            ),
                        )
                    } else {
                        (
                            "up_to_date".to_string(),
                            GITHUB_RELEASES_URL.to_string(),
                            format!("Votre application est à jour (v{}).", current),
                        )
                    };
                    return Some(UpdateCheckResult {
                        current_version: current.to_string(),
                        latest_version: Some(tag),
                        update_available,
                        status,
                        download_url,
                        release_notes: String::new(),
                        message,
                    });
                }
            }
        }
    }
    None
}

async fn fetch_latest_release_json(
    client: &Client,
    api_url: &str,
    token: Option<&str>,
) -> std::result::Result<reqwest::Response, reqwest::Error> {
    let mut req = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("SAPS-UT/{}", APP_VERSION))
        .timeout(Duration::from_secs(6));
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    req.send().await
}

/// Vérifie sur GitHub Releases s'il existe une version plus récente que `APP_VERSION`.
pub async fn check_latest_release(client: &Client) -> UpdateCheckResult {
    let api_url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        GITHUB_REPO
    );
    let current = APP_VERSION.to_string();

    let mut resp = fetch_latest_release_json(client, &api_url, None).await;
    if matches!(&resp, Ok(r) if matches!(r.status().as_u16(), 401 | 403 | 404)) {
        if let Some(tok) = find_github_token().await {
            resp = fetch_latest_release_json(client, &api_url, Some(&tok)).await;
        }
    }

    if let Ok(r) = resp {
        if r.status().is_success() {
            if let Ok(json) = r.json::<Value>().await {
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
                let update_available =
                    matches!((cur_ver, lat_ver), (Some(c), Some(l)) if l > c);

                let (status, message) = if update_available {
                    (
                        "update_available".to_string(),
                        format!(
                            "Nouvelle version disponible : {} (actuelle : v{}).",
                            tag, current
                        ),
                    )
                } else {
                    (
                        "up_to_date".to_string(),
                        format!("Votre application est à jour (v{}).", current),
                    )
                };

                return UpdateCheckResult {
                    current_version: current,
                    latest_version: if tag.is_empty() { None } else { Some(tag) },
                    update_available,
                    status,
                    download_url: html_url,
                    release_notes: notes,
                    message,
                };
            }
        }
    }

    if let Some(git_res) = check_latest_tag_via_git(&current).await {
        return git_res;
    }

    UpdateCheckResult {
        current_version: current,
        latest_version: None,
        update_available: false,
        status: "error".to_string(),
        download_url: GITHUB_RELEASES_URL.to_string(),
        release_notes: String::new(),
        message: "Vérification impossible (hors ligne ou dépôt GitHub privé).".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_semver_variants() {
        assert_eq!(parse_semver("v1.4.3"), Some((1, 4, 3)));
        assert_eq!(parse_semver("1.4.2"), Some((1, 4, 2)));
        assert!(parse_semver("v1.5.0") > parse_semver("v1.4.3"));
    }

    #[test]
    fn test_parse_git_ls_remote_latest_tag() {
        let sample = "\
deadbeef\trefs/tags/v1.3.2
cafebabe\trefs/tags/v1.4.2
feedface\trefs/tags/v1.4.1
";
        assert_eq!(
            parse_git_ls_remote_latest_tag(sample),
            Some("v1.4.2".to_string())
        );
    }
}
