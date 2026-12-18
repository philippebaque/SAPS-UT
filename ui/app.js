function getTauriInvoke() {
  if (window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke) {
    return window.__TAURI__.core.invoke;
  }
  if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {
    return window.__TAURI_INTERNALS__.invoke;
  }
  return null;
}

function getTauriEventListen() {
  if (window.__TAURI__ && window.__TAURI__.event && window.__TAURI__.event.listen) {
    return window.__TAURI__.event.listen;
  }
  return null;
}

const PRESETS = {
  mediateur: [
    "Quels laboratoires travaillent sur l'IA à l'UT ?",
    "Quels laboratoires travaillent sur l'IA et l'environnement sans projet SAPS ?",
    "Quels chercheurs à Toulouse travaillent sur la transition agroécologique et l'alimentation ?",
    "Quels domaines scientifiques forts de l'UT présentent des trous dans la raquette SAPS ?"
  ],
  mediateur_ut: [
    "Quelles équipes, chercheurs et plateformes UT sont mobilisables sur l'IA, la robotique et l'espace ?",
    "Quels experts volontaires UT et quelles unités DReV travaillent sur l'eau, l'écologie et la transition agroécologique ?",
    "Quelles compétences techniques et Focus TES de l'UT répondent aux enjeux de santé, numérique et société ?",
    "Quelles unités DReV UT en SHS/ACTIHS ont des équipes et responsables mobilisables pour un projet SAPS ?"
  ],
  elu: [
    "Quelles expertises scientifiques locales portent sur la gestion de la ressource en eau ?",
    "Quels leviers scientifiques pour l'adaptation climatique et les mobilités à Toulouse ?",
    "Quelles recherches locales portent sur l'économie circulaire et la valorisation des déchets ?",
    "Quelles recherches locales portent sur la santé publique et la qualité de l'air ?"
  ]
};

const ROLE_HINTS = {
  mediateur: "<strong>Vue Médiateur SAPS :</strong> socle 100 % scientifique identifiant chercheurs (IdHAL), laboratoires (RNSR/UMR), projets financés et <em>« trous dans la raquette »</em> (forte recherche sans projet SAPS).",
  mediateur_ut: "<strong>Médiateur · Vision UT :</strong> croise les <strong>fiches de compétences scientifiques DReV UT</strong>, le vivier d'<strong>experts volontaires UT</strong> et HAL/scanR pour proposer équipes, responsables, plateformes techniques et chercheurs de l'Université de Toulouse.",
  elu: "<strong>Vue Élu / Décideur :</strong> synthétise les consensus scientifiques locaux, les leviers d'action publique éclairés par la recherche et les limites/incertitudes (utiliser <em>Recherche étendue</em> pour inclure aussi les délibérations de Toulouse Métropole)."
};

function roleDisplayLabel(role) {
  if (role === "elu") return "Vue Élu / Décideur";
  if (role === "mediateur_ut") return "Médiateur · Vision UT";
  return "Vue Médiateur SAPS";
}

function roleShortTag(role) {
  if (role === "elu") return "Élu";
  if (role === "mediateur_ut") return "Vision UT";
  return "SAPS";
}

let currentRole = "mediateur";
let currentAppVersion = "1.8.5";
let lastRawMarkdown = "";
let lastRagResult = null;
let pendingDownloadUrl = "";
const history = JSON.parse(
  localStorage.getItem("saps_ut_history") || localStorage.getItem("saps_albert_history") || "[]"
);

const roleButtons = document.querySelectorAll(".role-btn");
const roleHint = document.getElementById("roleHint");
const presetsDiv = document.getElementById("presets");
const questionInput = document.getElementById("questionInput");
const collectionInput = document.getElementById("collectionInput");
const askBtn = document.getElementById("askBtn");
const askBtnLabel = document.getElementById("askBtnLabel");
const spinner = document.getElementById("spinner");
const askExtendedBtn = document.getElementById("askExtendedBtn");
const askExtBtnLabel = document.getElementById("askExtBtnLabel");
const spinnerExtended = document.getElementById("spinnerExtended");
const queryProgressWrap = document.getElementById("queryProgressWrap");
const queryProgressStage = document.getElementById("queryProgressStage");
const queryProgressStats = document.getElementById("queryProgressStats");
const queryProgressFill = document.getElementById("queryProgressFill");
const errorBox = document.getElementById("errorBox");
const resultCard = document.getElementById("resultCard");
const answerBody = document.getElementById("answerBody");
const sourcesGrid = document.getElementById("sourcesGrid");
const sourcesSummary = document.getElementById("sourcesSummary");

const settingsToggleBtn = document.getElementById("settingsToggleBtn");
const helpToggleBtn = document.getElementById("helpToggleBtn");
const closeSettingsBtn = document.getElementById("closeSettingsBtn");
const desktopPanel = document.getElementById("desktopPanel");
const apiKeyInput = document.getElementById("apiKeyInput");
const defaultColInput = document.getElementById("defaultColInput");
const desktopMsg = document.getElementById("desktopMsg");

const updateModal = document.getElementById("updateModal");
const updateMessage = document.getElementById("updateMessage");
const updateNotes = document.getElementById("updateNotes");
const updateLaterBtn = document.getElementById("updateLaterBtn");
const updateDownloadBtn = document.getElementById("updateDownloadBtn");

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function replaceOutsideHtmlTags(html, transformer) {
  return html
    .split(/(<[^>]+>)/g)
    .map((part, idx) => (idx % 2 === 1 ? part : transformer(part)))
    .join("");
}

function makeSourceChipHtml(num) {
  return `<button type="button" class="source-ref-chip" data-source-idx="${num}" title="Afficher et surligner la fiche Source #${num}">[Source ${num}]</button>`;
}

function openAndScrollToSource(idx) {
  const sourcesBox = document.getElementById("sourcesBox");
  if (sourcesBox) {
    sourcesBox.open = true;
  }
  const doScroll = () => {
    const card = document.getElementById(`source-card-${idx}`);
    if (!card) return;
    card.scrollIntoView({ behavior: "smooth", block: "center" });
    card.classList.remove("is-highlighted");
    void card.offsetWidth;
    card.classList.add("is-highlighted");
    setTimeout(() => card.classList.remove("is-highlighted"), 2400);
  };
  requestAnimationFrame(() => setTimeout(doScroll, 25));
}

function formatInline(text) {
  const maxSrc = (lastRagResult && Array.isArray(lastRagResult.sources) && lastRagResult.sources.length > 0)
    ? lastRagResult.sources.length
    : 20;
  let s = escapeHtml(text);
  // Retirer les backticks entourant uniquement une citation [Source N] / (Source N) / Source N
  s = s.replace(/`(\[[^\]]*Sources?[^\]]*\])`/gi, "$1");
  s = s.replace(/`(\([^\)]*Sources?[^\)]*\))`/gi, "$1");
  s = s.replace(/`(\bSources?\s*#?\d+\b)`/gi, "$1");

  s = s.replace(/`([^`]+)`/g, "<code>$1</code>");
  s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  s = s.replace(/\*([^*]+)\*/g, "<em>$1</em>");

  // 1) Groupes entre crochets ou parenthèses : [Source 1], [Source 1, Source 2], (Sources 1 et 3), [Source #2]...
  s = replaceOutsideHtmlTags(s, (chunk) =>
    chunk.replace(
      /[\[\(]\s*Sources?(?:\s*#?\s*\d+(?:\s*(?:,|;|\/|\+|&amp;|&|et)\s*(?:Sources?\s*)?#?\s*\d+)*)\s*[\]\)]/gi,
      (full) => {
        const nums = (full.match(/\d+/g) || [])
          .map((n) => parseInt(n, 10))
          .filter((n) => Number.isFinite(n) && n >= 1 && n <= maxSrc);
        if (!nums.length) return full;
        return [...new Set(nums)].map(makeSourceChipHtml).join(" ");
      }
    )
  );

  // 2) Références autonomes sans crochets : Source 1, Source #2 (ex. dans un tableau ou une phrase)
  s = replaceOutsideHtmlTags(s, (chunk) =>
    chunk.replace(/\bSources?\s*#?(\d+)\b/gi, (full, nStr) => {
      const n = parseInt(nStr, 10);
      if (!Number.isFinite(n) || n < 1 || n > maxSrc) return full;
      return makeSourceChipHtml(n);
    })
  );

  // 3) Liens HTTP(S) explicites cliquables
  s = replaceOutsideHtmlTags(s, (chunk) =>
    chunk.replace(/(https?:\/\/[^\s<>"'\)]+)/gi, (url) => {
      const clean = url.replace(/[.,;:!?]+$/, "");
      const trail = url.slice(clean.length);
      return `<a href="${clean}" target="_blank" rel="noopener noreferrer">${clean}</a>${trail}`;
    })
  );

  return s;
}

function renderMarkdown(md) {
  const lines = String(md || "").replace(/\r\n/g, "\n").split("\n");
  const out = [];
  let i = 0;

  function isTableSep(line) {
    return /^\s*\|?(\s*:?-{2,}:?\s*\|)+\s*:?-{2,}:?\s*\|?\s*$/.test(line);
  }
  function splitCells(line) {
    let trimmed = line.trim();
    if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
    if (trimmed.endsWith("|")) trimmed = trimmed.slice(0, -1);
    return trimmed.split("|").map(c => c.trim());
  }

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) { i++; continue; }
    if (/^---+$/.test(trimmed) || /^\*\*\*+$/.test(trimmed)) {
      out.push("<hr>");
      i++;
      continue;
    }
    const hMatch = trimmed.match(/^(#{1,4})\s+(.*)$/);
    if (hMatch) {
      const lvl = hMatch[1].length;
      out.push(`<h${lvl}>${formatInline(hMatch[2])}</h${lvl}>`);
      i++;
      continue;
    }
    if (trimmed.includes("|") && i + 1 < lines.length && isTableSep(lines[i + 1])) {
      const headers = splitCells(trimmed);
      i += 2;
      const rows = [];
      while (i < lines.length && lines[i].trim().includes("|")) {
        rows.push(splitCells(lines[i]));
        i++;
      }
      let tbl = '<div class="table-wrap"><table><thead><tr>';
      headers.forEach(h => { tbl += `<th>${formatInline(h)}</th>`; });
      tbl += "</tr></thead><tbody>";
      rows.forEach(r => {
        tbl += "<tr>";
        headers.forEach((_, idx) => {
          const formatted = formatInline(r[idx] || "").replace(/&lt;br\s*\/?&gt;/gi, "<br>");
          tbl += `<td>${formatted}</td>`;
        });
        tbl += "</tr>";
      });
      tbl += "</tbody></table></div>";
      out.push(tbl);
      continue;
    }
    if (trimmed.startsWith(">")) {
      const quoteLines = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        quoteLines.push(formatInline(lines[i].trim().replace(/^>\s?/, "")));
        i++;
      }
      out.push(`<blockquote>${quoteLines.join("<br>")}</blockquote>`);
      continue;
    }
    if (/^[-*•]\s+/.test(trimmed)) {
      out.push("<ul>");
      while (i < lines.length && /^[-*•]\s+/.test(lines[i].trim())) {
        out.push(`<li>${formatInline(lines[i].trim().replace(/^[-*•]\s+/, ""))}</li>`);
        i++;
      }
      out.push("</ul>");
      continue;
    }
    if (/^\d+\.\s+/.test(trimmed)) {
      out.push("<ol>");
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        out.push(`<li>${formatInline(lines[i].trim().replace(/^\d+\.\s+/, ""))}</li>`);
        i++;
      }
      out.push("</ol>");
      continue;
    }
    const para = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^(#{1,4})\s+/.test(lines[i].trim()) &&
      !/^[-*•]\s+/.test(lines[i].trim()) &&
      !/^\d+\.\s+/.test(lines[i].trim()) &&
      !lines[i].trim().startsWith(">") &&
      !/^---+$/.test(lines[i].trim())
    ) {
      if (lines[i].trim().includes("|") && i + 1 < lines.length && isTableSep(lines[i + 1])) break;
      para.push(formatInline(lines[i].trim()));
      i++;
    }
    out.push(`<p>${para.join("<br>")}</p>`);
  }
  return out.join("\n");
}

function renderPresets() {
  presetsDiv.innerHTML = "";
  PRESETS[currentRole].forEach(q => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "preset-chip";
    btn.textContent = q;
    btn.onclick = () => {
      questionInput.value = q;
      runQuery();
    };
    presetsDiv.appendChild(btn);
  });
}

function renderHistory() {
  const card = document.getElementById("historyCard");
  const list = document.getElementById("historyList");
  if (!history.length) {
    card.style.display = "none";
    return;
  }
  card.style.display = "block";
  list.innerHTML = "";
  history.slice(0, 6).forEach(entry => {
    const item = document.createElement("button");
    item.type = "button";
    item.className = "history-item";
    item.textContent = `[${roleShortTag(entry.role)}${entry.extended ? "+Métropole" : ""}] ${entry.question}`;
    item.onclick = () => {
      setRole(entry.role);
      questionInput.value = entry.question;
      displayResult(entry.result, 0);
    };
    list.appendChild(item);
  });
}

function setRole(role) {
  currentRole = role;
  roleButtons.forEach(b => b.classList.toggle("active", b.dataset.role === role));
  roleHint.innerHTML = ROLE_HINTS[role];
  renderPresets();
}

roleButtons.forEach(btn => {
  btn.addEventListener("click", () => setRole(btn.dataset.role));
});

function togglePanel(panel, show) {
  const isVisible = panel.style.display === "block";
  const next = typeof show === "boolean" ? show : !isVisible;
  panel.style.display = next ? "block" : "none";
}

settingsToggleBtn.addEventListener("click", () => {
  togglePanel(desktopPanel);
});
closeSettingsBtn.addEventListener("click", () => togglePanel(desktopPanel, false));

helpToggleBtn.addEventListener("click", async () => {
  const invoke = getTauriInvoke();
  if (invoke) {
    try {
      await invoke("open_help_window");
      return;
    } catch (err) {
      console.error("open_help_window:", err);
    }
  }
  const popup = window.open(
    "help.html",
    "saps_ut_help",
    "width=820,height=760,menubar=no,toolbar=no,location=no,status=no,resizable=yes,scrollbars=yes"
  );
  if (popup) {
    popup.focus();
  } else {
    window.open("help.html", "_blank", "noopener");
  }
});

function showUpdatePopup(upd) {
  pendingDownloadUrl = upd.download_url || "https://github.com/philippebaque/saps-ut/releases";
  updateMessage.textContent = upd.message || `Une nouvelle version (${upd.latest_version}) est disponible.`;
  if (upd.release_notes) {
    updateNotes.textContent = upd.release_notes;
    updateNotes.style.display = "block";
  } else {
    updateNotes.style.display = "none";
  }
  updateModal.classList.add("open");
}

updateLaterBtn.addEventListener("click", () => {
  updateModal.classList.remove("open");
});

const auditModal = document.getElementById("auditModal");
const auditModalTitle = document.getElementById("auditModalTitle");
const auditModalBody = document.getElementById("auditModalBody");
const auditModalCloseBtn = document.getElementById("auditModalCloseBtn");

function openAuditExplanationModal() {
  if (!auditModal || !auditModalTitle || !auditModalBody) return;
  const st = (lastRagResult && lastRagResult.audit_status) || "verified";
  const ungrounded = (lastRagResult && Array.isArray(lastRagResult.ungrounded_identifiers))
    ? lastRagResult.ungrounded_identifiers
    : [];

  if (st === "verified") {
    auditModalTitle.textContent = "✓ Audit passe 2 vérifié";
    auditModalBody.innerHTML =
      `<p><strong>Voici ce que veut dire chaque étape, sans jargon technique :</strong></p>` +
      `<ul class="audit-step-list">` +
      `<li><strong>1. Le tri des sources (« Socle filtré ») :</strong> avant de rédiger, un filtre de pertinence a relu et classé vos documents pour isoler <strong>jusqu'aux 10 passages les plus fiables</strong> (tout en écartant le bruit hors sujet). La synthèse ne s'appuie donc que sur le meilleur de l'information disponible.</li>` +
      `<li><strong>2. Une rédaction très prudente (« Génération ancrée ») :</strong> l'IA principale a rédigé le texte avec un réglage de « créativité » quasiment au minimum (<code>0,05</code>). Concrètement, cela l'oblige à coller strictement aux faits trouvés dans les extraits retenus, sans broder ni improviser.</li>` +
      `<li><strong>3. La relecture par un second vérificateur (« Seconde passe d'audit ») :</strong> une autre IA indépendante a relu la synthèse en la comparant aux extraits d'origine, sans aucune marge d'improvisation (réglage à <code>0,0</code>), pour traquer et corriger d'éventuelles approximations, inventions ou confusions.</li>` +
      `<li><strong>4. La vérification automatique des chiffres, codes et pôles (« Contrôle algorithmique · programme sans IA ») :</strong> enfin, un <strong>programme informatique classique (non-IA, déterministe)</strong> a scanné le texte à la loupe pour vérifier qu'aucune erreur ne s'est glissée dans les données sensibles : les codes officiels (<code>RNSR</code>, <code>UMR</code>, <code>UT-EXP</code>, <code>DEL</code>), les montants financiers, la cohérence des pôles UT en tableau (zéro recopie par défaut, correction <code>MST21 → MST2I</code>), et le signalement obligatoire des fiches DReV encore provisoires.</li>` +
      `</ul>` +
      `<details class="audit-tech-details">` +
      `<summary>Détails techniques (modèles &amp; paramètres)</summary>` +
      `<ul>` +
      `<li>Réordonnancement : <code>openweight-rerank</code> sur pool équilibré (max 45 candidats, plancher quota <code>1 %</code>, exclusion du bruit sous <code>0,5 %</code>).</li>` +
      `<li>Synthèse : <code>openweight-large</code> à température <code>0,05</code>.</li>` +
      `<li>Audit passe 2 : <code>openweight-medium</code> à température <code>0,0</code> sur contexte compacté (~12 000 car., timeout 85 s).</li>` +
      `<li>Contrôle algorithmique (non-IA) : expressions régulières et règles déterministes Rust (sans IA).</li>` +
      `</ul>` +
      `</details>`;
  } else if (st === "abstained") {
    auditModalTitle.textContent = "⚠ Abstention préventive";
    auditModalBody.innerHTML =
      `<p><strong>Aucun document suffisamment proche n'a été trouvé :</strong> le tri initial a mesuré un score maximal inférieur au <strong>seuil minimal de 1,5 %</strong>.</p>` +
      `<p>Par précaution, <strong>un programme informatique classique (sans IA)</strong> a automatiquement bloqué la rédaction afin d'empêcher l'IA d'improviser ou d'inventer une réponse sur des sources trop éloignées.</p>` +
      `<p><strong>Que faire ?</strong> Reformulez avec des termes scientifiques toulousains plus précis, ou cliquez sur <em>Recherche étendue (+ Toulouse Métropole)</em> si la question porte sur une délibération ou politique locale.</p>` +
      `<details class="audit-tech-details">` +
      `<summary>Détails techniques</summary>` +
      `<p>Seuil déterministe (non-IA) d'abstention sous <code>0,015</code> (1,5 %) appliqué après <code>openweight-rerank</code>.</p>` +
      `</details>`;
  } else {
    const reason = st === "fallback_short"
      ? "la seconde IA de relecture a renvoyé un retour trop court pour être exploité"
      : "la seconde IA de relecture n'a pas pu répondre dans le délai maximal imparti (85 s sur l'API Albert, avec bascule immédiate sans double attente)";
    auditModalTitle.textContent = "⚠ Repli contrôle algorithmique";
    auditModalBody.innerHTML =
      `<p><strong>Votre réponse reste exploitable :</strong> les étapes 1 et 2 ont bien fonctionné — le système a trié les meilleurs extraits et l'IA principale a rédigé la synthèse avec une créativité quasiment nulle (<code>0,05</code>), sans sortir des sources retenues.</p>` +
      `<p><strong>Pourquoi ce badge jaune s'affiche-t-il ?</strong> Par transparence, il signale simplement que l'étape 3 (<em>relecture par la seconde IA</em>) n'a pas abouti (${reason}).</p>` +
      `<p><strong>Ce qui reste pleinement garanti par programme classique (sans IA) :</strong></p>` +
      `<ul>` +
      `<li>Un <strong>programme algorithmique déterministe (non-IA)</strong> a bien passé la réponse au crible pour vérifier les codes officiels (<code>RNSR</code>, <code>UMR</code>, <code>UT-EXP-xxx</code>, <code>DEL-...</code>), les montants chiffrés, l'exactitude des pôles UT en tableau et la présence des réserves DReV provisoires.</li>` +
      `<li>Vous pouvez cliquer directement sur chaque puce <strong><code>[Source N]</code></strong> dans le texte pour afficher et vérifier l'extrait source d'origine.</li>` +
      `</ul>` +
      `<details class="audit-tech-details">` +
      `<summary>Détails techniques (modèles &amp; contrôles non-IA)</summary>` +
      `<ul>` +
      `<li>Synthèse : <code>openweight-rerank</code> + <code>openweight-large</code> (température <code>0,05</code>).</li>` +
      `<li>Passe 2 (<code>openweight-medium</code> à <code>0,0</code>) en repli ; garde-fous Rust déterministes (sans IA) actifs.</li>` +
      `</ul>` +
      `</details>`;
  }

  if (ungrounded.length > 0) {
    auditModalBody.innerHTML +=
      `<p style="color:#9a3412;"><strong>Attention — Référence(s) à vérifier manuellement :</strong> <code>${escapeHtml(ungrounded.join(", "))}</code> n'ont pas été retrouvées littéralement dans les extraits retenus.</p>`;
  }

  auditModal.classList.add("open");
}

if (auditModalCloseBtn && auditModal) {
  auditModalCloseBtn.addEventListener("click", () => auditModal.classList.remove("open"));
  auditModal.addEventListener("click", (e) => {
    if (e.target === auditModal) auditModal.classList.remove("open");
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") auditModal.classList.remove("open");
  });
}

const resultAuditBadgeBtn = document.getElementById("resultAuditBadge");
if (resultAuditBadgeBtn) {
  resultAuditBadgeBtn.addEventListener("click", openAuditExplanationModal);
}

const headerSourcesBar = document.getElementById("headerSourcesBar");
if (headerSourcesBar && typeof bindSourceButtons === "function" && auditModal && auditModalTitle && auditModalBody) {
  bindSourceButtons(headerSourcesBar, auditModal, auditModalTitle, auditModalBody);
}

updateDownloadBtn.addEventListener("click", async () => {
  const invoke = getTauriInvoke();
  const url = pendingDownloadUrl || "https://github.com/philippebaque/saps-ut/releases";
  if (invoke) {
    try {
      await invoke("open_download_and_quit", { url });
    } catch (err) {
      updateMessage.textContent = `Erreur : ${err}`;
    }
  } else {
    window.open(url, "_blank", "noopener");
    updateModal.classList.remove("open");
  }
});

function renderVersionBadge(state, latestVersion, detailMessage) {
  const badge = document.getElementById("headerVerBadge");
  if (!badge) return;
  badge.classList.remove("is-ok", "is-update", "is-err");

  if (state === "checking") {
    badge.textContent = `v${currentAppVersion} · vérif…`;
    badge.title = "Vérification des mises à jour en cours…";
  } else if (state === "update_available") {
    badge.classList.add("is-update");
    badge.textContent = `v${currentAppVersion} · MàJ ${latestVersion || "dispo"}`;
    badge.title = `${detailMessage || "Nouvelle version disponible"} — Cliquer pour télécharger`;
  } else if (state === "up_to_date") {
    badge.classList.add("is-ok");
    badge.textContent = `v${currentAppVersion} · à jour`;
    badge.title = `${detailMessage || "Application à jour"} — Cliquer pour revérifier`;
  } else {
    badge.classList.add("is-err");
    badge.textContent = `v${currentAppVersion} · non vérifiée`;
    badge.title = `${detailMessage || "Impossible de vérifier les mises à jour"} — Cliquer pour réessayer`;
  }
}

async function checkUpdates(manual) {
  const invoke = getTauriInvoke();
  renderVersionBadge("checking", null, null);
  try {
    let upd;
    if (invoke) {
      upd = await invoke("check_for_updates");
    } else {
      const resp = await fetch("/api/check-update");
      upd = await resp.json();
    }
    if (upd && upd.update_available) {
      renderVersionBadge("update_available", upd.latest_version, upd.message);
      showUpdatePopup(upd);
    } else if (upd && upd.status === "up_to_date") {
      renderVersionBadge("up_to_date", upd.latest_version, upd.message);
      if (manual) {
        desktopMsg.textContent = upd.message || "Votre application est à jour.";
      }
    } else if (upd) {
      renderVersionBadge("error", null, upd.message);
      if (manual) {
        desktopMsg.textContent = upd.message || "Vérification de mise à jour impossible.";
      }
    }
  } catch (err) {
    renderVersionBadge("error", null, `Erreur : ${err}`);
    if (manual) {
      desktopMsg.textContent = `Erreur vérification mise à jour : ${err}`;
    }
  }
}

const headerVerBadgeEl = document.getElementById("headerVerBadge");
if (headerVerBadgeEl) {
  headerVerBadgeEl.addEventListener("click", () => checkUpdates(true));
}

function computeCorpusAgeDays(harvestDateStr) {
  if (!harvestDateStr) return null;
  const m = String(harvestDateStr).match(/^(\d{4})-(\d{2})-(\d{2})/);
  if (!m) return null;
  const dt = Date.UTC(parseInt(m[1], 10), parseInt(m[2], 10) - 1, parseInt(m[3], 10));
  if (!Number.isFinite(dt)) return null;
  const days = Math.floor((Date.now() - dt) / 86400000);
  return days >= 0 ? days : 0;
}

function renderContactsDirectory(contacts) {
  const sec = document.getElementById("contactsSection");
  const grid = document.getElementById("contactsGrid");
  if (!sec || !grid) return;
  if (!Array.isArray(contacts) || contacts.length === 0) {
    sec.style.display = "none";
    grid.innerHTML = "";
    return;
  }
  grid.innerHTML = "";
  contacts.forEach((c) => {
    const card = document.createElement("div");
    card.className = "contact-card";
    const head = document.createElement("div");
    head.className = "contact-card-head";
    head.innerHTML =
      `<span class="contact-name">${escapeHtml(c.name)}</span>` +
      `<span class="contact-kind">${escapeHtml(c.kind || "Contact")}</span>`;
    card.appendChild(head);

    if (c.unit) {
      const unitDiv = document.createElement("div");
      unitDiv.className = "contact-unit";
      unitDiv.textContent = c.unit;
      card.appendChild(unitDiv);
    }

    const linksDiv = document.createElement("div");
    linksDiv.className = "contact-links";
    let hasDirect = false;
    if (c.email) {
      hasDirect = true;
      linksDiv.innerHTML += `<a href="mailto:${escapeHtml(c.email)}">✉ ${escapeHtml(c.email)}</a>`;
    }
    if (c.phone) {
      hasDirect = true;
      const telClean = escapeHtml(String(c.phone).replace(/\s+/g, ""));
      linksDiv.innerHTML += `<a href="tel:${telClean}">☎ ${escapeHtml(c.phone)}</a>`;
    }
    if (c.website) {
      hasDirect = true;
      linksDiv.innerHTML += `<a href="${escapeHtml(c.website)}" target="_blank" rel="noopener noreferrer">🌐 Fiche / Site web</a>`;
    }
    if (c.id_hal) {
      hasDirect = true;
      linksDiv.innerHTML += `<span class="tag">IdHAL : ${escapeHtml(c.id_hal)}</span>`;
    }
    if (!hasDirect) {
      linksDiv.innerHTML += `<span class="contact-missing">Coordonnées directes non renseignées dans les sources</span>`;
    }
    if (Array.isArray(c.source_refs) && c.source_refs.length > 0) {
      c.source_refs.forEach((r) => {
        linksDiv.innerHTML += makeSourceChipHtml(r);
      });
    }
    card.appendChild(linksDiv);
    grid.appendChild(card);
  });
  sec.style.display = "block";
}

async function sendRagFeedback(rating, btnContainer) {
  if (!lastRagResult) return;
  const invoke = getTauriInvoke();
  const payload = {
    question: lastRagResult.question || "",
    role: lastRagResult.role || currentRole,
    extended: Boolean(lastRagResult.extended),
    rating,
    audit_status: lastRagResult.audit_status || "",
    note: null
  };
  btnContainer.querySelectorAll("button").forEach((b) => { b.disabled = true; });
  const statusEl = btnContainer.querySelector(".feedback-status");
  try {
    if (invoke) {
      await invoke("save_rag_feedback_cmd", { entry: payload });
    } else {
      const resp = await fetch("/api/feedback", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload)
      });
      if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
    }
    if (statusEl) statusEl.textContent = "Merci ! Retour enregistré localement pour l'évaluation.";
  } catch (err) {
    if (statusEl) statusEl.textContent = `Erreur enregistrement : ${err}`;
    btnContainer.querySelectorAll("button").forEach((b) => { b.disabled = false; });
  }
}

function displayResult(data, elapsedSec) {
  lastRagResult = data;
  lastRawMarkdown = data.answer || "";
  const exportStatus = document.getElementById("exportStatus");
  if (exportStatus) exportStatus.textContent = "";
  resultCard.style.display = "block";
  const isExtended = Boolean(data.extended);
  document.getElementById("resultRoleBadge").textContent = roleDisplayLabel(data.role);
  const scopeBadge = document.getElementById("resultScopeBadge");
  if (scopeBadge) {
    scopeBadge.textContent = isExtended
      ? "⚠ Recherche étendue (+ Toulouse Métropole)"
      : "Socle 100 % scientifique";
    scopeBadge.className = `badge ${isExtended ? "scope-ext" : "scope-sci"}`;
  }
  const extAlert = document.getElementById("extendedScopeAlert");
  if (extAlert) {
    extAlert.style.display = isExtended ? "block" : "none";
  }
  document.getElementById("resultCollectionBadge").textContent =
    `${data.collection_name} (id=${data.collection_id})`;
  document.getElementById("resultTiming").textContent =
    elapsedSec > 0 ? `Réponse générée en ${elapsedSec.toFixed(1)} s` : "Depuis l'historique";
  const docTitleEl = document.getElementById("resultDocTitle");
  if (docTitleEl) {
    docTitleEl.textContent = data.title || "";
    docTitleEl.style.display = data.title ? "block" : "none";
  }

  const auditBadge = document.getElementById("resultAuditBadge");
  if (auditBadge) {
    const st = data.audit_status || "verified";
    if (st === "verified") {
      auditBadge.textContent = "✓ Audit passe 2 vérifié ⓘ";
      auditBadge.className = "badge audit-ok badge-btn";
    } else if (st === "abstained") {
      auditBadge.textContent = "⚠ Abstention préventive ⓘ";
      auditBadge.className = "badge audit-warn badge-btn";
    } else {
      auditBadge.textContent = "⚠ Repli contrôle algorithmique ⓘ";
      auditBadge.className = "badge audit-warn badge-btn";
    }
    auditBadge.title = "Cliquer pour afficher l'explication détaillée de ce statut";
    auditBadge.style.display = "inline-flex";
  }

  const harvestBadge = document.getElementById("resultHarvestBadge");
  if (harvestBadge) {
    if (data.harvest_date) {
      const age = computeCorpusAgeDays(data.harvest_date);
      if (age !== null && age >= 30) {
        harvestBadge.textContent = `Corpus : ${data.harvest_date} (il y a ${age} j — penser à actualiser)`;
        harvestBadge.className = "badge audit-warn";
      } else {
        harvestBadge.textContent = `Corpus : ${data.harvest_date}`;
        harvestBadge.className = "badge harvest-date";
      }
      harvestBadge.style.display = "inline-block";
    } else {
      harvestBadge.style.display = "none";
    }
  }

  const sources = data.sources || [];
  const quickChipsHtml = sources.length > 0
    ? `<div class="sources-quick-nav"><span>Accès direct aux fiches sources :</span> ${sources.map((_, i) => makeSourceChipHtml(i + 1)).join(" ")}</div>`
    : "";
  const feedbackHtml =
    `<div class="feedback-bar" id="feedbackBar">` +
    `<span>Évaluation qualité (locale) :</span>` +
    `<button type="button" class="btn-feedback" data-rating="reliable">👍 Synthèse fiable</button>` +
    `<button type="button" class="btn-feedback" data-rating="inaccurate">👎 Signaler une imprécision</button>` +
    `<span class="feedback-status"></span>` +
    `</div>`;

  const relBanner = document.getElementById("reliabilityBanner");
  if (relBanner) {
    const ungrounded = Array.isArray(data.ungrounded_identifiers) ? data.ungrounded_identifiers : [];
    if (ungrounded.length > 0) {
      relBanner.innerHTML =
        `<strong>Contrôle algorithmique :</strong> ${ungrounded.length} référence(s) (<code>${escapeHtml(ungrounded.join(", "))}</code>) non retrouvée(s) littéralement dans les extraits — à vérifier dans les fiches sources ci-dessous.` +
        quickChipsHtml +
        feedbackHtml;
    } else {
      relBanner.innerHTML =
        `<strong>Fiabilité &amp; précautions anti-hallucination :</strong> synthèse contrainte sur les seuls extraits retenus (température <code>0,05</code>), audit passe 2 (<code>openweight-medium</code> à <code>0,0</code>), contrôle algorithmique des identifiants sans anomalie et garde-fou DReV actif.` +
        quickChipsHtml +
        feedbackHtml;
    }
    const fbBar = document.getElementById("feedbackBar");
    if (fbBar) {
      fbBar.querySelectorAll(".btn-feedback").forEach((btn) => {
        btn.addEventListener("click", () => sendRagFeedback(btn.getAttribute("data-rating"), fbBar));
      });
    }
  }

  document.getElementById("resultQuestion").textContent = data.question;
  answerBody.innerHTML = renderMarkdown(data.answer);
  renderContactsDirectory(data.contacts || []);

  sourcesSummary.textContent = `Sources vérifiées utilisées par Albert (${sources.length} fiches retenues après reranking)`;
  sourcesGrid.innerHTML = "";
  sources.forEach((src, idx) => {
    const meta = src.metadata || {};
    const isTerritorial =
      meta.entity_type === "deliberation_territoriale" || meta.source === "Toulouse Métropole";
    const div = document.createElement("div");
    div.id = `source-card-${idx + 1}`;
    div.className = isTerritorial ? "source-item is-territorial" : "source-item";
    const tags = document.createElement("div");
    tags.className = "source-tags";
    const addTag = (txt, extraClass) => {
      if (!txt && txt !== false && txt !== 0) return;
      const sp = document.createElement("span");
      sp.className = extraClass ? `tag ${extraClass}` : "tag";
      sp.textContent = txt;
      tags.appendChild(sp);
    };
    addTag(`Source #${idx + 1}`);
    if (typeof src.score === "number" && src.score >= 0 && src.score <= 1) {
      addTag(`Pertinence : ${Math.round(src.score * 100)} %`, "tag-score");
    }
    if (isTerritorial) {
      addTag("Toulouse Métropole · hors socle 100 % scientifique", "tag-territorial");
    } else if (meta.entity_type) {
      addTag(meta.entity_type);
    }
    if (meta.rnsr) addTag(`RNSR: ${meta.rnsr}`);
    if (meta.id_hal) addTag(`IdHAL: ${meta.id_hal}`);
    if (meta.reference) addTag(meta.reference);
    if (meta.code_projet_anr) addTag(meta.code_projet_anr);
    if (typeof meta.has_anr_saps === "boolean") {
      addTag(`has_anr_saps: ${meta.has_anr_saps}`);
    }
    const content = document.createElement("div");
    content.textContent = src.content;
    div.appendChild(tags);
    div.appendChild(content);
    sourcesGrid.appendChild(div);
  });
}

function createProgressController(extended, t0) {
  let displayed = 4;
  let stageCap = 14;
  let stageLabel = "Initialisation de la recherche…";
  let timerId = null;

  const nextCapFor = (pct) => {
    if (pct < 15) return 14;
    if (pct < 24) return 23;
    if (pct < 36) return 35;
    if (pct < 50) return 49;
    if (pct < 80) return 78;
    if (pct < 95) return 94;
    if (pct < 100) return 99;
    return 100;
  };

  const render = () => {
    const elapsedSec = (performance.now() - t0) / 1000;
    const pctInt = Math.min(100, Math.max(0, Math.round(displayed)));
    if (queryProgressStage) queryProgressStage.textContent = stageLabel;
    if (queryProgressStats) queryProgressStats.textContent = `${pctInt} % · ${elapsedSec.toFixed(1)} s`;
    if (queryProgressFill) queryProgressFill.style.width = `${pctInt}%`;
  };

  if (queryProgressWrap) {
    queryProgressWrap.classList.add("active");
    queryProgressWrap.classList.toggle("is-extended", Boolean(extended));
  }
  render();

  timerId = setInterval(() => {
    if (displayed < stageCap) {
      // Progression douce dans la tranche de l'étape active pendant les appels longs à Albert
      displayed = Math.min(stageCap, displayed + Math.max(0.25, (stageCap - displayed) * 0.06));
    }
    render();
  }, 200);

  return {
    update(percent, stage) {
      if (typeof percent === "number" && Number.isFinite(percent)) {
        displayed = Math.max(displayed, Math.min(100, percent));
        stageCap = nextCapFor(percent);
      }
      if (stage) {
        stageLabel = stage;
      }
      render();
    },
    stop(success) {
      if (timerId) {
        clearInterval(timerId);
        timerId = null;
      }
      if (success) {
        displayed = 100;
        stageLabel = "Synthèse prête";
        render();
        setTimeout(() => {
          if (queryProgressWrap && !askBtn.disabled) {
            queryProgressWrap.classList.remove("active");
          }
        }, 550);
      } else if (queryProgressWrap) {
        queryProgressWrap.classList.remove("active");
      }
    }
  };
}

async function runQuery(extended = false) {
  const invoke = getTauriInvoke();
  const listen = getTauriEventListen();
  let question = questionInput.value.trim();
  if (!question && extended && lastRagResult && lastRagResult.question) {
    question = lastRagResult.question.trim();
    questionInput.value = question;
  }
  const collection = collectionInput.value.trim() || "SAPS Toulouse";
  if (!question) {
    questionInput.focus();
    return;
  }

  errorBox.style.display = "none";
  askBtn.disabled = true;
  if (askExtendedBtn) askExtendedBtn.disabled = true;
  if (extended && spinnerExtended && askExtBtnLabel) {
    spinnerExtended.style.display = "inline-block";
    askExtBtnLabel.textContent = "Recherche étendue en cours…";
  } else {
    spinner.style.display = "inline-block";
    askBtnLabel.textContent = "Recherche en cours…";
  }
  const t0 = performance.now();
  const progress = createProgressController(extended, t0);
  let unlistenProgress = null;
  let ok = false;

  try {
    let data;
    if (invoke) {
      if (listen) {
        try {
          unlistenProgress = await listen("rag-progress", (ev) => {
            if (ev && ev.payload) {
              progress.update(ev.payload.percent, ev.payload.stage);
            }
          });
        } catch (_) {}
      }
      data = await invoke("ask_albert", {
        question,
        role: currentRole,
        extended,
        collection,
        apiKey: apiKeyInput.value.trim() || null
      });
    } else {
      const resp = await fetch("/api/ask-stream", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ question, role: currentRole, collection, extended })
      });
      if (!resp.ok) {
        let errMsg = `Erreur HTTP ${resp.status}`;
        try {
          const errObj = await resp.json();
          if (errObj.error) errMsg = errObj.error;
        } catch (_) {}
        throw new Error(errMsg);
      }
      const reader = resp.body.getReader();
      const decoder = new TextDecoder();
      let buf = "";
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let nl;
        while ((nl = buf.indexOf("\n")) >= 0) {
          const line = buf.slice(0, nl).trim();
          buf = buf.slice(nl + 1);
          if (!line) continue;
          const evt = JSON.parse(line);
          if (evt.type === "progress") {
            progress.update(evt.percent, evt.stage);
          } else if (evt.type === "result") {
            data = evt.data;
          } else if (evt.type === "error") {
            throw new Error(evt.error || "Erreur Albert API");
          }
        }
      }
      if (buf.trim()) {
        const evt = JSON.parse(buf.trim());
        if (evt.type === "result") data = evt.data;
        else if (evt.type === "error") throw new Error(evt.error || "Erreur Albert API");
      }
      if (!data) {
        throw new Error("Réponse incomplète du serveur");
      }
    }
    const elapsed = (performance.now() - t0) / 1000;
    ok = true;
    progress.stop(true);
    displayResult(data, elapsed);

    history.unshift({ role: currentRole, extended, question, result: data });
    if (history.length > 6) history.pop();
    localStorage.setItem("saps_ut_history", JSON.stringify(history));
    renderHistory();
  } catch (err) {
    progress.stop(false);
    errorBox.textContent = `Erreur : ${typeof err === "string" ? err : err.message}`;
    errorBox.style.display = "block";
  } finally {
    if (typeof unlistenProgress === "function") {
      try { unlistenProgress(); } catch (_) {}
    }
    if (!ok) {
      progress.stop(false);
    }
    askBtn.disabled = false;
    if (askExtendedBtn) askExtendedBtn.disabled = false;
    spinner.style.display = "none";
    askBtnLabel.textContent = "100 % scientifique";
    if (spinnerExtended) spinnerExtended.style.display = "none";
    if (askExtBtnLabel) askExtBtnLabel.textContent = "Recherche étendue (+ Toulouse Métropole)";
  }
}

askBtn.addEventListener("click", () => runQuery(false));
if (askExtendedBtn) {
  askExtendedBtn.addEventListener("click", () => runQuery(true));
}
resultCard.addEventListener("click", (e) => {
  const chip = e.target.closest(".source-ref-chip");
  if (!chip) return;
  const idx = chip.getAttribute("data-source-idx");
  if (!idx) return;
  openAndScrollToSource(idx);
});
questionInput.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
    e.preventDefault();
    runQuery(false);
  }
});

document.getElementById("copyBtn").addEventListener("click", async () => {
  if (!lastRawMarkdown) return;
  await navigator.clipboard.writeText(lastRawMarkdown);
  const btn = document.getElementById("copyBtn");
  btn.textContent = "Copié !";
  setTimeout(() => { btn.textContent = "Copier"; }, 1600);
});

async function exportDocument(format, btn) {
  if (!lastRagResult) return;
  const exportStatus = document.getElementById("exportStatus");
  const invoke = getTauriInvoke();
  const originalLabel = btn.textContent;
  btn.disabled = true;
  btn.textContent = "Export…";
  if (exportStatus) exportStatus.textContent = "";

  try {
    if (invoke) {
      const savedPath = await invoke("export_result_cmd", {
        format,
        payload: lastRagResult
      });
      if (exportStatus) {
        exportStatus.textContent = savedPath
          ? `Fichier enregistré : ${savedPath}`
          : "Enregistrement annulé.";
      }
    } else {
      const resp = await fetch("/api/export", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          format,
          role: lastRagResult.role,
          collection_name: lastRagResult.collection_name,
          collection_id: lastRagResult.collection_id,
          extended: Boolean(lastRagResult.extended),
          question: lastRagResult.question,
          title: lastRagResult.title || null,
          answer: lastRagResult.answer,
          sources: lastRagResult.sources || [],
          contacts: lastRagResult.contacts || [],
          audit_status: lastRagResult.audit_status || null,
          ungrounded_identifiers: lastRagResult.ungrounded_identifiers || [],
          harvest_date: lastRagResult.harvest_date || null
        })
      });
      if (!resp.ok) {
        const txt = await resp.text();
        throw new Error(txt || `HTTP ${resp.status}`);
      }
      const blob = await resp.blob();
      const cd = resp.headers.get("Content-Disposition") || "";
      const match = cd.match(/filename="([^"]+)"/i);
      const roleSuffix = (lastRagResult.role === "elu") ? "elu" : (lastRagResult.role === "mediateur_ut") ? "mediateur-ut" : "mediateur";
      const extSuffix = lastRagResult.extended ? "-etendu" : "";
      const filename = match ? match[1] : `saps-ut-synthese-${roleSuffix}${extSuffix}.${format}`;
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      if (exportStatus) {
        exportStatus.textContent = `Téléchargement lancé : ${filename}`;
      }
    }
  } catch (err) {
    if (exportStatus) {
      exportStatus.textContent = `Erreur lors de l'export ${format.toUpperCase()} : ${err}`;
    }
  } finally {
    btn.disabled = false;
    btn.textContent = originalLabel;
  }
}

document.getElementById("exportPdfBtn").addEventListener("click", (e) => exportDocument("pdf", e.currentTarget));
document.getElementById("exportOdtBtn").addEventListener("click", (e) => exportDocument("odt", e.currentTarget));
document.getElementById("exportMdBtn").addEventListener("click", (e) => exportDocument("md", e.currentTarget));

function applyAppInfo(info) {
  if (!info) return;
  if (info.version) {
    currentAppVersion = info.version;
    const badge = document.getElementById("headerVerBadge");
    if (badge && !badge.classList.contains("is-ok") && !badge.classList.contains("is-update") && !badge.classList.contains("is-err")) {
      badge.textContent = `v${info.version}`;
    }
  }
  const footer = document.getElementById("appFooter");
  if (footer) {
    footer.innerHTML =
      `SAPS-UT <strong>v${escapeHtml(info.version)}</strong> (${escapeHtml(info.date)}) · ` +
      `© ${escapeHtml(info.year)} <strong>${escapeHtml(info.author)}</strong> — ` +
      `<a href="mailto:${escapeHtml(info.email)}">${escapeHtml(info.email)}</a>`;
  }
}

async function loadStatus() {
  const invoke = getTauriInvoke();
  const dot = document.getElementById("statusDot");
  const text = document.getElementById("statusText");
  try {
    let st;
    if (invoke) {
      st = await invoke("check_status", {
        collection: collectionInput.value.trim() || null,
        apiKey: apiKeyInput.value.trim() || null
      });
    } else {
      const resp = await fetch("/api/status");
      st = await resp.json();
      if (st.default_collection) {
        collectionInput.value = st.default_collection;
      }
    }

    if (st.connected && st.collection_id) {
      dot.className = "dot ok";
      const terrSuffix = st.territorial_documents > 0 ? ` + ${st.territorial_documents} Métropole` : "";
      const ageDays = computeCorpusAgeDays(st.harvest_date);
      const ageHint = (ageDays !== null && ageDays >= 30) ? ` [il y a ${ageDays} j]` : "";
      const dateSuffix = st.harvest_date ? ` · maj ${st.harvest_date}${ageHint}` : "";
      text.textContent = `Albert connecté · ${st.collection_name} (${st.documents} docs${terrSuffix})${dateSuffix}`;
    } else {
      dot.className = "dot err";
      text.textContent = st.error || "Albert non configuré";
      if (invoke) {
        togglePanel(desktopPanel, true);
      }
    }
  } catch (e) {
    dot.className = "dot err";
    text.textContent = "Connexion Albert indisponible";
  }
}

async function initDesktopOrWeb() {
  const invoke = getTauriInvoke();
  if (!invoke) {
    try {
      const info = await (await fetch("/api/info")).json();
      applyAppInfo(info);
    } catch (_) {}
    document.getElementById("saveCfgBtn").style.display = "none";
    document.getElementById("harvestBtn").style.display = "none";
    document.getElementById("pushBtn").style.display = "none";
    const utDriveInputWeb = document.getElementById("utDriveUrlInput");
    if (utDriveInputWeb) utDriveInputWeb.disabled = true;
    const extraTutellesWeb = document.getElementById("extraTutellesInput");
    if (extraTutellesWeb) extraTutellesWeb.disabled = true;
    apiKeyInput.disabled = true;
    apiKeyInput.placeholder = "Mode Web CLI : jeton lu depuis ALBERT_API_KEY / instance_albert.sh";
    document.getElementById("checkUpdateBtn").addEventListener("click", () => checkUpdates(true));
    return;
  }

  const utDriveUrlInput = document.getElementById("utDriveUrlInput");
  const extraTutellesInput = document.getElementById("extraTutellesInput");

  try {
    const cfg = await invoke("get_desktop_config");
    applyAppInfo(cfg.app_info);
    if (cfg.collection) {
      collectionInput.value = cfg.collection;
      defaultColInput.value = cfg.collection;
    }
    if (utDriveUrlInput && typeof cfg.ut_drive_url === "string") {
      utDriveUrlInput.value = cfg.ut_drive_url;
    }
    if (extraTutellesInput && typeof cfg.extra_tutelles === "string") {
      extraTutellesInput.value = cfg.extra_tutelles;
    }
    if (cfg.has_api_key) {
      apiKeyInput.placeholder = `Clé configurée (${cfg.api_key_masked})`;
      const utStatus = cfg.has_ut_data ? "Données UT DReV/Experts : prêtes" : "Données UT : non moissonnées";
      const harvestInfo = cfg.harvested_at ? ` · Moissonnage : ${cfg.harvested_at}` : "";
      const storageInfo = cfg.api_key_storage ? ` (${cfg.api_key_storage})` : "";
      desktopMsg.textContent = cfg.has_local_data
        ? `Clé API prête${storageInfo} · Données locales prêtes (${cfg.data_dir}) · ${utStatus}${harvestInfo}.`
        : `Clé API prête${storageInfo} · Aucune donnée locale dans ${cfg.data_dir}.`;
    } else {
      togglePanel(desktopPanel, true);
      desktopMsg.textContent = "Renseignez votre jeton ALBERT_API_KEY puis cliquez sur « Enregistrer la configuration ».";
    }
  } catch (err) {
    togglePanel(desktopPanel, true);
    desktopMsg.textContent = `Initialisation : ${err}`;
  }

  document.getElementById("saveCfgBtn").addEventListener("click", async () => {
    try {
      const cfg = await invoke("save_desktop_config", {
        apiKey: apiKeyInput.value.trim() || null,
        collection: defaultColInput.value.trim() || null,
        utDriveUrl: utDriveUrlInput ? utDriveUrlInput.value.trim() : null,
        extraTutelles: extraTutellesInput ? extraTutellesInput.value.trim() : null
      });
      collectionInput.value = cfg.collection;
      if (utDriveUrlInput && typeof cfg.ut_drive_url === "string") {
        utDriveUrlInput.value = cfg.ut_drive_url;
      }
      if (extraTutellesInput && typeof cfg.extra_tutelles === "string") {
        extraTutellesInput.value = cfg.extra_tutelles;
      }
      if (cfg.has_api_key) {
        apiKeyInput.value = "";
        apiKeyInput.placeholder = `Clé configurée (${cfg.api_key_masked})`;
      }
      desktopMsg.textContent = "Configuration enregistrée.";
      await loadStatus();
    } catch (err) {
      desktopMsg.textContent = `Erreur : ${err}`;
    }
  });

  document.getElementById("harvestBtn").addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    desktopMsg.textContent = "Moissonnage en cours (#dataESR, AureHAL, HAL, ANR SAPS, scanR, Métropole + Dépôt UT)…";
    try {
      const sum = await invoke("run_harvest_cmd", {
        utDriveUrl: utDriveUrlInput ? utDriveUrlInput.value.trim() : null,
        extraTutelles: extraTutellesInput ? extraTutellesInput.value.trim() : null
      });
      const ignInfo = typeof sum.ignored_structures === "number" ? `, ${sum.ignored_structures} écartée(s) -> aurehal_ignored.json` : "";
      desktopMsg.textContent =
        `Moissonnage terminé : ${sum.labs} labos, ${sum.researchers} chercheurs, ${sum.saps_projects} projets SAPS, ${sum.deliberations} délibérations, ${sum.ut_units} unités DReV UT, ${sum.ut_experts} experts UT${ignInfo} (${sum.output_dir}).`;
    } catch (err) {
      desktopMsg.textContent = `Erreur moissonnage : ${err}`;
    } finally {
      btn.disabled = false;
    }
  });

  document.getElementById("pushBtn").addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    desktopMsg.textContent = "Indexation des fiches vers Albert API en cours…";
    try {
      const msg = await invoke("push_albert_cmd", {
        collection: defaultColInput.value.trim() || collectionInput.value.trim() || null,
        replace: true,
        apiKey: apiKeyInput.value.trim() || null
      });
      desktopMsg.textContent = msg;
      await loadStatus();
    } catch (err) {
      desktopMsg.textContent = `Erreur indexation : ${err}`;
    } finally {
      btn.disabled = false;
    }
  });

  document.getElementById("checkUpdateBtn").addEventListener("click", () => checkUpdates(true));
}

renderPresets();
renderHistory();
(async () => {
  await initDesktopOrWeb();
  await Promise.all([loadStatus(), checkUpdates(false)]);
})();
