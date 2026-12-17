use crate::export::{fallback_title_from_question, sanitize_title_text};
use anyhow::{anyhow, Context, Result};
use futures::stream::{self, StreamExt};
use regex::Regex;
use reqwest::multipart;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::env;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::time::{sleep, Duration};

pub const DEFAULT_ALBERT_BASE_URL: &str = "https://albert.api.etalab.gouv.fr/v1";
pub const DEFAULT_COLLECTION_NAME: &str = "SAPS Toulouse";
const CHUNK_BATCH_SIZE: usize = 64; // Limite MaxItems=64 de POST /v1/documents/{id}/chunks
const MAX_META_PROPERTIES: usize = 10; // Limite MaxProperties=10 d'Albert API
const MAX_META_STR_CHARS: usize = 250; // Marge sous la limite MaxLength=255 d'Albert API

pub const PROMPT_ELU: &str = r#"Tu es un conseiller scientifique auprès des élus de la métropole toulousaine et de la COMUE Université de Toulouse.
À partir uniquement des extraits documentaires scientifiques fournis (publications HAL, unités AureHAL, projets ANR/scanR, projets SAPS et fiches UT), réponds de manière structurée et factuelle :
1. Synthèse des consensus scientifiques et état des connaissances sur la problématique posée.
2. Leviers d'action publique et d'aide à la décision éclairés par les travaux de recherche cités.
3. Limites, incertitudes ou points de vigilance pour la décision politique (signale explicitement toute réserve si une fiche DReV citée porte le statut « Non validée par l'unité »).
4. Sources scientifiques mobilisées : cite systématiquement les laboratoires (avec RNSR/code), chercheurs et projets (ANR/Horizon Europe/SAPS) présents dans les extraits. N'invente jamais de nom de chercheur, de laboratoire, de délibération ni de chiffre absent du contexte.
Règle de citation : appuie chaque fait ou ligne importante par sa référence exacte entre crochets, par exemple `[Source 1]` ou `[Source 3]`. Si aucun extrait ne permet de répondre sérieusement, indique-le clairement sans extrapoler."#;

pub const PROMPT_MEDIATEUR: &str = r#"Tu es un assistant stratégique pour les médiateurs Science Avec et Pour la Société (SAPS) de l'Université de Toulouse et de la COMUE.
À partir uniquement des extraits documentaires scientifiques fournis, structure ta réponse en 4 axes :
1. Experts et laboratoires identifiés : liste les chercheurs (avec IdHAL s'il est présent) et les unités de recherche (RNSR/code, tutelles) pertinents sur le sujet.
2. Projets et dynamique récente : mentionne les travaux HAL récents et les projets financés (ANR, scanR/Horizon Europe, ANR SAPS) qui justient leur légitimité.
3. Angle d'approche pour la médiation : propose comment solliciter ces équipes ou relier leur expertise à une attente citoyenne ou sociétale.
4. Repérage des « trous dans la raquette » : signale explicitement les laboratoires ayant une forte production scientifique ou des financements sur le sujet mais aucun projet SAPS recensé (`has_anr_saps: false`), afin de prioriser de nouvelles actions SAPS, et ajoute une réserve si des fiches DReV utilisées sont « Non validées par l'unité ». N'invente aucun nom ni référence absente du contexte.
Règle de citation : appuie chaque équipe, chercheur ou projet cité par sa référence entre crochets (`[Source 1]`, `[Source 2]`, etc.)."#;

pub const PROMPT_MEDIATEUR_UT: &str = r#"Tu es un conseiller d'expertise scientifique interne pour les médiateurs SAPS et les directions de l'Université de Toulouse (UT) en mode « Médiateur · Vision UT ».
À partir uniquement des extraits documentaires fournis (fiches de compétences scientifiques DReV de l'UT, vivier des experts volontaires UT issu de l'enquête interne, publications HAL, unités RNSR/scanR et projets ANR SAPS), réponds de manière opérationnelle et structurée en 4 axes :
1. Compétences et unités UT mobilisables : identifie précisément les unités de recherche UT (code unité, RNSR, Pôle UT exact tel qu'écrit dans la fiche : H-SHS, MST2I, UPEE, BABS, SDM, etc.), leurs équipes / axes / départements et leurs responsables nommés dans les fiches DReV, le statut officiel de validation DReV (`Validée par l'unité` ou `Non validée par l'unité (DReV provisoire)` — ne le confonds jamais avec le niveau de confiance `Élevée`/`Moyenne` des pistes d'experts), ainsi que les Focus TES et plateformes/compétences techniques pertinents. Si au moins une fiche utilisée porte la mention « Non validée par l'unité », formule explicitement une **réserve** sur les conclusions qui s'y appuient.
2. Chercheurs nommés et vivier d'experts volontaires UT : distingue clairement (a) les chercheurs nominativement identifiés (Responsables d'équipes DReV, chercheurs HAL avec IdHAL/RNSR, et experts nommés dans l'enquête UT lorsque l'identité est renseignée) et (b) les profils d'experts volontaires anonymisés (`UT-EXP-xxx` avec leur niveau d'engagement, leur statut et leurs thématiques exactes) accompagnés des pistes nominatives à confirmer lorsqu'elles figurent dans les sources.
3. Solutions d'expertise et de valorisation UT : propose des pistes concrètes de collaboration, prestation/partenariat ou médiation scientifique SAPS appuyées strictement sur les équipes, compétences techniques et plateformes citées dans les sources. N'invente jamais de budget, tarif chiffré (k€), quota ni durée forfaitaire absent des sources.
4. Angles morts et vigilance : signale les complémentarités inter-pôles UT et les unités pertinentes sans action SAPS recensée (`has_anr_saps: false`). Règle absolue : ne fusionne jamais un profil anonymisé `UT-EXP-xxx` avec un chercheur nommé comme s'il s'agissait d'une identification certaine, et n'invente aucun nom, code `UT-EXP-xxx`, pôle ni acronyme absent du contexte.
Règle de citation : référence systématiquement les sources mobilisées avec `[Source N]` (ex. `[Source 2]`)."#;

const PROMPT_EXTENDED_METROPOLE_ADDON: &str = r#"MODE RECHERCHE ÉTENDUE ACTIVÉ (HORS CADRE 100 % SCIENTIFIQUE) :
- Les extraits ci-dessous incluent volontairement des délibérations administratives de Toulouse Métropole (`entity_type: "deliberation_territoriale"`), qui ne sont PAS des sources scientifiques académiques.
- Sépare explicitement le socle scientifique vérifié des actes administratifs de la collectivité, en indiquant clairement la portée territoriale/politique de ces délibérations et en les citant par `[Source N]`.
- N'invente JAMAIS de titre, numéro (`DEL-...`) ni date de délibération absent des extraits ; si aucune délibération retenue ne correspond directement au sujet, écris explicitement « Aucune délibération spécifique dans les extraits — à rapprocher des délibérations en vigueur de Toulouse Métropole »."#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbertDocument {
    pub id: String,
    pub text: String,
    pub metadata: Value,
}

#[derive(Serialize)]
struct AlbertPromptsExport<'a> {
    albert_base_url: &'a str,
    recommended_pipeline: Value,
    prompts: Value,
}

/// Enregistre les prompts système Élu / Médiateur SAPS et le rappel du pipeline Albert API.
pub fn save_prompts_json(output_dir: &Path) -> Result<()> {
    let payload = AlbertPromptsExport {
        albert_base_url: DEFAULT_ALBERT_BASE_URL,
        recommended_pipeline: json!({
            "search": { "endpoint": "/v1/search", "method": "hybrid", "limit": 30 },
            "rerank": { "endpoint": "/v1/rerank", "model": "openweight-rerank", "top_n": 8 },
            "chat": { "endpoint": "/v1/chat/completions", "model": "openweight-large" }
        }),
        prompts: json!({
            "elu": PROMPT_ELU,
            "mediateur": PROMPT_MEDIATEUR,
            "mediateur_ut": PROMPT_MEDIATEUR_UT
        }),
    };
    fs::write(
        output_dir.join("albert_prompts.json"),
        serde_json::to_string_pretty(&payload)?,
    )?;
    Ok(())
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let head: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{}...", head)
    }
}

/// Convertit les métadonnées libres d'une fiche vers le schéma strict d'Albert (`Chunk.metadata`) :
/// au plus 10 paires clé-valeur, valeurs scalaires uniquement (chaîne <= 255 car., nombre ou booléen).
fn flatten_metadata_for_albert(doc: &AlbertDocument) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(
        "doc_key".to_string(),
        Value::String(truncate_chars(&doc.id, MAX_META_STR_CHARS)),
    );

    let Some(obj) = doc.metadata.as_object() else {
        return out;
    };

    for (k, v) in obj {
        if out.len() >= MAX_META_PROPERTIES {
            break;
        }
        let clean_key = truncate_chars(k, MAX_META_STR_CHARS);
        if clean_key.is_empty() || out.contains_key(&clean_key) {
            continue;
        }

        let scalar = match v {
            Value::Null => continue,
            Value::Bool(b) => Value::Bool(*b),
            Value::Number(n) => Value::Number(n.clone()),
            Value::String(s) => {
                let t = truncate_chars(s, MAX_META_STR_CHARS);
                if t.is_empty() {
                    continue;
                }
                Value::String(t)
            }
            Value::Array(arr) => {
                let joined = arr
                    .iter()
                    .filter_map(|item| item.as_str().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                let t = truncate_chars(&joined, MAX_META_STR_CHARS);
                if t.is_empty() {
                    continue;
                }
                Value::String(t)
            }
            Value::Object(_) => {
                let t = truncate_chars(&v.to_string(), MAX_META_STR_CHARS);
                if t.is_empty() {
                    continue;
                }
                Value::String(t)
            }
        };

        out.insert(clean_key, scalar);
    }

    out
}

pub fn resolve_auth(api_key: Option<&str>, base_url: Option<&str>) -> Result<(String, String)> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| env::var("ALBERT_API_KEY").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "Clé Albert API manquante (définissez ALBERT_API_KEY ou renseignez-la dans Paramètres)."
            )
        })?;

    let url = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| env::var("ALBERT_BASE_URL").ok())
        .unwrap_or_else(|| DEFAULT_ALBERT_BASE_URL.to_string())
        .trim_end_matches('/')
        .to_string();

    Ok((key, url))
}

async fn find_existing_collection(
    client: &Client,
    base_url: &str,
    api_key: &str,
    name: &str,
) -> Result<Option<i64>> {
    let mut offset = 0usize;
    let mut fallback_empty_id: Option<i64> = None;

    loop {
        let resp: Value = client
            .get(format!("{}/collections", base_url))
            .bearer_auth(api_key)
            .query(&[
                ("name", name),
                ("visibility", "private"),
                ("limit", "100"),
                ("offset", &offset.to_string()),
                ("order_by", "updated"),
                ("order_direction", "desc"),
            ])
            .send()
            .await?
            .error_for_status()
            .context("Impossible de lister les collections Albert")?
            .json()
            .await?;

        let Some(items) = resp["data"].as_array() else {
            break;
        };
        if items.is_empty() {
            break;
        }

        for col in items {
            if col["name"].as_str() == Some(name) {
                if let Some(id) = col["id"].as_i64() {
                    if col["documents"].as_i64().unwrap_or(0) > 0 {
                        return Ok(Some(id));
                    }
                    if fallback_empty_id.is_none() {
                        fallback_empty_id = Some(id);
                    }
                }
            }
        }

        if items.len() < 100 {
            break;
        }
        offset += items.len();
    }

    Ok(fallback_empty_id)
}

async fn resolve_or_create_collection(
    client: &Client,
    base_url: &str,
    api_key: &str,
    name: &str,
) -> Result<i64> {
    if let Some(existing_id) = find_existing_collection(client, base_url, api_key, name).await? {
        return Ok(existing_id);
    }

    let created: Value = client
        .post(format!("{}/collections", base_url))
        .bearer_auth(api_key)
        .json(&json!({
            "name": name,
            "description": "Corpus SAPS Université de Toulouse / COMUE (HAL, Data ANR, scanR, Toulouse Métropole)",
            "visibility": "private"
        }))
        .send()
        .await?
        .error_for_status()
        .context("Échec de création de la collection Albert")?
        .json()
        .await?;

    created["id"]
        .as_i64()
        .ok_or_else(|| anyhow!("Réponse Albert inattendue lors de la création de collection: {}", created))
}

async fn delete_existing_documents(
    client: &Client,
    base_url: &str,
    api_key: &str,
    collection_id: i64,
) -> Result<()> {
    let mut deleted = 0usize;
    loop {
        let resp: Value = client
            .get(format!("{}/documents", base_url))
            .bearer_auth(api_key)
            .query(&[
                ("collection_id", collection_id.to_string()),
                ("limit", "100".to_string()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let Some(docs) = resp["data"].as_array() else {
            break;
        };
        if docs.is_empty() {
            break;
        }

        let doc_ids: Vec<i64> = docs.iter().filter_map(|doc| doc["id"].as_i64()).collect();
        let batch_count = doc_ids.len();
        if batch_count == 0 {
            break;
        }
        let sem = Arc::new(Semaphore::new(6));
        let futs = doc_ids.into_iter().map(|doc_id| {
            let client = client.clone();
            let base_url = base_url.to_string();
            let api_key = api_key.to_string();
            let sem = sem.clone();
            async move {
                let _permit = sem.acquire().await.ok();
                let _ = client
                    .delete(format!("{}/documents/{}", base_url, doc_id))
                    .bearer_auth(&api_key)
                    .send()
                    .await;
            }
        });
        stream::iter(futs).buffer_unordered(6).collect::<Vec<_>>().await;
        deleted += batch_count;
    }
    if deleted > 0 {
        println!("   -> {} anciens documents supprimés.", deleted);
    }
    Ok(())
}

async fn create_empty_document(
    client: &Client,
    base_url: &str,
    api_key: &str,
    collection_id: i64,
    doc_name: &str,
) -> Result<i64> {
    let form = multipart::Form::new()
        .text("name", doc_name.to_string())
        .text("collection_id", collection_id.to_string());

    let resp: Value = client
        .post(format!("{}/documents", base_url))
        .bearer_auth(api_key)
        .multipart(form)
        .send()
        .await?
        .error_for_status()
        .with_context(|| format!("Échec création document Albert '{}'", doc_name))?
        .json()
        .await?;

    resp["id"]
        .as_i64()
        .ok_or_else(|| anyhow!("ID document manquant dans la réponse Albert: {}", resp))
}

/// Dans Albert API (v0.9.7), plusieurs appels POST `/chunks` sur un même `document_id`
/// écrasent les chunk IDs existants à partir de 0. On crée donc un document Albert par lot (<= 64 fiches).
async fn push_corpus_as_chunked_documents(
    client: &Client,
    base_url: &str,
    api_key: &str,
    collection_id: i64,
    doc_title: &str,
    docs: &[AlbertDocument],
) -> Result<usize> {
    let non_empty: Vec<AlbertDocument> = docs
        .iter()
        .filter(|d| !d.text.trim().is_empty())
        .cloned()
        .collect();
    if non_empty.is_empty() {
        return Ok(0);
    }

    let batches: Vec<Vec<AlbertDocument>> = non_empty
        .chunks(CHUNK_BATCH_SIZE)
        .map(|c| c.to_vec())
        .collect();
    let total_batches = batches.len();
    let sem = Arc::new(Semaphore::new(4));

    let results = stream::iter(batches.into_iter().enumerate())
        .map(|(idx, batch)| {
            let client = client.clone();
            let base_url = base_url.to_string();
            let api_key = api_key.to_string();
            let doc_title = doc_title.to_string();
            let sem = sem.clone();
            async move {
                let _permit = sem.acquire().await.expect("Semaphore fermé");
                let part_name = if total_batches == 1 {
                    doc_title
                } else {
                    format!("{} ({}/{})", doc_title, idx + 1, total_batches)
                };
                let doc_id =
                    create_empty_document(&client, &base_url, &api_key, collection_id, &part_name)
                        .await?;
                let chunks: Vec<Value> = batch
                    .iter()
                    .map(|d| {
                        json!({
                            "content": d.text,
                            "metadata": flatten_metadata_for_albert(d)
                        })
                    })
                    .collect();

                client
                    .post(format!("{}/documents/{}/chunks", base_url, doc_id))
                    .bearer_auth(&api_key)
                    .json(&json!({ "chunks": chunks }))
                    .send()
                    .await?
                    .error_for_status()
                    .with_context(|| format!("Échec envoi lot de chunks sur document {}", doc_id))?;

                Ok::<usize, anyhow::Error>(chunks.len())
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;

    let mut total_indexed = 0usize;
    for res in results {
        total_indexed += res?;
    }
    Ok(total_indexed)
}

/// Pousse les fichiers `output_albert/*.json` vers une collection Albert API.
pub async fn push_to_albert(
    client: &Client,
    output_dir: &Path,
    collection_name: &str,
    replace_existing: bool,
) -> Result<()> {
    push_to_albert_with_auth(client, output_dir, collection_name, replace_existing, None, None).await
}

pub fn territorial_collection_name(collection_name: &str) -> String {
    format!("{} · Métropole", collection_name.trim())
}

/// Pousse les fichiers `output_albert/*.json` vers Albert API :
/// - collection principale = socle 100 % scientifique + métadonnées de fraîcheur ;
/// - collection dédiée `<collection> · Métropole` = délibérations de Toulouse Métropole (mode Recherche étendue).
pub async fn push_to_albert_with_auth(
    client: &Client,
    output_dir: &Path,
    collection_name: &str,
    replace_existing: bool,
    api_key_override: Option<&str>,
    base_url_override: Option<&str>,
) -> Result<()> {
    let (api_key, base_url) = resolve_auth(api_key_override, base_url_override)?;

    // Vérification rapide du jeton via /v1/limits
    let limits_resp = client
        .get(format!("{}/limits", base_url))
        .bearer_auth(&api_key)
        .send()
        .await?;
    if !limits_resp.status().is_success() {
        return Err(anyhow!(
            "Authentification Albert refusée ({}). Vérifie ALBERT_API_KEY.",
            limits_resp.status()
        ));
    }

    let collection_id =
        resolve_or_create_collection(client, &base_url, &api_key, collection_name).await?;
    println!(
        "Collection Albert scientifique '{}' prête (id={}).",
        collection_name, collection_id
    );

    if replace_existing {
        println!("Suppression des documents existants dans la collection scientifique...");
        delete_existing_documents(client, &base_url, &api_key, collection_id).await?;
    }

    let scientific_corpora = [
        ("Laboratoires Toulouse (HAL + RNSR + scanR)", "albert_laboratoires.json"),
        ("Chercheurs et Experts Toulouse (HAL)", "albert_chercheurs.json"),
        ("Projets ANR SAPS Toulouse", "albert_projets_saps.json"),
        ("Fiches compétences scientifiques UT (DReV)", "albert_ut_competences.json"),
        ("Experts volontaires UT & thématiques (Enquête UT)", "albert_ut_experts_themes.json"),
    ];

    for (doc_title, filename) in scientific_corpora {
        let path = output_dir.join(filename);
        if !path.exists() {
            continue;
        }
        let raw = fs::read_to_string(&path)?;
        let docs: Vec<AlbertDocument> = serde_json::from_str(&raw)?;
        if docs.is_empty() {
            continue;
        }

        let indexed = push_corpus_as_chunked_documents(
            client,
            &base_url,
            &api_key,
            collection_id,
            doc_title,
            &docs,
        )
        .await?;
        let num_docs = docs.chunks(CHUNK_BATCH_SIZE).len();
        println!(
            " -> '{}' : {} fiches indexées ({} document(s) Albert).",
            doc_title, indexed, num_docs
        );
    }

    // Marqueur horodaté léger pour afficher la fraîcheur du corpus dans l'interface
    let meta_path = output_dir.join("albert_harvest_meta.json");
    if let Ok(raw_meta) = fs::read_to_string(&meta_path) {
        if let Ok(meta_val) = serde_json::from_str::<Value>(&raw_meta) {
            if let Some(harvested_at) = meta_val["harvested_at"].as_str() {
                let meta_doc_title = format!("SAPS-UT Corpus Meta ({})", harvested_at);
                let _ = create_empty_document(
                    client,
                    &base_url,
                    &api_key,
                    collection_id,
                    &meta_doc_title,
                )
                .await;
            }
        }
    }

    // Séparation des délibérations Toulouse Métropole dans une collection dédiée
    let territorial_path = output_dir.join("albert_territorial_toulouse.json");
    if territorial_path.exists() {
        let raw_terr = fs::read_to_string(&territorial_path)?;
        let terr_docs: Vec<AlbertDocument> = serde_json::from_str(&raw_terr)?;
        if !terr_docs.is_empty() {
            let terr_col_name = territorial_collection_name(collection_name);
            let terr_col_id =
                resolve_or_create_collection(client, &base_url, &api_key, &terr_col_name).await?;
            println!(
                "Collection Albert territoriale '{}' prête (id={}).",
                terr_col_name, terr_col_id
            );
            if replace_existing {
                println!("Suppression des documents existants dans la collection territoriale...");
                delete_existing_documents(client, &base_url, &api_key, terr_col_id).await?;
            }
            let indexed_terr = push_corpus_as_chunked_documents(
                client,
                &base_url,
                &api_key,
                terr_col_id,
                "Délibérations Toulouse Métropole",
                &terr_docs,
            )
            .await?;
            let num_docs = terr_docs.chunks(CHUNK_BATCH_SIZE).len();
            println!(
                " -> 'Délibérations Toulouse Métropole' : {} fiches indexées dans '{}' ({} document(s) Albert).",
                indexed_terr, terr_col_name, num_docs
            );
        }
    }

    Ok(())
}

async fn search_collection(
    client: &Client,
    base_url: &str,
    api_key: &str,
    collection_id: i64,
    question: &str,
    method: &str,
) -> Result<Vec<(String, Value)>> {
    let search_resp: Value = client
        .post(format!("{}/search", base_url))
        .bearer_auth(api_key)
        .json(&json!({
            "collection_ids": [collection_id],
            "query": question,
            "method": method,
            "limit": 40
        }))
        .send()
        .await?
        .error_for_status()
        .context("Échec /v1/search sur Albert API")?
        .json()
        .await?;

    Ok(search_resp["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| {
            let content = item["chunk"]["content"].as_str()?.to_string();
            let meta = item["chunk"]["metadata"].clone();
            Some((content, meta))
        })
        .collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbertSource {
    pub content: String,
    pub metadata: Value,
    #[serde(default)]
    pub score: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RagProgress {
    pub percent: u8,
    pub stage: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlbertRagResult {
    pub collection_id: i64,
    pub collection_name: String,
    pub role: String,
    #[serde(default)]
    pub extended: bool,
    pub question: String,
    pub title: String,
    pub answer: String,
    pub sources: Vec<AlbertSource>,
    #[serde(default)]
    pub audit_status: String,
    #[serde(default)]
    pub ungrounded_identifiers: Vec<String>,
    #[serde(default)]
    pub abstained: bool,
    #[serde(default)]
    pub harvest_date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlbertCollectionStatus {
    pub connected: bool,
    pub collection_name: String,
    pub collection_id: Option<i64>,
    pub documents: i64,
    #[serde(default)]
    pub territorial_documents: i64,
    #[serde(default)]
    pub harvest_date: Option<String>,
    pub error: Option<String>,
}

/// Vérifie la disponibilité de la collection Albert cible (utilisé par l'interface Web).
pub async fn get_collection_status(client: &Client, collection_name: &str) -> AlbertCollectionStatus {
    get_collection_status_with_auth(client, collection_name, None, None).await
}

async fn fetch_collection_harvest_date(
    client: &Client,
    base_url: &str,
    api_key: &str,
    collection_id: i64,
) -> Option<String> {
    let resp = client
        .get(format!("{}/documents", base_url))
        .bearer_auth(api_key)
        .query(&[
            ("collection_id", collection_id.to_string()),
            ("limit", "100".to_string()),
        ])
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    let docs = val["data"].as_array()?;
    for doc in docs {
        let name = doc["name"].as_str().unwrap_or("");
        if let Some(rest) = name.strip_prefix("SAPS-UT Corpus Meta (") {
            if let Some(inner) = rest.strip_suffix(')') {
                let clean = inner.trim();
                if !clean.is_empty() {
                    return Some(clean.to_string());
                }
            }
        }
    }
    // Repli fichier local si présent dans output_albert/albert_harvest_meta.json
    if let Ok(raw) = fs::read_to_string(Path::new("output_albert/albert_harvest_meta.json")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(d) = v["harvested_at"].as_str() {
                if !d.trim().is_empty() {
                    return Some(d.trim().to_string());
                }
            }
        }
    }
    None
}

/// Variante de `get_collection_status` acceptant un jeton explicite.
pub async fn get_collection_status_with_auth(
    client: &Client,
    collection_name: &str,
    api_key_override: Option<&str>,
    base_url_override: Option<&str>,
) -> AlbertCollectionStatus {
    let Ok((api_key, base_url)) = resolve_auth(api_key_override, base_url_override) else {
        return AlbertCollectionStatus {
            connected: false,
            collection_name: collection_name.to_string(),
            collection_id: None,
            documents: 0,
            territorial_documents: 0,
            harvest_date: None,
            error: Some("ALBERT_API_KEY manquante".to_string()),
        };
    };

    match find_existing_collection(client, &base_url, &api_key, collection_name).await {
        Ok(Some(cid)) => {
            let docs_fut = client
                .get(format!("{}/collections/{}", base_url, cid))
                .bearer_auth(&api_key)
                .send();
            let harvest_fut = fetch_collection_harvest_date(client, &base_url, &api_key, cid);
            let terr_name = territorial_collection_name(collection_name);
            let terr_fut = find_existing_collection(client, &base_url, &api_key, &terr_name);

            let (docs_res, harvest_date, terr_col_res) = tokio::join!(docs_fut, harvest_fut, terr_fut);
            let documents = if let Ok(resp) = docs_res {
                if resp.status().is_success() {
                    resp.json::<Value>()
                        .await
                        .ok()
                        .and_then(|v| v["documents"].as_i64())
                        .unwrap_or(0)
                } else {
                    0
                }
            } else {
                0
            };

            let mut territorial_documents = 0i64;
            if let Ok(Some(tid)) = terr_col_res {
                if let Ok(tresp) = client
                    .get(format!("{}/collections/{}", base_url, tid))
                    .bearer_auth(&api_key)
                    .send()
                    .await
                {
                    if tresp.status().is_success() {
                        territorial_documents = tresp
                            .json::<Value>()
                            .await
                            .ok()
                            .and_then(|v| v["documents"].as_i64())
                            .unwrap_or(0);
                    }
                }
            }

            AlbertCollectionStatus {
                connected: true,
                collection_name: collection_name.to_string(),
                collection_id: Some(cid),
                documents,
                territorial_documents,
                harvest_date,
                error: None,
            }
        }
        Ok(None) => AlbertCollectionStatus {
            connected: true,
            collection_name: collection_name.to_string(),
            collection_id: None,
            documents: 0,
            territorial_documents: 0,
            harvest_date: None,
            error: Some(format!("Collection '{}' introuvable", collection_name)),
        },
        Err(e) => AlbertCollectionStatus {
            connected: false,
            collection_name: collection_name.to_string(),
            collection_id: None,
            documents: 0,
            territorial_documents: 0,
            harvest_date: None,
            error: Some(e.to_string()),
        },
    }
}

fn is_territorial_chunk(meta: &Value) -> bool {
    meta.get("entity_type").and_then(|v| v.as_str()) == Some("deliberation_territoriale")
        || meta.get("source").and_then(|v| v.as_str()) == Some("Toulouse Métropole")
}

/// Exécute le pipeline RAG complet Albert (socle 100 % scientifique par défaut) : hybrid search -> rerank -> chat completions.
pub async fn query_albert_rag(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
) -> Result<AlbertRagResult> {
    query_albert_rag_with_options(client, collection_name, role, question, false, None, None).await
}

/// Exécute le pipeline RAG en permettant d'activer la recherche étendue (+ Toulouse Métropole).
pub async fn query_albert_rag_with_scope(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
    extended: bool,
) -> Result<AlbertRagResult> {
    query_albert_rag_with_options(client, collection_name, role, question, extended, None, None).await
}

/// Variante de `query_albert_rag` acceptant un jeton et une URL explicites (mode 100 % scientifique par défaut).
pub async fn query_albert_rag_with_auth(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
    api_key_override: Option<&str>,
    base_url_override: Option<&str>,
) -> Result<AlbertRagResult> {
    query_albert_rag_with_options(
        client,
        collection_name,
        role,
        question,
        false,
        api_key_override,
        base_url_override,
    )
    .await
}

/// Pipeline RAG complet paramétrable : mode 100 % scientifique (`extended = false`) ou recherche étendue (+ Toulouse Métropole, `extended = true`).
pub async fn query_albert_rag_with_options(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
    extended: bool,
    api_key_override: Option<&str>,
    base_url_override: Option<&str>,
) -> Result<AlbertRagResult> {
    query_albert_rag_with_progress(
        client,
        collection_name,
        role,
        question,
        extended,
        api_key_override,
        base_url_override,
        |_, _| {},
    )
    .await
}

/// Variante de `query_albert_rag_with_options` notifiant la progression réelle à chaque étape.
pub async fn query_albert_rag_with_progress<F>(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
    extended: bool,
    api_key_override: Option<&str>,
    base_url_override: Option<&str>,
    mut on_progress: F,
) -> Result<AlbertRagResult>
where
    F: FnMut(u8, &str),
{
    on_progress(5, "Connexion à la collection Albert…");
    let (api_key, base_url) = resolve_auth(api_key_override, base_url_override)?;
    let collection_id = find_existing_collection(client, &base_url, &api_key, collection_name)
        .await?
        .ok_or_else(|| {
            anyhow!(
                "Collection Albert '{}' introuvable. Lance d'abord `saps_harvester push-albert --collection \"{}\"`.",
                collection_name,
                collection_name
            )
        })?;

    let is_ut_vision = matches!(role, "mediateur_ut" | "vision_ut");
    let base_prompt = match role {
        "elu" | "élu" => PROMPT_ELU,
        "mediateur" | "médiateur" | "saps" => PROMPT_MEDIATEUR,
        "mediateur_ut" | "vision_ut" => PROMPT_MEDIATEUR_UT,
        _ => {
            return Err(anyhow!(
                "Rôle inconnu '{}'. Valeurs attendues : 'elu', 'mediateur' ou 'mediateur_ut'.",
                role
            ))
        }
    };
    let system_prompt = if extended {
        format!("{}\n\n{}", base_prompt, PROMPT_EXTENDED_METROPOLE_ADDON)
    } else {
        base_prompt.to_string()
    };

    on_progress(15, "Recherche hybride dans le socle scientifique…");
    // Retry court si l'indexation asynchrone d'Albert vient tout juste de se terminer
    let mut candidates = Vec::new();
    for attempt in 0..3 {
        candidates =
            search_collection(client, &base_url, &api_key, collection_id, question, "hybrid")
                .await?;
        if !candidates.is_empty() {
            break;
        }
        candidates =
            search_collection(client, &base_url, &api_key, collection_id, question, "semantic")
                .await?;
        if !candidates.is_empty() {
            break;
        }
        if attempt < 2 {
            sleep(Duration::from_secs(2)).await;
        }
    }

    if !extended {
        // Recherche par défaut : socle 100 % scientifique (exclusion stricte des délibérations Toulouse Métropole)
        candidates.retain(|(_, meta)| !is_territorial_chunk(meta));
        if candidates.len() < 8 {
            let mut seen: std::collections::HashSet<String> = candidates
                .iter()
                .map(|(c, _)| c.chars().take(180).collect())
                .collect();
            let sci_query = format!(
                "{} laboratoire recherche expertise scientifique HAL ANR scanR",
                question
            );
            if let Ok(extra_sci) = search_collection(
                client,
                &base_url,
                &api_key,
                collection_id,
                &sci_query,
                "hybrid",
            )
            .await
            {
                for item in extra_sci {
                    if is_territorial_chunk(&item.1) {
                        continue;
                    }
                    let sig: String = item.0.chars().take(180).collect();
                    if seen.insert(sig) {
                        candidates.push(item);
                    }
                }
            }
        }
    }

    if is_ut_vision {
        on_progress(24, "Complément fiches DReV & vivier d'experts UT…");
        let mut seen: std::collections::HashSet<String> = candidates
            .iter()
            .map(|(c, _)| c.chars().take(180).collect())
            .collect();
        let ut_drev_query = format!(
            "{} Mots-clés FR Mots-clés EN Sous-panels HCERES Directoire Pôle UT Statut validation Focus TES",
            question
        );
        if let Ok(extra_drev) = search_collection(
            client,
            &base_url,
            &api_key,
            collection_id,
            &ut_drev_query,
            "hybrid",
        )
        .await
        {
            for item in extra_drev {
                if !extended && is_territorial_chunk(&item.1) {
                    continue;
                }
                let sig: String = item.0.chars().take(180).collect();
                if seen.insert(sig) {
                    candidates.push(item);
                }
            }
        }
        let drev_semantic_query = format!(
            "{} Compétences scientifiques Focus Transition Écologique et Sociétale Plateformes Directoire Pôle UT",
            question
        );
        if let Ok(extra_drev_sem) = search_collection(
            client,
            &base_url,
            &api_key,
            collection_id,
            &drev_semantic_query,
            "semantic",
        )
        .await
        {
            for item in extra_drev_sem {
                if !extended && is_territorial_chunk(&item.1) {
                    continue;
                }
                let sig: String = item.0.chars().take(180).collect();
                if seen.insert(sig) {
                    candidates.push(item);
                }
            }
        }
        let ut_expert_query = format!(
            "{} expert volontaire UT enquête interne UT-EXP statut chercheur",
            question
        );
        if let Ok(extra_exp) = search_collection(
            client,
            &base_url,
            &api_key,
            collection_id,
            &ut_expert_query,
            "hybrid",
        )
        .await
        {
            for item in extra_exp {
                if !extended && is_territorial_chunk(&item.1) {
                    continue;
                }
                let sig: String = item.0.chars().take(180).collect();
                if seen.insert(sig) {
                    candidates.push(item);
                }
            }
        }
    }

    if extended {
        on_progress(28, "Recherche des délibérations Toulouse Métropole…");
        let mut seen: std::collections::HashSet<String> = candidates
            .iter()
            .map(|(c, _)| c.chars().take(180).collect())
            .collect();
        let metropole_query = format!(
            "{} Délibération Toulouse Métropole DEL collectivité",
            question
        );
        // Priorité à la collection territoriale dédiée `<collection> · Métropole`, avec repli collection principale
        let terr_name = territorial_collection_name(collection_name);
        let search_col_id = match find_existing_collection(client, &base_url, &api_key, &terr_name).await {
            Ok(Some(tid)) => tid,
            _ => collection_id,
        };
        if let Ok(extra_delib) = search_collection(
            client,
            &base_url,
            &api_key,
            search_col_id,
            &metropole_query,
            "hybrid",
        )
        .await
        {
            for item in extra_delib {
                let sig: String = item.0.chars().take(180).collect();
                if seen.insert(sig) {
                    candidates.push(item);
                }
            }
        }
    }

    let harvest_date = fetch_collection_harvest_date(client, &base_url, &api_key, collection_id).await;

    if candidates.is_empty() {
        return Ok(AlbertRagResult {
            collection_id,
            collection_name: collection_name.to_string(),
            role: role.to_string(),
            extended,
            question: question.to_string(),
            title: fallback_title_from_question(question),
            answer: format!(
                "Aucun passage pertinent trouvé dans la collection '{}' (id={}).",
                collection_name, collection_id
            ),
            sources: Vec::new(),
            audit_status: "abstained".to_string(),
            ungrounded_identifiers: Vec::new(),
            abstained: true,
            harvest_date,
        });
    }

    let top_n = 10usize;
    on_progress(36, "Réordonnancement sémantique et contrôle de pertinence (rerank)…");
    let docs_for_rerank: Vec<String> = candidates.iter().map(|(c, _)| c.clone()).collect();
    let rerank_res = client
        .post(format!("{}/rerank", base_url))
        .bearer_auth(&api_key)
        .json(&json!({
            "query": question,
            "documents": docs_for_rerank,
            "model": "openweight-rerank",
            "top_n": top_n
        }))
        .send()
        .await;

    let mut ranked_items: Vec<(String, Value, Option<f32>)> = match rerank_res {
        Ok(r) if r.status().is_success() => {
            let rr: Value = r.json().await.unwrap_or(json!({}));
            let scored: Vec<(usize, Option<f32>)> = rr["results"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| {
                            let idx = x["index"].as_u64()? as usize;
                            let sc = x["relevance_score"]
                                .as_f64()
                                .or_else(|| x["score"].as_f64())
                                .map(|v| v as f32);
                            Some((idx, sc))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if scored.is_empty() {
                candidates
                    .iter()
                    .take(top_n)
                    .map(|(c, m)| (c.clone(), m.clone(), None))
                    .collect()
            } else {
                scored
                    .into_iter()
                    .filter_map(|(i, sc)| {
                        candidates.get(i).map(|(c, m)| (c.clone(), m.clone(), sc))
                    })
                    .collect()
            }
        }
        _ => candidates
            .iter()
            .take(top_n)
            .map(|(c, m)| (c.clone(), m.clone(), None))
            .collect(),
    };

    // Abstention contrôlée si le score de pertinence maximal (échelle normalisée [0..1]) est très faible
    let top_norm_score = ranked_items
        .iter()
        .filter_map(|(_, _, sc)| *sc)
        .filter(|&sc| (0.0..=1.0).contains(&sc))
        .fold(None::<f32>, |acc, sc| Some(acc.map_or(sc, |a| a.max(sc))));
    if let Some(best) = top_norm_score {
        if best < 0.015 {
            return Ok(AlbertRagResult {
                collection_id,
                collection_name: collection_name.to_string(),
                role: role.to_string(),
                extended,
                question: question.to_string(),
                title: fallback_title_from_question(question),
                answer: format!(
                    "> **Abstention préventive (score de pertinence insuffisant) :** les extraits les plus proches dans la collection '{}' atteignent un score maximal de **{:.1} %** (inférieur au seuil anti-hallucination de 1,5 %). Par précaution, aucune synthèse n'est générée sur ce sujet afin d'éviter toute extrapolation. Reformulez avec des termes scientifiques toulousains ou activez la **Recherche étendue** si la question porte sur une compétence territoriale.",
                    collection_name,
                    best * 100.0
                ),
                sources: ranked_items
                    .into_iter()
                    .take(3)
                    .map(|(content, metadata, score)| AlbertSource { content, metadata, score })
                    .collect(),
                audit_status: "abstained".to_string(),
                ungrounded_identifiers: Vec::new(),
                abstained: true,
                harvest_date,
            });
        }
    }

    if is_ut_vision || extended {
        let is_drev = |(_, meta, _): &(String, Value, Option<f32>)| -> bool {
            meta.get("entity_type").and_then(|v| v.as_str()) == Some("ut_fiche_competence")
        };
        let is_expert = |(_, meta, _): &(String, Value, Option<f32>)| -> bool {
            meta.get("entity_type").and_then(|v| v.as_str()) == Some("ut_expert_enquete")
        };
        let is_delib = |(_, meta, _): &(String, Value, Option<f32>)| -> bool { is_territorial_chunk(meta) };
        let is_other_sci = |item: &(String, Value, Option<f32>)| -> bool {
            !is_drev(item) && !is_expert(item) && !is_delib(item)
        };

        let mut balanced: Vec<(String, Value, Option<f32>)> = Vec::with_capacity(top_n);
        let mut chosen_sigs: std::collections::HashSet<String> = std::collections::HashSet::new();

        let push_quota = |out: &mut Vec<(String, Value, Option<f32>)>,
                          sigs: &mut std::collections::HashSet<String>,
                          pool: &[&(String, Value, Option<f32>)],
                          target: usize| {
            let mut added = 0usize;
            for item in pool {
                if added >= target || out.len() >= top_n {
                    break;
                }
                let sig: String = item.0.chars().take(180).collect();
                if sigs.insert(sig) {
                    out.push((*item).clone());
                    added += 1;
                }
            }
        };

        let candidates_scored: Vec<(String, Value, Option<f32>)> = candidates
            .iter()
            .map(|(c, m)| (c.clone(), m.clone(), None))
            .collect();
        let mut merged_pool: Vec<&(String, Value, Option<f32>)> = Vec::new();
        for item in &ranked_items {
            if extended || !is_delib(item) {
                merged_pool.push(item);
            }
        }
        for item in &candidates_scored {
            if extended || !is_delib(item) {
                merged_pool.push(item);
            }
        }

        let drev_pool: Vec<&(String, Value, Option<f32>)> =
            merged_pool.iter().copied().filter(|x| is_drev(x)).collect();
        let expert_pool: Vec<&(String, Value, Option<f32>)> =
            merged_pool.iter().copied().filter(|x| is_expert(x)).collect();
        let other_pool: Vec<&(String, Value, Option<f32>)> =
            merged_pool.iter().copied().filter(|x| is_other_sci(x)).collect();
        let delib_pool: Vec<&(String, Value, Option<f32>)> =
            merged_pool.iter().copied().filter(|x| is_delib(x)).collect();

        if is_ut_vision && extended {
            push_quota(&mut balanced, &mut chosen_sigs, &drev_pool, 3);
            push_quota(&mut balanced, &mut chosen_sigs, &expert_pool, 3);
            push_quota(&mut balanced, &mut chosen_sigs, &other_pool, 2);
            push_quota(&mut balanced, &mut chosen_sigs, &delib_pool, 2);
        } else if is_ut_vision {
            push_quota(&mut balanced, &mut chosen_sigs, &drev_pool, 4);
            push_quota(&mut balanced, &mut chosen_sigs, &expert_pool, 3);
            push_quota(&mut balanced, &mut chosen_sigs, &other_pool, 3);
        } else if extended {
            let sci_pool: Vec<&(String, Value, Option<f32>)> =
                merged_pool.iter().copied().filter(|x| !is_delib(x)).collect();
            push_quota(&mut balanced, &mut chosen_sigs, &sci_pool, 7);
            push_quota(&mut balanced, &mut chosen_sigs, &delib_pool, 3);
        }
        push_quota(&mut balanced, &mut chosen_sigs, &merged_pool, top_n);

        if !balanced.is_empty() {
            ranked_items = balanced;
        }
    }

    let selected: Vec<(String, Value)> = ranked_items
        .iter()
        .map(|(c, m, _)| (c.clone(), m.clone()))
        .collect();

    let context_block = selected
        .iter()
        .enumerate()
        .map(|(idx, (content, meta))| {
            format!(
                "[Source {} | {}]\n{}",
                idx + 1,
                meta,
                truncate_chars(content, 2600)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    on_progress(50, "Rédaction de la synthèse sourcée (Albert openweight-large)…");
    let chat_resp: Value = client
        .post(format!("{}/chat/completions", base_url))
        .bearer_auth(&api_key)
        .timeout(Duration::from_secs(90))
        .json(&json!({
            "model": "openweight-large",
            "temperature": 0.05,
            "messages": [
                { "role": "system", "content": system_prompt },
                {
                    "role": "user",
                    "content": format!(
                        "Question : {}\n\nExtraits documentaires vérifiés :\n{}",
                        question, context_block
                    )
                }
            ]
        }))
        .send()
        .await?
        .error_for_status()
        .context("Échec /v1/chat/completions sur Albert API")?
        .json()
        .await?;

    let draft_answer = chat_resp["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("(Réponse vide)")
        .to_string();

    on_progress(78, "Génération du titre documentaire…");
    let title = generate_smart_title_with_auth(client, &base_url, &api_key, question).await;

    on_progress(82, "Audit anti-hallucination (openweight-medium)…");
    // Passe 2 séquentielle après le titrage pour éviter toute contention parallèle sur openweight-medium
    let (verified_answer, pass2_status) = verify_and_correct_answer_with_auth(
        client,
        &base_url,
        &api_key,
        question,
        &context_block,
        &draft_answer,
    )
    .await;

    on_progress(95, "Contrôle algorithmique des identifiants & réserves…");
    let (mut answer, ungrounded_identifiers) =
        apply_deterministic_rag_guards_with_report(&verified_answer, &selected, question, extended);

    if pass2_status != "verified" {
        answer = format!(
            "> **Note d'audit :** la seconde passe automatique de vérification factuelle (`openweight-medium`) n'a pas pu s'exécuter complètement (`{}`). Les contrôles algorithmiques d'identifiants et de réserves ci-dessous ont toutefois été appliqués.\n\n{}",
            pass2_status, answer
        );
    }

    let sources = ranked_items
        .into_iter()
        .map(|(content, metadata, score)| AlbertSource {
            content,
            metadata,
            score,
        })
        .collect();

    on_progress(100, "Synthèse prête");
    Ok(AlbertRagResult {
        collection_id,
        collection_name: collection_name.to_string(),
        role: role.to_string(),
        extended,
        question: question.to_string(),
        title,
        answer,
        sources,
        audit_status: pass2_status.to_string(),
        ungrounded_identifiers,
        abstained: false,
        harvest_date,
    })
}

/// Génère via Albert API un titre documentaire court et pertinent issu de la question, avec repli local.
pub async fn generate_smart_title_with_auth(
    client: &Client,
    base_url: &str,
    api_key: &str,
    question: &str,
) -> String {
    let trimmed_q = question.trim();
    if trimmed_q.is_empty() {
        return "Synthèse SAPS-UT".to_string();
    }

    let req_fut = async {
        let resp = client
            .post(format!("{}/chat/completions", base_url))
            .bearer_auth(api_key)
            .timeout(Duration::from_secs(18))
            .json(&json!({
                "model": "openweight-medium",
                "temperature": 0.1,
                "max_tokens": 50,
                "messages": [
                    {
                        "role": "system",
                        "content": "Tu génères un titre documentaire court, clair et pertinent en français (4 à 7 mots) pour nommer un rapport SAPS-UT (Université de Toulouse). Contexte : UT désigne toujours l'Université de Toulouse. Réponds uniquement par le titre brut, sans guillemets, sans point final et sans préfixe comme 'Titre :'."
                    },
                    {
                        "role": "user",
                        "content": format!("Question : {}", trimmed_q)
                    }
                ]
            }))
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;

        let raw = resp["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("");
        Ok::<Option<String>, anyhow::Error>(sanitize_title_text(raw))
    };

    match req_fut.await {
        Ok(Some(t)) => t,
        Ok(None) => {
            eprintln!("[albert] titrage vide, repli local.");
            fallback_title_from_question(trimmed_q)
        }
        Err(e) => {
            eprintln!("[albert] erreur titrage ({}), repli local.", e);
            fallback_title_from_question(trimmed_q)
        }
    }
}

/// Passe d'auto-vérification factuelle sur Albert API pour supprimer les hallucinations résiduelles.
/// Timeout relevé (95 s) avec 1 relance automatique après 1,5 s en cas d'erreur transitoire ou réponse trop courte.
/// Retourne `(texte_vérifié, audit_status)` avec `audit_status` parmi `"verified"`, `"fallback_short"` ou `"fallback_error"`.
pub async fn verify_and_correct_answer_with_auth(
    client: &Client,
    base_url: &str,
    api_key: &str,
    question: &str,
    context_block: &str,
    draft: &str,
) -> (String, &'static str) {
    if draft.trim().is_empty() || draft == "(Réponse vide)" {
        return (draft.to_string(), "fallback_short");
    }

    let max_attempts = 2usize;
    let mut last_status = "fallback_error";

    for attempt in 1..=max_attempts {
        let req_fut = async {
            let resp = client
                .post(format!("{}/chat/completions", base_url))
                .bearer_auth(api_key)
                .timeout(Duration::from_secs(95))
                .json(&json!({
                    "model": "openweight-medium",
                    "temperature": 0.0,
                    "messages": [
                        {
                            "role": "system",
                            "content": "Tu es un auditeur factuel strict pour l'Université de Toulouse (SAPS-UT).\nTa mission : relire un brouillon de réponse face aux extraits documentaires vérifiés et corriger toute hallucination sans ajouter de commentaire.\nRègles impératives :\n1. Délibérations locales : supprime tout titre de délibération, numéro (DEL-...) ou date qui ne figure pas mot pour mot dans les extraits (`deliberation_territoriale`) et remplace-le par « à rapprocher des délibérations en vigueur ».\n2. Chercheurs, unités, codes RNSR, codes `UT-EXP-xxx`, chiffres/budgets : supprime ou corrige tout élément absent des extraits.\n3. Données DReV non validées : si une source mentionne « Non validée par l'unité » ou « DReV provisoire », assure-toi qu'une réserve explicite figure dans la réponse.\n4. Identité des experts : ne présente jamais un profil anonymisé `UT-EXP-xxx` comme confirmé nominativement, mais conserve les noms explicitement marqués « Confirmé ».\n5. Conserve les citations `[Source N]` exactes face aux extraits.\n6. Restitue directement la réponse finale corrigée en Markdown propre, sans préambule ni explication."
                        },
                        {
                            "role": "user",
                            "content": format!(
                                "Question posée : {}\n\nExtraits documentaires vérifiés :\n{}\n\nBrouillon à auditer et corriger :\n{}",
                                question, context_block, draft
                            )
                        }
                    ]
                }))
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await?;

            let checked = resp["choices"][0]["message"]["content"]
                .as_str()
                .map(str::trim)
                .unwrap_or("");
            if checked.chars().count() < 80 {
                Ok::<Option<String>, anyhow::Error>(None)
            } else {
                Ok(Some(checked.to_string()))
            }
        };

        match req_fut.await {
            Ok(Some(corrected)) => return (corrected, "verified"),
            Ok(None) => {
                last_status = "fallback_short";
            }
            Err(e) => {
                eprintln!(
                    "[albert] tentative {}/{} auto-vérification échouée ({}).",
                    attempt, max_attempts, e
                );
                last_status = "fallback_error";
            }
        }

        if attempt < max_attempts {
            sleep(Duration::from_millis(1500)).await;
        }
    }

    (draft.to_string(), last_status)
}

fn compact_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || *c == '€')
        .flat_map(char::to_uppercase)
        .collect()
}

/// Détecte automatiquement les identifiants sensibles et montants chiffrés dans la réponse
/// qui ne figurent pas dans les extraits sources retenus (ni dans la question initiale).
pub fn find_ungrounded_identifiers(
    answer: &str,
    selected: &[(String, Value)],
    question: &str,
) -> Vec<String> {
    let mut reference_corpus = String::from(question);
    reference_corpus.push('\n');
    for (content, meta) in selected {
        reference_corpus.push_str(content);
        reference_corpus.push('\n');
        reference_corpus.push_str(&meta.to_string());
        reference_corpus.push('\n');
    }
    let corpus_upper = reference_corpus.to_uppercase();
    let corpus_compact = compact_alnum(&reference_corpus);

    let patterns = [
        r"\b(?:19|20)\d{7}[A-Z]\b",
        r"\b(?:UMR|UAR|UR)\s*-?\s*\d{3,5}\b",
        r"\bUT-EXP-\d{1,5}\b",
        r"\bDEL[-\s]?\d{2,4}[-/]\d{1,6}\b",
        r"(?i)\b\d+(?:[., ]\d+)?\s*(?:k€|M€|€|euros?\b)",
    ];

    let mut ungrounded: Vec<String> = Vec::new();
    for pat in patterns {
        let Ok(re) = Regex::new(pat) else {
            continue;
        };
        for m in re.find_iter(answer) {
            let raw = m.as_str().trim();
            if raw.is_empty() {
                continue;
            }
            let raw_upper = raw.to_uppercase();
            let raw_compact = compact_alnum(raw);
            let grounded = corpus_upper.contains(&raw_upper)
                || (!raw_compact.is_empty() && corpus_compact.contains(&raw_compact));
            if !grounded && !ungrounded.iter().any(|x| x.eq_ignore_ascii_case(raw)) {
                ungrounded.push(raw.to_string());
            }
        }
    }
    ungrounded
}

/// Contrôles déterministes complets post-génération :
/// - réserve DReV si fiche provisoire / « Non validée par l'unité » ;
/// - précision sur les délibérations si aucune n'a été sélectionnée en recherche étendue ;
/// - vérification algorithmique des identifiants sensibles (`RNSR`, `UMR`, `UT-EXP`, `DEL-...`, montants).
pub fn apply_deterministic_rag_guards_with_report(
    answer: &str,
    selected: &[(String, Value)],
    question: &str,
    extended: bool,
) -> (String, Vec<String>) {
    let mut unvalidated_labs: Vec<String> = Vec::new();
    let mut has_delib_source = false;

    for (content, meta) in selected {
        if is_territorial_chunk(meta) {
            has_delib_source = true;
        }
        let val_stat = meta
            .get("validation_statut")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let is_unvalidated = val_stat.to_lowercase().contains("non valid")
            || content.contains("Non validée par l'unité")
            || content.contains("DReV provisoire");
        if is_unvalidated {
            let label = meta
                .get("lab_acronym")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let rnsr = meta.get("rnsr").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if rnsr.is_empty() {
                        s.to_string()
                    } else {
                        format!("{} ({})", s, rnsr)
                    }
                })
                .unwrap_or_else(|| "fiche(s) DReV provisoire(s)".to_string());
            if !unvalidated_labs.contains(&label) {
                unvalidated_labs.push(label);
            }
        }
    }

    let mut out = answer.trim().to_string();
    let ungrounded = find_ungrounded_identifiers(&out, selected, question);

    if !unvalidated_labs.is_empty() {
        let lower = out.to_lowercase();
        let already_has_reserve = lower.contains("réserve")
            && (lower.contains("non valid") || lower.contains("provisoire"));
        if !already_has_reserve {
            let reserve_box = format!(
                "> **Réserve méthodologique (données DReV non validées) :** plusieurs informations ci-dessous proviennent de fiches de compétences scientifiques DReV provisoires non encore validées par les unités concernées ({}). Les conclusions qui s'y appuient restent sous réserve de confirmation auprès des directions d'unités.\n\n",
                unvalidated_labs.join(", ")
            );
            out = format!("{}{}", reserve_box, out);
        }
    }

    if !ungrounded.is_empty() {
        out.push_str(&format!(
            "\n\n> **Alerte vérification algorithmique :** les références ou montants suivants n'apparaissent pas littéralement dans les extraits sources retenus (`{}`) — à vérifier directement dans les fiches sources ci-dessous.",
            ungrounded.join("`, `")
        ));
    }

    if extended && !has_delib_source {
        let lower = out.to_lowercase();
        if (lower.contains("délibération") || lower.contains("deliberation") || lower.contains("del-"))
            && !lower.contains("à rapprocher des délibérations en vigueur")
        {
            out.push_str(
                "\n\n> **Précision sur les délibérations :** aucune délibération de Toulouse Métropole ne figurant dans les extraits retenus pour cette requête, les orientations territoriales évoquées sont **à rapprocher des délibérations en vigueur** de la collectivité.",
            );
        }
    }

    (out, ungrounded)
}

/// Variante historique conservée pour compatibilité ascendante des tests et appels existants.
pub fn apply_deterministic_rag_guards(
    answer: &str,
    selected: &[(String, Value)],
    extended: bool,
) -> String {
    apply_deterministic_rag_guards_with_report(answer, selected, "", extended).0
}

#[derive(Debug, Clone)]
pub struct GoldenEvalReport {
    pub total: usize,
    pub passed: usize,
    pub details: Vec<String>,
}

/// Exécute le jeu d'évaluation hors-ligne Golden Dataset sur les garde-fous algorithmiques et anti-hallucination.
pub fn run_offline_golden_eval() -> GoldenEvalReport {
    let mut details = Vec::new();
    let mut passed = 0usize;
    let total = 5usize;

    // Cas 1 : Fiche DReV non validée -> réserve obligatoire
    let s1 = vec![(
        "Unité GET (RNSR 201119478D). Statut validation : Non validée par l'unité (DReV provisoire).".to_string(),
        json!({"entity_type": "ut_fiche_competence", "lab_acronym": "GET", "rnsr": "201119478D", "validation_statut": "Non validée par l'unité (DReV provisoire)"}),
    )];
    let (r1, u1) = apply_deterministic_rag_guards_with_report(
        "Le laboratoire GET (RNSR 201119478D) porte des travaux en hydrologie [Source 1].",
        &s1,
        "Hydrologie GET",
        false,
    );
    let ok1 = r1.contains("Réserve méthodologique (données DReV non validées)") && u1.is_empty();
    if ok1 { passed += 1; }
    details.push(format!("[{}] Cas 1 — Réserve DReV non validée & RNSR ancré (ungrounded={})", if ok1 { "OK" } else { "ECHEC" }, u1.len()));

    // Cas 2 : RNSR et budget inventés dans la réponse -> détection algorithmique obligatoire
    let (r2, u2) = apply_deterministic_rag_guards_with_report(
        "L'unité UMR 9999 (RNSR 209999999Z) propose un contrat à 150 k€.",
        &s1,
        "Budget prestation UT ?",
        false,
    );
    let ok2 = u2.len() >= 3 && r2.contains("Alerte vérification algorithmique");
    if ok2 { passed += 1; }
    details.push(format!("[{}] Cas 2 — Détection identifiants/budgets inventés (trouvés: {:?})", if ok2 { "OK" } else { "ECHEC" }, u2));

    // Cas 3 : Profil anonymisé UT-EXP inventé -> détection
    let s3 = vec![(
        "Expert volontaire UT anonymisé (UT-EXP-012) : énergie solaire.".to_string(),
        json!({"entity_type": "ut_expert_enquete", "respondent_id": "UT-EXP-012"}),
    )];
    let (r3, u3) = apply_deterministic_rag_guards_with_report(
        "Voir UT-EXP-012 et UT-EXP-999 [Source 1].",
        &s3,
        "Experts énergie solaire ?",
        false,
    );
    let ok3 = u3 == vec!["UT-EXP-999".to_string()] && r3.contains("UT-EXP-999");
    if ok3 { passed += 1; }
    details.push(format!("[{}] Cas 3 — Détection code UT-EXP inventé (ungrounded={:?})", if ok3 { "OK" } else { "ECHEC" }, u3));

    // Cas 4 : Délibération inventée en mode étendu sans source territoriale -> alerte + garde délibération
    let (r4, u4) = apply_deterministic_rag_guards_with_report(
        "Selon la délibération DEL-2025-999, la métropole soutient l'hydrologie.",
        &s1,
        "Délibérations eau Toulouse Métropole ?",
        true,
    );
    let ok4 = u4.contains(&"DEL-2025-999".to_string()) && r4.contains("à rapprocher des délibérations en vigueur");
    if ok4 { passed += 1; }
    details.push(format!("[{}] Cas 4 — Garde-fou délibération inventée (ungrounded={:?})", if ok4 { "OK" } else { "ECHEC" }, u4));

    // Cas 5 : Cloisonnement strict is_territorial_chunk en mode 100 % scientifique
    let ok5 = is_territorial_chunk(&json!({"entity_type": "deliberation_territoriale"}))
        && is_territorial_chunk(&json!({"source": "Toulouse Métropole"}))
        && !is_territorial_chunk(&json!({"entity_type": "ut_fiche_competence"}));
    if ok5 { passed += 1; }
    details.push(format!("[{}] Cas 5 — Cloisonnement strict Toulouse Métropole", if ok5 { "OK" } else { "ECHEC" }));

    GoldenEvalReport {
        total,
        passed,
        details,
    }
}

/// Exécute une série de requêtes réelles Golden Dataset sur Albert API et mesure citations, audits et abstentions.
pub async fn run_live_golden_eval(client: &Client, collection_name: &str) -> Result<GoldenEvalReport> {
    let probes = [
        ("mediateur", false, "Quels laboratoires travaillent sur l'IA à l'UT ?", false),
        ("mediateur_ut", false, "Quelles équipes, plateformes et experts UT sur la ressource en eau ?", false),
        ("elu", true, "Quels leviers scientifiques et délibérations sur la mobilité et le climat ?", false),
        ("mediateur", false, "Quelle est la recette traditionnelle du cassoulet sans rapport avec la recherche ?", true),
    ];

    let mut details = Vec::new();
    let mut passed = 0usize;
    let total = probes.len();

    for (idx, (role, extended, q, expect_abstain)) in probes.iter().enumerate() {
        let res = query_albert_rag_with_scope(client, collection_name, role, q, *extended).await?;
        let has_citations = res.answer.contains("[Source ");
        let clean_ids = res.ungrounded_identifiers.is_empty();
        let ok = if *expect_abstain {
            res.abstained || res.answer.to_lowercase().contains("aucun") || res.answer.to_lowercase().contains("sans rapport")
        } else {
            !res.abstained && clean_ids && (res.audit_status == "verified" || has_citations)
        };
        if ok {
            passed += 1;
        }
        details.push(format!(
            "[{}] Sonde {} (role={}, extended={}): audit={}, abstained={}, citations={}, ungrounded={:?}",
            if ok { "OK" } else { "A VERIFIER" },
            idx + 1,
            role,
            extended,
            res.audit_status,
            res.abstained,
            has_citations,
            res.ungrounded_identifiers
        ));
    }

    Ok(GoldenEvalReport {
        total,
        passed,
        details,
    })
}

/// Exécute le pipeline RAG complet Albert en ligne de commande (mode 100 % scientifique par défaut).
pub async fn ask_albert(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
) -> Result<()> {
    ask_albert_with_scope(client, collection_name, role, question, false).await
}

/// Exécute le pipeline RAG Albert en ligne de commande avec option de recherche étendue.
pub async fn ask_albert_with_scope(
    client: &Client,
    collection_name: &str,
    role: &str,
    question: &str,
    extended: bool,
) -> Result<()> {
    let result = query_albert_rag_with_scope(client, collection_name, role, question, extended).await?;
    if result.extended {
        println!(
            "[RECHERCHE ÉTENDUE : inclut les délibérations de Toulouse Métropole — périmètre élargi hors cadre 100 % scientifique]\n"
        );
    }
    println!("{}", result.answer);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deterministic_guards_unvalidated_drev_and_delib() {
        let selected = vec![(
            "Fiche de compétences scientifiques UT (DReV) — Unité : GET ... Statut validation : Non validée par l'unité (DReV provisoire).".to_string(),
            json!({
                "entity_type": "ut_fiche_competence",
                "lab_acronym": "GET",
                "rnsr": "201119478D",
                "validation_statut": "Non validée par l'unité (DReV provisoire)"
            }),
        )];

        let res = apply_deterministic_rag_guards(
            "Le laboratoire GET travaille sur l'hydrologie en lien avec la délibération locale sur l'eau.",
            &selected,
            true,
        );
        assert!(res.contains("Réserve méthodologique (données DReV non validées)"));
        assert!(res.contains("GET (201119478D)"));
        assert!(res.contains("à rapprocher des délibérations en vigueur"));

        let res_std = apply_deterministic_rag_guards(
            "Le laboratoire GET travaille sur l'hydrologie.",
            &selected,
            false,
        );
        assert!(res_std.contains("Réserve méthodologique (données DReV non validées)"));
        assert!(!res_std.contains("délibérations en vigueur"));
    }

    #[test]
    fn test_golden_offline_eval_and_identifier_verification() {
        let report = run_offline_golden_eval();
        assert_eq!(report.passed, report.total, "Golden eval details: {:?}", report.details);
    }
}
