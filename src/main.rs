use anyhow::{anyhow, Context, Result};
use saps_harvester::albert::{
    ask_albert, push_to_albert, DEFAULT_COLLECTION_NAME,
};
use saps_harvester::harvester::{build_http_client, run_harvest};
use saps_harvester::server::serve_web_ui;
use saps_harvester::ut_data::run_ut_import;
use std::env;
use std::path::Path;

fn print_usage() {
    println!(
        r#"saps_harvester — Moissonneur SAPS Université de Toulouse / COMUE & client Albert API

USAGE:
  saps_harvester [harvest]
      Moissonne AureHAL, HAL, Data ANR SAPS, scanR (#dataESR) et Toulouse Métropole
      puis génère les fichiers JSON dans output_albert/ (et importe data_ut/ s'il existe).

  saps_harvester import-ut [--dir <DIR>] [--no-hal]
      Parse les fiches de compétences scientifiques DReV UT (PDF) et le fichier Excel
      d'experts volontaires UT dans <DIR> (défaut: data_ut), produit les corpus
      output_albert/albert_ut_*.json et génère le rapport de pré-identification
      output_albert/ut_experts_identifications (.md, .csv, .json).
      Options :
        --dir <DIR>   Dossier contenant CartographieUT/*.pdf et *.xlsx (défaut: data_ut)
        --no-hal      Désactive la vérification complémentaire en ligne sur HAL (2022-2026)

  saps_harvester push-albert [--collection <NOM>] [--replace]
      Envoie output_albert/*.json dans une collection Albert API (nécessite ALBERT_API_KEY).
      Options :
        --collection <NOM>   Nom de la collection Albert (défaut: "SAPS Toulouse")
        --replace            Supprime les documents existants de la collection avant réimport

  saps_harvester ask --role <elu|mediateur|mediateur_ut> [--collection <NOM>] "<QUESTION>"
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
    let client = build_http_client()?;

    let cmd = args.first().map(String::as_str).unwrap_or("harvest");
    match cmd {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "harvest" => {
            run_harvest(&client, output_dir).await?;
            let data_ut = Path::new("data_ut");
            if data_ut.is_dir() {
                println!("\nDossier interne data_ut/ détecté -> import des fiches UT & experts...");
                let summary = run_ut_import(&client, data_ut, output_dir, true).await?;
                println!(
                    "  -> {} unités DReV ({} fiches) + {} experts volontaires UT indexés.",
                    summary.pdf_units, summary.competence_docs, summary.active_experts
                );
                println!("  -> Rapport d'identification : {}", summary.report_md_path);
            }
            Ok(())
        }
        "import-ut" => {
            let mut dir = "data_ut".to_string();
            let mut verify_hal = true;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--dir" => {
                        i += 1;
                        dir = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --dir"))?
                            .clone();
                    }
                    "--no-hal" => verify_hal = false,
                    other => return Err(anyhow!("Option inconnue: {}", other)),
                }
                i += 1;
            }
            let summary = run_ut_import(&client, Path::new(&dir), output_dir, verify_hal).await?;
            println!("Import UT terminé depuis '{}' :", summary.data_dir);
            println!(
                "  - Unités DReV (PDF)     : {} ({} documents indexables)",
                summary.pdf_units, summary.competence_docs
            );
            println!(
                "  - Répondants Excel      : {} ({} profils actifs / volontaires)",
                summary.survey_rows, summary.active_experts
            );
            println!(
                "  - Vérification HAL      : {}",
                if summary.hal_verified { "oui" } else { "non (--no-hal)" }
            );
            println!("  - Rapport Markdown      : {}", summary.report_md_path);
            println!("  - Tableau Excel/CSV     : {}", summary.report_csv_path);
            Ok(())
        }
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
                return Err(anyhow!(
                    "Question manquante. Ex: saps_harvester ask --role elu \"Quels leviers sur la ressource en eau ?\""
                ));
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
