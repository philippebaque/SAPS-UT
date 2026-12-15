mod albert;
mod server;

use albert::{
    ask_albert, push_to_albert, save_prompts_json, AlbertDocument, DEFAULT_COLLECTION_NAME,
};
use server::serve_web_ui;
use anyhow::{anyhow, Context, Result};
use futures::stream::{self, StreamExt};
use regex::Regex;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Semaphore;

const HAL_SEARCH_URL: &str = "https://api.archives-ouvertes.fr/search/";
const AUREHAL_STRUCT_URL: &str = "https://api.archives-ouvertes.fr/ref/structure/";
const ANR_SAPS_PROJECTS_URL: &str =
    "https://data.anr.fr/api/explore/v2.1/catalog/datasets/saps-projets/records";
const ANR_SAPS_PARTNERS_URL: &str =
    "https://data.anr.fr/api/explore/v2.1/catalog/datasets/saps-partenaires/records";
const SCANR_FINANCINGS_URL: &str =
    "https://data.enseignementsup-recherche.gouv.fr/api/explore/v2.1/catalog/datasets/export-des-financements-exposes-dans-scanr/records";
const TOULOUSE_DELIBS_URL: &str =
    "https://data.toulouse-metropole.fr/api/explore/v2.1/catalog/datasets/deliberations-de-2020-a-fevrier-2026-toulouse-metropole/records";

// Périmètre AureHAL : laboratoires du site toulousain (Toulouse + métropole / campus INRAE-CNRS)
const AUREHAL_TOULOUSE_QUERY: &str = "type_s:laboratory AND (address_t:Toulouse OR address_t:Auzeville OR address_t:Castanet OR address_t:Ramonville OR address_t:Blagnac OR address_t:Labege OR parentName_t:Toulouse OR name_t:Toulouse)";
const YEAR_MIN: i64 = 2022;
const YEAR_MAX: i64 = 2026;
const MIN_PUBS_PER_LAB: i64 = 5;
const HAL_ROWS_PER_LAB: &str = "100";
const MAX_DELIBS: usize = 250;
const MAX_CONCURRENT_REQUESTS: usize = 5;

#[derive(Debug, Clone)]
struct LabInfo {
    id_key: String,
    rnsr: Option<String>,
    code_umr: String,
    acronym: String,
    name: String,
    institutions: Vec<String>,
    struct_ids: HashSet<String>,
}

#[derive(Debug, Clone)]
struct AnrPartner {
    nom_partenaire: String,
    nom_laboratoire: String,
    tutelle: String,
    region: String,
    coordinateur: bool,
}

#[derive(Debug, Clone)]
struct AnrProject {
    code: String,
    acronyme: String,
    edition: String,
    appel: String,
    departement: String,
    erc_libelle: String,
    aide_allouee: Option<f64>,
    lien: String,
    partners: Vec<AnrPartner>,
}

#[derive(Debug, Clone)]
struct ScanrProject {
    id: String,
    prog_type: String,
    year: String,
    acronym: String,
    title: String,
}

#[derive(Debug, Clone)]
struct Deliberation {
    reference: String,
    millesime: String,
    date_seance: String,
    domaine: String,
    emetteur: String,
    titre: String,
    type_vote: String,
}

#[derive(Debug, Clone)]
struct PublicationSnippet {
    title: String,
    year: i64,
    abstract_snippet: String,
}

#[derive(Debug)]
struct ResearcherProfile {
    name: String,
    id_hal: Option<String>,
    labs: Vec<(String, String)>,
    institutions: HashSet<String>,
    keywords: HashMap<String, usize>,
    publications: Vec<PublicationSnippet>,
    seen_hal_ids: HashSet<String>,
}

fn clean_text(input: &str, max_chars: usize) -> String {
    let normalized = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = normalized.chars().collect();
    if chars.len() <= max_chars {
        normalized
    } else {
        let truncated: String = chars.into_iter().take(max_chars).collect();
        format!("{}...", truncated)
    }
}

fn extract_str_or_first(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(arr)) => arr
            .first()
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

fn extract_str_vec(val: Option<&Value>) -> Vec<String> {
    match val {
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_string()],
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn fold_french_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let mapped = match ch {
            'à' | 'á' | 'â' | 'ä' | 'À' | 'Á' | 'Â' | 'Ä' => 'a',
            'ç' | 'Ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
            'ÿ' | 'Ÿ' => 'y',
            'œ' | 'Œ' => {
                out.push_str("oe");
                continue;
            }
            'æ' | 'Æ' => {
                out.push_str("ae");
                continue;
            }
            c if c.is_alphanumeric() => c.to_ascii_lowercase(),
            _ => ' ',
        };
        out.push(mapped);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn compact_norm(s: &str) -> String {
    fold_french_ascii(s).replace(' ', "")
}

fn contains_whole_word(haystack_norm: &str, needle_norm: &str) -> bool {
    if needle_norm.is_empty() {
        return false;
    }
    let padded_haystack = format!(" {} ", haystack_norm);
    let padded_needle = format!(" {} ", needle_norm);
    padded_haystack.contains(&padded_needle)
}

fn is_toulouse_address(addr: &str) -> bool {
    let norm = fold_french_ascii(addr);
    if norm.is_empty() {
        return false;
    }
    norm.contains("toulouse")
        || norm.contains("auzeville")
        || norm.contains("castanet")
        || norm.contains("ramonville")
        || norm.contains("blagnac")
        || norm.contains("labege")
        || norm.split_whitespace().any(|tok| tok.len() == 5 && tok.starts_with("31"))
}

fn has_toulouse_academic_parent(parents: &[String]) -> bool {
    parents.iter().any(|p| {
        let norm = fold_french_ascii(p);
        !norm.contains("etudes spatiales")
            && (norm.contains("toulouse")
                || norm.contains("isae")
                || norm.contains("enac")
                || norm.contains("envt"))
    })
}

fn is_public_academic_parent(parents: &[String]) -> bool {
    parents.iter().any(|p| {
        let norm = fold_french_ascii(p);
        norm.contains("universite")
            || norm.contains("cnrs")
            || norm.contains("centre national de la recherche")
            || norm.contains("inserm")
            || norm.contains("institut national de la sante")
            || norm.contains("inrae")
            || norm.contains("recherche pour l agriculture")
            || norm.contains("ird")
            || norm.contains("recherche pour le developpement")
            || norm.contains("institut national polytechnique")
            || norm.contains("institut national des sciences appliquees")
            || norm.contains("isae")
            || norm.contains("enac")
            || norm.contains("ecole nationale")
            || norm.contains("sciences po")
            || norm.contains("ehess")
    })
}

fn looks_like_hospital_ward_or_admin(name: &str, acronym: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.contains("[chu")
        || lower.starts_with("service ")
        || lower.starts_with("pôle ")
        || lower.starts_with("pole ")
        || lower.starts_with("département ")
        || lower.starts_with("departement ")
    {
        return true;
    }
    matches!(acronym, "SCD" | "SICD" | "DIROP" | "DSM" | "DSO" | "SCV")
}

/// Helper générique pour paginer les APIs OpenDataSoft v2.1 (Data ANR, #dataESR scanR, Toulouse Métropole).
async fn fetch_ods_paginated(
    client: &Client,
    url: &str,
    extra_params: &[(&str, &str)],
    max_records: usize,
) -> Result<Vec<Value>> {
    let mut records = Vec::new();
    let mut offset = 0usize;
    let limit = 100usize;

    loop {
        let remaining = max_records.saturating_sub(records.len());
        if remaining == 0 {
            break;
        }
        let page_limit = limit.min(remaining).to_string();
        let offset_str = offset.to_string();

        let mut params: Vec<(&str, &str)> = Vec::with_capacity(extra_params.len() + 2);
        params.extend_from_slice(extra_params);
        params.push(("limit", page_limit.as_str()));
        params.push(("offset", offset_str.as_str()));

        let resp = client.get(url).query(&params).send().await?;
        if !resp.status().is_success() {
            break;
        }

        let data: Value = resp.json().await?;
        let total = data["total_count"].as_u64().unwrap_or(0) as usize;
        let batch = data["results"].as_array().cloned().unwrap_or_default();
        if batch.is_empty() {
            break;
        }
        let batch_len = batch.len();
        records.extend(batch);
        offset += batch_len;
        if offset >= total || records.len() >= max_records {
            break;
        }
    }

    Ok(records)
}

/// 1. Récupère les laboratoires toulousains depuis AureHAL (avec RNSR ou code UMR/UR/EA public).
async fn fetch_active_labs(client: &Client) -> Result<Vec<LabInfo>> {
    let rnsr_re = Regex::new(r"\b\d{9}[A-Z]\b")?;
    let mut all_docs = Vec::new();
    let mut start = 0usize;
    let page_size = 200usize;

    loop {
        let start_str = start.to_string();
        let rows_str = page_size.to_string();
        let resp: Value = client
            .get(AUREHAL_STRUCT_URL)
            .query(&[
                ("q", AUREHAL_TOULOUSE_QUERY),
                (
                    "fl",
                    "docid,name_s,acronym_s,rnsr_s,code_s,address_s,valid_s,endDate_s,parentName_s",
                ),
                ("start", start_str.as_str()),
                ("rows", rows_str.as_str()),
                ("wt", "json"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let num_found = resp["response"]["numFound"].as_u64().unwrap_or(0) as usize;
        let docs = resp["response"]["docs"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        if docs.is_empty() {
            break;
        }
        all_docs.extend(docs);
        start += page_size;
        if start >= num_found {
            break;
        }
    }

    #[derive(Default)]
    struct LabGroup {
        rnsr: Option<String>,
        has_valid: bool,
        active_in_window: bool,
        best_score: u8,
        name: String,
        acronym: String,
        code_umr: String,
        institutions: Vec<String>,
        struct_ids: HashSet<String>,
    }

    let mut groups: HashMap<String, LabGroup> = HashMap::new();

    for doc in all_docs {
        let docid = extract_str_or_first(doc.get("docid"));
        if docid.is_empty() {
            continue;
        }
        let name = extract_str_or_first(doc.get("name_s"));
        let acronym = extract_str_or_first(doc.get("acronym_s"));
        let code_umr = extract_str_or_first(doc.get("code_s"));
        let address = extract_str_or_first(doc.get("address_s"));
        let institutions = extract_str_vec(doc.get("parentName_s"));
        let valid_s = doc["valid_s"].as_str().unwrap_or("");
        let end_date = doc["endDate_s"].as_str().unwrap_or("");
        let end_year = end_date
            .get(0..4)
            .and_then(|y| y.parse::<i64>().ok())
            .unwrap_or(9999);

        let in_toulouse = if !address.is_empty() {
            is_toulouse_address(&address)
        } else {
            fold_french_ascii(&name).contains("toulouse")
                || has_toulouse_academic_parent(&institutions)
        };
        if !in_toulouse {
            continue;
        }

        let rnsrs = extract_str_vec(doc.get("rnsr_s"));
        let parsed_rnsr = rnsrs
            .iter()
            .filter_map(|r| rnsr_re.find(&r.to_uppercase()).map(|m| m.as_str().to_string()))
            .next();

        let group_key = if let Some(ref rnsr) = parsed_rnsr {
            rnsr.clone()
        } else {
            if looks_like_hospital_ward_or_admin(&name, &acronym) {
                continue;
            }
            if code_umr.is_empty() && (acronym.is_empty() || !is_public_academic_parent(&institutions)) {
                continue;
            }
            if !is_public_academic_parent(&institutions) && !has_toulouse_academic_parent(&institutions) {
                continue;
            }
            let norm_name = fold_french_ascii(&name);
            let norm_acro = fold_french_ascii(&acronym);
            if !norm_acro.is_empty() {
                format!("NO_RNSR_{}_{}", norm_acro, norm_name)
            } else {
                format!("NO_RNSR_{}", norm_name)
            }
        };

        let entry = groups.entry(group_key).or_default();
        if entry.rnsr.is_none() {
            entry.rnsr = parsed_rnsr;
        }
        entry.struct_ids.insert(docid);

        if valid_s == "VALID" {
            entry.has_valid = true;
            entry.active_in_window = true;
        } else if end_year >= YEAR_MIN {
            entry.active_in_window = true;
        }

        let score = if valid_s == "VALID" {
            3
        } else if end_year >= YEAR_MIN {
            2
        } else {
            1
        };

        if score >= entry.best_score && (score > entry.best_score || entry.name.is_empty()) {
            entry.best_score = score;
            if !name.is_empty() {
                entry.name = name;
            }
            if !acronym.is_empty() {
                entry.acronym = acronym;
            }
            if !code_umr.is_empty() {
                entry.code_umr = code_umr;
            }
            if !institutions.is_empty() {
                entry.institutions = institutions;
            }
        }
    }

    let mut labs: Vec<LabInfo> = groups
        .into_iter()
        .filter(|(_, g)| g.has_valid || (g.rnsr.is_some() && g.active_in_window))
        .map(|(_, g)| {
            let id_key = if let Some(ref rnsr) = g.rnsr {
                rnsr.clone()
            } else if !g.code_umr.is_empty() {
                fold_french_ascii(&g.code_umr).replace(' ', "")
            } else {
                fold_french_ascii(&g.acronym).replace(' ', "_")
            };
            LabInfo {
                id_key,
                rnsr: g.rnsr,
                code_umr: g.code_umr,
                acronym: g.acronym,
                name: g.name,
                institutions: if g.institutions.is_empty() {
                    vec!["Université de Toulouse".to_string()]
                } else {
                    g.institutions
                },
                struct_ids: g.struct_ids,
            }
        })
        .collect();

    labs.sort_by(|a, b| a.id_key.cmp(&b.id_key));
    Ok(labs)
}

/// 2. Récupère tous les projets ANR SAPS et leurs partenaires (saps-projets + saps-partenaires).
async fn fetch_anr_saps_projects(client: &Client) -> Result<Vec<AnrProject>> {
    let (proj_res, part_res) = tokio::join!(
        fetch_ods_paginated(client, ANR_SAPS_PROJECTS_URL, &[], 5000),
        fetch_ods_paginated(client, ANR_SAPS_PARTNERS_URL, &[], 5000),
    );
    let proj_records = proj_res?;
    let part_records = part_res.unwrap_or_default();

    struct PartnerMeta {
        acronyme: String,
        edition: String,
        appel: String,
        partners: Vec<AnrPartner>,
    }

    let mut partners_by_code: HashMap<String, PartnerMeta> = HashMap::new();
    for rec in part_records {
        let code = rec["code_projet_anr"].as_str().unwrap_or("").trim().to_string();
        if code.is_empty() {
            continue;
        }
        let partner = AnrPartner {
            nom_partenaire: rec["nom_partenaire"].as_str().unwrap_or("").trim().to_string(),
            nom_laboratoire: rec["nom_laboratoire"].as_str().unwrap_or("").trim().to_string(),
            tutelle: rec["nom_tutelle_gestionnaire"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
            region: rec["libelle_de_region_tutelle_gestionnaire"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
            coordinateur: rec["partenaire_coordinateur"]
                .as_str()
                .map(|s| s.to_lowercase().contains("coordinateur"))
                .unwrap_or(false),
        };
        let meta = partners_by_code.entry(code).or_insert_with(|| PartnerMeta {
            acronyme: rec["acronyme_projet"].as_str().unwrap_or("").trim().to_string(),
            edition: rec["edition"].as_str().unwrap_or("").trim().to_string(),
            appel: rec["acronyme_appel_a_projet"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
            partners: Vec::new(),
        });
        meta.partners.push(partner);
    }

    let mut projects = Vec::new();
    for rec in proj_records {
        let code = rec["code_projet_anr"].as_str().unwrap_or("").trim().to_string();
        if code.is_empty() {
            continue;
        }
        let partners = partners_by_code
            .remove(&code)
            .map(|m| m.partners)
            .unwrap_or_default();
        projects.push(AnrProject {
            acronyme: rec["acronyme_projet"].as_str().unwrap_or("").trim().to_string(),
            edition: rec["edition"].as_str().unwrap_or("").trim().to_string(),
            appel: rec["acronyme_appel_a_projet"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
            departement: rec["departement_anr"].as_str().unwrap_or("").trim().to_string(),
            erc_libelle: rec["erc_libelle"].as_str().unwrap_or("").trim().to_string(),
            aide_allouee: rec["aide_allouee_projet"].as_f64(),
            lien: rec["lien"].as_str().unwrap_or("").trim().to_string(),
            code,
            partners,
        });
    }

    for (code, meta) in partners_by_code {
        projects.push(AnrProject {
            acronyme: meta.acronyme,
            edition: meta.edition,
            appel: meta.appel,
            departement: String::new(),
            erc_libelle: String::new(),
            aide_allouee: None,
            lien: format!("https://anr.fr/Projet-{}", code),
            code,
            partners: meta.partners,
        });
    }

    projects.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(projects)
}

fn parse_scanr_localized(raw: Option<&str>) -> String {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(s) else {
        return s.to_string();
    };
    val["fr"]
        .as_str()
        .or_else(|| val["default"].as_str())
        .or_else(|| val["en"].as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 3. Récupère les projets financés (ANR, Horizon Europe, etc.) depuis scanR (#dataESR) par lots de RNSR.
async fn fetch_scanr_projects_by_rnsr(
    client: &Client,
    labs: &[LabInfo],
) -> HashMap<String, Vec<ScanrProject>> {
    let rnsrs: Vec<String> = labs.iter().filter_map(|l| l.rnsr.clone()).collect();
    let rnsr_set: HashSet<String> = rnsrs.iter().cloned().collect();
    let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_REQUESTS));

    let batches: Vec<Vec<String>> = rnsrs.chunks(10).map(|c| c.to_vec()).collect();
    let batch_results = stream::iter(batches)
        .map(|chunk| {
            let client = client.clone();
            let sem = sem.clone();
            async move {
                let _permit = sem.acquire().await.expect("Semaphore fermé");
                let search_clauses: Vec<String> = chunk
                    .iter()
                    .map(|r| format!("search(participants,\"{}\")", r))
                    .collect();
                let where_clause = format!(
                    "year in (\"2022\",\"2023\",\"2024\",\"2025\",\"2026\") AND ({})",
                    search_clauses.join(" OR ")
                );
                fetch_ods_paginated(
                    &client,
                    SCANR_FINANCINGS_URL,
                    &[
                        ("where", where_clause.as_str()),
                        ("order_by", "year desc"),
                    ],
                    300,
                )
                .await
                .unwrap_or_default()
            }
        })
        .buffer_unordered(MAX_CONCURRENT_REQUESTS)
        .collect::<Vec<_>>()
        .await;

    let mut by_rnsr: HashMap<String, Vec<ScanrProject>> = HashMap::new();
    let mut seen_per_rnsr: HashMap<String, HashSet<String>> = HashMap::new();

    for records in batch_results {
        for rec in records {
            let id = rec["id"].as_str().unwrap_or("").trim().to_string();
            if id.is_empty() {
                continue;
            }
            let prog_type = rec["type"].as_str().unwrap_or("").trim().to_string();
            let year = rec["year"].as_str().unwrap_or("").trim().to_string();
            let acronym = parse_scanr_localized(rec["acronym"].as_str());
            let title = parse_scanr_localized(rec["label"].as_str());

            let participants_raw = rec["participants"].as_str().unwrap_or("[]");
            let Ok(Value::Array(participants)) = serde_json::from_str::<Value>(participants_raw)
            else {
                continue;
            };

            for p in participants {
                let Some(struct_code) = p["structure"].as_str() else {
                    continue;
                };
                if !rnsr_set.contains(struct_code) {
                    continue;
                }
                let seen = seen_per_rnsr.entry(struct_code.to_string()).or_default();
                if seen.insert(id.clone()) {
                    by_rnsr
                        .entry(struct_code.to_string())
                        .or_default()
                        .push(ScanrProject {
                            id: id.clone(),
                            prog_type: prog_type.clone(),
                            year: year.clone(),
                            acronym: acronym.clone(),
                            title: title.clone(),
                        });
                }
            }
        }
    }

    by_rnsr
}

/// 4. Récupère les délibérations récentes de Toulouse Métropole dans les domaines sociétaux/environnementaux.
async fn fetch_toulouse_deliberations(client: &Client) -> Result<Vec<Deliberation>> {
    let where_clause = concat!(
        "millesime in (\"2023\",\"2024\",\"2025\",\"2026\") AND libelle_domaine_de_competence in (",
        "\"Ecologie, développement durable, transition énergétique\",",
        "\"Eau et Assainissement\",",
        "\"Economie circulaire et déchets\",",
        "\"Mobilités\",",
        "\"Urbanisme et Projets urbains\",",
        "\"Habitat et Logement\",",
        "\"Cohésion sociale et inclusion\",",
        "\"Economie, innovation et emploi\",",
        "\"Culture\",",
        "\"Prospective et Contractualisation\"",
        ")"
    );

    let records = fetch_ods_paginated(
        client,
        TOULOUSE_DELIBS_URL,
        &[("where", where_clause), ("order_by", "millesime desc")],
        MAX_DELIBS,
    )
    .await?;

    let delibs = records
        .into_iter()
        .filter_map(|rec| {
            let reference = rec["reference"].as_str().unwrap_or("").trim().to_string();
            let titre = rec["titre"].as_str().unwrap_or("").trim().to_string();
            if reference.is_empty() || titre.is_empty() {
                return None;
            }
            Some(Deliberation {
                reference,
                millesime: rec["millesime"].as_str().unwrap_or("").trim().to_string(),
                date_seance: rec["date_seance"].as_str().unwrap_or("").trim().to_string(),
                domaine: rec["libelle_domaine_de_competence"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                emetteur: rec["libelle_emetteur"].as_str().unwrap_or("").trim().to_string(),
                titre,
                type_vote: rec["type_vote"].as_str().unwrap_or("").trim().to_string(),
            })
        })
        .collect();

    Ok(delibs)
}

/// 5. Interroge HAL via `labStructRnsrIdExt_s` et/ou `labStructId_i`.
async fn fetch_hal_by_lab(client: &Client, sem: Arc<Semaphore>, lab: &LabInfo) -> Value {
    let _permit = sem.acquire().await.expect("Semaphore fermé");
    let mut ids: Vec<&str> = lab.struct_ids.iter().map(|s| s.as_str()).collect();
    ids.sort_unstable();
    let ids_clause = format!("labStructId_i:({})", ids.join(" OR "));
    let query = match &lab.rnsr {
        Some(rnsr) => format!("labStructRnsrIdExt_s:\"{}\" OR {}", rnsr, ids_clause),
        None => ids_clause,
    };
    let fq = format!("producedDateY_i:[{} TO {}]", YEAR_MIN, YEAR_MAX);

    let res = client
        .get(HAL_SEARCH_URL)
        .query(&[
            ("q", query.as_str()),
            ("fq", fq.as_str()),
            (
                "fl",
                "halId_s,title_s,abstract_s,authFullNameIdHal_fs,structHasAuthIdHal_fs,keyword_s,domain_s,producedDateY_i,anrProjectReference_s,anrProjectAcronym_s",
            ),
            ("sort", "producedDateY_i desc"),
            ("rows", HAL_ROWS_PER_LAB),
            ("wt", "json"),
        ])
        .send()
        .await;

    match res {
        Ok(resp) if resp.status().is_success() => {
            let json_val: Value = resp.json().await.unwrap_or(json!({}));
            json_val["response"].clone()
        }
        _ => json!({ "docs": [], "numFound": 0 }),
    }
}

fn lab_matches_anr_project(
    lab_name_norm: &str,
    lab_name_compact: &str,
    lab_acro_norm: &str,
    hal_anr_refs: &HashSet<String>,
    project: &AnrProject,
) -> bool {
    if hal_anr_refs.contains(&project.code.to_uppercase()) {
        return true;
    }

    for partner in &project.partners {
        let region_norm = fold_french_ascii(&partner.region);
        if !region_norm.is_empty() && !region_norm.contains("occitanie") {
            continue;
        }

        let lab_field_norm = fold_french_ascii(&partner.nom_laboratoire);
        let part_field_norm = fold_french_ascii(&partner.nom_partenaire);
        let lab_field_compact = compact_norm(&partner.nom_laboratoire);
        let part_field_compact = compact_norm(&partner.nom_partenaire);

        if lab_name_norm.len() >= 12
            && (lab_field_norm.contains(lab_name_norm)
                || part_field_norm.contains(lab_name_norm)
                || lab_field_compact.contains(lab_name_compact)
                || part_field_compact.contains(lab_name_compact))
        {
            return true;
        }

        if lab_acro_norm.len() >= 3
            && (contains_whole_word(&lab_field_norm, lab_acro_norm)
                || contains_whole_word(&part_field_norm, lab_acro_norm))
        {
            return true;
        }
    }

    false
}

fn is_toulouse_anr_project(project: &AnrProject) -> bool {
    project.partners.iter().any(|p| {
        let combined = fold_french_ascii(&format!(
            "{} {} {}",
            p.nom_partenaire, p.nom_laboratoire, p.tutelle
        ));
        combined.contains("toulouse") || combined.contains("toulousain")
    })
}

fn build_albert_documents(
    labs: &[LabInfo],
    hal_results: &HashMap<String, Value>,
    anr_projects: &[AnrProject],
    scanr_by_rnsr: &HashMap<String, Vec<ScanrProject>>,
    delibs: &[Deliberation],
) -> (
    Vec<AlbertDocument>,
    Vec<AlbertDocument>,
    Vec<AlbertDocument>,
    Vec<AlbertDocument>,
) {
    let mut lab_chunks = Vec::new();
    let mut researchers: HashMap<String, ResearcherProfile> = HashMap::new();
    let id_sanitize_re = Regex::new(r"[^a-zA-Z0-9_-]").unwrap();

    for lab in labs {
        let hal_data = hal_results.get(&lab.id_key).cloned().unwrap_or(json!({}));
        let empty_vec = Vec::new();
        let docs = hal_data["docs"].as_array().unwrap_or(&empty_vec);
        let num_found = hal_data["numFound"].as_i64().unwrap_or(0);

        if num_found < MIN_PUBS_PER_LAB || docs.is_empty() {
            continue;
        }

        let mut kw_counts: HashMap<String, usize> = HashMap::new();
        let mut domain_counts: HashMap<String, usize> = HashMap::new();
        let mut recent_titles: Vec<String> = Vec::new();
        let mut hal_anr_refs: HashSet<String> = HashSet::new();
        let mut hal_anr_acronyms: HashSet<String> = HashSet::new();

        let lab_label = if lab.acronym.is_empty() {
            lab.name.clone()
        } else {
            format!("{} - {}", lab.acronym, lab.name)
        };
        let lab_code_display = lab
            .rnsr
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| lab.code_umr.as_str());

        for doc in docs {
            let hal_id = extract_str_or_first(doc.get("halId_s"));
            let title = extract_str_or_first(doc.get("title_s"));
            let year = doc["producedDateY_i"].as_i64().unwrap_or(0);
            let abstract_txt = clean_text(&extract_str_or_first(doc.get("abstract_s")), 250);

            if !title.is_empty() && recent_titles.len() < 4 {
                recent_titles.push(format!("{} ({})", title, year));
            }

            for r in extract_str_vec(doc.get("anrProjectReference_s")) {
                hal_anr_refs.insert(r.to_uppercase());
            }
            for a in extract_str_vec(doc.get("anrProjectAcronym_s")) {
                hal_anr_acronyms.insert(a);
            }

            if let Some(domains) = doc["domain_s"].as_array() {
                for d in domains.iter().filter_map(|v| v.as_str()) {
                    *domain_counts.entry(d.to_string()).or_insert(0) += 1;
                }
            }

            let mut doc_kws = Vec::new();
            if let Some(kws) = doc["keyword_s"].as_array() {
                for k in kws.iter().filter_map(|v| v.as_str()) {
                    let clean_k = k.trim().to_lowercase();
                    if clean_k.len() > 2 {
                        *kw_counts.entry(clean_k.clone()).or_insert(0) += 1;
                        doc_kws.push(clean_k);
                    }
                }
            }

            let mut idhal_to_name: HashMap<String, String> = HashMap::new();
            for auth_raw in extract_str_vec(doc.get("authFullNameIdHal_fs")) {
                let mut parts = auth_raw.splitn(2, "_FacetSep_");
                let full_name = parts.next().unwrap_or("").trim();
                let id_hal = parts.next().unwrap_or("").trim();
                if !id_hal.is_empty() && !full_name.is_empty() {
                    idhal_to_name.insert(id_hal.to_string(), full_name.to_string());
                }
            }

            let mut seen_doc_authors: HashSet<String> = HashSet::new();
            for entry in extract_str_vec(doc.get("structHasAuthIdHal_fs")) {
                let Some((struct_part, auth_part)) = entry.split_once("_JoinSep_") else {
                    continue;
                };
                let struct_id = struct_part.split("_FacetSep_").next().unwrap_or("").trim();
                if !lab.struct_ids.contains(struct_id) {
                    continue;
                }

                let mut auth_parts = auth_part.splitn(2, "_FacetSep_");
                let raw_id_hal = auth_parts.next().unwrap_or("").trim();
                let raw_name = auth_parts.next().unwrap_or("").trim();
                if raw_name.is_empty() && raw_id_hal.is_empty() {
                    continue;
                }

                let id_hal = if raw_id_hal.is_empty() {
                    None
                } else {
                    Some(raw_id_hal.to_string())
                };
                let display_name = id_hal
                    .as_ref()
                    .and_then(|id| idhal_to_name.get(id).cloned())
                    .unwrap_or_else(|| raw_name.to_string());

                let key = id_hal.clone().unwrap_or_else(|| {
                    format!("{}_{}", fold_french_ascii(&display_name), lab.id_key)
                });

                if !seen_doc_authors.insert(key.clone()) {
                    continue;
                }

                let profile = researchers.entry(key).or_insert_with(|| ResearcherProfile {
                    name: display_name,
                    id_hal,
                    labs: Vec::new(),
                    institutions: HashSet::new(),
                    keywords: HashMap::new(),
                    publications: Vec::new(),
                    seen_hal_ids: HashSet::new(),
                });

                let lab_pair = (lab_code_display.to_string(), lab_label.clone());
                if !profile.labs.contains(&lab_pair) {
                    profile.labs.push(lab_pair);
                }
                for inst in &lab.institutions {
                    profile.institutions.insert(inst.clone());
                }

                for k in &doc_kws {
                    *profile.keywords.entry(k.clone()).or_insert(0) += 1;
                }

                if !title.is_empty()
                    && profile.publications.len() < 5
                    && (hal_id.is_empty() || profile.seen_hal_ids.insert(hal_id.clone()))
                {
                    profile.publications.push(PublicationSnippet {
                        title: title.clone(),
                        year,
                        abstract_snippet: abstract_txt.clone(),
                    });
                }
            }
        }

        let lab_name_norm = fold_french_ascii(&lab.name);
        let lab_name_compact = compact_norm(&lab.name);
        let lab_acro_norm = fold_french_ascii(&lab.acronym);
        let matched_saps: Vec<&AnrProject> = anr_projects
            .iter()
            .filter(|p| {
                lab_matches_anr_project(
                    &lab_name_norm,
                    &lab_name_compact,
                    &lab_acro_norm,
                    &hal_anr_refs,
                    p,
                )
            })
            .collect();

        let scanr_projects: &[ScanrProject] = lab
            .rnsr
            .as_ref()
            .and_then(|r| scanr_by_rnsr.get(r))
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let scanr_str = if scanr_projects.is_empty() {
            "non renseignés".to_string()
        } else {
            scanr_projects
                .iter()
                .take(6)
                .map(|p| {
                    let head = if p.acronym.is_empty() {
                        p.id.clone()
                    } else {
                        p.acronym.clone()
                    };
                    if p.title.is_empty() {
                        format!("{} ({}, {})", head, p.prog_type, p.year)
                    } else {
                        format!(
                            "{} [{}, {}] : {}",
                            head,
                            p.prog_type,
                            p.year,
                            clean_text(&p.title, 80)
                        )
                    }
                })
                .collect::<Vec<_>>()
                .join(" ; ")
        };

        let mut sorted_kws: Vec<_> = kw_counts.into_iter().collect();
        sorted_kws.sort_by(|a, b| b.1.cmp(&a.1));
        let top_keywords: Vec<String> = sorted_kws.into_iter().take(12).map(|(k, _)| k).collect();

        let mut sorted_domains: Vec<_> = domain_counts.into_iter().collect();
        sorted_domains.sort_by(|a, b| b.1.cmp(&a.1));
        let top_domains: Vec<String> = sorted_domains.into_iter().take(4).map(|(d, _)| d).collect();

        let saps_str = if !matched_saps.is_empty() {
            matched_saps
                .iter()
                .map(|p| format!("{} ({}, {})", p.acronyme, p.code, p.appel))
                .collect::<Vec<_>>()
                .join("; ")
        } else {
            "Aucun projet ANR SAPS rattaché directement au laboratoire".to_string()
        };

        let mut anr_sample: Vec<String> = hal_anr_acronyms.into_iter().collect();
        anr_sample.sort();
        anr_sample.truncate(6);

        let lab_text = format!(
            "Laboratoire : {} (Identifiant : {}{}). Tutelles : {}. Domaines HAL : {}. Thématiques actives ({}-{}) : {}. Projets ANR SAPS : {}. Financements scanR ({}) : {}. Projets ANR cités (HAL) : {}. Publications récentes : {}.",
            lab_label,
            lab_code_display,
            if lab.rnsr.is_some() && !lab.code_umr.is_empty() {
                format!(", Code : {}", lab.code_umr)
            } else {
                String::new()
            },
            lab.institutions.join(", "),
            top_domains.join(", "),
            YEAR_MIN,
            YEAR_MAX,
            top_keywords.join(", "),
            saps_str,
            scanr_projects.len(),
            scanr_str,
            if anr_sample.is_empty() {
                "non renseignés".to_string()
            } else {
                anr_sample.join(", ")
            },
            recent_titles.join(" | ")
        );

        let saps_codes: Vec<&str> = matched_saps.iter().map(|p| p.code.as_str()).collect();
        let safe_lab_id = id_sanitize_re.replace_all(&lab.id_key, "_");
        lab_chunks.push(AlbertDocument {
            id: format!("lab_{}", safe_lab_id),
            text: clean_text(&lab_text, 1500),
            metadata: json!({
                "entity_type": "laboratoire",
                "rnsr": lab.rnsr,
                "code_umr": lab.code_umr,
                "acronym": lab.acronym,
                "institutions": lab.institutions,
                "hal_domains": top_domains,
                "hal_pub_count": num_found,
                "scanr_project_count": scanr_projects.len(),
                "has_anr_saps": !matched_saps.is_empty(),
                "anr_saps_codes": saps_codes,
            }),
        });
    }

    let mut researcher_chunks = Vec::new();
    let mut sorted_researchers: Vec<_> = researchers.into_iter().collect();
    sorted_researchers.sort_by(|a, b| a.0.cmp(&b.0));

    for (key, prof) in sorted_researchers {
        if prof.publications.len() < 2 && prof.id_hal.is_none() {
            continue;
        }
        if prof.publications.is_empty() {
            continue;
        }

        let mut sorted_kws: Vec<_> = prof.keywords.into_iter().collect();
        sorted_kws.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top_kw: Vec<String> = sorted_kws.into_iter().take(10).map(|(k, _)| k).collect();

        let pubs_desc = prof
            .publications
            .iter()
            .take(3)
            .map(|p| {
                if p.abstract_snippet.is_empty() {
                    format!("[{}] {}", p.year, p.title)
                } else {
                    format!("[{}] {} — {}", p.year, p.title, p.abstract_snippet)
                }
            })
            .collect::<Vec<_>>()
            .join(" | ");

        let lab_labels: Vec<String> = prof.labs.iter().map(|(_, lbl)| lbl.clone()).collect();
        let lab_codes: Vec<String> = prof.labs.iter().map(|(c, _)| c.clone()).collect();
        let mut insts: Vec<String> = prof.institutions.into_iter().collect();
        insts.sort();

        let res_text = format!(
            "Chercheur / Expert : {} (IdHAL : {}). Laboratoire(s) d'affiliation : {} ({}). Établissements : {}. Expertises et mots-clés : {}. Travaux récents : {}",
            prof.name,
            prof.id_hal.as_deref().unwrap_or("non renseigné"),
            lab_labels.join(" ; "),
            lab_codes.join(", "),
            insts.join(", "),
            top_kw.join(", "),
            pubs_desc
        );

        let safe_id = id_sanitize_re.replace_all(&key, "_");
        researcher_chunks.push(AlbertDocument {
            id: format!("expert_{}", safe_id),
            text: clean_text(&res_text, 1500),
            metadata: json!({
                "entity_type": "chercheur",
                "name": prof.name,
                "id_hal": prof.id_hal,
                "rnsr": lab_codes.first().cloned().unwrap_or_default(),
                "lab_codes": lab_codes,
                "institutions": insts,
            }),
        });
    }

    let saps_chunks: Vec<AlbertDocument> = anr_projects
        .iter()
        .filter(|p| is_toulouse_anr_project(p))
        .map(|p| {
            let partners_desc: Vec<String> = p
                .partners
                .iter()
                .map(|pt| {
                    let role = if pt.coordinateur { " [Coordinateur]" } else { "" };
                    if pt.nom_laboratoire.is_empty() {
                        format!("{}{}", pt.nom_partenaire, role)
                    } else {
                        format!("{} ({}){}", pt.nom_partenaire, pt.nom_laboratoire, role)
                    }
                })
                .collect();

            let text = format!(
                "Projet ANR SAPS : {} ({}). Édition : {}. Appel : {}. Département ANR : {}. Thématique ERC : {}. Partenaires : {}. Lien : {}",
                p.acronyme,
                p.code,
                p.edition,
                p.appel,
                if p.departement.is_empty() {
                    "non renseigné"
                } else {
                    &p.departement
                },
                if p.erc_libelle.is_empty() {
                    "non renseignée"
                } else {
                    &p.erc_libelle
                },
                partners_desc.join(" ; "),
                p.lien
            );

            let safe_code = id_sanitize_re.replace_all(&p.code, "_");
            AlbertDocument {
                id: format!("saps_{}", safe_code),
                text: clean_text(&text, 1500),
                metadata: json!({
                    "entity_type": "projet_saps",
                    "code_projet_anr": p.code,
                    "acronyme": p.acronyme,
                    "edition": p.edition,
                    "appel": p.appel,
                    "departement": p.departement,
                    "aide_allouee": p.aide_allouee,
                    "lien": p.lien,
                }),
            }
        })
        .collect();

    let territorial_chunks: Vec<AlbertDocument> = delibs
        .iter()
        .map(|d| {
            let text = format!(
                "Délibération Toulouse Métropole {} ({}, séance du {}). Domaine de compétence : {}. Service émetteur : {}. Objet : {}. Issue du vote : {}.",
                d.reference,
                d.millesime,
                if d.date_seance.is_empty() {
                    "date non précisée"
                } else {
                    &d.date_seance
                },
                d.domaine,
                if d.emetteur.is_empty() {
                    "non renseigné"
                } else {
                    &d.emetteur
                },
                d.titre,
                if d.type_vote.is_empty() {
                    "non précisé"
                } else {
                    &d.type_vote
                }
            );
            let safe_ref = id_sanitize_re.replace_all(&d.reference, "_");
            AlbertDocument {
                id: format!("delib_{}", safe_ref),
                text: clean_text(&text, 1500),
                metadata: json!({
                    "entity_type": "deliberation_territoriale",
                    "reference": d.reference,
                    "millesime": d.millesime,
                    "domaine": d.domaine,
                    "source": "Toulouse Métropole",
                }),
            }
        })
        .collect();

    (lab_chunks, researcher_chunks, saps_chunks, territorial_chunks)
}

async fn run_harvest(client: &Client, output_dir: &Path) -> Result<()> {
    fs::create_dir_all(output_dir)?;

    println!("1. Extraction AureHAL (Toulouse), Data ANR SAPS et Délibérations Toulouse Métropole...");
    let (labs_res, anr_res, delibs_res) = tokio::join!(
        fetch_active_labs(client),
        fetch_anr_saps_projects(client),
        fetch_toulouse_deliberations(client)
    );
    let labs = labs_res.context("Échec de l'interrogation AureHAL")?;
    let anr_projects = anr_res.context("Échec de l'interrogation Data ANR")?;
    let delibs = delibs_res.unwrap_or_else(|e| {
        eprintln!("   [Attention] Open Data Toulouse Métropole indisponible: {}", e);
        Vec::new()
    });
    println!(
        "   -> {} unités AureHAL, {} projets ANR SAPS, {} délibérations métropolitaines chargées.",
        labs.len(),
        anr_projects.len(),
        delibs.len()
    );

    println!("2. Moissonnage asynchrone HAL et scanR (#dataESR)...");
    let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_REQUESTS));
    let hal_fut = stream::iter(labs.iter().cloned())
        .map(|lab| {
            let client = client.clone();
            let sem = sem.clone();
            async move {
                let data = fetch_hal_by_lab(&client, sem, &lab).await;
                (lab.id_key, data)
            }
        })
        .buffer_unordered(MAX_CONCURRENT_REQUESTS)
        .collect::<Vec<_>>();

    let scanr_fut = fetch_scanr_projects_by_rnsr(client, &labs);
    let (hal_fetches, scanr_by_rnsr) = tokio::join!(hal_fut, scanr_fut);
    let hal_results: HashMap<String, Value> = hal_fetches.into_iter().collect();
    let scanr_total: usize = scanr_by_rnsr.values().map(Vec::len).sum();
    println!(
        "   -> {} financements récents scanR rattachés à {} unités RNSR.",
        scanr_total,
        scanr_by_rnsr.len()
    );

    println!("3. Fusion et formatage des fiches + prompts pour Albert API...");
    let (lab_chunks, researcher_chunks, saps_chunks, territorial_chunks) =
        build_albert_documents(&labs, &hal_results, &anr_projects, &scanr_by_rnsr, &delibs);

    fs::write(
        output_dir.join("albert_laboratoires.json"),
        serde_json::to_string_pretty(&lab_chunks)?,
    )?;
    fs::write(
        output_dir.join("albert_chercheurs.json"),
        serde_json::to_string_pretty(&researcher_chunks)?,
    )?;
    fs::write(
        output_dir.join("albert_projets_saps.json"),
        serde_json::to_string_pretty(&saps_chunks)?,
    )?;
    fs::write(
        output_dir.join("albert_territorial_toulouse.json"),
        serde_json::to_string_pretty(&territorial_chunks)?,
    )?;
    save_prompts_json(output_dir)?;

    println!(
        "Terminé : {} labos, {} chercheurs, {} projets SAPS, {} délibérations générés dans {}/ (+ albert_prompts.json).",
        lab_chunks.len(),
        researcher_chunks.len(),
        saps_chunks.len(),
        territorial_chunks.len(),
        output_dir.display()
    );

    Ok(())
}

fn print_usage() {
    println!(
        r#"saps_harvester — Moissonneur SAPS Université de Toulouse / COMUE & client Albert API

USAGE:
  saps_harvester [harvest]
      Moissonne AureHAL, HAL, Data ANR SAPS, scanR (#dataESR) et Toulouse Métropole
      puis génère les fichiers JSON dans output_albert/.

  saps_harvester push-albert [--collection <NOM>] [--replace]
      Envoie output_albert/*.json dans une collection Albert API (nécessite ALBERT_API_KEY).
      Options :
        --collection <NOM>   Nom de la collection Albert (défaut: "SAPS Toulouse")
        --replace            Supprime les documents existants de la collection avant réimport

  saps_harvester ask --role <elu|mediateur> [--collection <NOM>] "<QUESTION>"
      Interroge Albert (hybrid search -> openweight-rerank -> openweight-large).

  saps_harvester serve [--port <PORT>] [--collection <NOM>]
      Démarre une interface Web HTML locale (défaut: http://127.0.0.1:8080)
      pour poser des questions et afficher les réponses mises en forme.

VARIABLES D'ENVIRONNEMENT (pour push-albert / ask / serve):
  ALBERT_API_KEY    Jeton Bearer obtenu sur https://ia.numerique.gouv.fr (ProConnect)
  ALBERT_BASE_URL   URL de base (défaut: https://albert.api.etalab.gouv.fr/v1)"#
    );
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let output_dir = Path::new("output_albert");

    let client = Client::builder()
        .user_agent("UT-SAPS-DecisionEngine/1.0 (contact: dip-tdr@univ-tlse3.fr)")
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    let cmd = args.first().map(String::as_str).unwrap_or("harvest");
    match cmd {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "harvest" => run_harvest(&client, output_dir).await,
        "push-albert" => {
            let mut collection = DEFAULT_COLLECTION_NAME.to_string();
            let mut replace = false;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--collection" => {
                        i += 1;
                        collection = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --collection"))?
                            .clone();
                    }
                    "--replace" => replace = true,
                    other => return Err(anyhow!("Option inconnue: {}", other)),
                }
                i += 1;
            }
            push_to_albert(&client, output_dir, &collection, replace).await
        }
        "ask" => {
            let mut collection = DEFAULT_COLLECTION_NAME.to_string();
            let mut role = "mediateur".to_string();
            let mut question_parts = Vec::new();
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--collection" => {
                        i += 1;
                        collection = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --collection"))?
                            .clone();
                    }
                    "--role" => {
                        i += 1;
                        role = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --role"))?
                            .clone();
                    }
                    other => question_parts.push(other.to_string()),
                }
                i += 1;
            }
            let question = question_parts.join(" ");
            if question.trim().is_empty() {
                return Err(anyhow!("Question manquante. Ex: saps_harvester ask --role elu \"Quels leviers sur la ressource en eau ?\""));
            }
            ask_albert(&client, &collection, &role, &question).await
        }
        "serve" => {
            let mut port: u16 = 8080;
            let mut collection = DEFAULT_COLLECTION_NAME.to_string();
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" => {
                        i += 1;
                        let raw = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --port"))?;
                        port = raw
                            .parse::<u16>()
                            .with_context(|| format!("Port invalide '{}'", raw))?;
                    }
                    "--collection" => {
                        i += 1;
                        collection = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --collection"))?
                            .clone();
                    }
                    other => return Err(anyhow!("Option inconnue: {}", other)),
                }
                i += 1;
            }
            serve_web_ui(client, port, collection).await
        }
        other => Err(anyhow!(
            "Sous-commande inconnue '{}'. Lancez `saps_harvester --help`.",
            other
        )),
    }
}
