use anyhow::{anyhow, Context, Result};
use saps_harvester::albert::{
    ask_albert, push_to_albert, DEFAULT_COLLECTION_NAME,
};
use saps_harvester::harvester::{build_http_client, run_harvest};
use saps_harvester::server::serve_web_ui;
use std::env;
use std::path::Path;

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
    let client = build_http_client()?;

    let cmd = args.first().map(String::as_str).unwrap_or("harvest");
    match cmd {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "harvest" => {
            run_harvest(&client, output_dir).await?;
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
