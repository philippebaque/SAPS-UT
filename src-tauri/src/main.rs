#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use saps_harvester::albert::{
    append_rag_feedback, get_collection_status_with_auth, push_to_albert_with_auth,
    query_albert_rag_with_progress, AlbertCollectionStatus, AlbertRagResult, RagFeedbackEntry,
    RagProgress, DEFAULT_COLLECTION_NAME,
};
use saps_harvester::export::{
    export_markdown, export_odt, export_pdf, suggest_export_filename, ExportFormat, ExportPayload,
};
use saps_harvester::harvester::{
    build_http_client, run_harvest_with_options, HarvestSummary,
};
use saps_harvester::updater::{check_latest_release, get_app_info, AppInfo, UpdateCheckResult};
use saps_harvester::ut_data::DEFAULT_UT_DRIVE_URL;
use saps_harvester::Client;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

const KEYCHAIN_SERVICE: &str = "fr.univ-toulouse.saps-ut.albert-api-key";
const KEYCHAIN_ACCOUNT: &str = "saps-ut";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DesktopConfig {
    #[serde(default)]
    api_key: String,
    collection: String,
    #[serde(default)]
    ut_drive_url: Option<String>,
    #[serde(default)]
    extra_tutelles: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct DesktopConfigView {
    has_api_key: bool,
    api_key_masked: String,
    api_key_storage: String,
    collection: String,
    ut_drive_url: String,
    extra_tutelles: String,
    data_dir: String,
    has_local_data: bool,
    has_ut_data: bool,
    harvested_at: Option<String>,
    app_info: AppInfo,
}

struct AppState {
    client: Client,
    config_path: PathBuf,
    app_data_dir: PathBuf,
    config: Mutex<DesktopConfig>,
    storage_mode: Mutex<String>,
}

#[cfg(unix)]
fn enforce_private_file_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn enforce_private_file_mode(_path: &Path) {}

#[cfg(target_os = "macos")]
fn os_store_api_key(key: &str, _config_dir: &Path) -> Option<&'static str> {
    let status = Command::new("/usr/bin/security")
        .args([
            "add-generic-password",
            "-U",
            "-a",
            KEYCHAIN_ACCOUNT,
            "-s",
            KEYCHAIN_SERVICE,
            "-w",
            key,
        ])
        .status()
        .ok()?;
    if status.success() {
        Some("Trousseau macOS (Keychain)")
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn os_load_api_key(_config_dir: &Path) -> Option<(String, &'static str)> {
    let out = Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-w",
            "-a",
            KEYCHAIN_ACCOUNT,
            "-s",
            KEYCHAIN_SERVICE,
        ])
        .output()
        .ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some((s, "Trousseau macOS (Keychain)"));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn os_store_api_key(key: &str, config_dir: &Path) -> Option<&'static str> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$sec = ConvertTo-SecureString $env:SAPS_KEY_IN -AsPlainText -Force; ConvertFrom-SecureString $sec",
        ])
        .env("SAPS_KEY_IN", key)
        .output()
        .ok()?;
    if out.status.success() {
        let enc = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !enc.is_empty() {
            let _ = fs::create_dir_all(config_dir);
            if fs::write(config_dir.join("albert_key.dpapi"), enc).is_ok() {
                return Some("Chiffrement DPAPI Windows (CurrentUser)");
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn os_load_api_key(config_dir: &Path) -> Option<(String, &'static str)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let enc = fs::read_to_string(config_dir.join("albert_key.dpapi")).ok()?;
    let trimmed = enc.trim();
    if trimmed.is_empty() {
        return None;
    }
    let out = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$sec = ConvertTo-SecureString $env:SAPS_KEY_ENC; $ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec); try { [Runtime.InteropServices.Marshal]::PtrToStringAuto($ptr) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr) }",
        ])
        .env("SAPS_KEY_ENC", trimmed)
        .output()
        .ok()?;
    if out.status.success() {
        let plain = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !plain.is_empty() {
            return Some((plain, "Chiffrement DPAPI Windows (CurrentUser)"));
        }
    }
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn os_store_api_key(key: &str, config_dir: &Path) -> Option<&'static str> {
    if let Ok(mut child) = Command::new("secret-tool")
        .args([
            "store",
            "--label=SAPS-UT Albert API Key",
            "service",
            KEYCHAIN_SERVICE,
            "account",
            KEYCHAIN_ACCOUNT,
        ])
        .stdin(std::process::Stdio::piped())
        .spawn()
    {
        use std::io::Write;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(key.as_bytes());
        }
        if let Ok(status) = child.wait() {
            if status.success() {
                return Some("Secret Service Linux (secret-tool)");
            }
        }
    }
    let _ = fs::create_dir_all(config_dir);
    let sec_path = config_dir.join("albert_key.secret");
    if fs::write(&sec_path, key).is_ok() {
        enforce_private_file_mode(&sec_path);
        return Some("Fichier protégé (chmod 0600)");
    }
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn os_load_api_key(config_dir: &Path) -> Option<(String, &'static str)> {
    if let Ok(out) = Command::new("secret-tool")
        .args([
            "lookup",
            "service",
            KEYCHAIN_SERVICE,
            "account",
            KEYCHAIN_ACCOUNT,
        ])
        .output()
    {
        if out.status.success() {
            let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !val.is_empty() {
                return Some((val, "Secret Service Linux (secret-tool)"));
            }
        }
    }
    let sec_path = config_dir.join("albert_key.secret");
    if let Ok(val) = fs::read_to_string(&sec_path) {
        let trimmed = val.trim().to_string();
        if !trimmed.is_empty() {
            return Some((trimmed, "Fichier protégé (chmod 0600)"));
        }
    }
    None
}

fn load_key_from_instance_script() -> Option<String> {
    let candidates = [
        PathBuf::from("instance_albert.sh"),
        env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("instance_albert.sh")))
            .unwrap_or_default(),
    ];
    for path in candidates {
        if let Ok(content) = fs::read_to_string(&path) {
            for line in content.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("export ALBERT_API_KEY=") {
                    let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
                    if !unquoted.is_empty() {
                        return Some(unquoted.to_string());
                    }
                }
            }
        }
    }
    None
}

fn read_saved_config(path: &Path) -> DesktopConfig {
    let mut cfg: DesktopConfig = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    if cfg.collection.trim().is_empty() {
        cfg.collection = DEFAULT_COLLECTION_NAME.to_string();
    }
    cfg
}

fn effective_api_key(override_key: Option<&str>, state: &AppState) -> Option<String> {
    if let Some(k) = override_key.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(k.to_string());
    }
    if let Ok(guard) = state.config.lock() {
        let saved = guard.api_key.trim();
        if !saved.is_empty() {
            return Some(saved.to_string());
        }
    }
    if let Ok(env_key) = env::var("ALBERT_API_KEY") {
        let trimmed = env_key.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    load_key_from_instance_script()
}

fn effective_output_dir(state: &AppState) -> PathBuf {
    let cwd_out = PathBuf::from("output_albert");
    if cwd_out.join("albert_laboratoires.json").exists() {
        cwd_out
    } else {
        state.app_data_dir.join("output_albert")
    }
}

fn effective_ut_drive_url(override_url: Option<&str>, state: &AppState) -> Option<String> {
    if let Some(raw) = override_url {
        let trimmed = raw.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Ok(guard) = state.config.lock() {
        if let Some(saved) = guard.ut_drive_url.as_deref() {
            let trimmed = saved.trim();
            return if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
    }
    Some(DEFAULT_UT_DRIVE_URL.to_string())
}

fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 10 {
        "*".repeat(chars.len())
    } else {
        let prefix: String = chars.iter().take(6).collect();
        let suffix: String = chars.iter().skip(chars.len() - 4).collect();
        format!("{}...{}", prefix, suffix)
    }
}

fn read_local_harvest_date(out_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(out_dir.join("albert_harvest_meta.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    v["harvested_at"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

#[tauri::command]
fn get_desktop_config(state: State<'_, AppState>) -> DesktopConfigView {
    eprintln!("[SAPS-UT] IPC get_desktop_config");
    let key = effective_api_key(None, &state);
    let storage = state
        .storage_mode
        .lock()
        .ok()
        .map(|s| s.clone())
        .unwrap_or_else(|| "Configuration locale".to_string());
    let collection = state
        .config
        .lock()
        .ok()
        .map(|c| c.collection.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_COLLECTION_NAME.to_string());
    let out_dir = effective_output_dir(&state);
    let has_local_data = out_dir.join("albert_laboratoires.json").exists();
    let has_ut_data = out_dir.join("albert_ut_competences.json").exists();
    let ut_drive_url = effective_ut_drive_url(None, &state).unwrap_or_default();
    let extra_tutelles = state
        .config
        .lock()
        .ok()
        .and_then(|c| c.extra_tutelles.clone())
        .unwrap_or_default();
    let harvested_at = read_local_harvest_date(&out_dir);

    DesktopConfigView {
        has_api_key: key.is_some(),
        api_key_masked: key.as_deref().map(mask_key).unwrap_or_default(),
        api_key_storage: storage,
        collection,
        ut_drive_url,
        extra_tutelles,
        data_dir: out_dir.display().to_string(),
        has_local_data,
        has_ut_data,
        harvested_at,
        app_info: get_app_info(),
    }
}

#[tauri::command]
fn save_desktop_config(
    api_key: Option<String>,
    collection: Option<String>,
    ut_drive_url: Option<String>,
    extra_tutelles: Option<String>,
    state: State<'_, AppState>,
) -> Result<DesktopConfigView, String> {
    let config_dir = state
        .config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    {
        let mut guard = state.config.lock().map_err(|e| e.to_string())?;
        if let Some(k) = api_key {
            let trimmed = k.trim();
            if !trimmed.is_empty() {
                guard.api_key = trimmed.to_string();
            }
        }
        if let Some(c) = collection {
            let trimmed = c.trim();
            if !trimmed.is_empty() {
                guard.collection = trimmed.to_string();
            }
        }
        if let Some(u) = ut_drive_url {
            guard.ut_drive_url = Some(u.trim().to_string());
        }
        if let Some(ex) = extra_tutelles {
            guard.extra_tutelles = Some(ex.trim().to_string());
        }
        fs::create_dir_all(&config_dir).map_err(|e| e.to_string())?;

        let mut disk_cfg = guard.clone();
        if !guard.api_key.trim().is_empty() {
            if let Some(mode_label) = os_store_api_key(guard.api_key.trim(), &config_dir) {
                disk_cfg.api_key.clear();
                if let Ok(mut st) = state.storage_mode.lock() {
                    *st = mode_label.to_string();
                }
            } else if let Ok(mut st) = state.storage_mode.lock() {
                *st = "Fichier config.json (chmod 0600)".to_string();
            }
        }
        let serialized = serde_json::to_string_pretty(&disk_cfg).map_err(|e| e.to_string())?;
        fs::write(&state.config_path, serialized).map_err(|e| e.to_string())?;
        enforce_private_file_mode(&state.config_path);
    }
    Ok(get_desktop_config(state))
}

#[tauri::command]
async fn check_status(
    collection: Option<String>,
    api_key: Option<String>,
    state: State<'_, AppState>,
) -> Result<AlbertCollectionStatus, String> {
    let col = collection
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            state
                .config
                .lock()
                .ok()
                .map(|c| c.collection.clone())
                .unwrap_or_else(|| DEFAULT_COLLECTION_NAME.to_string())
        });
    let key = effective_api_key(api_key.as_deref(), &state);
    Ok(get_collection_status_with_auth(&state.client, &col, key.as_deref(), None).await)
}

#[tauri::command]
async fn ask_albert(
    app: AppHandle,
    question: String,
    role: String,
    extended: Option<bool>,
    collection: Option<String>,
    api_key: Option<String>,
    state: State<'_, AppState>,
) -> Result<AlbertRagResult, String> {
    let col = collection
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            state
                .config
                .lock()
                .ok()
                .map(|c| c.collection.clone())
                .unwrap_or_else(|| DEFAULT_COLLECTION_NAME.to_string())
        });
    let key = effective_api_key(api_key.as_deref(), &state);

    query_albert_rag_with_progress(
        &state.client,
        &col,
        &role,
        question.trim(),
        extended.unwrap_or(false),
        key.as_deref(),
        None,
        |percent, stage| {
            let _ = app.emit(
                "rag-progress",
                RagProgress {
                    percent,
                    stage: stage.to_string(),
                },
            );
        },
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn run_harvest_cmd(
    ut_drive_url: Option<String>,
    extra_tutelles: Option<String>,
    state: State<'_, AppState>,
) -> Result<HarvestSummary, String> {
    let out_dir = effective_output_dir(&state);
    let effective_url = effective_ut_drive_url(ut_drive_url.as_deref(), &state);
    let effective_extra = extra_tutelles
        .or_else(|| {
            state
                .config
                .lock()
                .ok()
                .and_then(|c| c.extra_tutelles.clone())
        })
        .filter(|s| !s.trim().is_empty());
    run_harvest_with_options(
        &state.client,
        &out_dir,
        effective_url.as_deref(),
        effective_extra.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn push_albert_cmd(
    collection: Option<String>,
    replace: bool,
    api_key: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let col = collection
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            state
                .config
                .lock()
                .ok()
                .map(|c| c.collection.clone())
                .unwrap_or_else(|| DEFAULT_COLLECTION_NAME.to_string())
        });
    let key = effective_api_key(api_key.as_deref(), &state);
    let out_dir = effective_output_dir(&state);

    if !out_dir.join("albert_laboratoires.json").exists() {
        return Err(
            "Aucune donnée locale trouvée. Lancez d'abord « Moissonner les données ».".to_string(),
        );
    }

    push_to_albert_with_auth(&state.client, &out_dir, &col, replace, key.as_deref(), None)
        .await
        .map_err(|e| e.to_string())?;

    Ok(format!("Collection '{}' indexée avec succès dans Albert.", col))
}

#[tauri::command]
async fn check_for_updates(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    Ok(check_latest_release(&state.client).await)
}

#[tauri::command]
async fn export_result_cmd(
    format: String,
    payload: ExportPayload,
    app: AppHandle,
) -> Result<Option<String>, String> {
    let fmt = ExportFormat::parse(&format)
        .ok_or_else(|| format!("Format d'export inconnu '{}'", format))?;

    let bytes = match fmt {
        ExportFormat::Markdown => export_markdown(&payload),
        ExportFormat::Odt => export_odt(&payload).map_err(|e| e.to_string())?,
        ExportFormat::Pdf => export_pdf(&payload).map_err(|e| e.to_string())?,
    };

    let filter_label = match fmt {
        ExportFormat::Pdf => "Document PDF",
        ExportFormat::Odt => "Document OpenDocument (.odt)",
        ExportFormat::Markdown => "Document Markdown (.md)",
    };
    let default_name = suggest_export_filename(&payload, fmt);

    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(&default_name)
        .add_filter(filter_label, &[fmt.extension()])
        .save_file(move |picked| {
            let _ = tx.send(picked);
        });

    let picked = rx.await.map_err(|e| e.to_string())?;
    let Some(file_path) = picked else {
        return Ok(None);
    };
    let path = file_path
        .into_path()
        .map_err(|e| format!("Chemin non pris en charge : {}", e))?;

    fs::write(&path, bytes).map_err(|e| format!("Échec écriture fichier : {}", e))?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
async fn open_help_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("help") {
        let _ = win.show();
        let _ = win.unminimize();
        win.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(&app, "help", tauri::WebviewUrl::App("help.html".into()))
        .title("Aide — SAPS-UT (Université de Toulouse)")
        .inner_size(820.0, 760.0)
        .min_inner_size(520.0, 480.0)
        .resizable(true)
        .build()
        .map_err(|e| format!("Impossible d'ouvrir la fenêtre d'aide : {}", e))?;
    Ok(())
}

#[tauri::command]
fn open_download_and_quit(url: String, app: AppHandle) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed
        .to_ascii_lowercase()
        .starts_with("https://github.com/philippebaque/saps-ut")
    {
        return Err("URL de téléchargement non autorisée.".to_string());
    }

    #[cfg(target_os = "macos")]
    let spawn_res = Command::new("open").arg(trimmed).spawn();
    #[cfg(target_os = "windows")]
    let spawn_res = Command::new("cmd").args(["/C", "start", "", trimmed]).spawn();
    #[cfg(target_os = "linux")]
    let spawn_res = Command::new("xdg-open").arg(trimmed).spawn();

    spawn_res.map_err(|e| format!("Impossible d'ouvrir le navigateur : {}", e))?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn save_rag_feedback_cmd(
    entry: RagFeedbackEntry,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let out_dir = effective_output_dir(&state);
    append_rag_feedback(&out_dir, &entry).map_err(|e| e.to_string())
}

fn main() {
    let client = build_http_client().expect("Impossible d'initialiser le client HTTP");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let config_path = config_dir.join("config.json");
            let mut initial_config = if config_path.exists() {
                read_saved_config(&config_path)
            } else if let Some(legacy_path) = config_dir
                .parent()
                .map(|p| p.join("fr.univ-toulouse.saps-albert").join("config.json"))
                .filter(|p| p.exists())
            {
                read_saved_config(&legacy_path)
            } else {
                read_saved_config(&config_path)
            };

            let mut storage_mode = "Non configurée".to_string();
            if !initial_config.api_key.trim().is_empty() {
                // Migration automatique d'une ancienne clé stockée en clair vers le trousseau OS
                if let Some(mode_label) =
                    os_store_api_key(initial_config.api_key.trim(), &config_dir)
                {
                    storage_mode = mode_label.to_string();
                    let mut clean_cfg = initial_config.clone();
                    clean_cfg.api_key.clear();
                    if fs::create_dir_all(&config_dir).is_ok() {
                        if let Ok(serialized) = serde_json::to_string_pretty(&clean_cfg) {
                            let _ = fs::write(&config_path, serialized);
                            enforce_private_file_mode(&config_path);
                        }
                    }
                } else {
                    storage_mode = "Fichier config.json (chmod 0600)".to_string();
                    enforce_private_file_mode(&config_path);
                }
            } else if let Some((loaded_key, mode_label)) = os_load_api_key(&config_dir) {
                initial_config.api_key = loaded_key;
                storage_mode = mode_label.to_string();
            }

            app.manage(AppState {
                client,
                config_path,
                app_data_dir,
                config: Mutex::new(initial_config),
                storage_mode: Mutex::new(storage_mode),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_config,
            save_desktop_config,
            check_status,
            ask_albert,
            run_harvest_cmd,
            push_albert_cmd,
            check_for_updates,
            open_download_and_quit,
            open_help_window,
            export_result_cmd,
            save_rag_feedback_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("Erreur au démarrage de l'application SAPS-UT");
}
