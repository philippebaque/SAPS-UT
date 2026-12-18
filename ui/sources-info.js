(function (global) {
  "use strict";

  const SAPS_SOURCES_INFO = {
    comue: {
      key: "comue",
      shortLabel: "UT / COMUE",
      title: "Université de Toulouse / COMUE (Périmètre toulousain)",
      tag: "Périmètre institutionnel",
      perimeter: "Site toulousain (COMUE) vs données internes UT",
      question: "Quel périmètre géographique et institutionnel couvrent les réponses ?",
      endpoint: "src/harvester.rs (AUREHAL_TOULOUSE_QUERY) & src/ut_data.rs",
      whatItIs:
        "Le socle ouvert (Vue Médiateur SAPS et Vue Élu) couvre le périmètre de la Communauté d'universités et établissements (COMUE) / Université de Toulouse sur le site toulousain : laboratoires implantés à Toulouse, Auzeville, Castanet, Ramonville, Blagnac, Labège (codes postaux 31xxx) ou rattachés à une tutelle toulousaine (Université de Toulouse, UT Capitole, UT2J, Toulouse INP, INSA Toulouse, ISAE-SUPAERO, ENAC, ENVT, Sciences Po Toulouse, etc., hors entités spatiales CNES purement techniques).",
      howUsed:
        "Toutes les sources ouvertes (AureHAL, HAL, scanR, ANR SAPS) sont moissonnées sur ce site toulousain/COMUE. En revanche, les fiches de compétences DReV et le vivier d'experts volontaires UT-EXP (mode Médiateur · Vision UT) proviennent spécifiquement des données internes de l'Université de Toulouse (UT). Limite assumée : les antennes COMUE hors Haute-Garonne (Albi, Tarbes, Castres, Auch, Rodez) ne sont reprises que si leur fiche AureHAL mentionne explicitement Toulouse ou une tutelle toulousaine.",
      whySelected: [
        "Garantit une cohérence territoriale entre les 5 briques scientifiques sans diluer les scores RAG dans tout le territoire national.",
        "Permet de distinguer clairement la vision élargie site/COMUE (Vue Médiateur SAPS) du pilotage interne propre à l'UT (Médiateur · Vision UT)."
      ]
    },
    aurehal: {
      key: "aurehal",
      shortLabel: "AureHAL",
      title: "1. AureHAL — Référentiel des structures de recherche",
      tag: "Socle 100 % scientifique",
      perimeter: "Structures du site toulousain / COMUE",
      question: "Quelles sont les unités officielles et leurs identifiants RNSR / structId ?",
      endpoint: "https://api.archives-ouvertes.fr/ref/structure/",
      whatItIs:
        "Référentiel officiel des structures de recherche associé à HAL (CNRS / CCSD). Il recense les unités, acronymes, intitulés complets, codes UMR/UR, tutelles (parentName_s), sites web, identifiants techniques structId et surtout leur identifiant national RNSR (9 chiffres + 1 lettre).",
      howUsed:
        "Dans src/harvester.rs, SAPS-UT interroge d'abord dynamiquement #dataESR (fr-esr-principaux-etablissements-enseignement-superieur sur reg_nom=\"Occitanie\" et fr-esr-structures-recherche-publiques-actives sur l'académie/COMUE de Toulouse), puis exécute AUREHAL_TOULOUSE_QUERY. Les structures sans RNSR mais valides sont acceptées dynamiquement si leur tutelle provient de #dataESR/extension configurable OU si leur activité HAL atteint >= 5 publications récentes ; les structures écartées sont tracées dans aurehal_ignored.json.",
      whySelected: [
        "Point d'entrée et de désambiguïsation : un même laboratoire possède souvent plusieurs graphies ou fiches historiques.",
        "Couplé à #dataESR et à l'activité HAL réelle, ne dépend plus d'une liste figée de tutelles et journalise les écarts."
      ]
    },
    hal: {
      key: "hal",
      shortLabel: "HAL",
      title: "2. HAL — Archive ouverte pluridisciplinaire (2022–2026)",
      tag: "Socle 100 % scientifique",
      perimeter: "Publications 2022–2026 & chercheurs IdHAL",
      question: "Qui publie activement aujourd'hui sur ce sujet et avec quel IdHAL ?",
      endpoint: "https://api.archives-ouvertes.fr/search/",
      whatItIs:
        "Archive ouverte pluridisciplinaire nationale (CNRS / CCSD) où les chercheurs déposent articles, communications, rapports et thèses.",
      howUsed:
        "Pour chaque laboratoire actif issu d'AureHAL (src/harvester.rs), le moissonneur récupère les publications récentes sur la fenêtre 2022–2026 (jusqu'à 100 publications par labo, en excluant sous 5 publications pour ne retenir que les unités actives), avec titres, résumés, mots-clés, références ANR (anrProjectReference_s) et l'IdHAL des auteurs (https://hal.science/search/index/?q=authIdHal_s:<id>).",
      whySelected: [
        "Preuve d'activité scientifique récente : contrairement à un organigramme figé, HAL reflète les travaux publiés aujourd'hui par les équipes.",
        "Identification nominative fiable : grâce à l'IdHAL, la Vue Médiateur SAPS et le Carnet de contacts proposent des chercheurs et liens vérifiés sans rien inventer."
      ]
    },
    anr_saps: {
      key: "anr_saps",
      shortLabel: "ANR SAPS",
      title: "3. Data ANR SAPS — Projets Science Avec et Pour la Société",
      tag: "Socle 100 % scientifique",
      perimeter: "Projets & partenaires SAPS financés (ANR)",
      question: "Qui a déjà une expérience financée SAPS, et où sont les manques (has_anr_saps: false) ?",
      endpoint: "https://data.anr.fr (jeux saps-projets & saps-partenaires)",
      whatItIs:
        "Jeux de données ouverts de l'Agence Nationale de la Recherche (ANR) consacrés aux appels Science Avec et Pour la Société (SAPS) et à leurs partenaires académiques ou associatifs.",
      howUsed:
        "Dans src/harvester.rs, le moissonneur croise les projets SAPS et leurs partenaires en Occitanie / Toulouse, relie les codes ANR aux publications HAL et marque chaque unité avec l'indicateur has_anr_saps (true / false).",
      whySelected: [
        "Véritable « thermomètre SAPS » indiquant qui a déjà porté un projet financé de médiation ou recherche participative.",
        "Permet de repérer les « trous dans la raquette » (has_anr_saps: false) : des laboratoires très actifs scientifiquement sur un enjeu (eau, IA, climat, déchets…) mais sans action SAPS labellisée."
      ]
    },
    scanr: {
      key: "scanr",
      shortLabel: "scanR",
      title: "4. scanR (#dataESR) — Financements & projets par RNSR",
      tag: "Socle 100 % scientifique",
      perimeter: "Financements ANR / Europe / publics 2022–2026",
      question: "Quels laboratoires portent des projets financés sur la thématique ?",
      endpoint: "https://data.enseignementsup-recherche.gouv.fr (export-des-financements-exposes-dans-scanr)",
      whatItIs:
        "Portail national du Ministère de l'Enseignement supérieur et de la Recherche (#dataESR) consolidant les projets de recherche financés (ANR hors SAPS, Horizon Europe, financements régionaux et publics) reliés aux structures RNSR.",
      howUsed:
        "Dans src/harvester.rs, le moissonneur interroge scanR par lots sur les codes RNSR des laboratoires toulousains sur la période 2022–2026 et rattache ces financements aux fiches d'unités.",
      whySelected: [
        "ANR SAPS ne couvrant que l'appel SAPS, scanR apporte la vision capacité de recherche et financements thématiques généraux.",
        "Indispensable pour évaluer le poids scientifique réel d'une unité face à une politique publique ou une sollicitation d'élu."
      ]
    },
    ut: {
      key: "ut",
      shortLabel: "UT (DReV + Enquête)",
      title: "5. UT — Données internes Université de Toulouse (DReV & Experts)",
      tag: "Vision UT · Interne dynamique",
      perimeter: "Université de Toulouse (DReV + vivier UT-EXP)",
      question: "Quelles équipes/plateformes UT, quels pôles et quels volontaires UT-EXP mobiliser à l'UT ?",
      endpoint: "Dépôt LaSuite config. (DEFAULT_UT_DRIVE_URL sur fichiers.numerique.gouv.fr, sans stockage brut dans l'app ni Git)",
      whatItIs:
        "Données internes propres à l'Université de Toulouse, lues temporairement lors du moissonnage (src/ut_data.rs) puis purgées des fichiers bruts : (1) fiches de compétences scientifiques DReV (PDF) indiquant pôles UT (H-SHS, UPEE, MST2I, BABS, SDM…), statuts de validation, directions, responsables d'équipes/axes, Focus TES et plateformes techniques ; (2) vivier Excel d'experts volontaires UT anonymisés (UT-EXP-xxx) avec statut, engagement, thématiques déclarées et rapprochement HAL à confirmer.",
      howUsed:
        "Cœur du profil Médiateur · Vision UT (src/albert.rs) : croise les fiches DReV et le vivier UT-EXP avec HAL/scanR/ANR via des quotas équilibrés, sépare chercheurs confirmés et pistes HAL à confirmer, et déclenche automatiquement une réserve méthodologique dès qu'une fiche DReV est marquée « Non validée par l'unité ».",
      whySelected: [
        "Les bases ouvertes nationales ne contiennent ni l'organisation interne UT (pôles UT, équipes DReV, Focus TES, équipements), ni la liste des volontaires UT prêts à s'engager en SAPS.",
        "Permet une mise en relation opérationnelle tout en préservant l'anonymat des répondants non confirmés et la traçabilité des validations d'unités."
      ]
    },
    metropole: {
      key: "metropole",
      shortLabel: "Toulouse Métropole",
      title: "6. Open Data Toulouse Métropole (Mode Recherche étendue)",
      tag: "Hors socle 100 % scientifique · Cloisonné",
      perimeter: "Délibérations 2020–2026 (collection dédiée)",
      question: "Quels actes ou délibérations locales rapprocher des enjeux scientifiques ?",
      endpoint: "https://data.toulouse-metropole.fr (deliberations-de-2020-a-fevrier-2026-toulouse-metropole)",
      whatItIs:
        "Registre Open Data des délibérations de Toulouse Métropole (jusqu'à 250 actes récents moissonnés). Ces textes relèvent des politiques publiques territoriales et ne sont pas des travaux scientifiques académiques.",
      howUsed:
        "Indexé dans une collection séparée (<collection> · Métropole) et totalement exclu par défaut du bouton « 100 % scientifique ». Consulté uniquement sur clic volontaire sur « Recherche étendue (+ Toulouse Métropole) », avec bandeau d'avertissement et suffixe -etendu sur les exports.",
      whySelected: [
        "Utile aux élus et décideurs pour confronter un consensus scientifique aux délibérations votées sur le territoire.",
        "Son isolement strict dans une collection dédiée évite toute hallucination ou confusion avec la production scientifique en mode standard."
      ]
    }
  };

  const ORDERED_SOURCE_KEYS = ["comue", "aurehal", "hal", "anr_saps", "scanr", "ut", "metropole"];

  function escHtml(str) {
    return String(str == null ? "" : str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function renderSourceDetailHtml(key) {
    const info = SAPS_SOURCES_INFO[key];
    if (!info) return "<p>Source inconnue.</p>";

    const switcher = ORDERED_SOURCE_KEYS.map((k) => {
      const s = SAPS_SOURCES_INFO[k];
      const activeCls = k === key ? " is-active" : "";
      return `<button type="button" class="source-modal-tab${activeCls}" data-source-key="${escHtml(k)}">${escHtml(s.shortLabel)}</button>`;
    }).join("");

    const whyItems = info.whySelected.map((w) => `<li>${escHtml(w)}</li>`).join("");

    return (
      `<div class="source-modal-tabs" role="tablist" aria-label="Changer de source">${switcher}</div>` +
      `<div class="source-modal-badges">` +
        `<span class="source-modal-pill">${escHtml(info.tag)}</span>` +
        `<span class="source-modal-pill is-outline">${escHtml(info.perimeter)}</span>` +
      `</div>` +
      `<p class="source-modal-question"><strong>Question couverte :</strong> <em>${escHtml(info.question)}</em></p>` +
      `<p><strong>À quoi cela correspond :</strong> ${escHtml(info.whatItIs)}</p>` +
      `<p><strong>Comment c'est utilisé dans le moissonnage :</strong> ${escHtml(info.howUsed)}</p>` +
      `<p><strong>Pourquoi elle a été sélectionnée :</strong></p>` +
      `<ul>${whyItems}</ul>` +
      `<p class="source-modal-endpoint"><strong>Référence / API :</strong> <code>${escHtml(info.endpoint)}</code></p>`
    );
  }

  function openSourceInfoModal(key, modalEl, titleEl, bodyEl) {
    const info = SAPS_SOURCES_INFO[key];
    if (!info || !modalEl || !titleEl || !bodyEl) return;
    titleEl.textContent = info.title;
    bodyEl.innerHTML = renderSourceDetailHtml(key);
    bodyEl.querySelectorAll("[data-source-key]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextKey = btn.getAttribute("data-source-key");
        if (nextKey) openSourceInfoModal(nextKey, modalEl, titleEl, bodyEl);
      });
    });
    modalEl.classList.add("open");
  }

  function bindSourceButtons(rootEl, modalEl, titleEl, bodyEl) {
    if (!rootEl) return;
    rootEl.querySelectorAll("[data-source-key]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const key = btn.getAttribute("data-source-key");
        if (key) openSourceInfoModal(key, modalEl, titleEl, bodyEl);
      });
    });
  }

  global.SAPS_SOURCES_INFO = SAPS_SOURCES_INFO;
  global.SAPS_ORDERED_SOURCE_KEYS = ORDERED_SOURCE_KEYS;
  global.renderSourceDetailHtml = renderSourceDetailHtml;
  global.openSourceInfoModal = openSourceInfoModal;
  global.bindSourceButtons = bindSourceButtons;
})(window);
