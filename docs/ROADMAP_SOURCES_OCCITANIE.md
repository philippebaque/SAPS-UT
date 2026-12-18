# Recommandations d'extension du moissonnage SAPS-UT (périmètre strict Occitanie)

> Mémo conservé en l'état pour les futures évolutions du moissonneur (`src/harvester.rs` / `src/ut_data.rs`) tout en préservant la séparation entre le **socle 100 % scientifique** et la collection **Recherche étendue**.

---

## A. Nouvelles sources pour le socle « 100 % scientifique » (filtrables strictement sur l'Occitanie)

| Source / API | Ce qu'elle contient | Filtre strict Occitanie | Intérêt pour SAPS-UT |
| :--- | :--- | :--- | :--- |
| **1. `theses.fr` (ABES — API JSON)** | Thèses soutenues et **en préparation**, directeurs de thèse, écoles doctorales et résumés. | Filtrage par codes `RNSR` des laboratoires ou établissements d'Occitanie (UT, Toulouse, Montpellier, Albi, Tarbes, Perpignan, Nîmes…). | Repère la **relève scientifique** et les sujets émergents **avant même qu'ils ne soient publiés dans HAL**, avec le couple *(doctorant + directeur de thèse)*. |
| **2. Référentiel RNSR & établissements sur `#dataESR`** (`fr-esr-structures-recherche-publiques-actives` + `fr-esr-principaux-etablissements-enseignement-superieur`) | Référentiel ministériel officiel des établissements et unités actives : **codes RNSR, tutelles exactes, domaines scientifiques ERC/CNU, thématiques, localisation**. | ✅ **Intégré au moissonnage (`v1.8.4`)** sur `reg_nom="Occitanie"` (établissements) et `code_postal` académie de Toulouse (`09, 12, 31, 32, 46, 65, 81, 82`) pour qualifier dynamiquement tutelles et RNSR actifs ; élargissement texte intégral sur toute l'Occitanie Est possible ensuite. | Évite de rater une unité peu déposante dans HAL, corrige/complète les rattachements d'unités et permet d'élargir proprement **au-delà de Toulouse** à toute la COMUE / Occitanie (Tarbes, Albi, Castres, Auch, Rodez…). |
| **3. Projets ANR génériques & France 2030 (`#dataESR` / `data.anr.fr`)** (`fr-esr-projets-de-recherche`, hors seul volet SAPS) | Ensemble des projets ANR, PEPR et financements France 2030 retenus. | Filtrage par `region="Occitanie"` ou par code `RNSR` des partenaires. | Complète `scanR` avec les **résumés complets des projets** et identifie les coordinateurs scientifiques en Occitanie (souvent absents des simples fiches HAL). |
| **4. Projets européens CORDIS (Horizon Europe / H2020)** | Projets européens, partenaires, budgets et résumés scientifiques. | Filtrage géographique sur `region=Occitanie` (NUTS2 `FRJ1` Languedoc-Roussillon + `FRJ2` Midi-Pyrénées) ou sur les organisations UT/CNRS/INRAE d'Occitanie. | Met en évidence les équipes toulousaines et occitanes insérées dans des **consortiums européens** (climat, transition agroécologique, IA, santé…). |
| **5. Magazines & dispositifs SAPS du `#dataESR`** | Jeux ouverts du MESR recensant les médias/revues *« Sciences, recherche, société »* et actions de culture scientifique portées par les établissements. | Filtrage par établissement / académie Toulouse & Montpellier. | Utile pour la **Vue Médiateur** : savoir quels vecteurs de médiation (revues, portails *Exploreur* de l'UT, etc.) existent déjà sur le site. |

---

## B. Nouvelles sources pour le mode « Recherche étendue » (politiques publiques & terrain en Occitanie)

Comme pour **Toulouse Métropole**, ces sources ne sont pas académiques : les isoler dans la collection étendue préserve la pureté du mode **100 % scientifique** tout en donnant beaucoup de relief aux décisions publiques des élus.

| Source / API | Ce qu'elle contient | Filtre strict Occitanie | Intérêt pour les élus & médiateurs |
| :--- | :--- | :--- | :--- |
| **1. `data.laregion.fr` (Région Occitanie — Délibérations & Subventions)** | Délibérations régionales et registre des subventions votées (dont **Défis Clés Occitanie**, appels à projets innovation/ESR, transition écologique, eau, hydrogène, biodiversité…). | Natif 100 % **Région Occitanie** (API Opendatasoft v2.1 identique à celle de Toulouse Métropole). | Permet de relier une thématique scientifique UT aux **Défis Clés** financés par la Région (souvent portés conjointement entre Toulouse et Montpellier) et aux priorités politiques régionales. |
| **2. `data.ademe.fr` (ADEME — Open Data Transition Écologique)** | Données territoriales déchets, économie circulaire, énergie, bilans gaz à effet de serre, mobilité, projets soutenus par l'ADEME. | Filtrage sur `code_region="76"` (Occitanie) ou départements (`31`, `09`, `12`, `32`, `46`, `65`, `81`, `82`, etc.). | Très fort complément sur des sujets comme la **gestion des déchets**, la méthanisation ou l'énergie pour croiser chiffres réels du territoire et compétences LGC / LMDC / CRBE. |
| **3. Portails Open Data des autres EPCI / Métropoles d'Occitanie** (ex. Montpellier Méditerranée Métropole, Sicoval, Grand Albigeois) | Délibérations et politiques locales hors Toulouse Métropole. | Déjà restreint aux collectivités occitanes (API Opendatasoft/data.gouv). | Utile dès que SAPS-UT s'ouvre à l'ensemble du périmètre COMUE / sites territoriaux de l'UT (Tarbes, Albi, Castres, Auch, Figeac…). |

---

## C. Priorités d'intégration recommandées

Pour garder un corpus rapide, propre et sans dilution des scores `openweight-rerank` :

1. **Top 2 le plus rentable côté scientifique (sans changer l'équilibre du RAG) :**
   - **`fr-esr-structures-recherche-publiques-actives` (Occitanie)** — ✅ **mis en œuvre dès la `v1.8.4`** pour l'extraction dynamique des RNSR et tutelles actives du périmètre académique/COMUE de Toulouse (avec repli hors-ligne).
   - **`theses.fr` (via `RNSR`)** *(à venir)* en ajoutant seulement les *thèses en cours et récentes* aux fiches laboratoires/chercheurs pour enrichir la détection d'experts de terrain.
2. **Top 1 le plus rentable côté « Recherche étendue » :**
   - **`data.laregion.fr` (Délibérations / Subventions Région Occitanie + Défis Clés)** *(à venir)* indexé dans la collection `· Métropole / Territoires`, afin que la **Vue Élu** couvre à la fois l'échelle métropolitaine toulousaine et la stratégie régionale (notamment les **Défis Clés Occitanie**).

---

## D. Sélection dynamique des structures & traçabilité (`✅ Mis en œuvre dans la v1.8.4`)

Pour éviter qu'une liste statique de tutelles ne bloque l'émergence de nouveaux acteurs ou partenaires sur le territoire, les trois mécanismes suivants sont désormais actifs dans l'application ([src/harvester.rs](file:///Users/philoxera/SAPS/saps_harverster/src/harvester.rs), [src/main.rs](file:///Users/philoxera/SAPS/saps_harverster/src/main.rs), [src-tauri/src/main.rs](file:///Users/philoxera/SAPS/saps_harverster/src-tauri/src/main.rs)) :

1. **Qualification dynamique via `#dataESR` (`fetch_dynamic_esr_registry`) :** chargement en début de moissonnage des établissements d'Occitanie (`fr-esr-principaux-etablissements-enseignement-superieur`) et des unités RNSR actives de l'académie/COMUE (`fr-esr-structures-recherche-publiques-actives`, départements `09, 12, 31, 32, 46, 65, 81, 82`) afin d'accepter dynamiquement leurs tutelles et `RNSR` sans toucher au code.
2. **Promotion automatique par activité HAL réelle :** toute structure AureHAL marquée `VALID`, non administrative (`!looks_like_hospital_ward_or_admin`), sans `RNSR` ni tutelle connue dans `#dataESR`, est testée sur HAL et intégrée automatiquement dès qu'elle compte au moins `5` publications récentes (`2022–2026`).
3. **Journal des écarts & extension sans recompilation :**
   - Production systématique de `output_albert/aurehal_ignored.json` listant chaque structure écartée, ses tutelles, son volume HAL observé et le motif d'exclusion ;
   - Ajout libre de tutelles, `RNSR` ou `structId` sans recompiler via le champ **« Tutelles / structures additionnelles »** dans **⚙ Paramètres**, l'option CLI `--extra-tutelles`, `SAPS_EXTRA_TUTELLES` ou le fichier `output_albert/extra_structures.txt`.
