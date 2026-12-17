use crate::albert::{split_header_body_chunks, AlbertDocument};
use anyhow::{anyhow, Context, Result};
use futures::stream::{self, StreamExt};
use regex::Regex;
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tokio::sync::Semaphore;
use zip::ZipArchive;

const HAL_API_URL: &str = "https://api.archives-ouvertes.fr/search/";
pub const DEFAULT_UT_DRIVE_URL: &str =
    "https://fichiers.numerique.gouv.fr/explorer/items/365b6a6c-fa9d-4448-9be4-4b6f2ccb870a";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Analyse une URL LaSuite Fichiers / Drive (`fichiers.numerique.gouv.fr`) et retourne `(origin, item_id)`.
pub fn parse_lasuite_drive_url(input: &str) -> Result<(String, String)> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(anyhow!("URL du dépôt UT vide."));
    }

    let is_valid_id = |s: &str| {
        s.len() >= 8
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };

    if is_valid_id(trimmed) && !trimmed.contains('/') && !trimmed.contains(':') {
        return Ok((
            "https://fichiers.numerique.gouv.fr".to_string(),
            trimmed.to_string(),
        ));
    }

    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed).trim_end_matches('/');
    let scheme_idx = without_query
        .find("://")
        .ok_or_else(|| anyhow!("URL de dépôt UT invalide : {}", input))?;
    let rest_after_scheme = &without_query[scheme_idx + 3..];
    let host_end = rest_after_scheme.find('/').unwrap_or(rest_after_scheme.len());
    let origin = without_query[..scheme_idx + 3 + host_end].to_string();
    let path = &rest_after_scheme[host_end..];

    if !origin.starts_with("https://") && !origin.starts_with("http://") {
        return Err(anyhow!("Protocole non supporté pour le dépôt UT : {}", origin));
    }

    let segments: Vec<&str> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    if let Some(pos) = segments.iter().position(|&s| s == "items") {
        if let Some(&item_id) = segments.get(pos + 1) {
            if is_valid_id(item_id) {
                return Ok((origin, item_id.to_string()));
            }
        }
    }

    Err(anyhow!(
        "Identifiant de dossier introuvable dans l'URL '{}' (attendu .../explorer/items/<id>).",
        input
    ))
}

#[derive(Debug, Clone)]
struct DriveRemoteFile {
    id: String,
    filename: String,
    download_url: String,
}

async fn collect_drive_files(
    client: &Client,
    origin: &str,
    folder_id: &str,
    depth: usize,
    visited: &mut HashSet<String>,
    out_files: &mut Vec<DriveRemoteFile>,
) -> Result<()> {
    if depth > 8 || !visited.insert(folder_id.to_string()) {
        return Ok(());
    }

    let mut next_url: Option<String> = Some(format!(
        "{}/api/v1.0/items/{}/children/?page_size=100",
        origin, folder_id
    ));
    let mut sub_folders: Vec<String> = Vec::new();
    let mut pages = 0usize;

    while let Some(url) = next_url {
        pages += 1;
        if pages > 50 {
            break;
        }
        let resp = client
            .get(&url)
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .with_context(|| format!("Impossible de contacter le dépôt UT ({})", url))?
            .error_for_status()
            .with_context(|| {
                format!(
                    "Accès refusé ou dossier introuvable sur le dépôt UT ({}). Vérifiez que le lien public est actif.",
                    url
                )
            })?;

        let json_val: Value = resp
            .json()
            .await
            .context("Réponse JSON invalide depuis le dépôt fichiers.numerique.gouv.fr")?;

        if let Some(results) = json_val["results"].as_array() {
            for item in results {
                let kind = item["type"].as_str().unwrap_or("");
                let id = item["id"].as_str().unwrap_or("").trim();
                if id.is_empty() {
                    continue;
                }
                if kind == "folder" {
                    sub_folders.push(id.to_string());
                } else if kind == "file" {
                    let fname = item["filename"]
                        .as_str()
                        .or_else(|| item["title"].as_str())
                        .unwrap_or("")
                        .trim();
                    let lower = fname.to_ascii_lowercase();
                    if lower.ends_with(".pdf") || lower.ends_with(".xlsx") {
                        let dl_url = item["url_permalink"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| item["url"].as_str().filter(|s| !s.trim().is_empty()))
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("{}/api/v1.0/items/{}/download/", origin, id));
                        out_files.push(DriveRemoteFile {
                            id: id.to_string(),
                            filename: fname.to_string(),
                            download_url: dl_url,
                        });
                    }
                }
            }
        }

        next_url = json_val["next"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }

    for sub_id in sub_folders {
        Box::pin(collect_drive_files(
            client,
            origin,
            &sub_id,
            depth + 1,
            visited,
            out_files,
        ))
        .await?;
    }

    Ok(())
}

async fn download_drive_tree_to_temp(
    client: &Client,
    drive_url: &str,
    temp_root: &Path,
) -> Result<(usize, usize)> {
    let (origin, root_id) = parse_lasuite_drive_url(drive_url)?;
    let mut visited = HashSet::new();
    let mut remote_files = Vec::new();
    collect_drive_files(client, &origin, &root_id, 0, &mut visited, &mut remote_files).await?;

    if remote_files.is_empty() {
        return Err(anyhow!(
            "Aucun fichier PDF ou Excel (.xlsx) accessible trouvé dans le dépôt {}",
            drive_url
        ));
    }

    fs::create_dir_all(temp_root)?;
    let results: Vec<Result<bool>> = stream::iter(remote_files.into_iter().map(|rf| {
        let client = client.clone();
        let dest_dir = temp_root.to_path_buf();
        async move {
            let safe_name: String = rf
                .filename
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let short_id: String = rf.id.chars().take(8).collect();
            let is_pdf = safe_name.to_ascii_lowercase().ends_with(".pdf");
            let sub_dir = dest_dir.join(&short_id);
            fs::create_dir_all(&sub_dir)?;
            let dest_path = sub_dir.join(&safe_name);

            let bytes = client
                .get(&rf.download_url)
                .timeout(std::time::Duration::from_secs(45))
                .send()
                .await
                .with_context(|| format!("Échec téléchargement {}", rf.filename))?
                .error_for_status()
                .with_context(|| format!("Erreur HTTP téléchargement {}", rf.filename))?
                .bytes()
                .await?;

            if bytes.is_empty() {
                return Err(anyhow!("Fichier vide reçu pour {}", rf.filename));
            }
            fs::write(&dest_path, &bytes)?;
            Ok(is_pdf)
        }
    }))
    .buffer_unordered(4)
    .collect()
    .await;

    let mut pdf_cnt = 0usize;
    let mut xlsx_cnt = 0usize;
    for res in results {
        if res? {
            pdf_cnt += 1;
        } else {
            xlsx_cnt += 1;
        }
    }

    Ok((pdf_cnt, xlsx_cnt))
}

fn collect_files_by_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_dir() {
            collect_files_by_ext(&p, ext, out)?;
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .map_or(false, |e| e.eq_ignore_ascii_case(ext))
        {
            out.push(p);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct UtImportSummary {
    pub data_dir: String,
    pub output_dir: String,
    pub pdf_units: usize,
    pub competence_docs: usize,
    pub survey_rows: usize,
    pub active_experts: usize,
    pub hal_verified: bool,
    pub report_md_path: String,
    pub report_csv_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DrevSubstructure {
    pub code: String,
    pub kind: String,
    pub name_fr: String,
    pub url: String,
    pub responsables: Vec<String>,
    pub text_fr: String,
    pub keywords_fr: Vec<String>,
    pub keywords_en: Vec<String>,
    pub hceres_panels: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DrevUnit {
    pub directoire: String,
    pub acronym: String,
    pub full_name: String,
    pub rnsr: String,
    pub labellisation: String,
    pub pole_ut: String,
    pub direction: String,
    pub localisation: String,
    pub url: String,
    pub emails: Vec<String>,
    pub phones: Vec<String>,
    pub validated: bool,
    pub presentation_fr: String,
    pub focus_tes: String,
    pub tech_skills: Vec<String>,
    pub substructures: Vec<DrevSubstructure>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SurveyExpertRow {
    pub row_number: usize,
    pub expert_name: Option<String>,
    pub expert_first_name: Option<String>,
    pub expert_id_hal: Option<String>,
    pub expert_lab: Option<String>,
    pub expert_email: Option<String>,
    pub expert_phone: Option<String>,
    pub expert_url: Option<String>,
    pub consent: String,
    pub available_for_expertise: bool,
    pub follow_only: bool,
    pub themes: String,
    pub statut: String,
}

impl SurveyExpertRow {
    pub fn full_name(&self) -> Option<String> {
        let last = self.expert_name.as_deref().map(str::trim).unwrap_or("");
        let first = self.expert_first_name.as_deref().map(str::trim).unwrap_or("");
        match (first.is_empty(), last.is_empty()) {
            (false, false) => Some(format!("{} {}", first, last)),
            (true, false) => Some(last.to_string()),
            (false, true) => Some(first.to_string()),
            (true, true) => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateResearcher {
    pub name: String,
    pub id_hal: String,
    pub lab: String,
    pub rnsr: String,
    pub confidence: String,
    pub score: f64,
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpertIdentificationProposal {
    pub row_number: usize,
    pub respondent_id: String,
    pub declared_expert_name: Option<String>,
    pub expert_email: Option<String>,
    pub expert_phone: Option<String>,
    pub expert_url: Option<String>,
    pub consent: String,
    pub statut: String,
    pub themes: String,
    pub matched_ut_labs: Vec<String>,
    pub matched_ut_teams: Vec<String>,
    pub candidate_researchers: Vec<CandidateResearcher>,
}

fn fold_char_ascii(ch: char) -> Option<&'static str> {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => Some("a"),
        'ç' | 'Ç' => Some("c"),
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => Some("e"),
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => Some("i"),
        'ñ' | 'Ñ' => Some("n"),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => Some("o"),
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => Some("u"),
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => Some("y"),
        'œ' | 'Œ' => Some("oe"),
        'æ' | 'Æ' => Some("ae"),
        _ => None,
    }
}

fn tokenize_ascii(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if let Some(f) = fold_char_ascii(ch) {
            cur.push_str(f);
        } else if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            if cur.len() >= 3 {
                tokens.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 3 {
        tokens.push(cur);
    }
    tokens
}

fn is_matching_stopword(tok: &str) -> bool {
    matches!(
        tok,
        "les" | "des" | "une" | "dans" | "pour" | "avec" | "sur" | "par" | "aux" | "est" | "sont"
            | "qui" | "que" | "etre" | "avoir" | "plus" | "tout" | "tous" | "toute" | "toutes"
            | "leurs" | "leur" | "mes" | "mon" | "notre" | "nos" | "votre" | "vos" | "cette"
            | "ces" | "comme" | "afin" | "entre" | "aussi" | "notamment" | "travaux" | "travaille"
            | "travaillent" | "recherches" | "recherche" | "expertise" | "expertises" | "expert"
            | "domaines" | "domaine" | "thematiques" | "thematique" | "enjeux" | "questions"
            | "question" | "approche" | "approches" | "analyse" | "analyses" | "etude" | "etudes"
            | "mise" | "base" | "projet" | "projets" | "acteur" | "acteurs" | "publics"
            | "publique" | "public" | "locales" | "local" | "fonctions" | "fonction" | "contre"
            | "lutte" | "associes" | "associe" | "associee" | "sciences" | "science" | "activites"
            | "activite" | "contexte" | "donnees" | "donnee" | "developpement" | "outils"
            | "outil" | "gestion" | "systemes" | "systeme" | "processus" | "effets" | "effet"
            | "impacts" | "impact" | "cadre" | "lien" | "interface" | "moyen" | "moyens"
            | "chercheur" | "chercheure" | "enseignant" | "ingenieur" | "autre" | "toulouse"
            | "toulousain" | "toulousains" | "universite" | "laboratoire" | "laboratoires"
            | "unite" | "unites" | "equipe" | "equipes" | "axes" | "axe" | "dispositif"
            | "societe" | "secteur" | "modes" | "mode" | "dimensions" | "forme" | "formes"
            | "prise" | "decision" | "particulier" | "largement" | "egalement" | "situation"
            | "concerne" | "concernant" | "permis" | "permettre" | "volonte" | "portant"
            | "the" | "and" | "for" | "with" | "from" | "study" | "analysis" | "research"
            | "based" | "using" | "new" | "high" | "role"
    )
}

fn extract_keywords(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tok in tokenize_ascii(text) {
        if !is_matching_stopword(&tok) && seen.insert(tok.clone()) {
            out.push(tok);
        }
    }
    out
}

fn decode_xml_entities(raw: &str) -> String {
    let mut s = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
        .replace("&#13;", "");

    // Décode &#xHHHH; / &#DDDD; basiques
    while let Some(pos) = s.find("&#") {
        let rest = &s[pos + 2..];
        let Some(end) = rest.find(';') else {
            break;
        };
        let code = &rest[..end];
        let parsed = if let Some(hex) = code.strip_prefix('x').or_else(|| code.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            code.parse::<u32>().ok()
        };
        if let Some(ch) = parsed.and_then(char::from_u32) {
            let mut next = String::with_capacity(s.len());
            next.push_str(&s[..pos]);
            next.push(ch);
            next.push_str(&s[pos + 2 + end + 1..]);
            s = next;
        } else {
            break;
        }
    }
    s
}

fn strip_xml_tags(xml_fragment: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in xml_fragment.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_xml_entities(&out)
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let dq = format!("{}=\"", name);
    if let Some(start) = attrs.find(&dq) {
        let rest = &attrs[start + dq.len()..];
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].to_string());
        }
    }
    let sq = format!("{}='", name);
    if let Some(start) = attrs.find(&sq) {
        let rest = &attrs[start + sq.len()..];
        if let Some(end) = rest.find('\'') {
            return Some(rest[..end].to_string());
        }
    }
    None
}

fn parse_shared_strings_xml(xml: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut pos = 0usize;
    while let Some(rel_start) = xml[pos..].find("<si") {
        let si_start = pos + rel_start;
        let Some(tag_end_rel) = xml[si_start..].find('>') else {
            break;
        };
        let content_start = si_start + tag_end_rel + 1;
        let Some(close_rel) = xml[content_start..].find("</si>") else {
            break;
        };
        let fragment = &xml[content_start..content_start + close_rel];
        strings.push(strip_xml_tags(fragment));
        pos = content_start + close_rel + 5;
    }
    strings
}

fn normalize_header_label(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if let Some(f) = fold_char_ascii(ch) {
            out.push_str(f);
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse un fichier Excel (.xlsx) en Rust pur via `zip`, avec détection dynamique des colonnes d'en-tête
/// (y compris une éventuelle colonne `Nom` / `Prénom` / `Expert` / `IdHAL` / `Laboratoire` non anonymisée).
pub fn parse_xlsx_survey(path: &Path) -> Result<Vec<SurveyExpertRow>> {
    let file = fs::File::open(path)
        .with_context(|| format!("Impossible d'ouvrir le fichier Excel {}", path.display()))?;
    let mut archive = ZipArchive::new(file)?;

    let shared_strings = if let Ok(mut f) = archive.by_name("xl/sharedStrings.xml") {
        let mut buf = String::new();
        f.read_to_string(&mut buf)?;
        parse_shared_strings_xml(&buf)
    } else {
        Vec::new()
    };

    let sheet_name = archive
        .file_names()
        .filter_map(|res| res.ok())
        .find(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .map(|s| s.into_owned())
        .ok_or_else(|| anyhow!("Aucune feuille XML trouvée dans {}", path.display()))?;

    let mut sheet_xml = String::new();
    archive.by_name(&sheet_name)?.read_to_string(&mut sheet_xml)?;

    let mut col_consent = "A".to_string();
    let mut col_themes = "B".to_string();
    let mut col_statut = "C".to_string();
    let mut col_name: Option<String> = None;
    let mut col_first_name: Option<String> = None;
    let mut col_id_hal: Option<String> = None;
    let mut col_lab: Option<String> = None;
    let mut col_email: Option<String> = None;
    let mut col_phone: Option<String> = None;
    let mut col_url: Option<String> = None;

    let mut rows_out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel_r) = sheet_xml[pos..].find("<row ") {
        let r_start = pos + rel_r;
        let Some(r_tag_end_rel) = sheet_xml[r_start..].find('>') else {
            break;
        };
        let r_attrs = &sheet_xml[r_start + 5..r_start + r_tag_end_rel];
        let row_num = extract_attr(r_attrs, "r")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let r_body_start = r_start + r_tag_end_rel + 1;
        let Some(r_close_rel) = sheet_xml[r_body_start..].find("</row>") else {
            break;
        };
        let r_body = &sheet_xml[r_body_start..r_body_start + r_close_rel];
        pos = r_body_start + r_close_rel + 6;

        let mut cols: HashMap<String, String> = HashMap::new();
        let mut cpos = 0usize;
        while let Some(rel_c) = r_body[cpos..].find("<c ") {
            let c_start = cpos + rel_c;
            let Some(c_tag_end_rel) = r_body[c_start..].find('>') else {
                break;
            };
            let self_closing = r_body[c_start..c_start + c_tag_end_rel].ends_with('/');
            let c_attrs = &r_body[c_start + 3..c_start + c_tag_end_rel];
            let col_ref = extract_attr(c_attrs, "r").unwrap_or_default();
            let col_letters: String = col_ref.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            let cell_type = extract_attr(c_attrs, "t").unwrap_or_default();

            if self_closing {
                cpos = c_start + c_tag_end_rel + 1;
                continue;
            }
            let c_body_start = c_start + c_tag_end_rel + 1;
            let Some(c_close_rel) = r_body[c_body_start..].find("</c>") else {
                break;
            };
            let c_body = &r_body[c_body_start..c_body_start + c_close_rel];
            cpos = c_body_start + c_close_rel + 4;

            let val = if cell_type == "inlineStr" {
                strip_xml_tags(c_body)
            } else if let (Some(vs), Some(ve)) = (c_body.find("<v>"), c_body.find("</v>")) {
                let raw_v = decode_xml_entities(&c_body[vs + 3..ve]);
                if cell_type == "s" {
                    raw_v
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx))
                        .cloned()
                        .unwrap_or_default()
                } else {
                    raw_v
                }
            } else {
                String::new()
            };

            if !col_letters.is_empty() {
                cols.insert(col_letters, val.trim().to_string());
            }
        }

        if row_num <= 1 {
            // Détection dynamique des en-têtes (sans dépendre d'un ordre de colonnes figé)
            let mut matched_any = false;
            for (col, val) in &cols {
                let h = normalize_header_label(val);
                if h.is_empty() {
                    continue;
                }
                if h.contains("prenom") {
                    col_first_name = Some(col.clone());
                    matched_any = true;
                } else if h.contains("idhal") || h == "hal" || h.contains("orcid") {
                    col_id_hal = Some(col.clone());
                    matched_any = true;
                } else if h.contains("labo") || h.contains("unite") || h.contains("rnsr") || h.contains("structure") {
                    col_lab = Some(col.clone());
                    matched_any = true;
                } else if h.contains("mail") || h.contains("courriel") {
                    col_email = Some(col.clone());
                    matched_any = true;
                } else if h.contains("tel") || h.contains("phone") || h.contains("mobile") {
                    col_phone = Some(col.clone());
                    matched_any = true;
                } else if h.contains("site") || h.contains("url") || h.contains("web") || h.contains("page") {
                    col_url = Some(col.clone());
                    matched_any = true;
                } else if h.contains("statut") || h.contains("fonction") || h.contains("corps") || h.contains("profil") {
                    col_statut = col.clone();
                    matched_any = true;
                } else if h.contains("theme") || h.contains("expertise") || h.contains("domaine") || h.contains("competence") || h.contains("sujet") {
                    col_themes = col.clone();
                    matched_any = true;
                } else if (h.contains("nom") && !h.contains("anony")) || h.contains("identit") || h.contains("chercheur") || h.contains("personne") || h == "expert" || h == "experts" {
                    col_name = Some(col.clone());
                    matched_any = true;
                } else if h.contains("souhait") || h.contains("consent") || h.contains("accord") || h.contains("dispositif") || h.contains("repond") {
                    col_consent = col.clone();
                    matched_any = true;
                }
            }
            if matched_any || row_num == 1 {
                continue;
            }
        }

        let consent = cols.remove(&col_consent).unwrap_or_default();
        let themes = cols.remove(&col_themes).unwrap_or_default();
        let statut = cols.remove(&col_statut).unwrap_or_default();
        let expert_name = col_name
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let expert_first_name = col_first_name
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let expert_id_hal = col_id_hal
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let expert_lab = col_lab
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let expert_email = col_email
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let expert_phone = col_phone
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let expert_url = col_url
            .as_ref()
            .and_then(|c| cols.remove(c))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if consent.is_empty() && themes.is_empty() && statut.is_empty() && expert_name.is_none() {
            continue;
        }

        let lower_consent = consent.to_lowercase();
        let available_for_expertise = lower_consent.contains("en tant qu") && lower_consent.contains("expert");
        let follow_only = lower_consent.contains("seulement pour suivre");

        rows_out.push(SurveyExpertRow {
            row_number: row_num,
            expert_name,
            expert_first_name,
            expert_id_hal,
            expert_lab,
            expert_email,
            expert_phone,
            expert_url,
            consent,
            available_for_expertise,
            follow_only,
            themes,
            statut,
        });
    }

    Ok(rows_out)
}

fn find_pdftotext_binary() -> Option<&'static str> {
    for bin in [
        "/opt/homebrew/bin/pdftotext",
        "/usr/local/bin/pdftotext",
        "/usr/bin/pdftotext",
        "pdftotext",
    ] {
        if Command::new(bin).arg("-v").output().is_ok() {
            return Some(bin);
        }
    }
    None
}

fn extract_pdf_layout_text(path: &Path, pdftotext_bin: &str) -> Result<String> {
    let out = Command::new(pdftotext_bin)
        .args(["-layout", &path.to_string_lossy(), "-"])
        .output()
        .with_context(|| format!("Échec exécution pdftotext sur {}", path.display()))?;
    if !out.status.success() {
        return Err(anyhow!(
            "pdftotext a échoué sur {} : {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn looks_like_resp_fragment(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    // Accepte les morceaux contenant au moins un nom en MAJUSCULES (>=2 lettres) ou un prénom capitalisé
    t.split(|c: char| c.is_whitespace() || c == ';')
        .filter(|w| !w.is_empty())
        .any(|w| {
            let alpha_upper = w.chars().filter(|c| c.is_uppercase()).count();
            let alpha_total = w.chars().filter(|c| c.is_alphabetic()).count();
            alpha_total >= 2 && (alpha_upper >= 2 || w.chars().next().is_some_and(|c| c.is_uppercase()))
        })
}

fn looks_like_person_name(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 4 {
        return false;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.len() < 2 {
        return false;
    }
    if !t.chars().next().is_some_and(|c| c.is_uppercase()) {
        return false;
    }
    let has_upper_surname = words.iter().any(|w| {
        let letters: Vec<char> = w.chars().filter(|c| c.is_alphabetic()).collect();
        letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase())
    });
    let lower = t.to_ascii_lowercase();
    let bad_english = [" and ", " of ", " for ", " in ", "laboratory", "evolution", "dynamics", "atmosphere", "environments", "climate", "systems", "structure", "oceanography", "research"];
    has_upper_surname && !bad_english.iter().any(|b| lower.contains(b))
}

fn slice_chars(line: &str, start_col: usize, end_col: Option<usize>) -> String {
    let chars: Vec<char> = line.chars().collect();
    if start_col >= chars.len() {
        return String::new();
    }
    let end = end_col.unwrap_or(chars.len()).min(chars.len());
    chars[start_col..end].iter().collect::<String>().trim().to_string()
}

fn parse_drev_pdf(path: &Path, pdftotext_bin: &str) -> Result<DrevUnit> {
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("UNKNOWN.pdf");
    let parts: Vec<&str> = fname.split('_').collect();
    let directoire = parts.first().copied().unwrap_or("").to_string();
    let acronym_from_file = parts.get(1).copied().unwrap_or("").to_string();
    let upper_name = fname.to_ascii_uppercase();
    let validated = upper_name.contains("VALIDEES")
        && !upper_name.contains("NON-VALIDEES")
        && !upper_name.contains("NON-VALIDEE");

    let text = extract_pdf_layout_text(path, pdftotext_bin)?;
    let pages: Vec<&str> = text.split('\x0c').filter(|p| !p.trim().is_empty()).collect();

    let mut rnsr = String::new();
    let mut labellisation = String::new();
    let mut pole_ut = String::new();
    let mut direction = String::new();
    let mut localisation = String::new();
    let mut url = String::new();
    let mut emails: Vec<String> = Vec::new();
    let mut phones: Vec<String> = Vec::new();
    let email_re = Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").ok();
    let phone_re = Regex::new(r"(?:(?:\+33|0)\s*[1-9](?:[\s.-]*\d{2}){4})").ok();
    let mut full_name_lines: Vec<String> = Vec::new();
    let mut presentation_lines: Vec<String> = Vec::new();
    let mut focus_tes_lines: Vec<String> = Vec::new();
    let mut tech_skills: Vec<String> = Vec::new();

    // Sous-structures (tableau Page 1/2) et fiches compétences scientifiques par code
    let mut table_subs: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut comp_map: HashMap<String, DrevSubstructure> = HashMap::new();
    let mut comp_order: Vec<String> = Vec::new();

    for (pg_idx, page) in pages.iter().enumerate() {
        let lines: Vec<&str> = page.lines().collect();
        let trimmed_nonempty: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        let first_line = trimmed_nonempty.first().copied().unwrap_or("");

        // 1. Fiche structure & tableau des sous-structures (pages 1..2)
        if pg_idx == 0 || first_line == "Axes" || first_line == "Equipes" || first_line == "Groupes" || first_line == "Pôles" || first_line == "Départements" || first_line == "Thématiques" {
            let mut in_pres = false;
            let mut in_table = false;
            let mut col_nom_fr = 0usize;
            let mut col_nom_en = 0usize;
            let mut col_resp = 0usize;

            for (li, raw_line) in lines.iter().enumerate() {
                let lt = raw_line.trim();
                if pg_idx == 0 && li >= 1 && li <= 5 {
                    if let Some(pos_lab) = raw_line.find("Labellisation") {
                        let left = raw_line[..pos_lab].trim();
                        if !left.is_empty() && left != acronym_from_file {
                            full_name_lines.push(left.to_string());
                        }
                        let rest = raw_line[pos_lab + "Labellisation".len()..].trim();
                        if let Some(d_pos) = rest.find("Directoire") {
                            labellisation = rest[..d_pos].trim().to_string();
                        }
                    } else if let Some(pos_rnsr) = raw_line.find("Identifiant RNSR") {
                        let left = raw_line[..pos_rnsr].trim();
                        if !left.is_empty() && left != acronym_from_file {
                            full_name_lines.push(left.to_string());
                        }
                        let after = raw_line[pos_rnsr + "Identifiant RNSR".len()..].trim();
                        rnsr = after.split_whitespace().next().unwrap_or("").to_string();
                        if let Some(p_pos) = raw_line.find("Pôle UT") {
                            let raw_pole = raw_line[p_pos + "Pôle UT".len()..].trim();
                            pole_ut = if raw_pole.eq_ignore_ascii_case("MST21") {
                                "MST2I".to_string()
                            } else {
                                raw_pole.to_string()
                            };
                        }
                    } else if let Some(pos_dir) = raw_line.find("Direction") {
                        let left = raw_line[..pos_dir].trim();
                        if !left.is_empty() && !left.starts_with("Research") && left != acronym_from_file {
                            full_name_lines.push(left.to_string());
                        }
                        direction = raw_line[pos_dir + "Direction".len()..].trim().to_string();
                    }
                }
                if localisation.is_empty() {
                    if let Some(pos) = raw_line.find("Localisation") {
                        localisation = raw_line[pos + "Localisation".len()..].trim().to_string();
                    }
                }
                if url.is_empty() {
                    if let Some(pos) = raw_line.find("URL:") {
                        url = raw_line[pos + 4..].trim().trim_matches('#').to_string();
                    }
                }
                if let Some(ref re) = email_re {
                    for m in re.find_iter(raw_line) {
                        let em = m.as_str().trim().to_string();
                        if !em.to_lowercase().contains("drev") && !emails.contains(&em) && emails.len() < 4 {
                            emails.push(em);
                        }
                    }
                }
                if let Some(ref re) = phone_re {
                    for m in re.find_iter(raw_line) {
                        let ph = m.as_str().split_whitespace().collect::<Vec<_>>().join(" ");
                        if !phones.contains(&ph) && phones.len() < 4 {
                            phones.push(ph);
                        }
                    }
                }

                if lt.starts_with("Texte de présentation de la structure (Fr)") {
                    in_pres = true;
                    in_table = false;
                    continue;
                }
                if lt.starts_with("Texte de présentation de la structure (En)") || lt.starts_with("Remarques") {
                    in_pres = false;
                }
                if in_pres && !lt.is_empty() && !lt.starts_with("DReV") {
                    presentation_lines.push(lt.to_string());
                }

                if raw_line.contains("Acronyme") && raw_line.contains("Nom en français") {
                    in_table = true;
                    in_pres = false;
                    col_nom_fr = raw_line.find("Nom en français").map(|b| raw_line[..b].chars().count()).unwrap_or(20);
                    col_nom_en = raw_line.find("Nom en anglais").map(|b| raw_line[..b].chars().count()).unwrap_or(60);
                    col_resp = raw_line.find("Responsable").map(|b| raw_line[..b].chars().count()).unwrap_or(95);
                    continue;
                }
                if in_table {
                    if lt.starts_with("Remarques") || lt.starts_with("DReV") {
                        in_table = false;
                        continue;
                    }
                    if lt.is_empty() {
                        continue;
                    }
                    let c_acr = slice_chars(raw_line, 0, Some(col_nom_fr.saturating_sub(2)));
                    let mut resp_start = col_resp.saturating_sub(2);
                    let chars: Vec<char> = raw_line.chars().collect();
                    if chars.len() > col_nom_en + 8 && col_resp > 4 {
                        // La colonne "Responsable(s)" est parfois centrée: reculer jusqu'à un séparateur d'au moins 3 espaces
                        let search_from = col_resp.saturating_sub(14).max(col_nom_en + 6);
                        let end_probe = chars.len().min(col_resp + 8);
                        if search_from < end_probe {
                            let slice_probe: String = chars[search_from..end_probe].iter().collect();
                            if let Some(gap_pos) = slice_probe.find("   ") {
                                let after_gap = slice_probe[gap_pos..].trim_start_matches(' ');
                                let offset = slice_probe.chars().count() - after_gap.chars().count();
                                resp_start = search_from + offset;
                            }
                        }
                    }
                    let c_nom = slice_chars(raw_line, col_nom_fr.saturating_sub(2), Some(col_nom_en.saturating_sub(2)));
                    let raw_c_resp = slice_chars(raw_line, resp_start, None);
                    let c_resp = if looks_like_resp_fragment(&raw_c_resp) {
                        raw_c_resp
                    } else {
                        String::new()
                    };
                    if !c_acr.is_empty() {
                        let resps = c_resp
                            .split(';')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        table_subs.push((c_acr, c_nom, resps));
                    } else if let Some(last) = table_subs.last_mut() {
                        if !c_nom.is_empty() {
                            if !last.1.is_empty() {
                                last.1.push(' ');
                            }
                            last.1.push_str(&c_nom);
                        }
                        if !c_resp.is_empty() {
                            for part in c_resp.split(';') {
                                let p = part.trim();
                                if p.is_empty() {
                                    continue;
                                }
                                if last.2.last().map_or(false, |prev| !prev.contains(' ') || prev.ends_with('-')) {
                                    if let Some(prev) = last.2.last_mut() {
                                        if !prev.ends_with('-') {
                                            prev.push(' ');
                                        }
                                        prev.push_str(p);
                                    }
                                } else {
                                    last.2.push(p.to_string());
                                }
                            }
                        }
                    }
                }
            }
            continue;
        }

        // 2. Focus Schéma directeur Transition Écologique et Sociétale (TES)
        if page.contains("Focus Schéma directeur de la Transition Ecologique") {
            for lt in &trimmed_nonempty {
                if !lt.starts_with("DReV") && !lt.starts_with("1- Objectif") {
                    focus_tes_lines.push(lt.to_string());
                }
            }
            continue;
        }

        // 3. Fiche compétences techniques
        if page.contains("Fiche compétences techniques") || (!page.contains("Sous-structuration:") && (page.contains("Plateau (le cas échéant)") || page.contains("Intitulé court"))) {
            let mut snippet = Vec::new();
            for lt in &trimmed_nonempty {
                if lt.starts_with("DReV") || lt.starts_with("Remarques") || *lt == acronym_from_file || *lt == "Fiche compétences techniques" {
                    continue;
                }
                snippet.push(lt.to_string());
                if snippet.len() >= 10 {
                    break;
                }
            }
            if !snippet.is_empty() {
                tech_skills.push(snippet.join(" | "));
            }
            continue;
        }

        // 4. Pages Sous-structuration (compétences scientifiques)
        if let Some(sub_line) = trimmed_nonempty.iter().find(|l| l.contains("Sous-structuration:")) {
            let mut sub_kind = String::new();
            let mut sub_code = String::new();
            if let Some(idx) = sub_line.find("Sous-structuration:") {
                let after = sub_line[idx + "Sous-structuration:".len()..].trim();
                let mut chunks: Vec<&str> = after
                    .split("  ")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if chunks.len() >= 2 {
                    sub_code = chunks.pop().unwrap_or("").to_string();
                    sub_kind = chunks.join(" ");
                } else {
                    sub_code = after.to_string();
                }
            }
            if sub_code.is_empty() {
                continue;
            }
            if !comp_map.contains_key(&sub_code) {
                comp_order.push(sub_code.clone());
                comp_map.insert(
                    sub_code.clone(),
                    DrevSubstructure {
                        code: sub_code.clone(),
                        kind: sub_kind,
                        name_fr: sub_code.clone(),
                        url: String::new(),
                        responsables: Vec::new(),
                        text_fr: String::new(),
                        keywords_fr: Vec::new(),
                        keywords_en: Vec::new(),
                        hceres_panels: Vec::new(),
                    },
                );
            }
            let entry = comp_map.get_mut(&sub_code).expect("just inserted");

            let mut in_kw_text = false;
            let mut col_text_en = 78usize;
            let mut in_kw_table = false;
            let mut col_kw_en = 42usize;
            let mut col_panel = 78usize;

            for raw_line in &lines {
                let lt = raw_line.trim();
                if lt.starts_with("Nom de la sous-structure (Fr):") {
                    let val = lt.trim_start_matches("Nom de la sous-structure (Fr):").trim();
                    if !val.is_empty() {
                        entry.name_fr = val.to_string();
                    }
                    continue;
                }
                if lt.starts_with("URL (page de la sous-structure / Fr):") {
                    let val = lt.trim_start_matches("URL (page de la sous-structure / Fr):").trim();
                    if !val.is_empty() {
                        entry.url = val.to_string();
                    }
                    continue;
                }
                if raw_line.contains("Texte à mots-clés (Fr)") {
                    in_kw_text = true;
                    in_kw_table = false;
                    if let Some(pos) = raw_line.find("Texte à mots-clés (En)") {
                        col_text_en = raw_line[..pos].chars().count();
                    }
                    continue;
                }
                if raw_line.contains("Mot-clé (Fr)") && raw_line.contains("Mot-clé (En)") {
                    in_kw_text = false;
                    in_kw_table = true;
                    col_kw_en = raw_line.find("Mot-clé (En)").map(|b| raw_line[..b].chars().count()).unwrap_or(42);
                    col_panel = raw_line.find("Sous-panel HCERES").map(|b| raw_line[..b].chars().count()).unwrap_or(78);
                    continue;
                }
                if lt.starts_with("DReV /") || lt.starts_with("Remarques") {
                    in_kw_text = false;
                    in_kw_table = false;
                    continue;
                }
                if lt.is_empty() {
                    continue;
                }

                if in_kw_text {
                    let left_fr = slice_chars(raw_line, 0, Some(col_text_en.saturating_sub(2)));
                    if !left_fr.is_empty() {
                        if !entry.text_fr.is_empty() {
                            entry.text_fr.push(' ');
                        }
                        entry.text_fr.push_str(&left_fr);
                    }
                } else if in_kw_table {
                    let k_fr = slice_chars(raw_line, 0, Some(col_kw_en.saturating_sub(2)));
                    let k_en = slice_chars(raw_line, col_kw_en.saturating_sub(2), Some(col_panel.saturating_sub(2)));
                    let pan = slice_chars(raw_line, col_panel.saturating_sub(2), None);
                    if !k_fr.is_empty() && !entry.keywords_fr.contains(&k_fr) {
                        entry.keywords_fr.push(k_fr);
                    }
                    if !k_en.is_empty() && !entry.keywords_en.contains(&k_en) {
                        entry.keywords_en.push(k_en);
                    }
                    if !pan.is_empty() && pan.contains('_') && !entry.hceres_panels.contains(&pan) {
                        entry.hceres_panels.push(pan);
                    }
                }
            }
        }
    }

    // Fusionner les Responsable(s) issus du tableau de Page 1/2 dans chaque sous-structure
    for (acr, nom, resps) in &table_subs {
        if let Some(sub) = comp_map.get_mut(acr) {
            if sub.name_fr == sub.code && !nom.is_empty() {
                sub.name_fr = nom.clone();
            }
            sub.responsables = resps.clone();
        } else if !nom.is_empty() || !resps.is_empty() {
            comp_order.push(acr.clone());
            comp_map.insert(
                acr.clone(),
                DrevSubstructure {
                    code: acr.clone(),
                    kind: "Sous-structure".to_string(),
                    name_fr: if nom.is_empty() { acr.clone() } else { nom.clone() },
                    url: String::new(),
                    responsables: resps.clone(),
                    text_fr: String::new(),
                    keywords_fr: Vec::new(),
                    keywords_en: Vec::new(),
                    hceres_panels: Vec::new(),
                },
            );
        }
    }

    let substructures = comp_order
        .into_iter()
        .filter_map(|k| {
            comp_map.remove(&k).map(|mut sub| {
                sub.responsables.retain(|r| looks_like_person_name(r));
                sub
            })
        })
        .collect();

    let full_name = if full_name_lines.is_empty() {
        acronym_from_file.clone()
    } else {
        full_name_lines.join(" ")
    };

    Ok(DrevUnit {
        directoire,
        acronym: acronym_from_file,
        full_name,
        rnsr,
        labellisation,
        pole_ut,
        direction,
        localisation,
        url,
        emails,
        phones,
        validated,
        presentation_fr: presentation_lines.join(" "),
        focus_tes: focus_tes_lines.into_iter().take(12).collect::<Vec<_>>().join(" "),
        tech_skills,
        substructures,
    })
}

const DREV_MAX_CHUNK_CHARS: usize = 1900;

/// Découpe proprement un texte DReV long en plusieurs sous-fiches cohérentes en conservant l'en-tête sur chaque partie.
fn split_drev_document_parts(header: &str, body: &str, max_chars: usize) -> Vec<String> {
    split_header_body_chunks(header, body, max_chars)
}

fn push_split_drev_docs(
    docs: &mut Vec<AlbertDocument>,
    base_id: String,
    header: &str,
    body: &str,
    metadata: Value,
) {
    let parts = split_drev_document_parts(header, body, DREV_MAX_CHUNK_CHARS);
    let total = parts.len();
    for (idx, text) in parts.into_iter().enumerate() {
        let doc_id = if total == 1 {
            base_id.clone()
        } else {
            format!("{}_p{}", base_id, idx + 1)
        };
        docs.push(AlbertDocument {
            id: doc_id,
            text,
            metadata: metadata.clone(),
        });
    }
}

fn build_ut_competence_docs(units: &[DrevUnit]) -> Vec<AlbertDocument> {
    let mut docs = Vec::new();

    for unit in units {
        let val_str = if unit.validated {
            "Validée par l'unité"
        } else {
            "Non validée par l'unité (DReV provisoire)"
        };
        let sub_summary: String = unit
            .substructures
            .iter()
            .map(|s| {
                if s.responsables.is_empty() {
                    format!("{} ({})", s.name_fr, s.code)
                } else {
                    format!("{} ({}) [Resp: {}]", s.name_fr, s.code, s.responsables.join(", "))
                }
            })
            .collect::<Vec<_>>()
            .join(" ; ");

        let unit_email = unit.emails.join(", ");
        let unit_phone = unit.phones.join(", ");
        let overview_header = format!(
            "Fiche de compétences scientifiques UT (DReV) — Unité : {} ({}, RNSR : {}, {}). Directoire : {}, Pôle UT : {}. Direction : {}. Localisation : {}. Statut validation : {}.{}{}{}",
            unit.acronym,
            unit.full_name,
            unit.rnsr,
            unit.labellisation,
            unit.directoire,
            unit.pole_ut,
            unit.direction,
            unit.localisation,
            val_str,
            if unit.url.is_empty() { String::new() } else { format!(" Site web : {}.", unit.url) },
            if unit_email.is_empty() { String::new() } else { format!(" E-mail : {}.", unit_email) },
            if unit_phone.is_empty() { String::new() } else { format!(" Téléphone : {}.", unit_phone) },
        );
        let overview_body = format!(
            "Présentation : {}. Équipes / Axes et responsables : {}.{}",
            unit.presentation_fr,
            sub_summary,
            if unit.focus_tes.is_empty() {
                String::new()
            } else {
                format!(" Focus Transition Écologique et Sociétale (TES) : {}.", unit.focus_tes)
            }
        );

        push_split_drev_docs(
            &mut docs,
            format!("ut_unit_{}_{}", unit.acronym, unit.rnsr),
            &overview_header,
            &overview_body,
            json!({
                "entity_type": "ut_fiche_competence",
                "lab_acronym": unit.acronym,
                "rnsr": unit.rnsr,
                "pole_ut": unit.pole_ut,
                "direction": unit.direction,
                "site_web": unit.url,
                "email": unit_email,
                "telephone": unit_phone,
                "validation_statut": val_str,
                "source_ut": "DReV ProjetCarto UT"
            }),
        );

        for sub in &unit.substructures {
            if sub.text_fr.is_empty() && sub.keywords_fr.is_empty() && sub.responsables.is_empty() {
                continue;
            }
            let kw_fr_str = sub.keywords_fr.iter().take(25).cloned().collect::<Vec<_>>().join(", ");
            let kw_en_str = sub.keywords_en.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
            let panels_str = sub.hceres_panels.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
            let resp_str = if sub.responsables.is_empty() {
                "Non précisé".to_string()
            } else {
                sub.responsables.join(", ")
            };
            let sub_site = if !sub.url.is_empty() { &sub.url } else { &unit.url };

            let sub_header = format!(
                "Fiche compétences scientifiques UT (DReV) — Laboratoire {} (RNSR : {}, {}, Pôle UT : {}). Sous-structure ({}) : {} ({}). Responsable(s) : {}. Direction unité : {}. Statut fiche : {}.{}",
                unit.acronym,
                unit.rnsr,
                unit.labellisation,
                unit.pole_ut,
                sub.kind,
                sub.name_fr,
                sub.code,
                resp_str,
                unit.direction,
                val_str,
                if sub_site.is_empty() { String::new() } else { format!(" Site web : {}.", sub_site) },
            );
            let sub_body = format!(
                "Compétences scientifiques : {}. Mots-clés FR : {}. Mots-clés EN : {}. Sous-panels HCERES : {}.",
                sub.text_fr,
                kw_fr_str,
                kw_en_str,
                panels_str
            );

            push_split_drev_docs(
                &mut docs,
                format!("ut_sub_{}_{}", unit.acronym, sub.code),
                &sub_header,
                &sub_body,
                json!({
                    "entity_type": "ut_fiche_competence",
                    "lab_acronym": unit.acronym,
                    "rnsr": unit.rnsr,
                    "pole_ut": unit.pole_ut,
                    "sub_structure": sub.name_fr,
                    "responsables": resp_str,
                    "site_web": sub_site,
                    "email": unit_email,
                    "validation_statut": val_str,
                    "source_ut": "DReV ProjetCarto UT"
                }),
            );
        }

        if !unit.tech_skills.is_empty() {
            let tech_header = format!(
                "Plateformes et compétences techniques UT (DReV) — Laboratoire {} (RNSR : {}, Direction : {}, Statut validation : {}).",
                unit.acronym,
                unit.rnsr,
                unit.direction,
                val_str,
            );
            let tech_body = format!(
                "Équipements / plateaux techniques : {}",
                unit.tech_skills.join(" || ")
            );
            push_split_drev_docs(
                &mut docs,
                format!("ut_tech_{}_{}", unit.acronym, unit.rnsr),
                &tech_header,
                &tech_body,
                json!({
                    "entity_type": "ut_fiche_competence",
                    "lab_acronym": unit.acronym,
                    "rnsr": unit.rnsr,
                    "pole_ut": unit.pole_ut,
                    "validation_statut": val_str,
                    "source_ut": "DReV Compétences techniques UT"
                }),
            );
        }
    }

    docs
}

struct HarvestedResearcher {
    name: String,
    id_hal: String,
    rnsr: String,
    labs: String,
    tokens: HashSet<String>,
}

fn load_harvested_researchers(output_dir: &Path) -> Vec<HarvestedResearcher> {
    let path = output_dir.join("albert_chercheurs.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(docs) = serde_json::from_str::<Vec<AlbertDocument>>(&raw) else {
        return Vec::new();
    };
    docs.into_iter()
        .map(|d| {
            let name = d.metadata["name"]
                .as_str()
                .or_else(|| d.metadata["researcher_name"].as_str())
                .unwrap_or("")
                .to_string();
            let id_hal = d.metadata["id_hal"].as_str().unwrap_or("").to_string();
            let mut rnsr = d.metadata["rnsr"].as_str().unwrap_or("").to_string();
            if let Some(arr) = d.metadata["lab_codes"].as_array() {
                for item in arr {
                    if let Some(code) = item.as_str() {
                        if !rnsr.contains(code) {
                            if !rnsr.is_empty() {
                                rnsr.push(',');
                            }
                            rnsr.push_str(code);
                        }
                    }
                }
            }
            let labs = d
                .text
                .split("Laboratoire(s) d'affiliation :")
                .nth(1)
                .and_then(|s| s.split(". Établissements :").next())
                .unwrap_or("")
                .trim()
                .to_string();
            let tokens: HashSet<String> = extract_keywords(&d.text).into_iter().collect();
            HarvestedResearcher {
                name,
                id_hal,
                rnsr,
                labs,
                tokens,
            }
        })
        .filter(|r| !r.name.is_empty())
        .collect()
}

fn load_all_ut_rnsrs(output_dir: &Path, units: &[DrevUnit]) -> Vec<String> {
    let mut rnsrs = BTreeSet::new();
    for u in units {
        if !u.rnsr.is_empty() {
            rnsrs.insert(u.rnsr.clone());
        }
    }
    if let Ok(raw) = fs::read_to_string(output_dir.join("albert_laboratoires.json")) {
        if let Ok(docs) = serde_json::from_str::<Vec<AlbertDocument>>(&raw) {
            for d in docs {
                if let Some(r) = d.metadata["rnsr"].as_str() {
                    if !r.is_empty() {
                        rnsrs.insert(r.to_string());
                    }
                }
            }
        }
    }
    rnsrs.into_iter().collect()
}

async fn query_hal_candidates(
    client: &Client,
    keywords: &[String],
    rnsr_scope: &[String],
) -> Vec<(String, String, String, usize)> {
    if keywords.is_empty() || rnsr_scope.is_empty() {
        return Vec::new();
    }
    let query_terms: Vec<String> = keywords.iter().take(6).cloned().collect();
    let q_str = format!("({})", query_terms.join(" OR "));
    let fq_rnsr = format!("labStructRnsrIdExt_s:({})", rnsr_scope.join(" OR "));

    let resp = client
        .get(HAL_API_URL)
        .query(&[
            ("q", q_str.as_str()),
            ("fq", fq_rnsr.as_str()),
            ("fq", "producedDateY_i:[2022 TO 2026]"),
            ("rows", "10"),
            ("fl", "authFullNameIdHal_fs,labStructAcronym_s,labStructRnsrIdExt_s"),
            ("wt", "json"),
        ])
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await;

    let Ok(r) = resp else {
        return Vec::new();
    };
    let Ok(val) = r.json::<Value>().await else {
        return Vec::new();
    };
    let Some(docs) = val["response"]["docs"].as_array() else {
        return Vec::new();
    };

    let mut counts: HashMap<String, (String, String, String, usize)> = HashMap::new();
    for doc in docs {
        let lab_acro = doc["labStructAcronym_s"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let lab_rnsr = doc["labStructRnsrIdExt_s"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if let Some(authors) = doc["authFullNameIdHal_fs"].as_array() {
            for a in authors {
                let Some(raw_a) = a.as_str() else {
                    continue;
                };
                let (name, id_hal) = match raw_a.split_once("_FacetSep_") {
                    Some((n, id)) => (n.trim().to_string(), id.trim().to_string()),
                    None => (raw_a.trim().to_string(), String::new()),
                };
                if name.is_empty() {
                    continue;
                }
                let key = name.to_lowercase();
                let entry = counts
                    .entry(key)
                    .or_insert_with(|| (name, id_hal.clone(), format!("{} ({})", lab_acro, lab_rnsr), 0));
                if entry.1.is_empty() && !id_hal.is_empty() {
                    entry.1 = id_hal;
                }
                entry.3 += 1;
            }
        }
    }

    let mut ranked: Vec<(String, String, String, usize)> = counts.into_values().collect();
    ranked.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| b.1.is_empty().cmp(&a.1.is_empty()).reverse()));
    ranked.truncate(5);
    ranked
}

/// Rapproche les thématiques des répondants anonymes Excel avec les fiches DReV et les chercheurs HAL.
async fn match_respondents_to_experts(
    client: &Client,
    units: &[DrevUnit],
    survey_rows: &[SurveyExpertRow],
    researchers: &[HarvestedResearcher],
    all_rnsrs: &[String],
    verify_with_hal: bool,
) -> Vec<ExpertIdentificationProposal> {
    // IDF sur le corpus des chercheurs récoltés
    let mut df: HashMap<String, usize> = HashMap::new();
    for r in researchers {
        for t in &r.tokens {
            *df.entry(t.clone()).or_insert(0) += 1;
        }
    }
    let n_res = researchers.len().max(1) as f64;

    // Préparer les index textuels des sous-structures DReV
    struct DrevIndexItem<'a> {
        unit: &'a DrevUnit,
        sub: Option<&'a DrevSubstructure>,
        tokens: HashSet<String>,
        en_keywords: Vec<String>,
    }

    let mut drev_index: Vec<DrevIndexItem<'_>> = Vec::new();
    let mut df_drev: HashMap<String, usize> = HashMap::new();
    for u in units {
        let base_str = format!("{} {} {} {}", u.acronym, u.full_name, u.presentation_fr, u.focus_tes);
        let base_toks: HashSet<String> = extract_keywords(&base_str).into_iter().collect();
        for t in &base_toks {
            *df_drev.entry(t.clone()).or_insert(0) += 1;
        }
        drev_index.push(DrevIndexItem {
            unit: u,
            sub: None,
            tokens: base_toks,
            en_keywords: Vec::new(),
        });
        for s in &u.substructures {
            let sub_str = format!(
                "{} {} {} {} {}",
                u.acronym,
                s.name_fr,
                s.text_fr,
                s.keywords_fr.join(" "),
                s.keywords_en.join(" ")
            );
            let sub_toks: HashSet<String> = extract_keywords(&sub_str).into_iter().collect();
            for t in &sub_toks {
                *df_drev.entry(t.clone()).or_insert(0) += 1;
            }
            let en_kw: Vec<String> = s
                .keywords_en
                .iter()
                .flat_map(|k| extract_keywords(k))
                .take(8)
                .collect();
            drev_index.push(DrevIndexItem {
                unit: u,
                sub: Some(s),
                tokens: sub_toks,
                en_keywords: en_kw,
            });
        }
    }
    let n_drev = drev_index.len().max(1) as f64;

    // 1er passage : matching DReV + chercheurs HAL locaux pour chaque répondant
    struct PendingHal {
        idx: usize,
        hal_keywords: Vec<String>,
        scoped_rnsrs: Vec<String>,
    }
    let mut proposals: Vec<ExpertIdentificationProposal> = Vec::with_capacity(survey_rows.len());
    let mut pending_hal: Vec<PendingHal> = Vec::new();

    for (p_idx, row) in survey_rows.iter().enumerate() {
        let resp_id = format!("UT-EXP-{:03}", row.row_number);
        let declared_name = row.full_name();
        let q_tokens = extract_keywords(&row.themes);
        let q_raw_lower = row.themes.to_lowercase();

        if q_tokens.is_empty() && declared_name.is_none() {
            proposals.push(ExpertIdentificationProposal {
                row_number: row.row_number,
                respondent_id: resp_id,
                declared_expert_name: None,
                expert_email: row.expert_email.clone(),
                expert_phone: row.expert_phone.clone(),
                expert_url: row.expert_url.clone(),
                consent: row.consent.clone(),
                statut: row.statut.clone(),
                themes: row.themes.clone(),
                matched_ut_labs: Vec::new(),
                matched_ut_teams: Vec::new(),
                candidate_researchers: Vec::new(),
            });
            continue;
        }

        // Scoring DReV
        let mut drev_scores: Vec<(f64, Vec<String>, &DrevIndexItem<'_>)> = Vec::new();
        for item in &drev_index {
            let mut sc = 0.0f64;
            let mut ov = Vec::new();
            let acro_lower = item.unit.acronym.to_lowercase();
            if q_raw_lower.contains(&acro_lower) && acro_lower.len() >= 3 {
                sc += 12.0;
                ov.push(format!("mention:{}", item.unit.acronym));
            }
            for t in &q_tokens {
                if item.tokens.contains(t) {
                    let df_v = *df_drev.get(t).unwrap_or(&1) as f64;
                    sc += ((n_drev + 1.0) / (df_v + 1.0)).ln().max(0.5);
                    if !ov.contains(t) {
                        ov.push(t.clone());
                    }
                }
            }
            if sc > 0.0 {
                drev_scores.push((sc, ov, item));
            }
        }
        drev_scores.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

        let mut matched_labs = Vec::new();
        let mut matched_lab_rnsrs = Vec::new();
        let mut matched_teams = Vec::new();
        let mut drev_en_boost: Vec<String> = Vec::new();
        let mut drev_candidates: Vec<CandidateResearcher> = Vec::new();

        for (sc, ov, item) in drev_scores.iter().take(4) {
            let lab_tag = format!("{} ({})", item.unit.acronym, item.unit.rnsr);
            if !matched_labs.contains(&lab_tag) {
                matched_labs.push(lab_tag);
                if !item.unit.rnsr.is_empty() {
                    matched_lab_rnsrs.push(item.unit.rnsr.clone());
                }
            }
            if let Some(sub) = item.sub {
                let team_tag = if sub.responsables.is_empty() {
                    format!("{} · {}", item.unit.acronym, sub.name_fr)
                } else {
                    format!(
                        "{} · {} (Resp: {})",
                        item.unit.acronym,
                        sub.name_fr,
                        sub.responsables.join(", ")
                    )
                };
                if !matched_teams.contains(&team_tag) && matched_teams.len() < 3 {
                    matched_teams.push(team_tag);
                }
                for ek in &item.en_keywords {
                    if !drev_en_boost.contains(ek) && drev_en_boost.len() < 4 {
                        drev_en_boost.push(ek.clone());
                    }
                }
                for resp_name in sub.responsables.iter().take(2) {
                    if *sc >= 5.0 {
                        drev_candidates.push(CandidateResearcher {
                            name: resp_name.clone(),
                            id_hal: String::new(),
                            lab: format!("{} · {}", item.unit.acronym, sub.name_fr),
                            rnsr: item.unit.rnsr.clone(),
                            confidence: if *sc >= 10.0 { "Élevée (DReV)".to_string() } else { "Moyenne (DReV)".to_string() },
                            score: *sc,
                            evidence: format!("Responsable d'équipe DReV ({})", ov.iter().take(4).cloned().collect::<Vec<_>>().join(", ")),
                        });
                    }
                }
            }
        }

        // Scoring chercheurs HAL locaux
        let mut expanded_q = q_tokens.clone();
        for ek in &drev_en_boost {
            if !expanded_q.contains(ek) {
                expanded_q.push(ek.clone());
            }
        }
        let mut res_scores: Vec<(f64, Vec<String>, &HarvestedResearcher)> = Vec::new();
        for r in researchers {
            let mut sc = 0.0f64;
            let mut ov = Vec::new();
            for t in &expanded_q {
                if r.tokens.contains(t) {
                    let df_v = *df.get(t).unwrap_or(&1) as f64;
                    sc += ((n_res + 1.0) / (df_v + 1.0)).ln().max(0.5);
                    ov.push(t.clone());
                }
            }
            if sc > 0.0 {
                if matched_lab_rnsrs
                    .iter()
                    .any(|rnsr| r.rnsr.contains(rnsr) || r.labs.contains(rnsr))
                {
                    sc *= 1.35;
                }
                res_scores.push((sc, ov, r));
            }
        }
        res_scores.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

        let mut candidates: Vec<CandidateResearcher> = Vec::new();
        if let Some(ref decl_name) = declared_name {
            let norm_decl = normalize_header_label(decl_name);
            let hal_match = researchers
                .iter()
                .find(|r| normalize_header_label(&r.name) == norm_decl);
            let id_hal = row
                .expert_id_hal
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| hal_match.map(|r| r.id_hal.clone()))
                .unwrap_or_default();
            let lab = row
                .expert_lab
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| hal_match.map(|r| r.labs.clone()))
                .unwrap_or_else(|| matched_labs.join(", "));
            let rnsr = hal_match.map(|r| r.rnsr.clone()).unwrap_or_default();
            candidates.push(CandidateResearcher {
                name: decl_name.clone(),
                id_hal,
                lab,
                rnsr,
                confidence: "Confirmé (Enquête UT)".to_string(),
                score: 100.0,
                evidence: "Identité renseignée directement dans le classeur Excel UT".to_string(),
            });
        }
        for c in drev_candidates {
            if !candidates.iter().any(|x| x.name.eq_ignore_ascii_case(&c.name)) {
                candidates.push(c);
            }
        }
        for (sc, ov, r) in res_scores.into_iter().take(3) {
            if candidates.iter().any(|c| c.name.eq_ignore_ascii_case(&r.name)) {
                continue;
            }
            let conf = if sc >= 14.0 && ov.len() >= 3 {
                "Élevée (HAL)"
            } else if sc >= 8.0 && ov.len() >= 2 {
                "Moyenne (HAL)"
            } else {
                "Piste à confirmer"
            };
            candidates.push(CandidateResearcher {
                name: r.name.clone(),
                id_hal: r.id_hal.clone(),
                lab: r.labs.clone(),
                rnsr: r.rnsr.clone(),
                confidence: conf.to_string(),
                score: (sc * 10.0).round() / 10.0,
                evidence: format!("Mots-clés HAL : {}", ov.iter().take(5).cloned().collect::<Vec<_>>().join(", ")),
            });
        }

        if declared_name.is_none() && verify_with_hal && (row.available_for_expertise || row.follow_only) {
            let mut hal_kw: Vec<String> = q_tokens.iter().take(4).cloned().collect();
            for ek in drev_en_boost.iter().take(2) {
                if !hal_kw.contains(ek) {
                    hal_kw.push(ek.clone());
                }
            }
            let scope = if matched_lab_rnsrs.is_empty() {
                all_rnsrs.iter().take(30).cloned().collect()
            } else {
                matched_lab_rnsrs
            };
            pending_hal.push(PendingHal {
                idx: p_idx,
                hal_keywords: hal_kw,
                scoped_rnsrs: scope,
            });
        }

        proposals.push(ExpertIdentificationProposal {
            row_number: row.row_number,
            respondent_id: resp_id,
            declared_expert_name: declared_name,
            expert_email: row.expert_email.clone(),
            expert_phone: row.expert_phone.clone(),
            expert_url: row.expert_url.clone(),
            consent: row.consent.clone(),
            statut: row.statut.clone(),
            themes: row.themes.clone(),
            matched_ut_labs: matched_labs,
            matched_ut_teams: matched_teams,
            candidate_researchers: candidates,
        });
    }

    // 2e passage (optionnel, réseau) : vérification ciblée sur HAL Search API 2022–2026
    if verify_with_hal && !pending_hal.is_empty() {
        let sem = Arc::new(Semaphore::new(4));
        let hal_results = stream::iter(pending_hal)
            .map(|task| {
                let client = client.clone();
                let sem = sem.clone();
                async move {
                    let _permit = sem.acquire().await.expect("Semaphore fermé");
                    let hits = query_hal_candidates(&client, &task.hal_keywords, &task.scoped_rnsrs).await;
                    (task.idx, hits)
                }
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;

        for (idx, hits) in hal_results {
            if let Some(prop) = proposals.get_mut(idx) {
                for (name, id_hal, lab, count) in hits.into_iter().take(3) {
                    if let Some(existing) = prop
                        .candidate_researchers
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&name))
                    {
                        if existing.id_hal.is_empty() && !id_hal.is_empty() {
                            existing.id_hal = id_hal;
                        }
                        existing.confidence = "Élevée (HAL direct + croisé)".to_string();
                        existing.evidence = format!("{} | {} pub. HAL 2022-2026", existing.evidence, count);
                    } else {
                        prop.candidate_researchers.push(CandidateResearcher {
                            name,
                            id_hal,
                            lab,
                            rnsr: String::new(),
                            confidence: if count >= 2 { "Moyenne (HAL 2022-2026)".to_string() } else { "Piste HAL 2022-2026".to_string() },
                            score: count as f64 * 4.0,
                            evidence: format!("{} publication(s) HAL UT 2022-2026 sur ces mots-clés", count),
                        });
                    }
                }
                prop.candidate_researchers.truncate(5);
            }
        }
    }

    proposals
}

fn build_ut_experts_docs(proposals: &[ExpertIdentificationProposal]) -> Vec<AlbertDocument> {
    let mut docs = Vec::new();
    for p in proposals {
        // Ne pas recommander dans Albert les répondants ayant explicitement refusé ("Non")
        if p.consent.trim().eq_ignore_ascii_case("Non") || p.themes.trim().len() < 3 {
            continue;
        }
        let labs_str = if p.matched_ut_labs.is_empty() {
            "À préciser".to_string()
        } else {
            p.matched_ut_labs.join(", ")
        };
        let teams_str = if p.matched_ut_teams.is_empty() {
            "Aucune équipe DReV directement rattachée".to_string()
        } else {
            p.matched_ut_teams.join(" ; ")
        };
        let cands_str = if p.candidate_researchers.is_empty() {
            "Aucune identité candidate trouvée automatiquement".to_string()
        } else {
            p.candidate_researchers
                .iter()
                .map(|c| {
                    let idh = if c.id_hal.is_empty() {
                        "IdHAL non renseigné".to_string()
                    } else {
                        format!("IdHAL: {}", c.id_hal)
                    };
                    format!("{} ({}, {} — {})", c.name, idh, c.lab, c.confidence)
                })
                .collect::<Vec<_>>()
                .join(" ; ")
        };

        let contact_suffix = {
            let mut cparts = Vec::new();
            if let Some(ref em) = p.expert_email { cparts.push(format!("E-mail : {}", em)); }
            if let Some(ref ph) = p.expert_phone { cparts.push(format!("Tél : {}", ph)); }
            if let Some(ref wu) = p.expert_url { cparts.push(format!("Site web : {}", wu)); }
            if cparts.is_empty() { String::new() } else { format!(" Coordonnées : {}.", cparts.join(" · ")) }
        };
        let text = if let Some(ref decl_name) = p.declared_expert_name {
            format!(
                "Expert volontaire UT identifié (Enquête interne — {}, nom confirmé : {}, ligne Excel {}, statut : {}, consentement : {}).{} Thématiques d'expertise déclarées : {}. Laboratoires UT rattachés/probables : {}. Équipes DReV rapprochées : {}. Fiche chercheur / pistes complémentaires : {}.",
                p.respondent_id,
                decl_name,
                p.row_number,
                p.statut,
                p.consent,
                contact_suffix,
                p.themes,
                labs_str,
                teams_str,
                cands_str
            )
        } else {
            format!(
                "Expert volontaire UT anonymisé (Enquête interne — {}, identité nominative non fournie dans le classeur source, ligne Excel {}, statut : {}, consentement : {}). Thématiques d'expertise déclarées : {}. Laboratoires UT probables : {}. Équipes DReV rapprochées : {}. Pistes d'identification chercheurs HAL/DReV (à confirmer ultérieurement) : {}.",
                p.respondent_id,
                p.row_number,
                p.statut,
                p.consent,
                p.themes,
                labs_str,
                teams_str,
                cands_str
            )
        };

        docs.push(AlbertDocument {
            id: format!("ut_expert_row_{}", p.row_number),
            text,
            metadata: json!({
                "entity_type": "ut_expert_enquete",
                "respondent_id": p.respondent_id,
                "expert_name": p.declared_expert_name.clone().unwrap_or_default(),
                "identification_statut": if p.declared_expert_name.is_some() { "Confirmée (Enquête UT)" } else { "Anonymisée (pistes à confirmer)" },
                "email": p.expert_email.clone().unwrap_or_default(),
                "telephone": p.expert_phone.clone().unwrap_or_default(),
                "site_web": p.expert_url.clone().unwrap_or_default(),
                "statut": p.statut,
                "labos_probables": labs_str,
                "source_ut": "Enquête Experts UT"
            }),
        });
    }
    docs
}

fn write_identification_reports(
    output_dir: &Path,
    proposals: &[ExpertIdentificationProposal],
) -> Result<(PathBuf, PathBuf)> {
    let md_path = output_dir.join("ut_experts_identifications.md");
    let csv_path = output_dir.join("ut_experts_identifications.csv");
    let json_path = output_dir.join("ut_experts_identifications.json");

    fs::write(&json_path, serde_json::to_string_pretty(proposals)?)?;

    let declared_count = proposals.iter().filter(|p| p.declared_expert_name.is_some()).count();
    let mut md = String::new();
    md.push_str("# Répertoire & pré-identification des experts UT (Enquête UT × Fiches DReV × HAL)\n\n");
    if declared_count == proposals.len() && declared_count > 0 {
        md.push_str("> **Note méthodologique :** Toutes les lignes du classeur Excel comportent l'identité de l'expert renseignée.\n\n");
    } else if declared_count > 0 {
        md.push_str(&format!(
            "> **Note méthodologique :** {} ligne(s) comportent l'identité directe de l'expert ; les autres profils sont anonymisés avec des pistes HAL/DReV à confirmer.\n\n",
            declared_count
        ));
    } else {
        md.push_str("> **Note méthodologique :** Le fichier Excel source actuel est anonymisé (sans colonne nom d'expert). Les noms ci-dessous sont des **pistes de rapprochement** générées automatiquement à partir des compétences DReV, des responsables d'équipes et des publications HAL UT (2022–2026). Dès l'ajout d'une colonne `Nom` / `Identité` dans le classeur source (quel que soit son nom de fichier), les experts seront référencés directement.\n\n");
    }
    md.push_str("| ID | Ligne | Nom déclaré | Consentement | Statut | Thématiques (extrait) | Labo(s) UT probable(s) | Chercheurs candidats / Confirmés |\n");
    md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");

    let mut csv = String::from("\u{FEFF}ID;Ligne;Nom_Declare;Consentement;Statut;Thematiques;Labos_UT_Probables;Equipes_DReV;Candidats_Chercheurs\n");
    let csv_esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\"").replace(['\r', '\n'], " "));

    for p in proposals {
        let decl = p.declared_expert_name.as_deref().unwrap_or("(anonymisé)");
        let excerpt: String = p.themes.replace(['\r', '\n'], " ").chars().take(90).collect();
        let labs = p.matched_ut_labs.join(", ");
        let teams = p.matched_ut_teams.join(" ; ");
        let cands = p
            .candidate_researchers
            .iter()
            .map(|c| {
                if c.id_hal.is_empty() {
                    format!("{} [{}]", c.name, c.confidence)
                } else {
                    format!("{} ({}) [{}]", c.name, c.id_hal, c.confidence)
                }
            })
            .collect::<Vec<_>>()
            .join(" ; ");

        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
            p.respondent_id,
            p.row_number,
            decl.replace('|', "/"),
            p.consent.replace('|', "/"),
            p.statut.replace('|', "/"),
            excerpt.replace('|', "/"),
            labs.replace('|', "/"),
            cands.replace('|', "/")
        ));

        csv.push_str(&format!(
            "{};{};{};{};{};{};{};{};{}\n",
            csv_esc(&p.respondent_id),
            p.row_number,
            csv_esc(p.declared_expert_name.as_deref().unwrap_or("")),
            csv_esc(&p.consent),
            csv_esc(&p.statut),
            csv_esc(&p.themes),
            csv_esc(&labs),
            csv_esc(&teams),
            csv_esc(&cands)
        ));
    }

    fs::write(&md_path, md)?;
    fs::write(&csv_path, csv)?;

    Ok((md_path, csv_path))
}

/// Télécharge temporairement les fiches DReV (PDF) et le tableau Excel depuis un dépôt LaSuite Fichiers,
/// génère les corpus et identifications dans `output_dir`, puis supprime automatiquement les fichiers bruts téléchargés.
pub async fn run_ut_drive_import(
    client: &Client,
    drive_url: &str,
    output_dir: &Path,
    verify_with_hal: bool,
) -> Result<UtImportSummary> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let temp_dir = std::env::temp_dir().join(format!(
        "saps_ut_drive_{}_{}",
        std::process::id(),
        stamp
    ));
    let _guard = TempDirGuard(temp_dir.clone());

    println!("1. Lecture du dépôt distant UT ({})...", drive_url);
    let (pdf_dl, xlsx_dl) = download_drive_tree_to_temp(client, drive_url, &temp_dir).await?;
    println!(
        "   -> {} PDF(s) et {} classeur(s) Excel récupérés en mémoire temporaire.",
        pdf_dl, xlsx_dl
    );

    let mut summary = run_ut_import(client, &temp_dir, output_dir, verify_with_hal).await?;
    summary.data_dir = drive_url.to_string();
    Ok(summary)
}

/// Importe les fiches DReV (PDF) + Excel experts UT depuis un dossier local vers `output_dir`.
pub async fn run_ut_import(
    client: &Client,
    data_dir: &Path,
    output_dir: &Path,
    verify_with_hal: bool,
) -> Result<UtImportSummary> {
    if !data_dir.exists() {
        return Err(anyhow!(
            "Répertoire de données UT introuvable : {}",
            data_dir.display()
        ));
    }
    fs::create_dir_all(output_dir)?;

    let mut pdf_paths: Vec<PathBuf> = Vec::new();
    collect_files_by_ext(data_dir, "pdf", &mut pdf_paths)?;
    pdf_paths.sort();

    let mut units = Vec::new();
    if !pdf_paths.is_empty() {
        let pdftotext_bin = find_pdftotext_binary().ok_or_else(|| {
            anyhow!("Outil `pdftotext` (Poppler) requis pour extraire les fiches PDF CartographieUT.")
        })?;
        println!(
            "   -> Extraction des {} fiches de compétences scientifiques UT (DReV)...",
            pdf_paths.len()
        );
        for p in &pdf_paths {
            match parse_drev_pdf(p, pdftotext_bin) {
                Ok(u) => units.push(u),
                Err(e) => eprintln!("   [avertissement] {} ignoré : {}", p.display(), e),
            }
        }
    }

    let comp_docs = build_ut_competence_docs(&units);
    fs::write(
        output_dir.join("albert_ut_competences.json"),
        serde_json::to_string_pretty(&comp_docs)?,
    )?;
    println!(
        "   -> {} fiches compétences UT générées ({} unités DReV).",
        comp_docs.len(),
        units.len()
    );

    // Trouver le fichier Excel des experts UT quel que soit son nom (en ignorant les fichiers temporaires ~$)
    let mut xlsx_paths: Vec<PathBuf> = Vec::new();
    collect_files_by_ext(data_dir, "xlsx", &mut xlsx_paths)?;
    xlsx_paths.retain(|p| {
        !p.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .starts_with("~$")
    });
    xlsx_paths.sort_by_key(|p| {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let priority = if name.contains("expert") || name.contains("repond") || name.contains("theme") {
            0
        } else {
            1
        };
        (priority, name)
    });
    let xlsx_path = xlsx_paths.into_iter().next();

    let mut survey_rows = Vec::new();
    let mut active_experts = 0usize;
    let mut report_md_path = output_dir.join("ut_experts_identifications.md");
    let mut report_csv_path = output_dir.join("ut_experts_identifications.csv");

    if let Some(xp) = xlsx_path {
        let fname = xp.file_name().and_then(|s| s.to_str()).unwrap_or("experts.xlsx");
        println!("   -> Lecture du fichier Excel des experts UT ({})...", fname);
        survey_rows = parse_xlsx_survey(&xp)?;
        let researchers = load_harvested_researchers(output_dir);
        let all_rnsrs = load_all_ut_rnsrs(output_dir, &units);

        println!(
            "   -> Rapprochement des {} répondants UT avec {} chercheurs HAL et {} unités DReV{}...",
            survey_rows.len(),
            researchers.len(),
            units.len(),
            if verify_with_hal { " (+ interrogation HAL API)" } else { "" }
        );
        let proposals = match_respondents_to_experts(
            client,
            &units,
            &survey_rows,
            &researchers,
            &all_rnsrs,
            verify_with_hal,
        )
        .await;

        let expert_docs = build_ut_experts_docs(&proposals);
        active_experts = expert_docs.len();
        fs::write(
            output_dir.join("albert_ut_experts_themes.json"),
            serde_json::to_string_pretty(&expert_docs)?,
        )?;

        let (md_p, csv_p) = write_identification_reports(output_dir, &proposals)?;
        report_md_path = md_p;
        report_csv_path = csv_p;
        println!(
            "   -> {} profils experts UT générés + rapport écrit dans {}.",
            active_experts,
            report_md_path.display()
        );
    }

    Ok(UtImportSummary {
        data_dir: data_dir.display().to_string(),
        output_dir: output_dir.display().to_string(),
        pdf_units: units.len(),
        competence_docs: comp_docs.len(),
        survey_rows: survey_rows.len(),
        active_experts,
        hal_verified: verify_with_hal,
        report_md_path: report_md_path.display().to_string(),
        report_csv_path: report_csv_path.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_xml_entities_and_keywords() {
        assert_eq!(decode_xml_entities("A &amp; B &#233; &#xE9;"), "A & B é é");
        let kws = extract_keywords("Pollution atmosphérique et modélisation physico-chimique");
        assert!(kws.contains(&"pollution".to_string()));
        assert!(kws.contains(&"atmospherique".to_string()));
        assert!(kws.contains(&"modelisation".to_string()));
    }

    #[test]
    fn test_parse_lasuite_drive_url() {
        let (o1, id1) = parse_lasuite_drive_url(DEFAULT_UT_DRIVE_URL).expect("URL valide");
        assert_eq!(o1, "https://fichiers.numerique.gouv.fr");
        assert_eq!(id1, "365b6a6c-fa9d-4448-9be4-4b6f2ccb870a");

        let (o2, id2) = parse_lasuite_drive_url(
            "https://fichiers.numerique.gouv.fr/api/v1.0/items/365b6a6c-fa9d-4448-9be4-4b6f2ccb870a/?foo=1",
        )
        .expect("API URL valide");
        assert_eq!(o2, "https://fichiers.numerique.gouv.fr");
        assert_eq!(id2, "365b6a6c-fa9d-4448-9be4-4b6f2ccb870a");

        let (o3, id3) = parse_lasuite_drive_url("365b6a6c-fa9d-4448-9be4-4b6f2ccb870a").expect("UUID");
        assert_eq!(o3, "https://fichiers.numerique.gouv.fr");
        assert_eq!(id3, "365b6a6c-fa9d-4448-9be4-4b6f2ccb870a");

        assert!(parse_lasuite_drive_url("").is_err());
        assert!(parse_lasuite_drive_url("https://fichiers.numerique.gouv.fr/explorer/").is_err());
    }

    #[test]
    fn test_parse_xlsx_with_missing_col_b() {
        use std::io::Write;
        let tmp = std::env::temp_dir().join(format!("test_saps_ut_{}.xlsx", std::process::id()));
        let file = fs::File::create(&tmp).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();

        zip.start_file("xl/sharedStrings.xml", opts).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?><sst><si><t>Consentement</t></si><si><t>Themes</t></si><si><t>Statut</t></si><si><t>Oui, en tant qu'expert·e</t></si><si><t>Hydrologie &amp; sols</t></si><si><t>Chercheur·e</t></si><si><t>Non</t></si></sst>"#.as_bytes(),
        )
        .unwrap();

        zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row><row r="2"><c r="A2" t="s"><v>3</v></c><c r="B2" t="s"><v>4</v></c><c r="C2" t="s"><v>5</v></c></row><row r="12"><c r="A12" t="s"><v>6</v></c><c r="C12" t="s"><v>5</v></c></row></sheetData></worksheet>"#,
        )
        .unwrap();
        zip.finish().unwrap();

        let rows = parse_xlsx_survey(&tmp).expect("Excel synthétique lisible");
        let _ = fs::remove_file(&tmp);

        assert_eq!(rows.len(), 2);
        assert!(rows[0].available_for_expertise);
        assert!(rows[0].full_name().is_none());
        assert_eq!(rows[0].themes, "Hydrologie & sols");
        let r12 = rows.iter().find(|r| r.row_number == 12).expect("Ligne 12 présente");
        assert_eq!(r12.consent, "Non");
        assert_eq!(r12.themes, "");
        assert_eq!(r12.statut, "Chercheur·e");
    }

    #[test]
    fn test_parse_xlsx_with_expert_name_column() {
        use std::io::Write;
        let tmp = std::env::temp_dir().join(format!("test_saps_ut_named_{}.xlsx", std::process::id()));
        let file = fs::File::create(&tmp).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();

        zip.start_file("xl/sharedStrings.xml", opts).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?><sst><si><t>Nom</t></si><si><t>Prénom</t></si><si><t>IdHAL</t></si><si><t>Thématiques d'expertise</t></si><si><t>Consentement</t></si><si><t>Statut</t></si><si><t>DUPONT</t></si><si><t>Camille</t></si><si><t>camille-dupont</t></si><si><t>Hydrologie urbaine</t></si><si><t>Oui, en tant qu'expert·e</t></si><si><t>Chercheur·e</t></si></sst>"#.as_bytes(),
        )
        .unwrap();

        zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c><c r="D1" t="s"><v>3</v></c><c r="E1" t="s"><v>4</v></c><c r="F1" t="s"><v>5</v></c></row><row r="2"><c r="A2" t="s"><v>6</v></c><c r="B2" t="s"><v>7</v></c><c r="C2" t="s"><v>8</v></c><c r="D2" t="s"><v>9</v></c><c r="E2" t="s"><v>10</v></c><c r="F2" t="s"><v>11</v></c></row></sheetData></worksheet>"#.as_bytes(),
        )
        .unwrap();
        zip.finish().unwrap();

        let rows = parse_xlsx_survey(&tmp).expect("Excel nommé lisible");
        let _ = fs::remove_file(&tmp);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].full_name().as_deref(), Some("Camille DUPONT"));
        assert_eq!(rows[0].expert_id_hal.as_deref(), Some("camille-dupont"));
        assert_eq!(rows[0].themes, "Hydrologie urbaine");
        assert!(rows[0].available_for_expertise);
    }

    #[test]
    fn test_split_long_drev_document_preserves_header() {
        let header = "Fiche compétences UT (DReV) — GET (RNSR : 201119478D). Statut validation : Validée par l'unité.";
        let sentence = "Analyse hydrogéochimique et modélisation des ressources en eau souterraines dans le bassin Adour-Garonne. ";
        let long_body = sentence.repeat(30); // ~3150 caractères
        let parts = split_drev_document_parts(header, &long_body, 1900);
        assert!(parts.len() >= 2);
        for (idx, part) in parts.iter().enumerate() {
            assert!(part.contains("201119478D"));
            assert!(part.contains(&format!("[Partie {}/{}]", idx + 1, parts.len())));
            assert!(part.chars().count() <= 1900);
        }
    }
}
