# SAPS-ALBERT (`saps_harvester`)

Moissonneur Rust asynchrone et client RAG pour **Albert API** (DINUM), conçu pour alimenter une plateforme d’aide à la décision **Science Avec et Pour la Société (SAPS)** sur le périmètre de l’**Université de Toulouse / COMUE** :

- **Vue Élu** : synthèse des consensus scientifiques, leviers d’action publique et rapprochement avec les délibérations de Toulouse Métropole.
- **Vue Médiateur SAPS** : identification des experts (IdHAL), des laboratoires (RNSR/UMR), des projets financés et repérage des *« trous dans la raquette »* (`has_anr_saps: false`).

## Sources moissonnées

1. **AureHAL** (`api.archives-ouvertes.fr/ref/structure/`) : unités de recherche du site toulousain (regroupement `VALID` / `OLD` par RNSR ou code UMR/UR).
2. **HAL** (`api.archives-ouvertes.fr/search/`) : publications 2022–2026 (`labStructRnsrIdExt_s`, `labStructId_i`) et attribution des chercheurs affiliés (`structHasAuthIdHal_fs`, `authFullNameIdHal_fs`).
3. **Data ANR SAPS** (`data.anr.fr`, jeux `saps-projets` + `saps-partenaires`) : projets SAPS nationaux et toulousains rapprochés des laboratoires.
4. **scanR / #dataESR** (`data.enseignementsup-recherche.gouv.fr`, `export-des-financements-exposes-dans-scanr`) : financements récents ANR et Horizon Europe par RNSR.
5. **Open Data Toulouse Métropole** (`data.toulouse-metropole.fr`) : délibérations 2023–2026 sur les compétences sociétales, environnementales et territoriales.

## Compilation

```bash
cargo build --release
```

## Utilisation

### 1. Moissonnage (`harvest`)

```bash
./target/release/saps_harvester harvest
```

Génère dans `output_albert/` :
- `albert_laboratoires.json`
- `albert_chercheurs.json`
- `albert_projets_saps.json`
- `albert_territorial_toulouse.json`
- `albert_prompts.json`

### 2. Indexation dans Albert API (`push-albert`)

```bash
export ALBERT_API_KEY="votre_jeton_bearer_proconnect"
./target/release/saps_harvester push-albert --collection "SAPS Toulouse" --replace
```

### 3. Interrogation RAG en ligne de commande (`ask`) — conservé via `instance_albert.sh`

```bash
./instance_albert.sh
# ou directement :
./target/release/saps_harvester ask --role elu "Quelles expertises locales sur la gestion de l'eau ?"
./target/release/saps_harvester ask --role mediateur "Quels laboratoires travaillent sur l'IA à l'UT ?"
```

### 4. Interface Web HTML (`serve` / `serve_albert.sh`)

```bash
./serve_albert.sh --port 8080
# puis ouvrir http://127.0.0.1:8080
```

L’interface web charge automatiquement la clé `ALBERT_API_KEY` depuis `instance_albert.sh` (s’il est présent) ou depuis l’environnement, propose le sélecteur **Vue Médiateur SAPS / Vue Élu**, des questions types, le rendu Markdown lisible (tableaux, titres, listes, export/impression PDF) et le détail des sources vérifiées utilisées par Albert.

*(Voir [instance_albert.sh.example](instance_albert.sh.example) pour un script prêt à l’emploi ; `instance_albert.sh` est exclu par `.gitignore` afin de protéger `ALBERT_API_KEY`.)*
