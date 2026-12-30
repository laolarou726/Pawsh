#!/usr/bin/env node
/**
 * Pawsh Bilingual Apple-Grade Long Poster Builder
 *
 * Reads marketing/poster/brief-and-copy.json and marketing/poster/design-system.json,
 * and outputs standalone HTML posters with clean relative image paths:
 *   - marketing/poster/output/pawsh-poster-en.html
 *   - marketing/poster/output/pawsh-poster-cn.html
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { icon } from "./icons.mjs";
import { generateStyles } from "./styles.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const POSTER_ROOT = path.resolve(__dirname, "..");
const REPO_ROOT = path.resolve(POSTER_ROOT, "..", "..");
const OUTPUT_DIR = path.join(POSTER_ROOT, "output");

function esc(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

/**
 * Escapes HTML and wraps compound technical tokens (flags, hyphenated specs,
 * versioned protocol names) in <span class="nowrap"> so Chromium never splits
 * tokens like SFTP 2.0, SHA-256-pinned, 50,000-line, AT-SPI2, cargo-deny,
 * FIDO2 CTAP2, wasmi 2.0, or Option-as-Alt across line wraps while preserving
 * exact native font glyphs and clean ASCII copy-paste.
 */
const TECH_TOKEN_RE = new RegExp(
  [
    // Explicit multi-word technical / versioned phrases
    "SFTP 2\\.0",
    "Cloud Sync 2\\.0",
    "云同步 2\\.0",
    "BYOK AI 2\\.0",
    "AI 2\\.0",
    "Triggers 2\\.0",
    "触发器 2\\.0",
    "wasmi 2\\.0",
    "AccessKit 0\\.24",
    "FIDO2 CTAP2(?: HID)?",
    "TLS VeNCrypt",
    "RFC 6238",
    "OSC 1337?",
    "OSC 7",
    "WCAG AAA",
    "WIT ABI v2",
    "Tier 1\\+2",
    "~?2\\.59\\s*µs",
    "pawsh cli",
    "JSON Inspect",
    "Live Stats",
    "Fig/withfig",
    "RDP/VNC",
    "RDP / VNC",
    "RGB/HSL",
    "RGB / HSL",
    "X/YMODEM",
    "1-way/2-way",
    "0\\.75x–2\\.0x",
    "1–8",
    // CLI flags like --no-plugins
    "--[A-Za-z0-9][A-Za-z0-9-]*",
    // Hyphenated technical identifiers / compounds (SHA-256-pinned, AT-SPI2, cargo-deny, 50,000-line, Option-as-Alt, etc.)
    "(?:\\d{1,3}(?:,\\d{3})+|[A-Za-z0-9]+)(?:-[A-Za-z0-9]+)+",
  ].join("|"),
  "g"
);

function escCopy(str) {
  const escaped = esc(str);
  return escaped.replace(TECH_TOKEN_RE, (m) => `<span class="nowrap">${m}</span>`);
}

/**
 * Convert a repo-relative asset path (e.g. "assets/screenshots/hero-workspace.png"
 * or "marketing/poster/assets/hero-studio-aura.png") into a clean relative path
 * from marketing/poster/output/ so both file:// and HTTP server resolve identically.
 */
function relAsset(repoRelPath) {
  const abs = path.resolve(REPO_ROOT, repoRelPath);
  if (!fs.existsSync(abs)) {
    throw new Error(`Missing asset referenced in JSON: ${repoRelPath} (resolved: ${abs})`);
  }
  return path.relative(OUTPUT_DIR, abs).split(path.sep).join("/");
}

function renderHeadline(lines, tag, className) {
  const inner = lines.map((line) => `<span class="display-line">${esc(line)}</span>`).join("");
  return `<${tag} class="${className}">${inner}</${tag}>`;
}

function renderFramedShot(repoRelPath, alt, { bezelClass = "window-bezel--dark", viewportClass = "" } = {}) {
  const src = relAsset(repoRelPath);
  const vpCls = viewportClass ? `shot-viewport ${viewportClass}` : "shot-viewport";
  return `
    <div class="window-bezel ${bezelClass}">
      <div class="${vpCls}">
        <img class="shot-img" src="${esc(src)}" alt="${esc(alt)}" />
      </div>
    </div>
  `;
}

function renderCh1Hero(ch, loc) {
  const c = ch[loc];
  const iconSrc = relAsset(ch.assets.app_icon);
  const backdropSrc = relAsset(ch.assets.backdrop);
  const shotPath = ch.assets.screenshot[loc];

  const specsHtml = c.spec_bar
    .map(
      (s) => `
      <div class="spec-item">
        <div class="spec-value tabular">${esc(s.value)}</div>
        <div class="spec-label">${esc(s.label)}</div>
      </div>`
    )
    .join("");

  return `
  <section class="chapter chapter--dark chapter--hero" data-chapter="${esc(ch.id)}">
    <img class="chapter-backdrop chapter-backdrop--hero" src="${esc(backdropSrc)}" alt="" data-bleed />
    <div class="container">
      <header class="chapter-header chapter-header--centered" style="margin-block-end: 0;">
        <img class="app-icon-hero" src="${esc(iconSrc)}" alt="Pawsh app icon" width="96" height="96" />
        <p class="eyebrow tabular">${esc(c.eyebrow)}</p>
        ${renderHeadline(c.headline_lines, "h1", "display-h1")}
        <p class="hero-subtitle">${escCopy(c.subtitle)}</p>
      </header>
    </div>

    <div class="container--wide hero-stage">
      ${renderFramedShot(shotPath, c.screenshot_caption, { bezelClass: "window-bezel--hero" })}
      <p class="shot-caption shot-caption--centered">${escCopy(c.screenshot_caption)}</p>
    </div>

    <div class="container">
      <div class="spec-bar">${specsHtml}</div>
    </div>
  </section>`;
}

function renderCh2Philosophy(ch, loc) {
  const c = ch[loc];

  const statsHtml = c.stats
    .map(
      (st) => `
      <article class="stat-card">
        <div class="stat-numeral tabular">${esc(st.value)}</div>
        <h3 class="stat-label">${esc(st.label)}</h3>
        <p class="stat-detail">${esc(st.detail)}</p>
      </article>`
    )
    .join("");

  const pillarsHtml = c.pillars
    .map(
      (p) => `
      <article class="pillar-card">
        <div class="icon-well">${icon(p.icon_hint, { size: 20, strokeWidth: 1.5 })}</div>
        <h3 class="card-title">${escCopy(p.title)}</h3>
        <p class="card-body">${escCopy(p.body)}</p>
      </article>`
    )
    .join("");

  return `
  <section class="chapter chapter--light" data-chapter="${esc(ch.id)}">
    <div class="container">
      <header class="chapter-header">
        <p class="eyebrow">${esc(c.eyebrow)}</p>
        ${renderHeadline(c.headline_lines, "h2", "display-h2")}
        <p class="chapter-lead">${escCopy(c.lead)}</p>
      </header>

      <div class="stats-grid">${statsHtml}</div>
      <div class="pillars-grid">${pillarsHtml}</div>
    </div>
  </section>`;
}

function renderCh3Workspace(ch, loc) {
  const c = ch[loc];
  const shotMap = {
    split_intellisense: ch.assets.showcase_a[loc],
    command_palette: ch.assets.showcase_b[loc],
  };

  const showcasesHtml = c.showcases
    .map((sc) => {
      const featuresHtml = sc.features
        .map((f, fIdx) => {
          const isHighlight = sc.id === "split_intellisense" && fIdx === 0;
          const tagCls = isHighlight ? "subtle-tag subtle-tag--highlight" : "subtle-tag";
          const wellCls = isHighlight ? "icon-well icon-well--accent" : "icon-well";
          return `
            <article class="feature-card-dark">
              <div class="feature-card-top">
                <div class="${wellCls}">${icon(f.icon_hint, { size: 19, strokeWidth: 1.5 })}</div>
                <span class="${tagCls}">${esc(f.badge)}</span>
              </div>
              <h4 class="card-title">${escCopy(f.title)}</h4>
              <p class="card-body">${escCopy(f.body)}</p>
            </article>`;
        })
        .join("");

      return `
        <div class="showcase-block">
          <h3 class="showcase-subhead">${escCopy(sc.sub_headline)}</h3>
          ${renderFramedShot(shotMap[sc.id], sc.screenshot_caption, { bezelClass: "window-bezel--dark" })}
          <p class="shot-caption">${escCopy(sc.screenshot_caption)}</p>
          <div class="feature-trio">${featuresHtml}</div>
        </div>`;
    })
    .join("");

  return `
  <section class="chapter chapter--dark" data-chapter="${esc(ch.id)}">
    <div class="container">
      <header class="chapter-header">
        <p class="eyebrow">${esc(c.eyebrow)}</p>
        ${renderHeadline(c.headline_lines, "h2", "display-h2")}
        <p class="chapter-lead">${escCopy(c.lead)}</p>
      </header>

      <div class="showcase-stack">${showcasesHtml}</div>
    </div>
  </section>`;
}

function renderCh4Infrastructure(ch, loc) {
  const c = ch[loc];
  const shotPath = ch.assets.screenshot[loc];

  const cardsHtml = c.cards
    .map(
      (card) => `
      <article class="infra-card">
        <div class="infra-card-top">
          <div class="icon-well">${icon(card.icon_hint, { size: 20, strokeWidth: 1.5 })}</div>
          <span class="infra-micro-spec">${esc(card.micro_spec)}</span>
        </div>
        <h3 class="card-title">${escCopy(card.title)}</h3>
        <p class="card-body">${escCopy(card.body)}</p>
      </article>`
    )
    .join("");

  return `
  <section class="chapter chapter--light" data-chapter="${esc(ch.id)}">
    <div class="container">
      <header class="chapter-header">
        <p class="eyebrow">${esc(c.eyebrow)}</p>
        ${renderHeadline(c.headline_lines, "h2", "display-h2")}
        <p class="chapter-lead">${escCopy(c.lead)}</p>
      </header>

      ${renderFramedShot(shotPath, c.screenshot_caption, { bezelClass: "window-bezel--light" })}
      <p class="shot-caption">${escCopy(c.screenshot_caption)}</p>

      <div class="infra-cards">${cardsHtml}</div>
    </div>
  </section>`;
}

/**
 * Verified architectural micro-rows for the two 5-column titanium Bento cards,
 * sourced verbatim from brief-and-copy.json verified_facts so Row 1 and Row 3
 * maintain genuine Apple Keynote balance beside the 7-column visual tiles.
 */
function renderAccentSpecRows(tileKey, loc) {
  const specs = {
    remote_desktop: {
      en: [
        { k: "Protocols", v: "IronRDP · TLS VeNCrypt", tone: "azure" },
        { k: "GPU Atlas", v: "254×254 · 0 Idle Wakeups", tone: "" },
        { k: "SSH Tunnel", v: "127.0.0.1 Ephemeral", tone: "emerald" },
        { k: "Audio & Drives", v: "rdpsnd · rdpdr Sandbox", tone: "" },
      ],
      cn: [
        { k: "原生协议栈", v: "IronRDP · TLS VeNCrypt", tone: "azure" },
        { k: "GPU 渲染图集", v: "254×254 · 零空闲唤醒", tone: "" },
        { k: "SSH 跳板隧道", v: "127.0.0.1 临时回环", tone: "emerald" },
        { k: "音频与磁盘", v: "rdpsnd · rdpdr 沙箱", tone: "" },
      ],
    },
    cloud_sync: {
      en: [
        { k: "E2E Personal", v: "5 Toggleable Scopes", tone: "azure" },
        { k: "Encrypted Data", v: "Hosts · Keys · Runbooks +2", tone: "" },
        { k: "Team Vaults", v: "Ed25519 Signed", tone: "emerald" },
        { k: "Governance", v: "Roles · Audit Trail", tone: "" },
      ],
      cn: [
        { k: "个人端到端", v: "5 项独立加密范围", tone: "azure" },
        { k: "同步数据域", v: "主机 · 快捷键 · 手册等 5 项", tone: "" },
        { k: "团队保险库", v: "Ed25519 签名校验", tone: "emerald" },
        { k: "安全治理", v: "角色策略 · 审计日志", tone: "" },
      ],
    },
  };

  const rows = specs[tileKey]?.[loc];
  if (!rows) return "";
  return `
    <div class="bento-arch-specs">
      ${rows
        .map((r) => {
          const valCls = r.tone ? `bento-arch-val bento-arch-val--${r.tone}` : "bento-arch-val";
          return `
            <div class="bento-arch-row">
              <span class="bento-arch-key">${esc(r.k)}</span>
              <span class="${valCls} tabular">${esc(r.v)}</span>
            </div>`;
        })
        .join("")}
    </div>`;
}

function renderCh5Bento(ch, loc) {
  const c = ch[loc];
  const order = ch.bento_layout.tile_order[loc];

  const tilesHtml = order
    .map((key) => {
      const t = c.tiles[key];
      const spanCls = `bento-span-${t.span}`;

      if (t.kind === "visual_feature") {
        const shotSrc = relAsset(t.screenshot);
        return `
          <article class="bento-tile bento-tile--visual ${spanCls}">
            <div class="bento-visual-copy">
              <div class="bento-visual-head">
                <div class="icon-well icon-well--accent">${icon(t.icon_hint, { size: 20, strokeWidth: 1.5 })}</div>
                <span class="bento-visual-micro">${esc(t.micro_spec)}</span>
              </div>
              <h3 class="bento-title-featured">${escCopy(t.title)}</h3>
              <p class="bento-subtitle">${escCopy(t.subtitle)}</p>
            </div>
            <div class="bento-visual-media">
              <div class="shot-viewport shot-viewport--bento">
                <img class="shot-img" src="${esc(shotSrc)}" alt="${esc(t.title)}" />
              </div>
            </div>
          </article>`;
      }

      if (t.kind === "accent_spec") {
        return `
          <article class="bento-tile bento-tile--accent ${spanCls}">
            <div>
              <div class="icon-well icon-well--accent">${icon(t.icon_hint, { size: 20, strokeWidth: 1.5 })}</div>
              <h3 class="bento-title-featured" style="margin-block-start: 16px;">${escCopy(t.title)}</h3>
              <p class="bento-subtitle">${escCopy(t.subtitle)}</p>
            </div>
            <div class="bento-accent-mid">
              ${renderAccentSpecRows(key, loc)}
            </div>
            <div class="bento-micro-footer tabular" style="margin-block-start: 0;">${esc(t.micro_spec)}</div>
          </article>`;
      }

      const kindCls = t.kind === "wide_spec" ? "bento-tile--wide" : "bento-tile--compact";
      return `
        <article class="bento-tile ${kindCls} ${spanCls}">
          <div>
            <div class="icon-well">${icon(t.icon_hint, { size: 19, strokeWidth: 1.5 })}</div>
            <h3 class="bento-title-standard">${escCopy(t.title)}</h3>
            <p class="bento-subtitle">${escCopy(t.subtitle)}</p>
          </div>
          <div class="bento-micro-footer tabular">${esc(t.micro_spec)}</div>
        </article>`;
    })
    .join("");

  return `
  <section class="chapter chapter--dark" data-chapter="${esc(ch.id)}">
    <div class="container">
      <header class="chapter-header">
        <p class="eyebrow">${esc(c.eyebrow)}</p>
        ${renderHeadline(c.headline_lines, "h2", "display-h2")}
        <p class="chapter-lead">${escCopy(c.lead)}</p>
      </header>

      <div class="bento-grid">${tilesHtml}</div>
    </div>
  </section>`;
}

function renderCh6Themes(ch, loc) {
  const c = ch[loc];
  const shots = [
    { path: ch.assets.left_screenshot[loc], vpCls: "shot-viewport--dual shot-viewport--light" },
    { path: ch.assets.right_screenshot[loc], vpCls: "shot-viewport--dual shot-viewport--catppuccin" },
  ];

  const dualHtml = c.showcases
    .map((sc, idx) => {
      const src = relAsset(shots[idx].path);
      return `
        <article class="dual-card">
          <div class="shot-viewport ${shots[idx].vpCls}">
            <img class="shot-img" src="${esc(src)}" alt="${esc(sc.title)}" />
          </div>
          <div class="dual-card-copy">
            <h3 class="card-title">${escCopy(sc.title)}</h3>
            <p class="card-body">${escCopy(sc.caption)}</p>
          </div>
        </article>`;
    })
    .join("");

  const detailsHtml = c.details
    .map(
      (d) => `
      <div class="detail-col">
        <div class="detail-icon">${icon(d.icon_hint, { size: 21, strokeWidth: 1.5 })}</div>
        <h4 class="detail-title">${escCopy(d.title)}</h4>
        <p class="detail-body">${escCopy(d.body)}</p>
      </div>`
    )
    .join("");

  return `
  <section class="chapter chapter--light" data-chapter="${esc(ch.id)}">
    <div class="container">
      <header class="chapter-header">
        <p class="eyebrow">${esc(c.eyebrow)}</p>
        ${renderHeadline(c.headline_lines, "h2", "display-h2")}
        <p class="chapter-lead">${escCopy(c.lead)}</p>
      </header>

      <div class="dual-showcases">${dualHtml}</div>
      <div class="details-strip">${detailsHtml}</div>
    </div>
  </section>`;
}

function renderCh7Finale(ch, loc, product) {
  const c = ch[loc];
  const iconSrc = relAsset(ch.assets.app_icon);
  const backdropSrc = relAsset(ch.assets.backdrop);

  const installHtml = c.install_cues
    .map(
      (ic) => `
      <div class="install-card">
        <div class="install-platform">${esc(ic.platform)}</div>
        <code class="install-cmd"><span class="install-prompt">$</span>${esc(ic.command)}</code>
      </div>`
    )
    .join("");

  const metaHtml = c.footer_meta
    .map((m) => `<span>${esc(m)}</span>`)
    .join(`<span class="footer-dot" aria-hidden="true">·</span>`);

  return `
  <section class="chapter chapter--dark chapter--finale" data-chapter="${esc(ch.id)}">
    <img class="chapter-backdrop chapter-backdrop--finale" src="${esc(backdropSrc)}" alt="" data-bleed />
    <div class="container finale-content">
      <img class="app-icon-finale" src="${esc(iconSrc)}" alt="Pawsh app icon" width="84" height="84" />
      <p class="eyebrow">${esc(c.eyebrow)}</p>
      ${renderHeadline(c.headline_lines, "h2", "display-finale")}
      <p class="chapter-lead" style="max-inline-size: 660px; text-align: center; text-wrap: balance;">${esc(c.lead)}</p>

      <div class="finale-cta-row">
        <a class="cta-primary" href="${esc(product.repo_url)}">
          <span>${esc(c.cta_label)}</span>
          ${icon("arrow-up-right", { size: 17, strokeWidth: 1.75 })}
        </a>
        <a class="cta-repo" href="${esc(product.repo_url)}">
          ${icon("github", { size: 17, strokeWidth: 1.6 })}
          <span>${esc(c.repo_display)}</span>
        </a>
      </div>

      <div class="install-grid">${installHtml}</div>

      <footer class="footer-meta">
        <div class="footer-meta-row tabular">${metaHtml}</div>
        <p class="footer-packages">${esc(c.packages_note)}</p>
      </footer>
    </div>
  </section>`;
}

function buildPosterHtml(copy, ds, loc) {
  const lang = loc === "cn" ? "zh-CN" : "en";
  const title =
    loc === "cn"
      ? `Pawsh ${copy.product.version_tag} — 原生 GPU 终端 · 一体化远程工作台`
      : `Pawsh ${copy.product.version_tag} — Native GPU Terminal & Unified Remote Workspace`;

  const byId = Object.fromEntries(copy.chapters.map((ch) => [ch.id, ch]));
  const css = generateStyles(ds);

  const sections = [
    renderCh1Hero(byId.ch1_hero, loc),
    renderCh2Philosophy(byId.ch2_philosophy, loc),
    renderCh3Workspace(byId.ch3_workspace, loc),
    renderCh4Infrastructure(byId.ch4_infrastructure, loc),
    renderCh5Bento(byId.ch5_bento, loc),
    renderCh6Themes(byId.ch6_themes, loc),
    renderCh7Finale(byId.ch7_finale, loc, copy.product),
  ].join("\n");

  return `<!doctype html>
<html lang="${lang}">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=1200" />
  <title>${esc(title)}</title>
  <style>${css}</style>
</head>
<body>
  <main class="poster">${sections}
  </main>
</body>
</html>
`;
}

function main() {
  const copy = JSON.parse(fs.readFileSync(path.join(POSTER_ROOT, "brief-and-copy.json"), "utf-8"));
  const ds = JSON.parse(fs.readFileSync(path.join(POSTER_ROOT, "design-system.json"), "utf-8"));

  fs.mkdirSync(OUTPUT_DIR, { recursive: true });

  for (const loc of ["en", "cn"]) {
    const html = buildPosterHtml(copy, ds, loc);
    const outPath = path.join(OUTPUT_DIR, `pawsh-poster-${loc}.html`);
    fs.writeFileSync(outPath, html, "utf-8");
    console.log(`Built ${path.relative(REPO_ROOT, outPath)} (${(Buffer.byteLength(html) / 1024).toFixed(1)} KB)`);
  }
}

main();
