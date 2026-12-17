use crate::albert::{AlbertSource, ContactEntry};
use crate::updater::{APP_DATE, APP_VERSION};
use anyhow::Result;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use regex::Regex;
use serde::Deserialize;
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const EXPORT_ORG_FOOTER: &str = "SAPS Université de Toulouse";
const UT_LOGO_PNG: &[u8] = include_bytes!("../ui/ut-logo.png");
const RELIABILITY_PRECAUTION_TITLE: &str =
    "Fiabilité et précautions anti-hallucination";

fn reliability_precaution_text(extended: bool) -> &'static str {
    if extended {
        "Cette synthèse a été générée en Recherche étendue (socle scientifique complété par les délibérations administratives de Toulouse Métropole). Sa rédaction est contrainte par une température faible (0,05), une seconde passe d'audit indépendant (openweight-medium à température 0,0) qui confronte chaque affirmation aux extraits retenus, ainsi que des garde-fous déterministes signalant les fiches DReV non validées et distinguant les actes locaux des travaux scientifiques. Toutes les sources exploitées sont tracées ci-après."
    } else {
        "Cette synthèse s'appuie par défaut sur un socle 100 % scientifique (AureHAL, HAL, ANR SAPS, scanR, et données UT en mode Vision UT), sans délibérations territoriales. Sa rédaction est contrainte par une température faible (0,05), une seconde passe d'audit indépendant (openweight-medium à température 0,0) qui confronte chaque affirmation aux extraits retenus, ainsi que des garde-fous déterministes signalant automatiquement les fiches DReV provisoires ou non validées. Toutes les sources exploitées sont tracées ci-après."
    }
}

fn audit_status_label(status: Option<&str>) -> &'static str {
    match status.unwrap_or("verified") {
        "verified" | "" => "Vérifié (passe 2 openweight-medium réussie)",
        "abstained" => "Abstention préventive (pertinence insuffisante)",
        "fallback_short" => "Audit abrégé (repli sur brouillon contrôlé)",
        "fallback_error" => "Audit passe 2 indisponible (contrôle algorithmique actif)",
        _ => "Contrôlé",
    }
}

fn reliability_precaution_summary(payload: &ExportPayload) -> String {
    let mut parts = vec![reliability_precaution_text(payload.extended).to_string()];
    parts.push(format!(
        "Statut d'audit : {}.",
        audit_status_label(payload.audit_status.as_deref())
    ));
    if let Some(ref d) = payload.harvest_date {
        if !d.trim().is_empty() {
            parts.push(format!("Corpus moissonné le {}.", d.trim()));
        }
    }
    if !payload.ungrounded_identifiers.is_empty() {
        parts.push(format!(
            "Attention : identifiant(s)/montant(s) signalé(s) pour vérification manuelle ({}).",
            payload.ungrounded_identifiers.join(", ")
        ));
    }
    parts.join(" ")
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExportPayload {
    pub role: String,
    pub collection_name: String,
    #[serde(default)]
    pub collection_id: i64,
    #[serde(default)]
    pub extended: bool,
    pub question: String,
    #[serde(default)]
    pub title: Option<String>,
    pub answer: String,
    #[serde(default)]
    pub sources: Vec<AlbertSource>,
    #[serde(default)]
    pub contacts: Vec<ContactEntry>,
    #[serde(default)]
    pub audit_status: Option<String>,
    #[serde(default)]
    pub ungrounded_identifiers: Vec<String>,
    #[serde(default)]
    pub harvest_date: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Odt,
    Pdf,
}

impl ExportFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "odt" => Some(Self::Odt),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Odt => "odt",
            Self::Pdf => "pdf",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Markdown => "text/markdown; charset=utf-8",
            Self::Odt => "application/vnd.oasis.opendocument.text",
            Self::Pdf => "application/pdf",
        }
    }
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

fn ascii_tokens(text: &str) -> Vec<String> {
    let composed = compose_nfd_latin_accents(text);
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in composed.chars() {
        if let Some(folded) = fold_char_ascii(ch) {
            current.push_str(folded);
        } else if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn is_french_question_stopword(tok: &str) -> bool {
    matches!(
        tok,
        "l" | "d"
            | "s"
            | "n"
            | "c"
            | "j"
            | "m"
            | "t"
            | "qu"
            | "le"
            | "la"
            | "les"
            | "un"
            | "une"
            | "des"
            | "du"
            | "de"
            | "au"
            | "aux"
            | "a"
            | "en"
            | "dans"
            | "sur"
            | "sous"
            | "par"
            | "pour"
            | "avec"
            | "vers"
            | "chez"
            | "entre"
            | "et"
            | "ou"
            | "ni"
            | "mais"
            | "donc"
            | "or"
            | "car"
            | "ne"
            | "pas"
            | "plus"
            | "quel"
            | "quels"
            | "quelle"
            | "quelles"
            | "qui"
            | "quoi"
            | "que"
            | "comment"
            | "pourquoi"
            | "combien"
            | "quand"
            | "il"
            | "elle"
            | "ils"
            | "elles"
            | "on"
            | "nous"
            | "vous"
            | "ce"
            | "cet"
            | "cette"
            | "ces"
            | "se"
            | "sa"
            | "son"
            | "ses"
            | "leur"
            | "leurs"
            | "mon"
            | "ma"
            | "mes"
            | "notre"
            | "nos"
            | "votre"
            | "vos"
            | "y"
            | "est"
            | "sont"
            | "etre"
            | "avoir"
            | "ai"
            | "as"
            | "ont"
            | "peut"
            | "peuvent"
            | "faut"
            | "fait"
            | "font"
            | "travaille"
            | "travaillent"
            | "porte"
            | "portent"
            | "concerne"
            | "concernent"
            | "presente"
            | "presentent"
            | "existe"
            | "existent"
            | "existant"
            | "existants"
            | "existantes"
            | "donne"
            | "donner"
            | "liste"
            | "lister"
            | "identifie"
            | "identifier"
            | "indique"
            | "indiquer"
            | "propose"
            | "proposer"
            | "croiser"
            | "quelque"
            | "quelques"
            | "tout"
            | "tous"
            | "toute"
            | "toutes"
            | "tres"
            | "bien"
            | "faire"
    )
}

/// Génère un slug ASCII court, lisible et représentatif du sujet de la question.
pub fn suggest_export_slug(question: &str) -> String {
    const MAX_SLUG_LEN: usize = 42;
    const MAX_WORDS: usize = 6;

    let raw_tokens = ascii_tokens(question);
    let mut selected: Vec<String> = Vec::new();
    for tok in &raw_tokens {
        if tok.len() >= 2
            && tok != "ut"
            && !is_french_question_stopword(tok)
            && !selected.contains(tok)
        {
            selected.push(tok.clone());
        }
    }
    if selected.is_empty() {
        for tok in &raw_tokens {
            if tok.len() >= 2 && !selected.contains(tok) {
                selected.push(tok.clone());
            }
        }
    }
    if selected.is_empty() {
        return "synthese".to_string();
    }

    let mut slug = String::new();
    for (idx, word) in selected.into_iter().take(MAX_WORDS).enumerate() {
        if idx == 0 {
            if word.len() > MAX_SLUG_LEN {
                return word[..MAX_SLUG_LEN].to_string();
            }
            slug.push_str(&word);
        } else if slug.len() + 1 + word.len() <= MAX_SLUG_LEN {
            slug.push('-');
            slug.push_str(&word);
        } else {
            break;
        }
    }

    if slug.is_empty() {
        "synthese".to_string()
    } else {
        slug.strip_suffix("-sans").unwrap_or(&slug).to_string()
    }
}

/// Nettoie un titre généré (par LLM ou utilisateur) : 1ère ligne sans guillemets, préfixes ni ponctuation finale.
pub fn sanitize_title_text(raw: &str) -> Option<String> {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?;

    let mut s = first_line
        .trim_start_matches(|c: char| matches!(c, '#' | '-' | '*' | '>' | ' '))
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '«' | '»' | '`'))
        .trim()
        .to_string();

    for prefix in [
        "Titre court :",
        "Titre court:",
        "Titre :",
        "Titre:",
        "Synthèse :",
        "Synthèse:",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        } else if s.to_lowercase().starts_with(&prefix.to_lowercase()) {
            s = s[prefix.len()..].trim().to_string();
        }
    }

    s = s
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '«' | '»' | '`'))
        .trim_end_matches(|c: char| matches!(c, '.' | ':' | ';' | '?' | '!' | ' '))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    if s.chars().count() < 3 {
        return None;
    }

    const MAX_TITLE_CHARS: usize = 92;
    if s.chars().count() > MAX_TITLE_CHARS {
        let mut clipped = String::new();
        for w in s.split_whitespace() {
            if clipped.is_empty() {
                clipped = w.chars().take(MAX_TITLE_CHARS).collect();
            } else if clipped.chars().count() + 1 + w.chars().count() <= MAX_TITLE_CHARS {
                clipped.push(' ');
                clipped.push_str(w);
            } else {
                break;
            }
        }
        s = clipped;
    }

    Some(s)
}

/// Construit un titre lisible de repli à partir des mots-clés de la question si Albert API est indisponible.
pub fn fallback_title_from_question(question: &str) -> String {
    let mut kept = Vec::new();
    for raw_word in question.split_whitespace() {
        let cleaned = raw_word.trim_matches(|c: char| !c.is_alphanumeric() && fold_char_ascii(c).is_none());
        if cleaned.is_empty() {
            continue;
        }
        let toks = ascii_tokens(cleaned);
        let meaningful = toks
            .iter()
            .any(|t| t.len() >= 2 && !is_french_question_stopword(t));
        if meaningful {
            // Pour "l'IA" ou "d'eau", retirer l'élision initiale
            let display = if let Some((_, tail)) = cleaned.split_once(['\'', '’']) {
                if tail.len() >= 2 { tail } else { cleaned }
            } else {
                cleaned
            };
            kept.push(display.to_string());
        }
        if kept.len() >= 7 {
            break;
        }
    }

    if kept.is_empty() {
        return sanitize_title_text(question)
            .unwrap_or_else(|| "Synthèse SAPS-UT".to_string());
    }

    let joined = kept.join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Synthèse SAPS-UT".to_string(),
    }
}

/// Retourne le titre documentaire retenu (titre Albert s'il est présent, sinon repli sur la question).
pub fn resolve_document_title(payload: &ExportPayload) -> String {
    payload
        .title
        .as_deref()
        .and_then(sanitize_title_text)
        .unwrap_or_else(|| fallback_title_from_question(&payload.question))
}

fn role_filename_suffix(role: &str) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "elu" | "élu" => "elu",
        "mediateur_ut" | "vision_ut" => "mediateur-ut",
        _ => "mediateur",
    }
}

/// Propose un nom de fichier court et pertinent issu du titre, suffixé par -elu, -mediateur ou -mediateur-ut (et -etendu en recherche étendue).
pub fn suggest_export_filename(payload: &ExportPayload, fmt: ExportFormat) -> String {
    let source = payload
        .title
        .as_deref()
        .and_then(sanitize_title_text)
        .unwrap_or_else(|| payload.question.clone());
    let slug = suggest_export_slug(&source);
    let role_suffix = role_filename_suffix(&payload.role);
    let ext_suffix = if payload.extended { "-etendu" } else { "" };
    format!(
        "saps-ut-{}-{}{}.{}",
        slug,
        role_suffix,
        ext_suffix,
        fmt.extension()
    )
}

#[derive(Debug, Clone)]
enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    BulletList(Vec<String>),
    OrderedList(Vec<String>),
    Blockquote(String),
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    HorizontalRule,
}

#[derive(Debug, Clone)]
enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    Code(String),
}

fn role_label(role: &str) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "elu" | "élu" => "Vue Élu / Décideur",
        "mediateur_ut" | "vision_ut" => "Médiateur · Vision UT",
        _ => "Vue Médiateur SAPS",
    }
}

fn is_table_sep(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    trimmed
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_table_cells(line: &str) -> Vec<String> {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('|') {
        s = rest;
    }
    s.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_bullet_line(trimmed: &str) -> Option<&str> {
    for prefix in ["- ", "* ", "• "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some(rest.trim());
        }
    }
    None
}

fn is_ordered_line(trimmed: &str) -> Option<&str> {
    let bytes = trimmed.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx > 0 && idx + 1 < bytes.len() && bytes[idx] == b'.' && bytes[idx + 1] == b' ' {
        return Some(trimmed[idx + 2..].trim());
    }
    None
}

fn parse_markdown_blocks(md: &str) -> Vec<MdBlock> {
    let normalized = md.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed.chars().all(|c| c == '-') && trimmed.len() >= 3
            || trimmed.chars().all(|c| c == '*') && trimmed.len() >= 3
        {
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }
        if let Some(hashes) = trimmed.split_whitespace().next() {
            if !hashes.is_empty() && hashes.len() <= 4 && hashes.chars().all(|c| c == '#') {
                let rest = trimmed[hashes.len()..].trim();
                if !rest.is_empty() {
                    blocks.push(MdBlock::Heading {
                        level: hashes.len() as u8,
                        text: rest.to_string(),
                    });
                    i += 1;
                    continue;
                }
            }
        }
        if trimmed.contains('|') && i + 1 < lines.len() && is_table_sep(lines[i + 1]) {
            let headers = split_table_cells(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') {
                rows.push(split_table_cells(lines[i]));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }
        if trimmed.starts_with('>') {
            let mut q = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                q.push(lines[i].trim().trim_start_matches('>').trim().to_string());
                i += 1;
            }
            blocks.push(MdBlock::Blockquote(q.join(" ")));
            continue;
        }
        if is_bullet_line(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = is_bullet_line(lines[i].trim()) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::BulletList(items));
            continue;
        }
        if is_ordered_line(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = is_ordered_line(lines[i].trim()) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::OrderedList(items));
            continue;
        }

        let mut para = Vec::new();
        while i < lines.len() {
            let cur = lines[i].trim();
            if cur.is_empty()
                || cur.starts_with('#')
                || cur.starts_with('>')
                || is_bullet_line(cur).is_some()
                || is_ordered_line(cur).is_some()
                || (cur.contains('|') && i + 1 < lines.len() && is_table_sep(lines[i + 1]))
            {
                break;
            }
            para.push(cur.to_string());
            i += 1;
        }
        if !para.is_empty() {
            blocks.push(MdBlock::Paragraph(para.join(" ")));
        } else {
            i += 1;
        }
    }

    blocks
}

fn parse_inline_spans(text: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut rest = text;

    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_code = rest.find('`');
        let next_italic = rest.find('*');

        let earliest = [next_bold, next_code, next_italic]
            .into_iter()
            .flatten()
            .min();

        let Some(pos) = earliest else {
            spans.push(InlineSpan::Plain(rest.to_string()));
            break;
        };

        if pos > 0 {
            spans.push(InlineSpan::Plain(rest[..pos].to_string()));
            rest = &rest[pos..];
        }

        if rest.starts_with("**") {
            if let Some(end) = rest[2..].find("**") {
                spans.push(InlineSpan::Bold(rest[2..2 + end].to_string()));
                rest = &rest[2 + end + 2..];
                continue;
            }
        } else if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                spans.push(InlineSpan::Code(rest[1..1 + end].to_string()));
                rest = &rest[1 + end + 1..];
                continue;
            }
        } else if rest.starts_with('*') && !rest.starts_with("**") {
            if let Some(end) = rest[1..].find('*') {
                spans.push(InlineSpan::Italic(rest[1..1 + end].to_string()));
                rest = &rest[1 + end + 1..];
                continue;
            }
        }

        let ch_len = rest.chars().next().map(char::len_utf8).unwrap_or(1);
        spans.push(InlineSpan::Plain(rest[..ch_len].to_string()));
        rest = &rest[ch_len..];
    }

    spans
}

fn strip_markdown_inline(text: &str) -> String {
    let replaced = text
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n");
    parse_inline_spans(&replaced)
        .into_iter()
        .map(|s| match s {
            InlineSpan::Plain(t)
            | InlineSpan::Bold(t)
            | InlineSpan::Italic(t)
            | InlineSpan::Code(t) => t,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn source_summary_label(idx: usize, src: &AlbertSource) -> String {
    let meta = &src.metadata;
    let mut tags = vec![format!("#{}", idx + 1)];
    if let Some(et) = meta["entity_type"].as_str() {
        if et == "deliberation_territoriale" {
            tags.push("Toulouse Métropole — HORS SOCLE 100 % SCIENTIFIQUE".to_string());
        } else {
            tags.push(et.to_string());
        }
    }
    if let Some(r) = meta["rnsr"].as_str().filter(|s| !s.is_empty()) {
        tags.push(format!("RNSR: {}", r));
    }
    if let Some(id) = meta["id_hal"].as_str().filter(|s| !s.is_empty()) {
        tags.push(format!("IdHAL: {}", id));
    }
    if let Some(r) = meta["reference"].as_str().filter(|s| !s.is_empty()) {
        tags.push(r.to_string());
    }
    if let Some(c) = meta["code_projet_anr"].as_str().filter(|s| !s.is_empty()) {
        tags.push(c.to_string());
    }
    if let Some(sc) = src.score {
        if (0.0..=1.0).contains(&sc) {
            tags.push(format!("Pertinence: {:.0}%", sc * 100.0));
        }
    }
    if let Some(b) = meta["has_anr_saps"].as_bool() {
        tags.push(format!("has_anr_saps: {}", b));
    }
    format!("[{}]", tags.join(" | "))
}

fn scope_label(extended: bool) -> &'static str {
    if extended {
        "Recherche étendue (+ Toulouse Métropole — hors cadre 100 % scientifique)"
    } else {
        "Socle 100 % scientifique (HAL, AureHAL, ANR SAPS, scanR, UT)"
    }
}

/// Exporte la synthèse complète en Markdown (.md).
pub fn export_markdown(payload: &ExportPayload) -> Vec<u8> {
    let doc_title = resolve_document_title(payload);
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", doc_title));
    out.push_str("- **Document :** SAPS-UT — Synthèse d'aide à la décision\n");
    out.push_str(&format!("- **Profil :** {}\n", role_label(&payload.role)));
    out.push_str(&format!(
        "- **Périmètre des sources :** {}\n",
        scope_label(payload.extended)
    ));
    out.push_str(&format!(
        "- **Collection :** {} (id={})\n",
        payload.collection_name, payload.collection_id
    ));
    out.push_str(&format!("- **Question :** {}\n", payload.question.trim()));
    out.push_str(&format!(
        "- **Généré par :** SAPS-UT v{} ({}) — {}\n\n---\n\n",
        APP_VERSION, APP_DATE, EXPORT_ORG_FOOTER
    ));
    if payload.extended {
        out.push_str("> **Avertissement — Recherche étendue :** ce document inclut des délibérations de **Toulouse Métropole** (actes administratifs locaux) en plus des sources académiques ; les sources dépassent le cadre 100 % scientifique.\n\n");
    }
    out.push_str(payload.answer.trim());
    out.push_str("\n\n");

    if !payload.contacts.is_empty() {
        out.push_str("---\n\n## Carnet de contacts — Index des personnes citées\n\n");
        out.push_str("| Personne | Rôle / Qualité | Unité | E-mail | Téléphone | Site / Profil | Sources |\n");
        out.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
        for c in &payload.contacts {
            let em = c.email.as_deref().unwrap_or("—");
            let ph = c.phone.as_deref().unwrap_or("—");
            let web = c
                .website
                .as_deref()
                .map(|u| format!("[Lien]({})", u))
                .unwrap_or_else(|| "—".to_string());
            let refs = if c.source_refs.is_empty() {
                "—".to_string()
            } else {
                c.source_refs
                    .iter()
                    .map(|r| format!("[Source {}]", r))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                c.name.replace('|', "/"),
                c.kind.replace('|', "/"),
                if c.unit.is_empty() { "—" } else { c.unit.as_str() }.replace('|', "/"),
                em.replace('|', "/"),
                ph.replace('|', "/"),
                web.replace('|', "/"),
                refs
            ));
        }
        out.push('\n');
    }

    out.push_str(&format!(
        "---\n\n> **{} :** {}\n\n",
        RELIABILITY_PRECAUTION_TITLE,
        reliability_precaution_summary(payload)
    ));

    if !payload.sources.is_empty() {
        out.push_str("---\n\n## Sources vérifiées utilisées par Albert\n\n");
        for (idx, src) in payload.sources.iter().enumerate() {
            out.push_str(&format!(
                "### {}\n{}\n\n",
                source_summary_label(idx, src),
                src.content.trim()
            ));
        }
    }

    out.push_str(&format!(
        "---\n\n*SAPS-UT v{} ({}) · {}*\n",
        APP_VERSION, APP_DATE, EXPORT_ORG_FOOTER
    ));

    out.into_bytes()
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

fn render_odt_plain_with_links(text: &str) -> String {
    let Ok(url_re) = Regex::new(r"https?://[^\s<>\x22')]+") else {
        return xml_escape(text);
    };
    let mut out = String::new();
    let mut last = 0usize;
    for m in url_re.find_iter(text) {
        if m.start() > last {
            out.push_str(&xml_escape(&text[last..m.start()]));
        }
        let clean = m.as_str().trim_end_matches(['.', ',', ';', ')']);
        let trail = &m.as_str()[clean.len()..];
        out.push_str(&format!(
            "<text:a xlink:type=\"simple\" xlink:href=\"{}\">{}</text:a>",
            xml_escape(clean),
            xml_escape(clean)
        ));
        out.push_str(&xml_escape(trail));
        last = m.end();
    }
    if last < text.len() {
        out.push_str(&xml_escape(&text[last..]));
    }
    out
}

fn render_odt_inline(text: &str) -> String {
    let cleaned = text
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n");
    let mut xml = String::new();
    for span in parse_inline_spans(&cleaned) {
        match span {
            InlineSpan::Plain(t) => xml.push_str(&render_odt_plain_with_links(&t)),
            InlineSpan::Bold(t) => {
                xml.push_str("<text:span text:style-name=\"Bold\">");
                xml.push_str(&xml_escape(&t));
                xml.push_str("</text:span>");
            }
            InlineSpan::Italic(t) => {
                xml.push_str("<text:span text:style-name=\"Italic\">");
                xml.push_str(&xml_escape(&t));
                xml.push_str("</text:span>");
            }
            InlineSpan::Code(t) => {
                xml.push_str("<text:span text:style-name=\"Code\">");
                xml.push_str(&xml_escape(&t));
                xml.push_str("</text:span>");
            }
        }
    }
    xml.replace('\n', "<text:line-break/>")
}

/// Exporte la synthèse complète au format OpenDocument Text (.odt) compatible LibreOffice / Word.
pub fn export_odt(payload: &ExportPayload) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut buf);

    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // 1. mimetype (doit impérativement être le premier fichier, non compressé)
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/vnd.oasis.opendocument.text")?;

    // 2. META-INF/manifest.xml
    zip.start_file("META-INF/manifest.xml", deflated)?;
    zip.write_all(
        br##"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2">
  <manifest:file-entry manifest:full-path="/" manifest:version="1.2" manifest:media-type="application/vnd.oasis.opendocument.text"/>
  <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
  <manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>
  <manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>
  <manifest:file-entry manifest:full-path="Pictures/ut-logo.png" manifest:media-type="image/png"/>
</manifest:manifest>"##,
    )?;

    // 2b. Logo Université de Toulouse embarqué
    zip.start_file("Pictures/ut-logo.png", stored)?;
    zip.write_all(UT_LOGO_PNG)?;

    let doc_title = resolve_document_title(payload);

    // 3. meta.xml
    zip.start_file("meta.xml", deflated)?;
    let meta_xml = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" office:version="1.2">
  <office:meta>
    <dc:title>{}</dc:title>
    <dc:description>{}</dc:description>
    <dc:creator>{}</dc:creator>
    <meta:generator>SAPS-UT v{}</meta:generator>
  </office:meta>
</office:document-meta>"##,
        xml_escape(&doc_title),
        xml_escape(payload.question.trim()),
        xml_escape(EXPORT_ORG_FOOTER),
        xml_escape(APP_VERSION)
    );
    zip.write_all(meta_xml.as_bytes())?;

    // 4. styles.xml
    zip.start_file("styles.xml", deflated)?;
    zip.write_all(
        br##"<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" office:version="1.2">
  <office:styles>
    <style:default-style style:family="paragraph">
      <style:paragraph-properties fo:line-height="135%" fo:margin-bottom="0.22cm"/>
      <style:text-properties fo:font-family="Liberation Sans" fo:font-size="10.5pt" fo:color="#1a2433"/>
    </style:default-style>
    <style:style style:name="HeaderKicker" style:family="paragraph">
      <style:paragraph-properties fo:margin-bottom="0.06cm"/>
      <style:text-properties fo:font-size="8.5pt" fo:font-weight="bold" fo:color="#6d2624"/>
    </style:style>
    <style:style style:name="DocTitle" style:family="paragraph">
      <style:paragraph-properties fo:margin-bottom="0cm"/>
      <style:text-properties fo:font-size="13.5pt" fo:font-weight="bold" fo:color="#541212"/>
    </style:style>
    <style:style style:name="HeaderLogoPara" style:family="paragraph">
      <style:paragraph-properties fo:text-align="right" fo:margin-bottom="0cm"/>
    </style:style>
    <style:style style:name="MetaBox" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.24cm" fo:margin-bottom="0.25cm" fo:padding="0.22cm" fo:background-color="#f8fafc" fo:border="0.5pt solid #dce3ec"/>
      <style:text-properties fo:font-size="9.5pt" fo:color="#334155"/>
    </style:style>
    <style:style style:name="Heading1" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.45cm" fo:margin-bottom="0.18cm" fo:border-bottom="1pt solid #e7c4be" fo:padding-bottom="0.08cm"/>
      <style:text-properties fo:font-size="13.5pt" fo:font-weight="bold" fo:color="#611313"/>
    </style:style>
    <style:style style:name="Heading2" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.35cm" fo:margin-bottom="0.15cm"/>
      <style:text-properties fo:font-size="12pt" fo:font-weight="bold" fo:color="#541212"/>
    </style:style>
    <style:style style:name="Heading3" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.25cm" fo:margin-bottom="0.1cm"/>
      <style:text-properties fo:font-size="11pt" fo:font-weight="bold" fo:color="#6d2624"/>
    </style:style>
    <style:style style:name="Blockquote" style:family="paragraph">
      <style:paragraph-properties fo:margin-left="0.5cm" fo:padding="0.18cm" fo:background-color="#fff8f7" fo:border-left="2.5pt solid #e93328"/>
      <style:text-properties fo:font-size="10pt" fo:font-style="italic" fo:color="#334155"/>
    </style:style>
    <style:style style:name="ExtendedBanner" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.1cm" fo:margin-bottom="0.28cm" fo:padding="0.22cm" fo:background-color="#fff7ed" fo:border="0.75pt solid #f59e0b" fo:border-left="3pt solid #d97706"/>
      <style:text-properties fo:font-size="9.5pt" fo:font-weight="bold" fo:color="#92400e"/>
    </style:style>
    <style:style style:name="ReliabilityBox" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.32cm" fo:margin-bottom="0.25cm" fo:padding="0.22cm" fo:background-color="#f0fdf4" fo:border="0.6pt solid #86efac" fo:border-left="3pt solid #166534"/>
      <style:text-properties fo:font-size="9pt" fo:color="#1e293b"/>
    </style:style>
    <style:style style:name="SourceCard" style:family="paragraph">
      <style:paragraph-properties fo:margin-bottom="0.18cm" fo:padding="0.18cm" fo:background-color="#f8fafc" fo:border="0.5pt solid #dce3ec"/>
      <style:text-properties fo:font-size="9pt" fo:color="#334155"/>
    </style:style>
    <style:style style:name="FooterNote" style:family="paragraph">
      <style:paragraph-properties fo:margin-top="0.5cm" fo:border-top="0.5pt solid #e7c4be" fo:padding-top="0.15cm"/>
      <style:text-properties fo:font-size="8.5pt" fo:color="#5a687c"/>
    </style:style>
  </office:styles>
  <office:automatic-styles>
    <style:page-layout style:name="pm1">
      <style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="1.8cm" fo:margin-bottom="1.8cm" fo:margin-left="1.8cm" fo:margin-right="1.8cm"/>
    </style:page-layout>
  </office:automatic-styles>
  <office:master-styles>
    <style:master-page style:name="Standard" style:page-layout-name="pm1"/>
  </office:master-styles>
</office:document-styles>"##,
    )?;

    // 5. content.xml (en-tête aux tons UT + titre à gauche + logo UT à droite)
    let mut body_xml = String::new();
    body_xml.push_str("<table:table table:name=\"HeaderBanner\" table:style-name=\"HeaderTable\">\n");
    body_xml.push_str("  <table:table-column table:style-name=\"HeaderLeftCol\"/>\n");
    body_xml.push_str("  <table:table-column table:style-name=\"HeaderRightCol\"/>\n");
    body_xml.push_str("  <table:table-row>\n");
    body_xml.push_str(&format!(
        "    <table:table-cell table:style-name=\"HeaderLeftCell\" office:value-type=\"string\"><text:p text:style-name=\"HeaderKicker\">SAPS-UT — Synthèse d&apos;aide à la décision</text:p><text:p text:style-name=\"DocTitle\">{}</text:p></table:table-cell>\n",
        xml_escape(&doc_title)
    ));
    body_xml.push_str("    <table:table-cell table:style-name=\"HeaderRightCell\" office:value-type=\"string\"><text:p text:style-name=\"HeaderLogoPara\"><draw:frame draw:style-name=\"LogoFrame\" draw:name=\"LogoUT\" text:anchor-type=\"as-char\" svg:width=\"3.5cm\" svg:height=\"1.121cm\"><draw:image xlink:href=\"Pictures/ut-logo.png\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/></draw:frame></text:p></table:table-cell>\n");
    body_xml.push_str("  </table:table-row>\n");
    body_xml.push_str("</table:table>\n");
    body_xml.push_str(&format!(
        "<text:p text:style-name=\"MetaBox\"><text:span text:style-name=\"Bold\">Profil :</text:span> {}<text:line-break/><text:span text:style-name=\"Bold\">Périmètre :</text:span> {}<text:line-break/><text:span text:style-name=\"Bold\">Collection :</text:span> {} (id={})<text:line-break/><text:span text:style-name=\"Bold\">Question :</text:span> {}</text:p>\n",
        xml_escape(role_label(&payload.role)),
        xml_escape(scope_label(payload.extended)),
        xml_escape(&payload.collection_name),
        payload.collection_id,
        xml_escape(payload.question.trim()),
    ));
    if payload.extended {
        body_xml.push_str("<text:p text:style-name=\"ExtendedBanner\">Recherche étendue activée : ce document inclut des délibérations administratives de Toulouse Métropole en complément du socle 100 % scientifique.</text:p>\n");
    }

    let blocks = parse_markdown_blocks(&payload.answer);
    for (idx_b, block) in blocks.iter().enumerate() {
        match block {
            MdBlock::Heading { level, text } => {
                let st = match level {
                    1 => "Heading1",
                    2 => "Heading2",
                    _ => "Heading3",
                };
                body_xml.push_str(&format!(
                    "<text:h text:style-name=\"{}\" text:outline-level=\"{}\">{}</text:h>\n",
                    st,
                    (*level).min(3),
                    render_odt_inline(text)
                ));
            }
            MdBlock::Paragraph(text) => {
                body_xml.push_str(&format!("<text:p>{}</text:p>\n", render_odt_inline(text)));
            }
            MdBlock::Blockquote(text) => {
                body_xml.push_str(&format!(
                    "<text:p text:style-name=\"Blockquote\">{}</text:p>\n",
                    render_odt_inline(text)
                ));
            }
            MdBlock::BulletList(items) => {
                body_xml.push_str("<text:list text:style-name=\"BulletList\">\n");
                for item in items {
                    body_xml.push_str(&format!(
                        "  <text:list-item><text:p>{}</text:p></text:list-item>\n",
                        render_odt_inline(item)
                    ));
                }
                body_xml.push_str("</text:list>\n");
            }
            MdBlock::OrderedList(items) => {
                body_xml.push_str("<text:list text:style-name=\"OrderedList\">\n");
                for item in items {
                    body_xml.push_str(&format!(
                        "  <text:list-item><text:p>{}</text:p></text:list-item>\n",
                        render_odt_inline(item)
                    ));
                }
                body_xml.push_str("</text:list>\n");
            }
            MdBlock::Table { headers, rows } => {
                let cols = headers.len().max(1);
                body_xml.push_str(&format!(
                    "<table:table table:name=\"Tableau{}\" table:style-name=\"SapsTable\">\n",
                    idx_b + 1
                ));
                body_xml.push_str(&format!(
                    "<table:table-column table:style-name=\"SapsCol\" table:number-columns-repeated=\"{}\"/>\n",
                    cols
                ));
                body_xml.push_str("<table:table-row>\n");
                for h in headers {
                    body_xml.push_str(&format!(
                        "  <table:table-cell table:style-name=\"TableHeaderCell\" office:value-type=\"string\"><text:p text:style-name=\"TableHeaderText\">{}</text:p></table:table-cell>\n",
                        render_odt_inline(h)
                    ));
                }
                body_xml.push_str("</table:table-row>\n");
                for row in rows {
                    body_xml.push_str("<table:table-row>\n");
                    for c_idx in 0..cols {
                        let cell = row.get(c_idx).map(String::as_str).unwrap_or("");
                        body_xml.push_str(&format!(
                            "  <table:table-cell table:style-name=\"TableBodyCell\" office:value-type=\"string\"><text:p>{}</text:p></table:table-cell>\n",
                            render_odt_inline(cell)
                        ));
                    }
                    body_xml.push_str("</table:table-row>\n");
                }
                body_xml.push_str("</table:table>\n");
            }
            MdBlock::HorizontalRule => {
                body_xml.push_str("<text:p>────────────────────────</text:p>\n");
            }
        }
    }

    if !payload.contacts.is_empty() {
        body_xml.push_str("<text:h text:style-name=\"Heading2\" text:outline-level=\"2\">Carnet de contacts — Index des personnes citées</text:h>\n");
        for c in &payload.contacts {
            let mut details = Vec::new();
            details.push(xml_escape(&c.kind));
            if !c.unit.is_empty() {
                details.push(xml_escape(&c.unit));
            }
            if let Some(ref em) = c.email {
                details.push(format!(
                    "<text:a xlink:type=\"simple\" xlink:href=\"mailto:{}\">{}</text:a>",
                    xml_escape(em),
                    xml_escape(em)
                ));
            }
            if let Some(ref ph) = c.phone {
                details.push(format!(
                    "<text:a xlink:type=\"simple\" xlink:href=\"tel:{}\">{}</text:a>",
                    xml_escape(&ph.replace(' ', "")),
                    xml_escape(ph)
                ));
            }
            if let Some(ref wu) = c.website {
                details.push(format!(
                    "<text:a xlink:type=\"simple\" xlink:href=\"{}\">{}</text:a>",
                    xml_escape(wu),
                    xml_escape(wu)
                ));
            }
            if let Some(ref idh) = c.id_hal {
                details.push(format!("IdHAL : {}", xml_escape(idh)));
            }
            if !c.source_refs.is_empty() {
                let refs = c
                    .source_refs
                    .iter()
                    .map(|r| format!("[Source {}]", r))
                    .collect::<Vec<_>>()
                    .join(" ");
                details.push(xml_escape(&refs));
            }
            body_xml.push_str(&format!(
                "<text:p text:style-name=\"SourceCard\"><text:span text:style-name=\"Bold\">{}</text:span><text:line-break/>{}</text:p>\n",
                xml_escape(&c.name),
                details.join(" · ")
            ));
        }
    }

    body_xml.push_str(&format!(
        "<text:p text:style-name=\"ReliabilityBox\"><text:span text:style-name=\"Bold\">{} :</text:span> {}</text:p>\n",
        xml_escape(RELIABILITY_PRECAUTION_TITLE),
        xml_escape(&reliability_precaution_summary(payload))
    ));

    if !payload.sources.is_empty() {
        body_xml.push_str("<text:h text:style-name=\"Heading2\" text:outline-level=\"2\">Sources vérifiées utilisées par Albert</text:h>\n");
        for (idx, src) in payload.sources.iter().enumerate() {
            body_xml.push_str(&format!(
                "<text:p text:style-name=\"SourceCard\"><text:span text:style-name=\"Bold\">{}</text:span><text:line-break/>{}</text:p>\n",
                xml_escape(&source_summary_label(idx, src)),
                xml_escape(src.content.trim())
            ));
        }
    }

    body_xml.push_str(&format!(
        "<text:p text:style-name=\"FooterNote\">SAPS-UT v{} ({}) · {}</text:p>\n",
        xml_escape(APP_VERSION),
        xml_escape(APP_DATE),
        xml_escape(EXPORT_ORG_FOOTER)
    ));

    let content_xml = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" office:version="1.2">
  <office:automatic-styles>
    <style:style style:name="Bold" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
    <style:style style:name="Italic" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>
    <style:style style:name="Code" style:family="text"><style:text-properties fo:font-family="Liberation Mono" fo:background-color="#eef2f6" fo:font-size="9.5pt"/></style:style>
    <style:style style:name="HeaderTable" style:family="table"><style:table-properties style:width="17.4cm" table:align="margins"/></style:style>
    <style:style style:name="HeaderLeftCol" style:family="table-column"><style:table-column-properties style:column-width="13.2cm"/></style:style>
    <style:style style:name="HeaderRightCol" style:family="table-column"><style:table-column-properties style:column-width="4.2cm"/></style:style>
    <style:style style:name="HeaderLeftCell" style:family="table-cell"><style:table-cell-properties fo:background-color="#fbf0ee" fo:padding="0.24cm" fo:border-top="0.75pt solid #e7c4be" fo:border-bottom="0.75pt solid #e7c4be" fo:border-left="3pt solid #e93328" fo:border-right="none" style:vertical-align="middle"/></style:style>
    <style:style style:name="HeaderRightCell" style:family="table-cell"><style:table-cell-properties fo:background-color="#fbf0ee" fo:padding="0.22cm" fo:border-top="0.75pt solid #e7c4be" fo:border-bottom="0.75pt solid #e7c4be" fo:border-left="none" fo:border-right="0.75pt solid #e7c4be" style:vertical-align="middle"/></style:style>
    <style:style style:name="LogoFrame" style:family="graphic"><style:graphic-properties style:run-through="foreground" style:wrap="none" fo:border="none"/></style:style>
    <style:style style:name="SapsTable" style:family="table"><style:table-properties style:width="17.4cm" table:align="margins"/></style:style>
    <style:style style:name="SapsCol" style:family="table-column"><style:table-column-properties style:use-optimal-column-width="true"/></style:style>
    <style:style style:name="TableHeaderCell" style:family="table-cell"><style:table-cell-properties fo:background-color="#fbf0ee" fo:padding="0.14cm" fo:border="0.5pt solid #e7c4be"/></style:style>
    <style:style style:name="TableBodyCell" style:family="table-cell"><style:table-cell-properties fo:padding="0.14cm" fo:border="0.5pt solid #dce3ec"/></style:style>
    <style:style style:name="TableHeaderText" style:family="paragraph"><style:text-properties fo:font-weight="bold" fo:color="#541212" fo:font-size="9.5pt"/></style:style>
    <text:list-style style:name="BulletList">
      <text:list-level-style-bullet text:level="1" text:bullet-char="•"><style:list-level-properties text:space-before="0.4cm" text:min-label-width="0.35cm"/></text:list-level-style-bullet>
    </text:list-style>
    <text:list-style style:name="OrderedList">
      <text:list-level-style-number text:level="1" style:num-suffix="." style:num-format="1"><style:list-level-properties text:space-before="0.4cm" text:min-label-width="0.45cm"/></text:list-level-style-number>
    </text:list-style>
  </office:automatic-styles>
  <office:body>
    <office:text>
{}    </office:text>
  </office:body>
</office:document-content>"##,
        body_xml
    );

    zip.start_file("content.xml", deflated)?;
    zip.write_all(content_xml.as_bytes())?;
    zip.finish()?;

    Ok(buf.into_inner())
}

// ============================================================================
// Générateur PDF 1.4 pur Rust (WinAnsi / CP1252 pour tous les accents français)
// ============================================================================

fn compose_nfd_latin_accents(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        let combined = match (c, next) {
            ('a', Some('\u{0300}')) => Some('à'),
            ('a', Some('\u{0302}')) => Some('â'),
            ('a', Some('\u{0308}')) => Some('ä'),
            ('e', Some('\u{0300}')) => Some('è'),
            ('e', Some('\u{0301}')) => Some('é'),
            ('e', Some('\u{0302}')) => Some('ê'),
            ('e', Some('\u{0308}')) => Some('ë'),
            ('i', Some('\u{0302}')) => Some('î'),
            ('i', Some('\u{0308}')) => Some('ï'),
            ('o', Some('\u{0302}')) => Some('ô'),
            ('o', Some('\u{0308}')) => Some('ö'),
            ('u', Some('\u{0300}')) => Some('ù'),
            ('u', Some('\u{0302}')) => Some('û'),
            ('u', Some('\u{0308}')) => Some('ü'),
            ('y', Some('\u{0308}')) => Some('ÿ'),
            ('c', Some('\u{0327}')) => Some('ç'),
            ('A', Some('\u{0300}')) => Some('À'),
            ('A', Some('\u{0302}')) => Some('Â'),
            ('E', Some('\u{0300}')) => Some('È'),
            ('E', Some('\u{0301}')) => Some('É'),
            ('E', Some('\u{0302}')) => Some('Ê'),
            ('E', Some('\u{0308}')) => Some('Ë'),
            ('I', Some('\u{0302}')) => Some('Î'),
            ('I', Some('\u{0308}')) => Some('Ï'),
            ('O', Some('\u{0302}')) => Some('Ô'),
            ('U', Some('\u{0300}')) => Some('Ù'),
            ('U', Some('\u{0302}')) => Some('Û'),
            ('U', Some('\u{0308}')) => Some('Ü'),
            ('C', Some('\u{0327}')) => Some('Ç'),
            _ => None,
        };
        if let Some(comp) = combined {
            chars.next();
            out.push(comp);
        } else {
            out.push(c);
        }
    }
    out
}

fn normalize_non_winansi(s: &str) -> String {
    let composed = compose_nfd_latin_accents(s)
        .replace("0️⃣", "0. ")
        .replace("1️⃣", "1. ")
        .replace("2️⃣", "2. ")
        .replace("3️⃣", "3. ")
        .replace("4️⃣", "4. ")
        .replace("5️⃣", "5. ")
        .replace("6️⃣", "6. ")
        .replace("7️⃣", "7. ")
        .replace("8️⃣", "8. ")
        .replace("9️⃣", "9. ")
        .replace("→", "->")
        .replace("←", "<-")
        .replace("↔", "<->")
        .replace("≥", ">=")
        .replace("≤", "<=")
        .replace("≈", "~=")
        .replace("≠", "!=")
        .replace('✓', "[OK]")
        .replace('✅', "[OK]")
        .replace('❌', "[X]")
        .replace("⚠", "[!]")
        .replace("…", "...")
        .replace("«\u{202F}", "\"")
        .replace("«\u{00A0}", "\"")
        .replace("« ", "\"")
        .replace("\u{202F}»", "\"")
        .replace("\u{00A0}»", "\"")
        .replace(" »", "\"");

    let mut out = String::with_capacity(composed.len());
    for ch in composed.chars() {
        match ch {
            // Espaces spéciaux / insécables (fréquents avant ':', ';', '«', '»')
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
                out.push(' ')
            }
            // Caractères invisibles / sélecteurs d'emoji / césure conditionnelle
            '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{FE0E}'
            | '\u{FE0F}' | '\u{20E3}' => {}
            // Tous les tirets Unicode (y compris tiret insécable U+2011, demi-cadratin, cadratin, moins)
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
            | '\u{2212}' => out.push('-'),
            // Apostrophes et guillemets simples typographiques
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' | '\u{02BC}' => out.push('\''),
            // Guillemets doubles (français et anglais)
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{2033}' | '\u{00AB}' | '\u{00BB}'
            | '\u{2039}' | '\u{203A}' => out.push('"'),
            other => out.push(other),
        }
    }

    out.split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn char_to_winansi(ch: char) -> Option<u8> {
    let cp = ch as u32;
    if (0x20..=0x7E).contains(&cp) || (0xA0..=0xFF).contains(&cp) {
        return Some(cp as u8);
    }
    match ch {
        '€' => Some(0x80),
        '‚' => Some(0x82),
        'ƒ' => Some(0x83),
        '„' => Some(0x84),
        '…' => Some(0x85),
        '†' => Some(0x86),
        '‡' => Some(0x87),
        'ˆ' => Some(0x88),
        '‰' => Some(0x89),
        'Š' => Some(0x8A),
        '‹' => Some(0x8B),
        'Œ' => Some(0x8C),
        'Ž' => Some(0x8E),
        '‘' => Some(0x91),
        '’' => Some(0x92),
        '“' => Some(0x93),
        '”' => Some(0x94),
        '•' => Some(0x95),
        '–' => Some(0x96),
        '—' => Some(0x97),
        '˜' => Some(0x98),
        '™' => Some(0x99),
        'š' => Some(0x9A),
        '›' => Some(0x9B),
        'œ' => Some(0x9C),
        'ž' => Some(0x9E),
        'Ÿ' => Some(0x9F),
        _ => None,
    }
}

fn pdf_escape_winansi(text: &str) -> String {
    let norm = normalize_non_winansi(text);
    let mut out = String::with_capacity(norm.len() + 8);
    for ch in norm.chars() {
        let Some(byte) = char_to_winansi(ch) else {
            continue;
        };
        match byte {
            b'(' => out.push_str("\\("),
            b')' => out.push_str("\\)"),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7E => out.push(byte as char),
            b => out.push_str(&format!("\\{:03o}", b)),
        }
    }
    out
}

fn approx_char_width(ch: char, font_size: f32) -> f32 {
    let ratio = match ch {
        'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '\'' | '|' => 0.28,
        'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' => 0.34,
        'm' | 'w' | 'M' | 'W' | 'Œ' | '—' => 0.80,
        'A'..='Z' | 'À'..='Ý' => 0.66,
        ' ' => 0.28,
        _ => 0.54,
    };
    ratio * font_size
}

fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let cleaned = normalize_non_winansi(text);
    let mut lines = Vec::new();

    for raw_line in cleaned.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut cur_w = 0.0f32;
        let space_w = approx_char_width(' ', font_size);

        for word in trimmed.split_whitespace() {
            let word_w: f32 = word.chars().map(|c| approx_char_width(c, font_size)).sum();
            if !current.is_empty() && cur_w + space_w + word_w > max_width {
                lines.push(current);
                current = String::new();
                cur_w = 0.0;
            }
            if word_w > max_width && current.is_empty() {
                let mut part = String::new();
                let mut part_w = 0.0f32;
                for ch in word.chars() {
                    let cw = approx_char_width(ch, font_size);
                    if part_w + cw > max_width && !part.is_empty() {
                        lines.push(part);
                        part = String::new();
                        part_w = 0.0;
                    }
                    part.push(ch);
                    part_w += cw;
                }
                current = part;
                cur_w = part_w;
            } else {
                if !current.is_empty() {
                    current.push(' ');
                    cur_w += space_w;
                }
                current.push_str(word);
                cur_w += word_w;
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }

    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

struct PdfBuilder {
    pages: Vec<String>,
    page_annots: Vec<Vec<(f32, f32, f32, f32, String)>>,
    current: String,
    cur_annots: Vec<(f32, f32, f32, f32, String)>,
    y: f32,
}

const PAGE_W: f32 = 595.0;
const PAGE_H: f32 = 842.0;
const MARGIN_X: f32 = 46.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN_X;
const TOP_Y: f32 = PAGE_H - 48.0;
const BOTTOM_Y: f32 = 54.0;

impl PdfBuilder {
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            page_annots: Vec::new(),
            current: String::new(),
            cur_annots: Vec::new(),
            y: TOP_Y,
        }
    }

    fn ensure_space(&mut self, needed: f32) {
        if self.y - needed < BOTTOM_Y {
            self.new_page();
        }
    }

    fn new_page(&mut self) {
        if !self.current.is_empty() {
            self.pages.push(std::mem::take(&mut self.current));
            self.page_annots.push(std::mem::take(&mut self.cur_annots));
        }
        self.y = TOP_Y;
    }

    fn add_uri_annot(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, uri: String) {
        self.cur_annots.push((x1, y1, x2, y2, uri));
    }

    fn attach_urls_on_line(&mut self, x: f32, y: f32, font_size: f32, line: &str) {
        let Ok(re) = Regex::new(r"(?:https?://[^\s<>\x22')]+|mailto:[^\s<>\x22')]+)") else {
            return;
        };
        for m in re.find_iter(line) {
            let uri = m.as_str().trim_end_matches(['.', ',', ';', ')']);
            if uri.is_empty() {
                continue;
            }
            let prefix_w: f32 = line[..m.start()]
                .chars()
                .map(|c| approx_char_width(c, font_size))
                .sum();
            let link_w: f32 = uri
                .chars()
                .map(|c| approx_char_width(c, font_size))
                .sum::<f32>()
                .max(24.0);
            self.add_uri_annot(
                x + prefix_w,
                y - 2.0,
                x + prefix_w + link_w,
                y + font_size + 2.0,
                uri.to_string(),
            );
        }
    }

    fn draw_rect(&mut self, x: f32, y_bottom: f32, w: f32, h: f32, fill_rgb: (f32, f32, f32), stroke_rgb: Option<(f32, f32, f32)>) {
        self.current.push_str(&format!(
            "q {:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re ",
            fill_rgb.0, fill_rgb.1, fill_rgb.2, x, y_bottom, w, h
        ));
        if let Some(st) = stroke_rgb {
            self.current.push_str(&format!(
                "{:.3} {:.3} {:.3} RG 0.6 w B Q\n",
                st.0, st.1, st.2
            ));
        } else {
            self.current.push_str("f Q\n");
        }
    }

    fn draw_text(&mut self, x: f32, y: f32, font: &str, size: f32, rgb: (f32, f32, f32), text: &str) {
        let esc = pdf_escape_winansi(text);
        self.current.push_str(&format!(
            "BT /{} {:.1} Tf {:.3} {:.3} {:.3} rg 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET\n",
            font, size, rgb.0, rgb.1, rgb.2, x, y, esc
        ));
    }

    fn write_wrapped(&mut self, x: f32, max_w: f32, font: &str, size: f32, line_h: f32, rgb: (f32, f32, f32), text: &str) {
        for line in wrap_text(text, max_w, size) {
            self.ensure_space(line_h);
            self.draw_text(x, self.y, font, size, rgb, &line);
            self.attach_urls_on_line(x, self.y, size, &line);
            self.y -= line_h;
        }
    }

    fn finish_pages(mut self) -> (Vec<String>, Vec<Vec<(f32, f32, f32, f32, String)>>) {
        if !self.current.is_empty() {
            self.pages.push(self.current);
            self.page_annots.push(self.cur_annots);
        }
        let total = self.pages.len().max(1);
        let footer_left = format!(
            "SAPS-UT v{} ({}) - {}",
            APP_VERSION, APP_DATE, EXPORT_ORG_FOOTER
        );
        for (idx, page) in self.pages.iter_mut().enumerate() {
            let line = format!(
                "q 0.863 0.890 0.925 RG 0.6 w {:.2} 36.0 m {:.2} 36.0 l S Q\n",
                MARGIN_X,
                PAGE_W - MARGIN_X
            );
            let left_esc = pdf_escape_winansi(&footer_left);
            let right_esc = pdf_escape_winansi(&format!("Page {}/{}", idx + 1, total));
            page.push_str(&line);
            page.push_str(&format!(
                "BT /F1 8.0 Tf 0.353 0.408 0.486 rg 1 0 0 1 {:.2} 24.0 Tm ({}) Tj ET\n",
                MARGIN_X, left_esc
            ));
            page.push_str(&format!(
                "BT /F1 8.0 Tf 0.353 0.408 0.486 rg 1 0 0 1 {:.2} 24.0 Tm ({}) Tj ET\n",
                PAGE_W - MARGIN_X - 48.0,
                right_esc
            ));
        }
        (self.pages, self.page_annots)
    }
}

fn encode_ut_logo_pdf_rgb(bg: (u8, u8, u8)) -> Result<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(UT_LOGO_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut raw = vec![0; reader.output_buffer_size().ok_or_else(|| anyhow::anyhow!("Buffer PNG invalide"))?];
    let info = reader.next_frame(&mut raw)?;
    let w = info.width;
    let h = info.height;
    let pixel_count = (w as usize) * (h as usize);
    let mut rgb = Vec::with_capacity(pixel_count * 3);

    match info.color_type {
        png::ColorType::Rgba => {
            for px in raw[..pixel_count * 4].chunks_exact(4) {
                let a = px[3] as u16;
                let inv = 255 - a;
                let r = ((px[0] as u16 * a + bg.0 as u16 * inv + 127) / 255) as u8;
                let g = ((px[1] as u16 * a + bg.1 as u16 * inv + 127) / 255) as u8;
                let b = ((px[2] as u16 * a + bg.2 as u16 * inv + 127) / 255) as u8;
                rgb.extend_from_slice(&[r, g, b]);
            }
        }
        png::ColorType::Rgb => {
            rgb.extend_from_slice(&raw[..pixel_count * 3]);
        }
        _ => anyhow::bail!("Format couleur PNG non supporté pour le logo UT"),
    }

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&rgb)?;
    let compressed = enc.finish()?;
    Ok((w, h, compressed))
}

/// Exporte la synthèse complète au format PDF (.pdf).
pub fn export_pdf(payload: &ExportPayload) -> Result<Vec<u8>> {
    let doc_title = resolve_document_title(payload);
    let (logo_px_w, logo_px_h, logo_zlib) = encode_ut_logo_pdf_rgb((251, 240, 238))?;
    let mut pdf = PdfBuilder::new();

    // Bandeau titre aux tons doux UT (#fbf0ee, bordure #e7c4be, liseré #e93328) + logo UT à droite
    let logo_h = 28.0f32;
    let logo_w = logo_h * (logo_px_w as f32 / logo_px_h.max(1) as f32);
    let title_max_w = CONTENT_W - logo_w - 36.0;
    let title_lines = wrap_text(&doc_title, title_max_w, 12.5);
    let banner_h = (26.0 + (title_lines.len() as f32 * 16.0)).max(44.0);
    let banner_bottom = pdf.y - banner_h + 10.0;

    pdf.draw_rect(
        MARGIN_X,
        banner_bottom,
        CONTENT_W,
        banner_h,
        (0.984, 0.941, 0.933),
        Some((0.906, 0.769, 0.745)),
    );
    // Liseré vertical rouge UT à gauche du bandeau
    pdf.draw_rect(
        MARGIN_X,
        banner_bottom,
        3.5,
        banner_h,
        (0.914, 0.200, 0.157),
        None,
    );
    // Logo UT centré verticalement à droite du bandeau
    let logo_x = MARGIN_X + CONTENT_W - logo_w - 10.0;
    let logo_y = banner_bottom + (banner_h - logo_h) / 2.0;
    pdf.current.push_str(&format!(
        "q {:.2} 0 0 {:.2} {:.2} {:.2} cm /Im1 Do Q\n",
        logo_w, logo_h, logo_x, logo_y
    ));

    pdf.draw_text(
        MARGIN_X + 12.0,
        pdf.y - 4.0,
        "F2",
        8.5,
        (0.427, 0.149, 0.141),
        "SAPS-UT — Synthèse d'aide à la décision",
    );
    pdf.y -= 21.0;
    for tl in title_lines {
        pdf.draw_text(MARGIN_X + 12.0, pdf.y, "F2", 12.5, (0.329, 0.071, 0.071), &tl);
        pdf.y -= 16.0;
    }
    pdf.y = banner_bottom - 14.0;

    // Cartouche métadonnées + question
    let q_lines = wrap_text(&format!("Question : {}", payload.question.trim()), CONTENT_W - 20.0, 10.0);
    let box_h = 48.0 + (q_lines.len() as f32 * 13.5);
    pdf.draw_rect(
        MARGIN_X,
        pdf.y - box_h + 10.0,
        CONTENT_W,
        box_h,
        (0.957, 0.965, 0.976),
        Some((0.863, 0.890, 0.925)),
    );
    pdf.draw_text(
        MARGIN_X + 10.0,
        pdf.y - 6.0,
        "F2",
        9.5,
        (0.059, 0.298, 0.506),
        &format!(
            "Profil : {}   |   Collection : {} (id={})",
            role_label(&payload.role),
            payload.collection_name,
            payload.collection_id
        ),
    );
    pdf.y -= 19.0;
    pdf.draw_text(
        MARGIN_X + 10.0,
        pdf.y,
        "F2",
        8.8,
        if payload.extended {
            (0.573, 0.251, 0.055)
        } else {
            (0.086, 0.396, 0.204)
        },
        &format!("Périmètre : {}", scope_label(payload.extended)),
    );
    pdf.y -= 17.0;
    for ql in q_lines {
        pdf.draw_text(MARGIN_X + 10.0, pdf.y, "F2", 10.0, (0.102, 0.141, 0.200), &ql);
        pdf.y -= 13.5;
    }
    pdf.y -= 10.0;

    if payload.extended {
        let ext_lines = wrap_text(
            "Avertissement - Recherche étendue : ce document inclut des délibérations administratives de Toulouse Métropole (actes politiques locaux, hors cadre 100 % scientifique).",
            CONTENT_W - 22.0,
            9.2,
        );
        let ext_h = 14.0 + (ext_lines.len() as f32 * 12.5);
        pdf.ensure_space(ext_h + 6.0);
        pdf.draw_rect(
            MARGIN_X,
            pdf.y - ext_h + 10.0,
            CONTENT_W,
            ext_h,
            (1.0, 0.969, 0.929),
            Some((0.851, 0.467, 0.024)),
        );
        pdf.draw_rect(
            MARGIN_X,
            pdf.y - ext_h + 10.0,
            3.0,
            ext_h,
            (0.851, 0.467, 0.024),
            None,
        );
        pdf.y -= 4.0;
        for el in ext_lines {
            pdf.draw_text(MARGIN_X + 10.0, pdf.y, "F2", 9.2, (0.573, 0.251, 0.055), &el);
            pdf.y -= 12.5;
        }
        pdf.y -= 12.0;
    } else {
        pdf.y -= 4.0;
    }

    // Corps Markdown
    for block in parse_markdown_blocks(&payload.answer) {
        match block {
            MdBlock::Heading { level, text } => {
                let clean = strip_markdown_inline(&text);
                let (size, lh) = match level {
                    1 => (13.0, 17.0),
                    2 => (11.5, 15.5),
                    _ => (10.5, 14.0),
                };
                pdf.y -= 4.0;
                pdf.ensure_space(lh + 6.0);
                pdf.write_wrapped(MARGIN_X, CONTENT_W, "F2", size, lh, (0.059, 0.212, 0.361), &clean);
                pdf.y -= 2.0;
            }
            MdBlock::Paragraph(text) => {
                let clean = strip_markdown_inline(&text);
                pdf.write_wrapped(MARGIN_X, CONTENT_W, "F1", 10.0, 13.5, (0.102, 0.141, 0.200), &clean);
                pdf.y -= 5.0;
            }
            MdBlock::Blockquote(text) => {
                let clean = strip_markdown_inline(&text);
                let lines = wrap_text(&clean, CONTENT_W - 22.0, 9.5);
                let h = (lines.len() as f32 * 13.0) + 10.0;
                pdf.ensure_space(h);
                pdf.draw_rect(
                    MARGIN_X,
                    pdf.y - h + 10.0,
                    CONTENT_W,
                    h,
                    (0.973, 0.980, 0.988),
                    Some((0.863, 0.890, 0.925)),
                );
                pdf.draw_rect(MARGIN_X, pdf.y - h + 10.0, 3.0, h, (0.059, 0.298, 0.506), None);
                pdf.y -= 2.0;
                for l in lines {
                    pdf.draw_text(MARGIN_X + 12.0, pdf.y, "F3", 9.5, (0.20, 0.255, 0.333), &l);
                    pdf.y -= 13.0;
                }
                pdf.y -= 8.0;
            }
            MdBlock::BulletList(items) => {
                for item in items {
                    let clean = strip_markdown_inline(&item);
                    let wrapped = wrap_text(&clean, CONTENT_W - 18.0, 10.0);
                    for (idx, l) in wrapped.into_iter().enumerate() {
                        pdf.ensure_space(13.5);
                        if idx == 0 {
                            pdf.draw_text(MARGIN_X + 6.0, pdf.y, "F2", 10.0, (0.059, 0.298, 0.506), "-");
                        }
                        pdf.draw_text(MARGIN_X + 16.0, pdf.y, "F1", 10.0, (0.102, 0.141, 0.200), &l);
                        pdf.y -= 13.5;
                    }
                }
                pdf.y -= 4.0;
            }
            MdBlock::OrderedList(items) => {
                for (num, item) in items.iter().enumerate() {
                    let clean = strip_markdown_inline(item);
                    let wrapped = wrap_text(&clean, CONTENT_W - 22.0, 10.0);
                    for (idx, l) in wrapped.into_iter().enumerate() {
                        pdf.ensure_space(13.5);
                        if idx == 0 {
                            pdf.draw_text(
                                MARGIN_X + 4.0,
                                pdf.y,
                                "F2",
                                10.0,
                                (0.059, 0.298, 0.506),
                                &format!("{}.", num + 1),
                            );
                        }
                        pdf.draw_text(MARGIN_X + 22.0, pdf.y, "F1", 10.0, (0.102, 0.141, 0.200), &l);
                        pdf.y -= 13.5;
                    }
                }
                pdf.y -= 4.0;
            }
            MdBlock::Table { headers, rows } => {
                let cols = headers.len().max(1);
                let col_w = CONTENT_W / (cols as f32);
                let cell_font = 8.5f32;
                let cell_lh = 11.5f32;

                let draw_row = |pdf: &mut PdfBuilder, cells: &[String], is_header: bool| {
                    let mut wrapped_cols: Vec<Vec<String>> = Vec::with_capacity(cols);
                    let mut max_lines = 1usize;
                    for c in 0..cols {
                        let txt = cells.get(c).map(String::as_str).unwrap_or("");
                        let clean = strip_markdown_inline(txt);
                        let lines = wrap_text(&clean, col_w - 10.0, cell_font);
                        max_lines = max_lines.max(lines.len());
                        wrapped_cols.push(lines);
                    }
                    let row_h = (max_lines as f32 * cell_lh) + 8.0;
                    pdf.ensure_space(row_h + 2.0);
                    let top = pdf.y + 4.0;
                    let fill = if is_header {
                        (0.933, 0.953, 0.976)
                    } else {
                        (1.0, 1.0, 1.0)
                    };
                    let font = if is_header { "F2" } else { "F1" };
                    let color = if is_header {
                        (0.059, 0.212, 0.361)
                    } else {
                        (0.102, 0.141, 0.200)
                    };
                    for c in 0..cols {
                        let cx = MARGIN_X + (c as f32 * col_w);
                        pdf.draw_rect(
                            cx,
                            top - row_h,
                            col_w,
                            row_h,
                            fill,
                            Some((0.820, 0.855, 0.902)),
                        );
                        let mut cy = top - 11.0;
                        for line in &wrapped_cols[c] {
                            pdf.draw_text(cx + 5.0, cy, font, cell_font, color, line);
                            cy -= cell_lh;
                        }
                    }
                    pdf.y = top - row_h - 4.0;
                };

                pdf.y -= 4.0;
                draw_row(&mut pdf, &headers, true);
                for row in rows {
                    draw_row(&mut pdf, &row, false);
                }
                pdf.y -= 10.0;
            }
            MdBlock::HorizontalRule => {
                pdf.ensure_space(10.0);
                pdf.current.push_str(&format!(
                    "q 0.863 0.890 0.925 RG 0.7 w {:.2} {:.2} m {:.2} {:.2} l S Q\n",
                    MARGIN_X,
                    pdf.y,
                    PAGE_W - MARGIN_X,
                    pdf.y
                ));
                pdf.y -= 10.0;
            }
        }
    }

    // Carnet de contacts des personnes citées (coordonnées vérifiées)
    if !payload.contacts.is_empty() {
        pdf.y -= 4.0;
        pdf.ensure_space(34.0);
        pdf.write_wrapped(
            MARGIN_X,
            CONTENT_W,
            "F2",
            11.5,
            15.5,
            (0.059, 0.298, 0.506),
            "Carnet de contacts — Index des personnes citées",
        );
        pdf.y -= 2.0;
        for c in &payload.contacts {
            let mut info_parts = vec![c.kind.clone()];
            if !c.unit.is_empty() {
                info_parts.push(c.unit.clone());
            }
            if let Some(ref em) = c.email {
                info_parts.push(format!("mailto:{}", em));
            }
            if let Some(ref ph) = c.phone {
                info_parts.push(format!("Tél : {}", ph));
            }
            if let Some(ref idh) = c.id_hal {
                info_parts.push(format!("IdHAL : {}", idh));
            }
            if !c.source_refs.is_empty() {
                let refs = c
                    .source_refs
                    .iter()
                    .map(|r| format!("[Source {}]", r))
                    .collect::<Vec<_>>()
                    .join(" ");
                info_parts.push(refs);
            }
            pdf.ensure_space(24.0);
            pdf.write_wrapped(MARGIN_X, CONTENT_W, "F2", 9.0, 12.0, (0.059, 0.212, 0.361), &c.name);
            pdf.write_wrapped(
                MARGIN_X + 8.0,
                CONTENT_W - 8.0,
                "F1",
                8.5,
                11.2,
                (0.200, 0.255, 0.333),
                &info_parts.join(" | "),
            );
            if let Some(ref wu) = c.website {
                pdf.write_wrapped(
                    MARGIN_X + 8.0,
                    CONTENT_W - 8.0,
                    "F1",
                    8.5,
                    11.2,
                    (0.059, 0.298, 0.506),
                    wu,
                );
            }
            pdf.y -= 3.0;
        }
        pdf.y -= 4.0;
    }

    // Précautions méthodologiques et fiabilité anti-hallucination
    {
        let rel_summary = reliability_precaution_summary(payload);
        let rel_lines = wrap_text(&rel_summary, CONTENT_W - 22.0, 8.8);
        let rel_h = 14.0 + 13.5 + (rel_lines.len() as f32 * 11.8);
        pdf.y -= 4.0;
        pdf.ensure_space(rel_h + 8.0);
        pdf.draw_rect(
            MARGIN_X,
            pdf.y - rel_h + 10.0,
            CONTENT_W,
            rel_h,
            (0.941, 0.992, 0.957),
            Some((0.525, 0.937, 0.675)),
        );
        pdf.draw_rect(
            MARGIN_X,
            pdf.y - rel_h + 10.0,
            3.0,
            rel_h,
            (0.086, 0.396, 0.204),
            None,
        );
        pdf.y -= 4.0;
        pdf.draw_text(
            MARGIN_X + 10.0,
            pdf.y,
            "F2",
            9.4,
            (0.086, 0.396, 0.204),
            RELIABILITY_PRECAUTION_TITLE,
        );
        pdf.y -= 13.5;
        for rl in rel_lines {
            pdf.draw_text(MARGIN_X + 10.0, pdf.y, "F1", 8.8, (0.118, 0.161, 0.231), &rl);
            pdf.y -= 11.8;
        }
        pdf.y -= 12.0;
    }

    // Sources vérifiées
    if !payload.sources.is_empty() {
        pdf.y -= 6.0;
        pdf.ensure_space(28.0);
        pdf.write_wrapped(
            MARGIN_X,
            CONTENT_W,
            "F2",
            11.5,
            15.5,
            (0.059, 0.298, 0.506),
            "Sources vérifiées utilisées par Albert",
        );
        pdf.y -= 2.0;
        for (idx, src) in payload.sources.iter().enumerate() {
            let label = source_summary_label(idx, src);
            pdf.ensure_space(24.0);
            pdf.write_wrapped(MARGIN_X, CONTENT_W, "F2", 8.5, 11.0, (0.059, 0.298, 0.506), &label);
            pdf.write_wrapped(
                MARGIN_X + 6.0,
                CONTENT_W - 6.0,
                "F1",
                8.5,
                11.0,
                (0.200, 0.255, 0.333),
                src.content.trim(),
            );
            pdf.y -= 4.0;
        }
    }

    let (pages, page_annots) = pdf.finish_pages();

    // Assemblage binaire PDF 1.4 avec table xref exacte + annotations URI cliquables
    // Objets: 1=Catalog, 2=Pages, 3..6=Fonts(F1..F4), 7=Info, 8=Logo UT, 9..=Page + Content pairs, puis Annots
    let mut out = Vec::<u8>::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = vec![0]; // index 0 inutilisé (objet 0 libre)
    let mut push_obj = |id: usize, body: &[u8]| {
        while offsets.len() <= id {
            offsets.push(0);
        }
        offsets[id] = out.len();
        out.extend_from_slice(format!("{} 0 obj\n", id).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };

    let page_count = pages.len();
    let first_page_obj = 9usize;
    let mut next_annot_obj = first_page_obj + page_count * 2;
    let mut page_annot_ids: Vec<Vec<(usize, (f32, f32, f32, f32, String))>> = Vec::with_capacity(page_count);
    for i in 0..page_count {
        let mut ids = Vec::new();
        if let Some(annots) = page_annots.get(i) {
            for a in annots {
                ids.push((next_annot_obj, a.clone()));
                next_annot_obj += 1;
            }
        }
        page_annot_ids.push(ids);
    }

    let page_ids: Vec<String> = (0..page_count)
        .map(|i| format!("{} 0 R", first_page_obj + i * 2))
        .collect();

    push_obj(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(
        2,
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            page_count,
            page_ids.join(" ")
        )
        .as_bytes(),
    );
    push_obj(3, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    push_obj(4, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>");
    push_obj(5, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>");
    push_obj(6, b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>");
    push_obj(
        7,
        format!(
            "<< /Title ({}) /Author ({}) /Subject ({}) /Creator (SAPS-UT v{}) >>",
            pdf_escape_winansi(&doc_title),
            pdf_escape_winansi(EXPORT_ORG_FOOTER),
            pdf_escape_winansi(payload.question.trim()),
            pdf_escape_winansi(APP_VERSION)
        )
        .as_bytes(),
    );
    let mut img_obj = format!(
        "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
        logo_px_w,
        logo_px_h,
        logo_zlib.len()
    )
    .into_bytes();
    img_obj.extend_from_slice(&logo_zlib);
    img_obj.extend_from_slice(b"\nendstream");
    push_obj(8, &img_obj);

    for (i, stream_str) in pages.iter().enumerate() {
        let page_id = first_page_obj + i * 2;
        let content_id = page_id + 1;
        let annots_entry = if page_annot_ids[i].is_empty() {
            String::new()
        } else {
            let refs: Vec<String> = page_annot_ids[i]
                .iter()
                .map(|(aid, _)| format!("{} 0 R", aid))
                .collect();
            format!(" /Annots [{}]", refs.join(" "))
        };
        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.0} {:.0}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> /XObject << /Im1 8 0 R >> >>{} /Contents {} 0 R >>",
            PAGE_W, PAGE_H, annots_entry, content_id
        );
        push_obj(page_id, page_dict.as_bytes());

        let stream_bytes = stream_str.as_bytes();
        let content_obj = format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            stream_bytes.len(),
            stream_str
        );
        push_obj(content_id, content_obj.as_bytes());
    }

    for page_list in page_annot_ids {
        for (aid, (x1, y1, x2, y2, uri)) in page_list {
            let uri_esc = uri.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
            let annot_obj = format!(
                "<< /Type /Annot /Subtype /Link /Rect [{:.2} {:.2} {:.2} {:.2}] /Border [0 0 0] /A << /S /URI /URI ({}) >> >>",
                x1, y1, x2, y2, uri_esc
            );
            push_obj(aid, annot_obj.as_bytes());
        }
    }

    let xref_offset = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", offsets.len()).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info 7 0 R >>\nstartxref\n{}\n%%EOF\n",
            offsets.len(),
            xref_offset
        )
        .as_bytes(),
    );

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Read;
    use zip::ZipArchive;

    fn sample_payload() -> ExportPayload {
        ExportPayload {
            role: "mediateur".to_string(),
            collection_name: "SAPS Toulouse".to_string(),
            collection_id: 402721,
            extended: false,
            question: "Quels laboratoires travaillent sur l'IA à l'UT ?".to_string(),
            title: Some("Laboratoires de recherche en IA à l'Université de Toulouse".to_string()),
            answer: "# 1. Experts identifiés\n\nRéponse avec **accents** (`IdHAL`), € et œuvre.\n\n| Laboratoire | Domaine | SAPS |\n| --- | --- | --- |\n| IRIT (UMR 5505) | IA & données | Non |\n\n- Élément 1\n- Élément 2\n\n> Note de médiation territoriale.".to_string(),
            sources: vec![AlbertSource {
                content: "IRIT travaille sur l'apprentissage automatique à Toulouse.".to_string(),
                metadata: json!({
                    "source_type": "laboratoire",
                    "lab_name": "IRIT",
                    "rnsr": "200317720R"
                }),
                score: Some(0.89),
            }],
            contacts: vec![ContactEntry {
                name: "Camille DUPONT".to_string(),
                kind: "Chercheur HAL".to_string(),
                unit: "IRIT (200317720R)".to_string(),
                email: Some("camille.dupont@irit.example".to_string()),
                phone: Some("05 61 55 00 00".to_string()),
                website: Some("https://hal.science/search/index/?q=authIdHal_s:camille-dupont".to_string()),
                id_hal: Some("camille-dupont".to_string()),
                source_refs: vec![1],
            }],
            audit_status: Some("verified".to_string()),
            ungrounded_identifiers: vec![],
            harvest_date: Some("2026-12-17 15:00 UTC".to_string()),
        }
    }

    #[test]
    fn test_export_markdown() {
        let md_bytes = export_markdown(&sample_payload());
        let md = String::from_utf8(md_bytes).expect("Valid UTF-8 Markdown");
        assert!(md.starts_with("# Laboratoires de recherche en IA à l'Université de Toulouse"));
        assert!(md.contains("Synthèse d'aide à la décision"));
        assert!(md.contains("Quels laboratoires travaillent sur l'IA à l'UT ?"));
        assert!(md.contains("IRIT (UMR 5505)"));
        assert!(md.contains("Carnet de contacts — Index des personnes citées"));
        assert!(md.contains("Camille DUPONT"));
        assert!(md.contains("camille.dupont@irit.example"));
        assert!(md.contains("Fiabilité et précautions anti-hallucination"));
        assert!(md.contains("openweight-medium"));
        assert!(md.contains("SAPS Université de Toulouse"));
        assert!(!md.contains("Philippe BAQUÉ"));
        assert!(!md.contains("baque.fr"));
    }

    #[test]
    fn test_export_odt_valid_zip_and_xml() {
        let bytes = export_odt(&sample_payload()).expect("ODT export should succeed");
        assert!(bytes.starts_with(b"PK"));
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("Valid ZIP");
        let mut content = String::new();
        archive
            .by_name("content.xml")
            .expect("content.xml present")
            .read_to_string(&mut content)
            .unwrap();
        let mut meta = String::new();
        archive
            .by_name("meta.xml")
            .expect("meta.xml present")
            .read_to_string(&mut meta)
            .unwrap();
        assert!(meta.contains("<dc:title>Laboratoires de recherche en IA à l&apos;Université de Toulouse</dc:title>"));
        assert!(meta.contains("<dc:creator>SAPS Université de Toulouse</dc:creator>"));
        assert!(content.contains("Pictures/ut-logo.png"));
        assert!(content.contains("Synthèse d&apos;aide à la décision"));
        assert!(content.contains("SAPS Université de Toulouse"));
        assert!(!content.contains("Philippe BAQUÉ"));
        assert!(content.contains("IRIT (UMR 5505)"));
        assert!(content.contains("Carnet de contacts — Index des personnes citées"));
        assert!(content.contains("<text:a xlink:type=\"simple\" xlink:href=\"mailto:camille.dupont@irit.example\">"));
        assert!(content.contains("Fiabilité et précautions anti-hallucination"));
        assert!(content.contains("openweight-medium"));
        assert!(content.contains("table:table"));
        assert!(archive.by_name("Pictures/ut-logo.png").is_ok());
        assert!(archive.by_name("mimetype").is_ok());
        assert!(archive.by_name("styles.xml").is_ok());
    }

    #[test]
    fn test_export_pdf_structure_and_winansi() {
        let mut payload = sample_payload();
        payload.title = Some("Évaluation e\u{0301}cologique à l'UT".to_string());
        let bytes = export_pdf(&payload).expect("PDF export should succeed");
        let pdf_str = String::from_utf8_lossy(&bytes);
        assert!(pdf_str.starts_with("%PDF-1.4"));
        assert!(pdf_str.contains("/Info 7 0 R"));
        assert!(pdf_str.contains("/Im1 8 0 R"));
        assert!(pdf_str.contains("/Im1 Do"));
        assert!(pdf_str.contains("WinAnsiEncoding"));
        assert!(pdf_str.contains("\\311valuation \\351cologique \\340 l'UT"));
        assert!(pdf_str.contains("Synth\\350se d'aide \\340 la d\\351cision"));
        assert!(pdf_str.contains("Fiabilit\\351 et pr\\351cautions anti-hallucination"));
        assert!(pdf_str.contains("openweight-medium"));
        assert!(pdf_str.contains("SAPS Universit\\351 de Toulouse"));
        assert!(pdf_str.contains("Carnet de contacts - Index des personnes cit\\351es"));
        assert!(pdf_str.contains("/Subtype /Link"));
        assert!(pdf_str.contains("/URI (https://hal.science/search/index/?q=authIdHal_s:camille-dupont)"));
        assert!(!pdf_str.contains("Philippe"));
        assert!(pdf_str.contains("\\340")); // 'à' in WinAnsi octal
        assert!(pdf_str.contains("\\200")); // '€' in WinAnsi octal
        assert!(pdf_str.trim_end().ends_with("%%EOF"));
    }

    #[test]
    fn test_suggest_export_filename_representative_and_short() {
        let make = |role: &str, extended: bool, q: &str, title: Option<&str>| ExportPayload {
            role: role.to_string(),
            collection_name: "SAPS Toulouse".to_string(),
            collection_id: 1,
            extended,
            question: q.to_string(),
            title: title.map(str::to_string),
            answer: String::new(),
            sources: vec![],
            contacts: vec![],
            audit_status: None,
            ungrounded_identifiers: vec![],
            harvest_date: None,
        };

        assert_eq!(
            suggest_export_filename(
                &make(
                    "mediateur",
                    false,
                    "Quels laboratoires travaillent sur l'IA à l'UT ?",
                    Some("Titre : \"L'intelligence artificielle dans les laboratoires de l'UT.\"")
                ),
                ExportFormat::Pdf
            ),
            "saps-ut-intelligence-artificielle-laboratoires-mediateur.pdf"
        );
        assert_eq!(
            suggest_export_filename(
                &make("elu", false, "Quels laboratoires travaillent sur l'IA à l'UT ?", None),
                ExportFormat::Pdf
            ),
            "saps-ut-laboratoires-ia-elu.pdf"
        );
        assert_eq!(
            suggest_export_filename(
                &make("elu", false, "Quelles expertises locales sur la gestion de l'eau et les délibérations récentes ?", None),
                ExportFormat::Odt
            ),
            "saps-ut-expertises-locales-gestion-eau-elu.odt"
        );
        assert_eq!(
            suggest_export_filename(
                &make("mediateur", false, "Quels laboratoires travaillent sur l'IA et l'environnement sans projet SAPS ?", None),
                ExportFormat::Markdown
            ),
            "saps-ut-laboratoires-ia-environnement-sans-projet-mediateur.md"
        );
        assert_eq!(
            suggest_export_filename(
                &make(
                    "mediateur",
                    false,
                    "Quels laboratoires travaillent sur l'IA à l'UT ?",
                    Some("Évaluation écologique et IA dans les laboratoires de l'UT")
                ),
                ExportFormat::Pdf
            ),
            "saps-ut-evaluation-ecologique-ia-laboratoires-mediateur.pdf"
        );
        assert_eq!(
            suggest_export_filename(&make("mediateur", false, "   ???   ", None), ExportFormat::Pdf),
            "saps-ut-synthese-mediateur.pdf"
        );
        assert_eq!(
            suggest_export_filename(
                &make("mediateur_ut", false, "Quelles plateformes et experts UT sur la robotique ?", None),
                ExportFormat::Pdf
            ),
            "saps-ut-plateformes-experts-robotique-mediateur-ut.pdf"
        );
        assert_eq!(
            suggest_export_filename(
                &make("elu", true, "Quels leviers sur la gestion de l'eau ?", None),
                ExportFormat::Pdf
            ),
            "saps-ut-leviers-gestion-eau-elu-etendu.pdf"
        );
        assert_eq!(
            suggest_export_filename(
                &make("mediateur_ut", true, "Quelles plateformes UT sur la robotique ?", None),
                ExportFormat::Odt
            ),
            "saps-ut-plateformes-robotique-mediateur-ut-etendu.odt"
        );
    }

    #[test]
    fn test_export_extended_banner_pdf_and_md() {
        let mut payload = sample_payload();
        payload.extended = true;
        let md = String::from_utf8(export_markdown(&payload)).unwrap();
        assert!(md.contains("Recherche étendue (+ Toulouse Métropole"));
        assert!(md.contains("dépassent le cadre 100 % scientifique"));

        let pdf = String::from_utf8_lossy(&export_pdf(&payload).unwrap()).into_owned();
        assert!(pdf.contains("Recherche \\351tendue"));
        assert!(pdf.contains("hors cadre 100 % scientifique"));
    }

    #[test]
    fn test_pdf_cleans_dashes_quotes_and_spaces() {
        let mut payload = sample_payload();
        payload.title = Some("« Agro‑écologie » — Synthèse d’aide".to_string());
        payload.answer = "1️⃣ **Données non‑validées** : “l’UT” – `TEST‑01` « provisoire ».".to_string();
        let bytes = export_pdf(&payload).expect("PDF export should clean typography");
        let pdf_str = String::from_utf8_lossy(&bytes);
        assert!(pdf_str.contains("Agro-\\351cologie"));
        assert!(pdf_str.contains("non-valid\\351es"));
        assert!(pdf_str.contains("l'UT"));
        assert!(pdf_str.contains("TEST-01"));
        assert!(pdf_str.contains("\"provisoire\""));
    }
}
