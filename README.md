# SAPS-UT (`saps_harvester`)

Plateforme d’aide à la décision **Science Avec et Pour la Société (SAPS)** pour l’**Université de Toulouse / COMUE**, combinant un moissonneur Rust asynchrone, un client RAG **Albert API** (DINUM), une interface Web et une application Desktop multiplateforme (Rust + Tauri v2) :

- **Vue Élu / Décideur** : synthèse des consensus scientifiques locaux, leviers d’action publique et rapprochement avec les délibérations de Toulouse Métropole.
- **Vue Médiateur SAPS** : identification des experts (IdHAL), des laboratoires (RNSR/UMR), des projets financés et repérage des *« trous dans la raquette »* (`has_anr_saps: false`).
- **Médiateur · Vision UT** : croisement des **fiches de compétences scientifiques DReV de l’Université de Toulouse** et du vivier d’**experts volontaires UT** (lus dynamiquement lors du moissonnage depuis le dépôt `fichiers.numerique.gouv.fr` sans embarquer de fichiers bruts dans l’application, et exclus de Git) avec HAL/scanR/ANR SAPS pour proposer équipes, responsables, plateformes techniques et chercheurs UT.
- **Titrage, Carnet de contacts & exports directs** : génération automatique d’un titre court et représentatif via Albert API, extraction déterministe d’un **Carnet de contacts — Index des personnes citées** (e-mail, téléphone, site web, IdHAL issus exclusivement des sources vérifiées), puis sauvegarde en **PDF**, **ODT** et **Markdown** avec liens hypertextes cliquables, encadré méthodologique et sources vérifiées.
- **Socle 100 % scientifique par défaut & transparence** : deux modes d’interrogation bien distincts — **100 % scientifique** (exclusion des délibérations politiques locales) et **Recherche étendue (+ Toulouse Métropole)** (avec bandeau d’avertissement et suffixe `-etendu` sur les fichiers exportés) — accompagnés d’une barre de progression en temps réel.

---

## Fiabilité des réponses & dispositif anti-hallucination

Afin de solidifier les synthèses d’aide à la décision et de réduire au minimum les risques d’hallucination, **SAPS-UT** enchaîne **cinq verrouillages complémentaires** avant toute restitution à l’écran ou en export :

| Étape | Mécanisme mis en œuvre | Ce que cela garantit |
| :--- | :--- | :--- |
| **1. Périmètre cloisonné** | Bouton principal **100 % scientifique** actif par défaut ; les délibérations de Toulouse Métropole sont isolées dans la collection `<collection> · Métropole` et consultées uniquement en **Recherche étendue**. | Évite tout amalgame entre actes politiques territoriaux et production scientifique académique dans le top 40 initial. |
| **2. Découpage intégral & seuil `rerank`** | Découpage logique sans troncature (HAL + DReV), recherches parallèles, pré-équilibrage (max 45 candidats) puis réordonnancement **`openweight-rerank`** avec plancher `1 %` sur quotas (`4 DReV + 3 HAL + 3 UT-EXP` en Vision UT, exclusion du bruit à `0 %` < `0,5 %`) et **abstention préventive** sous `1,5 %`. | Évite de perdre des publications ou fiches DReV/HAL sous l'afflux de réponses d'enquête, garantit la diversité des sources et exclut le bruit à `0 %`. |
| **3. Rédaction ancrée, `[Source N]` & Carnet de contacts** | Synthèse **`openweight-large`** (`0,05`) sans extrapolation de livrables absents des extraits ni allusion délibération hors mode étendu, puces **`[Source N]`** et carnet de contacts vérifié (directions DReV, chercheurs HAL et pistes `IdHAL` à confirmer). | Empêche l’invention d’identifiants, de livrables ou de coordonnées et fournit un carnet de contacts immédiat en fin d’analyse et d’exports. |
| **4. Double passe d’audit rapide (`AUDIT_OK`)** | Relecture indépendante par **`openweight-medium`** à **température `0,0`** sur un contexte compacté (~12 000 car.) différenciée selon le mode (réponse rapide `AUDIT_OK` ou correction ciblée, timeout 85 s sans double attente sur timeout) et statut cliquable. | Évite les expirations sur gros contexte, assure l'isolation du mode 100 % scientifique et corrige la séparation `2a` / `2b`. |
| **5. Contrôle algorithmique, pôles UT, fraîcheur & retour terrain** | Vérification regex des codes (`RNSR`, `UMR`, `UT-EXP`, `DEL`, montants), chercheurs titrés, garde-fou déterministe sur la colonne **`Pôle UT`** (`H-SHS` recopié / `MST21` → `MST2I`), réserve DReV, alerte corpus > 30 j et retour `👍/👎`. | Garantit l'exactitude des pôles UT en tableau, annote tout élément non étayé et enrichit le jeu d’évaluation `eval`. |

> **Transparence pour les décideurs :** chaque synthèse générée et chaque document exporté inclut explicitement la liste complète des extraits vérifiés ayant servi à la rédaction ainsi que le rappel de ces précautions méthodologiques.

### Comment interpréter les badges de contrôle affichés dans l’application

| Badge affiché | Signification et conduite à tenir |
| :--- | :--- |
| **`✓ Audit passe 2 vérifié`** *(vert)* | Les deux passes IA (`openweight-large` à `0,05` puis relecture `openweight-medium` à `0,0`) ainsi que les contrôles algorithmiques se sont exécutés intégralement. |
| **`⚠ Repli contrôle algorithmique`** *(jaune)* | La réponse a bien été rédigée par le modèle principal (`openweight-large`, température `0,05`) sur les extraits `rerank`, mais la seconde passe de relecture (`openweight-medium`) n’a pas abouti dans le délai imparti (85 s sur contexte compacté ou erreur transitoire, repli rapide sans double attente). **Ce n’est pas une erreur bloquante :** les contrôles algorithmiques déterministes (`RNSR`, `UMR`, `UT-EXP`, `DEL`, montants, pôles UT et réserves DReV) restent pleinement appliqués ; le badge vous informe simplement par transparence d’utiliser les puces **`[Source N]`** pour un contrôle visuel direct. |
| **`⚠ Abstention préventive`** *(jaune)* | Aucun extrait n’atteint le seuil minimal de pertinence (`1,5 %` sur `openweight-rerank`). L’application préfère ne pas répondre plutôt que d’extrapoler ; reformulez avec des termes scientifiques toulousains ou activez **Recherche étendue**. |

---

## Télécharger l’application Desktop (macOS, Windows, Linux)

Les installateurs précompilés sont publiés dans la rubrique **Releases** du dépôt :
 **https://github.com/philippebaque/saps-ut/releases**

| Système | Fichiers à télécharger dans la dernière release | Installation |
| :--- | :--- | :--- |
| **macOS (Apple Silicon M1–M4)** | `SAPS-UT_*_aarch64.dmg` (ou `SAPS-UT_*_universal.dmg`) | Ouvrir le `.dmg` et glisser `SAPS-UT.app` dans `/Applications`. |
| **macOS (Intel)** | `SAPS-UT_*_x64.dmg` (ou `SAPS-UT_*_universal.dmg`) | Ouvrir le `.dmg` et glisser `SAPS-UT.app` dans `/Applications`. |
| **Windows (64 bits)** | `SAPS-UT_*_x64-setup.exe` ou `SAPS-UT_*_x64_en-US.msi` | Lancer l’installateur et suivre l’assistant Windows. |
| **Linux (Debian / Ubuntu)** | `SAPS-UT_*_amd64.deb` | `sudo apt install ./SAPS-UT_*_amd64.deb` |
| **Linux (autres distributions)** | `SAPS-UT_*_amd64.AppImage` | `chmod +x SAPS-UT_*_amd64.AppImage && ./SAPS-UT_*_amd64.AppImage` |

> **Note macOS (Gatekeeper) :** si l’application n’est pas signée/notarisée avec un certificat Apple Developer payant, macOS peut afficher un avertissement au premier lancement. Faites un **clic droit → Ouvrir** sur `SAPS-UT.app`, ou exécutez dans le Terminal :
> ```bash
> xattr -cr /Applications/SAPS-UT.app
> ```
> De la même façon sous Windows, cliquez sur *Informations complémentaires → Exécuter quand même* si SmartScreen s’affiche.

### Premier démarrage de l’application Desktop

1. Cliquez sur **⚙ Paramètres** en haut à gauche.
2. Renseignez votre jeton **`ALBERT_API_KEY`** (obtenu via ProConnect sur `https://ia.numerique.gouv.fr/outils-ia/albert-api/` / `https://albert.playground.etalab.gouv.fr`) puis cliquez sur **Enregistrer** (stockage automatique dans le **trousseau sécurisé du système** : Keychain macOS, DPAPI Windows ou Secret Service / `chmod 0600` Linux).
3. Optionnel : cliquez sur **Moissonner les données** puis **Indexer dans Albert** si vous souhaitez reconstruire ou mettre à jour la collection locale.
4. Utilisez le bouton **? Aide** à tout moment pour consulter le mode d’emploi et les bonnes pratiques de sécurité pour votre clé API.

---

## Sources ouvertes moissonnées

1. **AureHAL + `#dataESR` dynamique** (`api.archives-ouvertes.fr/ref/structure/` + `fr-esr-principaux-etablissements-enseignement-superieur` + `fr-esr-structures-recherche-publiques-actives`) : qualification dynamique des tutelles et `RNSR` actifs sur l'Occitanie / académie de Toulouse, promotion automatique des unités actives sans RNSR dès `>= 5` publications HAL, journal des écarts dans `output_albert/aurehal_ignored.json` et extension configurable sans recompilation (`--extra-tutelles`, `extra_structures.txt` ou **⚙ Paramètres**).
2. **HAL** (`api.archives-ouvertes.fr/search/`) : publications 2022–2026 (`labStructRnsrIdExt_s`, `labStructId_i`) et chercheurs affiliés (`structHasAuthIdHal_fs`, `authFullNameIdHal_fs`).
3. **Data ANR SAPS** (`data.anr.fr`, jeux `saps-projets` + `saps-partenaires`) : projets SAPS nationaux et toulousains rapprochés des laboratoires.
4. **scanR / #dataESR** (`data.enseignementsup-recherche.gouv.fr`, `export-des-financements-exposes-dans-scanr`) : financements récents ANR et Horizon Europe par RNSR.
5. **Open Data Toulouse Métropole** (`data.toulouse-metropole.fr`) : délibérations 2020–2026 sur les compétences sociétales, environnementales et territoriales *(exclues par défaut en mode 100 % scientifique et activées uniquement sur clic sur « Recherche étendue »)*.

---

## Utilisation en ligne de commande (CLI), script Bash & serveur local

### Compilation du binaire CLI (`saps_harvester`)

```bash
cargo build --release
```

### 1. Script Bash tout-en-un (`instance_albert.sh`)

Copiez le modèle fourni et renseignez votre clé Albert API (`instance_albert.sh` est ignoré par Git) :

```bash
cp instance_albert.sh.example instance_albert.sh
chmod 700 instance_albert.sh
# Éditer instance_albert.sh pour y placer export ALBERT_API_KEY="sk-..."
./instance_albert.sh
```

### 2. Commandes CLI unitaires (`harvest`, `push-albert`, `ask`)

```bash
export ALBERT_API_KEY="votre_jeton_bearer_proconnect"

# Moissonnage -> génère output_albert/*.json (+ aurehal_ignored.json ; sources ouvertes + lecture distante du dépôt UT fichiers.numerique.gouv.fr)
./target/release/saps_harvester harvest

# Optionnel : forcer des tutelles, RNSR ou structId additionnels sans recompiler
./target/release/saps_harvester harvest --extra-tutelles "ONERA, Météo-France, IMT Mines Albi"

# Optionnel : ne moissonner que le dépôt UT distant (PDF DReV + Excel experts)
./target/release/saps_harvester import-ut --url "https://fichiers.numerique.gouv.fr/explorer/items/365b6a6c-fa9d-4448-9be4-4b6f2ccb870a"

# Indexation dans Albert API
./target/release/saps_harvester push-albert --collection "SAPS Toulouse" --replace

# Interrogation RAG directe en CLI (socle 100 % scientifique par défaut)
./target/release/saps_harvester ask --role elu "Quelles expertises scientifiques sur la gestion de l'eau ?"
./target/release/saps_harvester ask --role mediateur "Quels laboratoires travaillent sur l'IA à l'UT ?"
./target/release/saps_harvester ask --role mediateur_ut "Quelles équipes, chercheurs et plateformes UT sur la transition écologique ?"

# Recherche étendue incluant aussi les délibérations administratives de Toulouse Métropole
./target/release/saps_harvester ask --role elu --extended "Quels leviers locaux et délibérations sur la mobilité et le climat ?"

# Évaluation anti-hallucination (Golden Dataset hors-ligne ou sondes réelles Albert API)
./target/release/saps_harvester eval --offline
./target/release/saps_harvester eval --collection "SAPS Toulouse"
```

### 3. Serveur Web local (`serve` / `serve_albert.sh`)

Pour utiliser l’interface HTML dans votre navigateur sur votre poste :

```bash
./serve_albert.sh --port 8080
# ou directement :
./target/release/saps_harvester serve --port 8080 --collection "SAPS Toulouse"
```

Ouvrez ensuite **http://127.0.0.1:8080**. Le script [serve_albert.sh](serve_albert.sh) lit automatiquement `ALBERT_API_KEY` depuis `instance_albert.sh` (ou depuis votre environnement).

---

## Déployer SAPS-UT sur un serveur Web partagé (pour les utilisateurs sans application installée)

Pour mettre l’outil à disposition d’élus, de médiateurs ou d’équipes qui n’installent pas l’application Desktop sur leur poste, la méthode recommandée consiste à héberger **`saps_harvester serve`** sur un serveur Linux (VM institutionnelle, Debian/Ubuntu) derrière un **reverse proxy HTTPS**.

### Architecture et principes de sécurité

- **Écoute locale uniquement :** `saps_harvester serve` écoute volontairement sur `127.0.0.1:<port>` afin de ne jamais être exposé en clair sur Internet.
- **Clé `ALBERT_API_KEY` côté serveur :** la clé API reste stockée dans un fichier d’environnement serveur (`chmod 600`), **jamais transmise au navigateur** des utilisateurs.
- **Contrôle d’accès, quota et traçabilité :** chaque requête consomme du quota Albert API ; le serveur applique nativement une **limitation de débit** (12 requêtes/min par IP sur `/api/ask` et `/api/ask-stream`, `HTTP 429`) et une **journalisation d’audit structurée** (`[AUDIT]`) sans jamais enregistrer la clé API. Protégez en complément l’accès HTTP via le reverse proxy (SSO établissement / OIDC / Shibboleth / LemonLDAP::NG, ou authentification HTTP + restriction IP / VPN de l’Université de Toulouse ou de la COMUE).
- **Exports directs côté navigateur :** sur la version Web, les utilisateurs téléchargent directement les synthèses en `.pdf`, `.odt` et `.md` générées par le serveur, sans plugin ni logiciel supplémentaire.

### 1. Préparer le binaire et le fichier de configuration sécurisé

Sur le serveur Linux (compilation sur place ou copie du binaire compilé) :

```bash
sudo useradd --system --create-home --home-dir /opt/saps-ut --shell /usr/sbin/nologin saps-ut
sudo mkdir -p /opt/saps-ut /etc/saps-ut
sudo cp target/release/saps_harvester /opt/saps-ut/saps_harvester
sudo chown -R saps-ut:saps-ut /opt/saps-ut
```

Créer `/etc/saps-ut/saps-ut.env` (droits stricts `600`) :

```ini
ALBERT_API_KEY=sk-votre_cle_albert_ici
ALBERT_BASE_URL=https://albert.api.etalab.gouv.fr/v1
```

```bash
sudo chmod 600 /etc/saps-ut/saps-ut.env
sudo chown saps-ut:saps-ut /etc/saps-ut/saps-ut.env
```

### 2. Service `systemd` (`/etc/systemd/system/saps-ut.service`)

```ini
[Unit]
Description=SAPS-UT Serveur Web d'aide à la décision (Albert API)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=saps-ut
Group=saps-ut
WorkingDirectory=/opt/saps-ut
EnvironmentFile=/etc/saps-ut/saps-ut.env
ExecStart=/opt/saps-ut/saps_harvester serve --port 8080 --collection "SAPS Toulouse"
Restart=always
RestartSec=5
NoNewPrivileges=yes
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
```

Activation :

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now saps-ut
sudo systemctl status saps-ut
```

### 3. Reverse Proxy HTTPS (Nginx ou Caddy)

#### Option A — Nginx (avec timeout étendu pour le RAG Albert)

> **Important :** le pipeline RAG (`hybrid search` + `rerank` + `openweight-large` + seconde passe d’audit `openweight-medium` avec relance + garde-fous déterministes) peut durer 15 à 90 secondes ; prévoyez `proxy_read_timeout 180s;` et `proxy_buffering off;` afin d’afficher la barre de progression en temps réel (`/api/ask-stream`).

```nginx
server {
    listen 443 ssl http2;
    server_name saps-ut.exemple.fr;

    ssl_certificate     /etc/letsencrypt/live/saps-ut.exemple.fr/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/saps-ut.exemple.fr/privkey.pem;

    # Protection recommandée (à remplacer idéalement par SSO / auth_request / VPN)
    auth_basic "Accès réservé SAPS-UT";
    auth_basic_user_file /etc/nginx/.htpasswd_saps_ut;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_connect_timeout 15s;
        proxy_read_timeout 180s;
        proxy_send_timeout 180s;
        proxy_buffering off;
    }
}
```

#### Option B — Caddy (TLS Let’s Encrypt automatique)

```caddyfile
saps-ut.exemple.fr {
    basic_auth {
        utilisateur $2a$14$hash_genere_par_caddy_hash_password
    }
    reverse_proxy 127.0.0.1:8080
}
```

### 4. Actualisation périodique du corpus moissonné (optionnel)

La consultation Web interroge directement la collection déjà indexée dans Albert API. Pour rafraîchir automatiquement les publications HAL, projets ANR SAPS, scanR et délibérations de Toulouse Métropole (ex. chaque dimanche à 03h00), créez une tâche `cron` ou un `systemd timer` exécutant sous `saps-ut` :

```bash
set -a && source /etc/saps-ut/saps-ut.env && set +a
cd /opt/saps-ut && ./saps_harvester harvest && ./saps_harvester push-albert --collection "SAPS Toulouse" --replace
```

---

## Compilation de l’application Desktop depuis les sources

Le dossier [src-tauri/](src-tauri/) embarque la bibliothèque `saps_harvester` et l’interface [ui/](ui/) dans une application native multiplateforme :

```bash
# Build local macOS Universal (Apple Silicon + Intel)
cargo tauri build --target universal-apple-darwin

# Build local ARM64 ou Intel séparé
cargo tauri build --target aarch64-apple-darwin
cargo tauri build --target x86_64-apple-darwin
```

Le workflow GitHub Actions [.github/workflows/release.yml](.github/workflows/release.yml) génère automatiquement les installateurs pour **macOS** (`.dmg` ARM, Intel, Universal), **Windows** (`.exe` / `.msi`) et **Linux** (`.deb` / `.AppImage`) lors du push d’un tag `v*`.

*(Voir [instance_albert.sh.example](instance_albert.sh.example) pour démarrer rapidement en local ; `instance_albert.sh` est exclu par `.gitignore` afin de protéger `ALBERT_API_KEY`.)*

---

**Auteur :** Philippe BAQUÉ ([philippe@baque.fr](mailto:philippe@baque.fr)) · © 2026 Philippe BAQUÉ
