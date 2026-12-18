use anyhow::{anyhow, Context, Result};
use saps_harvester::albert::{
    ask_albert_with_scope, push_to_albert, run_live_golden_eval, run_offline_golden_eval,
    DEFAULT_COLLECTION_NAME,
};
use saps_harvester::harvester::{build_http_client, run_harvest, run_harvest_with_options};
use saps_harvester::server::serve_web_ui;
use saps_harvester::ut_data::{run_ut_drive_import, DEFAULT_UT_DRIVE_URL};
use std::env;
use std::path::Path;

fn print_usage() {
    println!(
        r#"saps_harvester — Moissonneur SAPS Université de Toulouse / COMUE & client Albert API

USAGE:
  saps_harvester [harvest] [--ut-url <URL>] [--no-ut] [--extra-tutelles <LISTE>]
      Moissonne #dataESR (Occitanie/UT), AureHAL, HAL, Data ANR SAPS, scanR, Toulouse Métropole
      et le dépôt UT (fichiers.numerique.gouv.fr) sans conserver de fichiers bruts localement,
      puis génère les fiches JSON (+ aurehal_ignored.json) dans output_albert/.
      Options :
        --ut-url <URL>             URL LaSuite Fichiers UT (défaut: dépôt UT configuré / UT_DRIVE_URL)
        --no-ut                    Ignore le dépôt UT (sources ouvertes uniquement)
        --extra-tutelles <LISTE>   Tutelles, RNSR ou structId additionnels (virgules ou extra_structures.txt)

  saps_harvester import-ut [--url <URL>] [--no-hal]
      Récupère uniquement les fiches de compétences DReV UT (PDF) et le classeur Excel
      d'experts UT depuis <URL> (défaut: dépôt fichiers.numerique.gouv.fr), génère
      output_albert/albert_ut_*.json et output_albert/ut_experts_identifications (.md, .csv, .json),
      puis supprime les fichiers bruts temporaires.
      Options :
        --url <URL>   URL LaSuite Fichiers UT (défaut: dépôt UT fichiers.numerique.gouv.fr)
        --no-hal      Désactive la vérification complémentaire en ligne sur HAL (2022-2026)

  saps_harvester push-albert [--collection <NOM>] [--replace]
      Envoie output_albert/*.json dans une collection Albert API (nécessite ALBERT_API_KEY).
      Options :
        --collection <NOM>   Nom de la collection Albert (défaut: "SAPS Toulouse")
        --replace            Supprime les documents existants de la collection avant réimport

  saps_harvester ask --role <elu|mediateur|mediateur_ut> [--extended] [--collection <NOM>] "<QUESTION>"
      Interroge Albert sur le socle 100 % scientifique par défaut (ou inclut
      les délibérations Toulouse Métropole avec --extended / --etendu).

  saps_harvester serve [--port <PORT>] [--collection <NOM>]
      Démarre une interface Web HTML locale (défaut: http://127.0.0.1:8080)
      pour poser des questions et afficher les réponses mises en forme.

  saps_harvester eval [--offline] [--collection <NOM>]
      Exécute le jeu d'évaluation Golden Dataset (garde-fous déterministes avec --offline,
      ou sondes RAG complètes sur Albert API).

VARIABLES D'ENVIRONNEMENT :
  ALBERT_API_KEY    Jeton Bearer obtenu sur https://ia.numerique.gouv.fr (ProConnect)
  ALBERT_BASE_URL   URL de base (défaut: https://albert.api.etalab.gouv.fr/v1)
  UT_DRIVE_URL      URL du dossier fichiers.numerique.gouv.fr UT (vide = désactivé)"#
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
            if args.len() <= 1 {
                run_harvest(&client, output_dir).await?;
            } else {
                let mut ut_url_opt: Option<String> = None;
                let mut extra_tutelles_opt: Option<String> = None;
                let mut no_ut = false;
                let mut i = 1usize;
                while i < args.len() {
                    match args[i].as_str() {
                        "--ut-url" => {
                            i += 1;
                            ut_url_opt = Some(
                                args.get(i)
                                    .ok_or_else(|| anyhow!("Valeur manquante après --ut-url"))?
                                    .clone(),
                            );
                        }
                        "--extra-tutelles" => {
                            i += 1;
                            extra_tutelles_opt = Some(
                                args.get(i)
                                    .ok_or_else(|| anyhow!("Valeur manquante après --extra-tutelles"))?
                                    .clone(),
                            );
                        }
                        "--no-ut" => no_ut = true,
                        other => return Err(anyhow!("Option inconnue: {}", other)),
                    }
                    i += 1;
                }
                if no_ut {
                    run_harvest_with_options(&client, output_dir, None, extra_tutelles_opt.as_deref()).await?;
                } else if let Some(u) = ut_url_opt {
                    run_harvest_with_options(&client, output_dir, Some(&u), extra_tutelles_opt.as_deref()).await?;
                } else if extra_tutelles_opt.is_some() {
                    let default_u = env::var("UT_DRIVE_URL").ok().filter(|s| !s.trim().is_empty()).or_else(|| Some(DEFAULT_UT_DRIVE_URL.to_string()));
                    run_harvest_with_options(&client, output_dir, default_u.as_deref(), extra_tutelles_opt.as_deref()).await?;
                } else {
                    run_harvest(&client, output_dir).await?;
                }
            }
            Ok(())
        }
        "import-ut" => {
            let mut url = env::var("UT_DRIVE_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| DEFAULT_UT_DRIVE_URL.to_string());
            let mut verify_hal = true;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--url" => {
                        i += 1;
                        url = args
                            .get(i)
                            .ok_or_else(|| anyhow!("Valeur manquante après --url"))?
                            .clone();
                    }
                    "--no-hal" => verify_hal = false,
                    other => return Err(anyhow!("Option inconnue: {}", other)),
                }
                i += 1;
            }
            let summary = run_ut_drive_import(&client, &url, output_dir, verify_hal).await?;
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
            let mut extended = false;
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
                    "--extended" | "--etendu" => extended = true,
                    other => question_parts.push(other.to_string()),
                }
                i += 1;
            }
            let question = question_parts.join(" ");
            if question.trim().is_empty() {
                return Err(anyhow!(
                    "Question manquante. Ex: saps_harvester ask --role elu \"Quels leviers scientifiques sur la ressource en eau ?\""
                ));
            }
            ask_albert_with_scope(&client, &collection, &role, &question, extended).await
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
        "eval" => {
            let mut offline = false;
            let mut collection = DEFAULT_COLLECTION_NAME.to_string();
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--offline" => offline = true,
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
            let off_rep = run_offline_golden_eval();
            println!(
                "Golden Eval (hors-ligne / déterministe) : {}/{} réussi(s)",
                off_rep.passed, off_rep.total
            );
            for line in &off_rep.details {
                println!("  {}", line);
            }
            if off_rep.passed < off_rep.total {
                return Err(anyhow!("Échec du jeu d'évaluation hors-ligne."));
            }
            if !offline {
                let live_rep = run_live_golden_eval(&client, &collection).await?;
                println!(
                    "\nGolden Eval (Albert API live sur '{}') : {}/{} conforme(s)",
                    collection, live_rep.passed, live_rep.total
                );
                for line in &live_rep.details {
                    println!("  {}", line);
                }
                if live_rep.passed < live_rep.total {
                    return Err(anyhow!("Certaines sondes Golden Eval live nécessitent vérification."));
                }
            }
            Ok(())
        }
        other => Err(anyhow!(
            "Sous-commande inconnue '{}'. Lancez `saps_harvester --help`.",
            other
        )),
    }
}
