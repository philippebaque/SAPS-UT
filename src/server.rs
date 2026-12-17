use crate::albert::{
    get_collection_status, query_albert_rag_with_progress, query_albert_rag_with_scope,
};
use crate::export::{
    export_markdown, export_odt, export_pdf, suggest_export_filename, ExportFormat, ExportPayload,
};
use crate::updater::{check_latest_release, get_app_info};
use anyhow::{Context, Result};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const INDEX_HTML: &str = include_str!("../ui/index.html");
const HELP_HTML: &str = include_str!("../ui/help.html");
const STYLES_CSS: &str = include_str!("../ui/styles.css");
const APP_JS: &str = include_str!("../ui/app.js");
const FAVICON_SVG: &str = include_str!("../ui/favicon.svg");
const UT_LOGO_PNG: &[u8] = include_bytes!("../ui/ut-logo.png");
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct AskRequest {
    question: String,
    role: Option<String>,
    collection: Option<String>,
    #[serde(default)]
    extended: Option<bool>,
}

#[derive(Deserialize)]
struct ExportRequest {
    format: String,
    #[serde(flatten)]
    payload: ExportPayload,
}

async fn write_http_response_with_headers(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\nCache-Control: no-store\r\n\r\n",
        status,
        content_type,
        body.len(),
        extra_headers
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    write_http_response_with_headers(stream, status, content_type, "", body).await
}

async fn read_http_request(stream: &mut TcpStream) -> Result<(String, String, Vec<u8>)> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end;

    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(anyhow::anyhow!("Connexion fermée"));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return Err(anyhow::anyhow!("En-têtes HTTP trop volumineux"));
        }
    }

    let header_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_str.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/").to_string();

    let content_length: usize = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0)
        .min(MAX_REQUEST_BYTES);

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    Ok((method, path, body))
}

async fn handle_connection(
    mut stream: TcpStream,
    client: Client,
    default_collection: String,
) -> Result<()> {
    let (method, path, body) = read_http_request(&mut stream).await?;

    match (method.as_str(), path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                INDEX_HTML.as_bytes(),
            )
            .await?;
        }
        ("GET", "/styles.css") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "text/css; charset=utf-8",
                STYLES_CSS.as_bytes(),
            )
            .await?;
        }
        ("GET", "/app.js") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "application/javascript; charset=utf-8",
                APP_JS.as_bytes(),
            )
            .await?;
        }
        ("GET", "/help.html") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                HELP_HTML.as_bytes(),
            )
            .await?;
        }
        ("GET", "/favicon.svg") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "image/svg+xml; charset=utf-8",
                FAVICON_SVG.as_bytes(),
            )
            .await?;
        }
        ("GET", "/ut-logo.png") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "image/png",
                UT_LOGO_PNG,
            )
            .await?;
        }
        ("GET", "/api/info") => {
            let info = get_app_info();
            write_http_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_vec(&info)?.as_slice(),
            )
            .await?;
        }
        ("GET", "/api/check-update") => {
            let upd = check_latest_release(&client).await;
            write_http_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_vec(&upd)?.as_slice(),
            )
            .await?;
        }
        ("GET", "/api/status") => {
            let status = get_collection_status(&client, &default_collection).await;
            let mut payload = serde_json::to_value(&status)?;
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "default_collection".to_string(),
                    json!(default_collection),
                );
            }
            write_http_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_vec(&payload)?.as_slice(),
            )
            .await?;
        }
        ("POST", "/api/export") => {
            let req: ExportRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => {
                    let err = serde_json::to_vec(&json!({ "error": format!("JSON invalide: {}", e) }))?;
                    write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err).await?;
                    return Ok(());
                }
            };
            let Some(fmt) = ExportFormat::parse(&req.format) else {
                let err = serde_json::to_vec(&json!({ "error": "Format inconnu (attendu: pdf, odt ou md)" }))?;
                write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err).await?;
                return Ok(());
            };
            let bytes = match fmt {
                ExportFormat::Markdown => Ok(export_markdown(&req.payload)),
                ExportFormat::Odt => export_odt(&req.payload),
                ExportFormat::Pdf => export_pdf(&req.payload),
            };
            match bytes {
                Ok(data) => {
                    let filename = suggest_export_filename(&req.payload, fmt);
                    let disp = format!(
                        "Content-Disposition: attachment; filename=\"{}\"\r\n",
                        filename
                    );
                    write_http_response_with_headers(
                        &mut stream,
                        "200 OK",
                        fmt.mime_type(),
                        &disp,
                        &data,
                    )
                    .await?;
                }
                Err(e) => {
                    let err = serde_json::to_vec(&json!({ "error": e.to_string() }))?;
                    write_http_response(&mut stream, "500 Internal Server Error", "application/json; charset=utf-8", &err).await?;
                }
            }
        }
        ("POST", "/api/ask") => {
            let req: AskRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => {
                    let err = serde_json::to_vec(&json!({ "error": format!("JSON invalide: {}", e) }))?;
                    write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err).await?;
                    return Ok(());
                }
            };
            let question = req.question.trim();
            if question.is_empty() {
                let err = serde_json::to_vec(&json!({ "error": "La question ne peut pas être vide." }))?;
                write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err).await?;
                return Ok(());
            }

            let role = req.role.as_deref().unwrap_or("mediateur");
            let collection = req
                .collection
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&default_collection);

            let extended = req.extended.unwrap_or(false);
            match query_albert_rag_with_scope(&client, collection, role, question, extended).await {
                Ok(res) => {
                    let json_bytes = serde_json::to_vec(&res)?;
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        &json_bytes,
                    )
                    .await?;
                }
                Err(e) => {
                    let err = serde_json::to_vec(&json!({ "error": e.to_string() }))?;
                    write_http_response(
                        &mut stream,
                        "500 Internal Server Error",
                        "application/json; charset=utf-8",
                        &err,
                    )
                    .await?;
                }
            }
        }
        ("POST", "/api/ask-stream") => {
            let req: AskRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => {
                    let err = serde_json::to_vec(&json!({ "error": format!("JSON invalide: {}", e) }))?;
                    write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err).await?;
                    return Ok(());
                }
            };
            let question = req.question.trim().to_string();
            if question.is_empty() {
                let err = serde_json::to_vec(&json!({ "error": "La question ne peut pas être vide." }))?;
                write_http_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", &err).await?;
                return Ok(());
            }

            let role = req.role.as_deref().unwrap_or("mediateur").to_string();
            let collection = req
                .collection
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| default_collection.clone());
            let extended = req.extended.unwrap_or(false);

            let header = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
            stream.write_all(header.as_bytes()).await?;
            stream.flush().await?;

            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let client_task = client.clone();
            tokio::spawn(async move {
                let tx_prog = tx.clone();
                let res = query_albert_rag_with_progress(
                    &client_task,
                    &collection,
                    &role,
                    &question,
                    extended,
                    None,
                    None,
                    |percent, stage| {
                        let line = json!({
                            "type": "progress",
                            "percent": percent,
                            "stage": stage
                        })
                        .to_string();
                        let _ = tx_prog.send(line);
                    },
                )
                .await;
                let final_line = match res {
                    Ok(data) => json!({ "type": "result", "data": data }).to_string(),
                    Err(e) => json!({ "type": "error", "error": e.to_string() }).to_string(),
                };
                let _ = tx.send(final_line);
            });

            while let Some(line) = rx.recv().await {
                if stream.write_all(line.as_bytes()).await.is_err()
                    || stream.write_all(b"\n").await.is_err()
                    || stream.flush().await.is_err()
                {
                    break;
                }
            }
        }
        _ => {
            let err = serde_json::to_vec(&json!({ "error": "Route non trouvée" }))?;
            write_http_response(
                &mut stream,
                "404 Not Found",
                "application/json; charset=utf-8",
                &err,
            )
            .await?;
        }
    }

    Ok(())
}

/// Démarre le serveur HTTP local embarquant l'interface HTML SAPS-UT.
pub async fn serve_web_ui(
    client: Client,
    port: u16,
    default_collection: String,
) -> Result<()> {
    let addr = format!("127.0.0.1:{}", port);
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("Impossible d'écouter sur {}", addr))?;

    println!("Interface Web SAPS-UT démarrée :");
    println!("  -> http://{}", addr);
    println!("  -> Collection par défaut : '{}'", default_collection);
    println!("  -> Ctrl+C pour arrêter.");

    loop {
        let (stream, _) = listener.accept().await?;
        let client = client.clone();
        let collection = default_collection.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, client, collection).await {
                eprintln!("[serve] Erreur requête HTTP: {}", e);
            }
        });
    }
}
