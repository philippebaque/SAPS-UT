const tauriInvoke =
  (window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke) ||
  (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) ||
  null;
const isTauri = Boolean(tauriInvoke);

const PRESETS = {
  mediateur: [
    "Quels laboratoires travaillent sur l'IA à l'UT ?",
    "Quels laboratoires travaillent sur l'IA et l'environnement sans projet SAPS ?",
    "Quels chercheurs à Toulouse travaillent sur la transition agroécologique et l'alimentation ?",
    "Quels domaines scientifiques forts de l'UT présentent des trous dans la raquette SAPS ?"
  ],
  elu: [
    "Quelles expertises locales sur la gestion de l'eau et les délibérations récentes ?",
    "Quels leviers scientifiques et territoriaux pour l'adaptation climatique et les mobilités à Toulouse ?",
    "Comment croiser les délibérations d'économie circulaire avec les laboratoires toulousains ?",
    "Quelles recherches locales portent sur la santé publique et la qualité de l'air ?"
  ]
};

const ROLE_HINTS = {
  mediateur: "<strong>Vue Médiateur SAPS :</strong> identifie les chercheurs (IdHAL), laboratoires (RNSR/UMR), projets financés et repère les <em>« trous dans la raquette »</em> (forte recherche sans projet SAPS).",
  elu: "<strong>Vue Élu / Décideur :</strong> synthétise les consensus scientifiques, propose des leviers d'action publique territoriale et les croise avec les délibérations de Toulouse Métropole."
};

let currentRole = "mediateur";
let lastRawMarkdown = "";
const history = JSON.parse(localStorage.getItem("saps_albert_history") || "[]");

const roleButtons = document.querySelectorAll(".role-btn");
const roleHint = document.getElementById("roleHint");
const presetsDiv = document.getElementById("presets");
const questionInput = document.getElementById("questionInput");
const collectionInput = document.getElementById("collectionInput");
const askBtn = document.getElementById("askBtn");
const askBtnLabel = document.getElementById("askBtnLabel");
const spinner = document.getElementById("spinner");
const errorBox = document.getElementById("errorBox");
const resultCard = document.getElementById("resultCard");
const answerBody = document.getElementById("answerBody");
const sourcesGrid = document.getElementById("sourcesGrid");
const sourcesSummary = document.getElementById("sourcesSummary");

const settingsToggleBtn = document.getElementById("settingsToggleBtn");
const desktopPanel = document.getElementById("desktopPanel");
const apiKeyInput = document.getElementById("apiKeyInput");
const defaultColInput = document.getElementById("defaultColInput");
const desktopMsg = document.getElementById("desktopMsg");

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function formatInline(text) {
  let s = escapeHtml(text);
  s = s.replace(/`([^`]+)`/g, "<code>$1</code>");
  s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  s = s.replace(/\*([^*]+)\*/g, "<em>$1</em>");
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
    item.textContent = `[${entry.role === "elu" ? "Élu" : "SAPS"}] ${entry.question}`;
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

function displayResult(data, elapsedSec) {
  lastRawMarkdown = data.answer || "";
  resultCard.style.display = "block";
  document.getElementById("resultRoleBadge").textContent =
    data.role === "elu" ? "Vue Élu / Décideur" : "Vue Médiateur SAPS";
  document.getElementById("resultCollectionBadge").textContent =
    `${data.collection_name} (id=${data.collection_id})`;
  document.getElementById("resultTiming").textContent =
    elapsedSec > 0 ? `Réponse générée en ${elapsedSec.toFixed(1)} s` : "Depuis l'historique";
  document.getElementById("resultQuestion").textContent = data.question;
  answerBody.innerHTML = renderMarkdown(data.answer);

  const sources = data.sources || [];
  sourcesSummary.textContent = `Sources vérifiées utilisées par Albert (${sources.length} fiches retenues après reranking)`;
  sourcesGrid.innerHTML = "";
  sources.forEach((src, idx) => {
    const div = document.createElement("div");
    div.className = "source-item";
    const tags = document.createElement("div");
    tags.className = "source-tags";
    const meta = src.metadata || {};
    const addTag = (txt) => {
      if (!txt && txt !== false && txt !== 0) return;
      const sp = document.createElement("span");
      sp.className = "tag";
      sp.textContent = txt;
      tags.appendChild(sp);
    };
    addTag(`#${idx + 1}`);
    if (meta.entity_type) addTag(meta.entity_type);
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

async function runQuery() {
  const question = questionInput.value.trim();
  const collection = collectionInput.value.trim() || "SAPS Toulouse";
  if (!question) {
    questionInput.focus();
    return;
  }

  errorBox.style.display = "none";
  askBtn.disabled = true;
  spinner.style.display = "inline-block";
  askBtnLabel.textContent = "Recherche & synthèse Albert…";
  const t0 = performance.now();

  try {
    let data;
    if (isTauri) {
      data = await tauriInvoke("ask_albert", {
        question,
        role: currentRole,
        collection,
        apiKey: apiKeyInput.value.trim() || null
      });
    } else {
      const resp = await fetch("/api/ask", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ question, role: currentRole, collection })
      });
      data = await resp.json();
      if (!resp.ok) {
        throw new Error(data.error || `Erreur HTTP ${resp.status}`);
      }
    }
    const elapsed = (performance.now() - t0) / 1000;
    displayResult(data, elapsed);

    history.unshift({ role: currentRole, question, result: data });
    if (history.length > 6) history.pop();
    localStorage.setItem("saps_albert_history", JSON.stringify(history));
    renderHistory();
  } catch (err) {
    errorBox.textContent = `Erreur : ${typeof err === "string" ? err : err.message}`;
    errorBox.style.display = "block";
  } finally {
    askBtn.disabled = false;
    spinner.style.display = "none";
    askBtnLabel.textContent = "Interroger Albert";
  }
}

askBtn.addEventListener("click", runQuery);
questionInput.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
    e.preventDefault();
    runQuery();
  }
});

document.getElementById("copyBtn").addEventListener("click", async () => {
  if (!lastRawMarkdown) return;
  await navigator.clipboard.writeText(lastRawMarkdown);
  const btn = document.getElementById("copyBtn");
  btn.textContent = "Copié !";
  setTimeout(() => { btn.textContent = "Copier Markdown"; }, 1600);
});

async function loadStatus() {
  const dot = document.getElementById("statusDot");
  const text = document.getElementById("statusText");
  try {
    let st;
    if (isTauri) {
      st = await tauriInvoke("check_status", {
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
      text.textContent = `Albert connecté · ${st.collection_name} (${st.documents} docs)`;
    } else {
      dot.className = "dot err";
      text.textContent = st.error || "Albert non configuré";
      if (isTauri) {
        desktopPanel.style.display = "block";
      }
    }
  } catch (e) {
    dot.className = "dot err";
    text.textContent = "Connexion Albert indisponible";
  }
}

async function initDesktopControls() {
  if (!isTauri) return;
  settingsToggleBtn.style.display = "inline-block";
  settingsToggleBtn.addEventListener("click", () => {
    const visible = desktopPanel.style.display === "block";
    desktopPanel.style.display = visible ? "none" : "block";
  });

  try {
    const cfg = await tauriInvoke("get_desktop_config");
    if (cfg.collection) {
      collectionInput.value = cfg.collection;
      defaultColInput.value = cfg.collection;
    }
    if (cfg.has_api_key) {
      apiKeyInput.placeholder = `Clé configurée (${cfg.api_key_masked})`;
    }
    desktopMsg.textContent = cfg.has_local_data
      ? `Données locales prêtes (${cfg.data_dir}).`
      : `Aucune donnée locale dans ${cfg.data_dir} — utilisez « Moissonner les données » si besoin.`;
  } catch (_) {}

  document.getElementById("saveCfgBtn").addEventListener("click", async () => {
    try {
      const cfg = await tauriInvoke("save_desktop_config", {
        apiKey: apiKeyInput.value.trim() || null,
        collection: defaultColInput.value.trim() || null
      });
      collectionInput.value = cfg.collection;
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
    desktopMsg.textContent = "Moissonnage en cours (AureHAL, HAL, ANR SAPS, scanR, Toulouse Métropole)…";
    try {
      const sum = await tauriInvoke("run_harvest_cmd");
      desktopMsg.textContent =
        `Moissonnage terminé : ${sum.labs} labos, ${sum.researchers} chercheurs, ${sum.saps_projects} projets SAPS, ${sum.deliberations} délibérations (${sum.output_dir}).`;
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
      const msg = await tauriInvoke("push_albert_cmd", {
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
}

renderPresets();
renderHistory();
(async () => {
  await initDesktopControls();
  await loadStatus();
})();

document.getElementById("printBtn").addEventListener("click", () => window.print());
