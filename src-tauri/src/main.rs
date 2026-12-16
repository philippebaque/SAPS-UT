#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use saps_harvester::albert::{
    get_collection_status_with_auth, push_to_albert_with_auth, query_albert_rag_with_auth,
    AlbertCollectionStatus, AlbertRagResult, DEFAULT_COLLECTION_NAME,
};
use saps_harvester::export::{
    export_markdown, export_odt, export_pdf, suggest_export_filename, ExportFormat, ExportPayload,
};
use saps_harvester::harvester::{build_http_client, run_harvest, HarvestSummary};
use saps_harvester::updater::{check_latest_release, get_app_info, AppInfo, UpdateCheckResult};
use saps_harvester::ut_data::{run_ut_import, UtImportSummary};
use saps_harvester::Client;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DesktopConfig {
    api_key: String,
    collection: String,
}

#[derive(Debug, Clone, Serialize)]
struct DesktopConfigView {
    has_api_key: bool,
    api_key_masked: String,
    collection: String,
    data_dir: String,
    has_local_data: bool,
    has_ut_data: bool,
    app_info: AppInfo,
}

struct AppState {
    client: Client,
    config_path: PathBuf,
    app_data_dir: PathBuf,
    config: Mutex<DesktopConfig>,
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

fn effective_data_ut_dir(state: &AppState) -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from("data_ut"),
        state.app_data_dir.join("data_ut"),
    ];
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("data_ut"));
            if let Some(p1) = dir.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
                candidates.push(p1.join("data_ut"));
            }
        }
    }
    candidates.into_iter().find(|p| p.is_dir())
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

#[tauri::command]
fn get_desktop_config(state: State<'_, AppState>) -> DesktopConfigView {
    eprintln!("[SAPS-UT] IPC get_desktop_config");
    let key = effective_api_key(None, &state);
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

    DesktopConfigView {
        has_api_key: key.is_some(),
        api_key_masked: key.as_deref().map(mask_key).unwrap_or_default(),
        collection,
        data_dir: out_dir.display().to_string(),
        has_local_data,
        has_ut_data,
        app_info: get_app_info(),
    }
}

#[tauri::command]
fn save_desktop_config(
    api_key: Option<String>,
    collection: Option<String>,
    state: State<'_, AppState>,
) -> Result<DesktopConfigView, String> {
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
        if let Some(parent) = state.config_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let serialized = serde_json::to_string_pretty(&*guard).map_err(|e| e.to_string())?;
        fs::write(&state.config_path, serialized).map_err(|e| e.to_string())?;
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
    question: String,
    role: String,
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

    query_albert_rag_with_auth(
        &state.client,
        &col,
        &role,
        question.trim(),
        key.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn run_harvest_cmd(state: State<'_, AppState>) -> Result<HarvestSummary, String> {
    let out_dir = effective_output_dir(&state);
    let summary = run_harvest(&state.client, &out_dir)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(ut_dir) = effective_data_ut_dir(&state) {
        let _ = run_ut_import(&state.client, &ut_dir, &out_dir, true).await;
    }
    Ok(summary)
}

#[tauri::command]
async fn import_ut_data_cmd(
    app: AppHandle,
    data_dir: Option<String>,
    verify_hal: Option<bool>,
    state: State<'_, AppState>,
) -> Result<UtImportSummary, String> {
    let out_dir = effective_output_dir(&state);
    let ut_dir = if let Some(raw) = data_dir.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        PathBuf::from(raw)
    } else if let Some(found) = effective_data_ut_dir(&state) {
        found
    } else {
        let picked = app
            .dialog()
            .file()
            .set_title("Sélectionner le dossier des données UT (CartographieUT + Excel experts)")
            .blocking_pick_folder();
        match picked {
            Some(fp) => fp
                .into_path()
                .map_err(|e| format!("Chemin du dossier UT invalide : {}", e))?,
            None => {
                return Err(format!(
                    "Import UT annulé. Placez vos PDF et fichier Excel dans 'data_ut/' ou '{}' ou sélectionnez le dossier.",
                    state.app_data_dir.join("data_ut").display()
                ));
            }
        }
    };

    run_ut_import(&state.client, &ut_dir, &out_dir, verify_hal.unwrap_or(true))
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
            let initial_config = if config_path.exists() {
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

            app.manage(AppState {
                client,
                config_path,
                app_data_dir,
                config: Mutex::new(initial_config),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_config,
            save_desktop_config,
            check_status,
            ask_albert,
            run_harvest_cmd,
            import_ut_data_cmd,
            push_albert_cmd,
            check_for_updates,
            open_download_and_quit,
            open_help_window,
            export_result_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("Erreur au démarrage de l'application SAPS-UT");
}
