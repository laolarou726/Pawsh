/**
 * Generates the complete, modern, Apple-grade CSS stylesheet for Pawsh EN/CN posters
 * directly from design-system.json tokens.
 *
 * Uses modern CSS architecture: @layer, @scope, logical properties, CSS Grid + Subgrid,
 * text-wrap: balance/pretty, tabular-nums, overflow: clip, and exact concentric radii.
 */

export function generateStyles(ds) {
  const dark = ds.colors.dark_chapter;
  const light = ds.colors.light_chapter;
  const typo = ds.typography;
  const geom = ds.geometry_and_surfaces;
  const shadows = geom.shadows;
  const radii = geom.concentric_radii;

  return `
@layer reset, tokens, base, chapters, components, utilities;

@layer reset {
  *, *::before, *::after {
    box-sizing: border-box;
  }

  html, body {
    margin: 0;
    padding: 0;
  }

  h1, h2, h3, h4, p, figure, ul, ol {
    margin: 0;
    padding: 0;
  }

  img, svg {
    display: block;
  }

  a {
    color: inherit;
    text-decoration: none;
  }
}

@layer tokens {
  :root {
    /* Canvas */
    --poster-width: ${ds.canvas.logical_width_px}px;
    --content-width: ${ds.canvas.content_max_width_px}px;
    --hero-media-width: ${ds.canvas.hero_showcase_max_width_px}px;
    --gutter: ${ds.canvas.grid.gutter_px}px;

    /* Typography stacks */
    --font-en-display: ${typo.font_families.en_display};
    --font-en-text: ${typo.font_families.en_text};
    --font-cn-display: ${typo.font_families.cn_display};
    --font-cn-text: ${typo.font_families.cn_text};
    --font-mono: "SF Mono", "JetBrains Mono", ui-monospace, Menlo, monospace;

    /* Dark Chapter Palette */
    --dark-bg: ${dark.canvas_bg};
    --dark-card: ${dark.surface_card};
    --dark-elevated: ${dark.surface_elevated};
    --dark-inset: ${dark.surface_inset};
    --dark-pill: ${dark.surface_pill};
    --dark-icon-well: ${dark.surface_icon_well};
    --dark-display: ${dark.text_display};
    --dark-primary: ${dark.text_primary};
    --dark-body: ${dark.text_body};
    --dark-secondary: #98989D;
    --dark-muted: ${dark.text_muted};
    --dark-border: ${dark.border_hairline};
    --dark-border-subtle: ${dark.border_hairline_subtle};
    --dark-specular: ${dark.border_specular_top};
    --dark-bezel-border: ${dark.border_window_bezel};
    --dark-accent-blue: ${dark.accent_blue};
    --dark-accent-azure: ${dark.accent_azure};
    --dark-accent-titanium: ${dark.accent_titanium};
    --dark-accent-emerald: ${dark.accent_emerald};
    --dark-badge-bg: ${dark.accent_badge_bg};
    --dark-badge-border: ${dark.accent_badge_border};
    --dark-badge-text: ${dark.accent_badge_text};
    --dark-headline-grad: ${dark.headline_gradient};
    --dark-divider: ${dark.divider};

    /* Light Chapter Palette */
    --light-bg: ${light.canvas_bg};
    --light-card: ${light.surface_card};
    --light-elevated: ${light.surface_elevated};
    --light-inset: ${light.surface_inset};
    --light-pill: ${light.surface_pill};
    --light-icon-well: ${light.surface_icon_well};
    --light-display: ${light.text_display};
    --light-primary: ${light.text_primary};
    --light-body: ${light.text_body};
    --light-secondary: ${light.text_secondary};
    --light-muted: ${light.text_muted};
    --light-border: ${light.border_hairline};
    --light-border-strong: ${light.border_hairline_strong};
    --light-specular: ${light.border_specular_top};
    --light-bezel-border: ${light.border_window_bezel};
    --light-accent-blue: ${light.accent_blue};
    --light-accent-blue-text: ${light.accent_blue_text};
    --light-accent-slate: ${light.accent_slate};
    --light-accent-emerald: ${light.accent_emerald};
    --light-badge-bg: ${light.accent_badge_bg};
    --light-badge-border: ${light.accent_badge_border};
    --light-badge-text: ${light.accent_badge_text};
    --light-stat-grad: ${light.stat_numeral_gradient};
    --light-divider: ${light.divider};

    /* Concentric Radii (R_inner = R_outer - pad) */
    --r-card-outer: ${radii.card_outer_px}px;
    --r-card-inner-media: ${radii.card_inner_media_px}px;
    --r-window-outer: ${radii.standalone_window_bezel_outer_px}px;
    --r-window-inner: ${radii.standalone_window_media_inner_px}px;
    --r-icon-well: ${radii.icon_well_px}px;

    /* Shadows */
    --shadow-hero-dark: ${shadows.hero_window_dark};
    --shadow-feature-dark: ${shadows.feature_window_dark};
    --shadow-feature-light: ${shadows.feature_window_light};
    --shadow-bento-dark: ${shadows.bento_card_dark};
    --shadow-white-light: ${shadows.white_card_light};
    --shadow-dual-media-light: ${shadows.dual_showcase_media_light};
  }
}

@layer base {
  html {
    background: #000000;
    scrollbar-width: none;
    -webkit-font-smoothing: antialiased;
    -moz-osx-font-smoothing: grayscale;
    text-rendering: optimizeLegibility;
  }

  html::-webkit-scrollbar,
  body::-webkit-scrollbar {
    display: none;
  }

  body {
    inline-size: var(--poster-width);
    margin-inline: auto;
    background: #000000;
    color: var(--dark-primary);
  }

  html[lang="en"] body {
    font-family: var(--font-en-text);
    hyphens: none;
  }

  html[lang="zh-CN"] body {
    font-family: var(--font-cn-text);
    line-break: strict;
    word-break: normal;
    overflow-wrap: break-word;
    font-kerning: normal;
  }

  .poster {
    inline-size: var(--poster-width);
    display: flex;
    flex-direction: column;
  }

  .container {
    inline-size: var(--content-width);
    margin-inline: auto;
    position: relative;
    z-index: 2;
  }

  .container--wide {
    inline-size: var(--hero-media-width);
    margin-inline: auto;
    position: relative;
    z-index: 2;
  }

  .tabular {
    font-variant-numeric: tabular-nums;
    font-feature-settings: "tnum" 1;
  }

  .nowrap {
    white-space: nowrap;
  }
}

@layer chapters {
  .chapter {
    inline-size: var(--poster-width);
    position: relative;
    overflow: clip;
    padding-block: 112px;
  }

  .chapter--dark {
    background-color: var(--dark-bg);
    color: var(--dark-primary);
    --ch-eyebrow: var(--dark-accent-azure);
    --ch-display: var(--dark-display);
    --ch-primary: var(--dark-primary);
    --ch-body: var(--dark-body);
    --ch-secondary: var(--dark-secondary);
    --ch-muted: var(--dark-muted);
    --ch-border: var(--dark-border);
    --ch-divider: var(--dark-divider);
    --ch-icon-well-bg: var(--dark-icon-well);
    --ch-icon-stroke: var(--dark-accent-titanium);
    --icon-dot-bg: var(--dark-card);
  }

  .chapter--light {
    background-color: var(--light-bg);
    color: var(--light-primary);
    --ch-eyebrow: var(--light-accent-blue-text);
    --ch-display: var(--light-display);
    --ch-primary: var(--light-primary);
    --ch-body: var(--light-body);
    --ch-secondary: var(--light-secondary);
    --ch-muted: var(--light-muted);
    --ch-border: var(--light-border);
    --ch-divider: var(--light-divider);
    --ch-icon-well-bg: var(--light-icon-well);
    --ch-icon-stroke: var(--light-accent-blue);
    --icon-dot-bg: var(--light-card);
  }

  /* Studio Backdrop Plates */
  .chapter-backdrop {
    position: absolute;
    inset-inline: 0;
    inline-size: 1200px;
    block-size: 675px;
    object-fit: cover;
    pointer-events: none;
    user-select: none;
    z-index: 0;
  }

  .chapter-backdrop--hero {
    inset-block-start: 92px;
    block-size: 860px;
    object-fit: fill;
    opacity: 1;
  }

  .chapter-backdrop--finale {
    inset-block-end: 0;
    opacity: 1;
  }

  /* Chapter Headers */
  .chapter-header {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    margin-block-end: 52px;
  }

  .chapter-header--centered {
    align-items: center;
    text-align: center;
  }

  .eyebrow {
    font-size: 14px;
    line-height: 1.35;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--ch-eyebrow);
    margin-block-end: 14px;
  }

  html[lang="zh-CN"] .eyebrow {
    font-weight: 500;
    letter-spacing: 0.04em;
    line-height: 1.4;
  }

  .display-h1,
  .display-h2,
  .display-finale {
    display: flex;
    flex-direction: column;
    color: var(--ch-display);
  }

  .display-line {
    display: block;
    padding-block-end: 0.04em;
  }

  html[lang="en"] .display-h1 {
    font-family: var(--font-en-display);
    font-size: 68px;
    line-height: 1.05;
    font-weight: 700;
    letter-spacing: -0.035em;
  }

  html[lang="zh-CN"] .display-h1 {
    font-family: var(--font-cn-display);
    font-size: 64px;
    line-height: 1.16;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  html[lang="en"] .display-h2 {
    font-family: var(--font-en-display);
    font-size: 50px;
    line-height: 1.08;
    font-weight: 700;
    letter-spacing: -0.032em;
  }

  html[lang="zh-CN"] .display-h2 {
    font-family: var(--font-cn-display);
    font-size: 46px;
    line-height: 1.18;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  html[lang="en"] .display-finale {
    font-family: var(--font-en-display);
    font-size: 56px;
    line-height: 1.06;
    font-weight: 700;
    letter-spacing: -0.034em;
  }

  html[lang="zh-CN"] .display-finale {
    font-family: var(--font-cn-display);
    font-size: 52px;
    line-height: 1.16;
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  .chapter--dark .display-line {
    background: var(--dark-headline-grad);
    -webkit-background-clip: text;
    background-clip: text;
    color: transparent;
  }

  .hero-subtitle {
    margin-block-start: 20px;
    color: var(--ch-body);
    text-wrap: balance;
  }

  html[lang="en"] .hero-subtitle {
    font-size: 21px;
    line-height: 1.44;
    letter-spacing: -0.012em;
    max-inline-size: 760px;
  }

  html[lang="zh-CN"] .hero-subtitle {
    font-size: 20px;
    line-height: 1.58;
    letter-spacing: 0.005em;
    max-inline-size: 740px;
  }

  .chapter-lead {
    margin-block-start: 18px;
    color: var(--ch-body);
    text-wrap: balance;
  }

  html[lang="en"] .chapter-lead {
    font-size: 19px;
    line-height: 1.48;
    letter-spacing: -0.01em;
    max-inline-size: 860px;
  }

  html[lang="zh-CN"] .chapter-lead {
    font-size: 18px;
    line-height: 1.62;
    letter-spacing: 0.005em;
    max-inline-size: 820px;
  }

  /* Chapter-specific vertical rhythm */
  .chapter--hero {
    padding-block-start: 84px;
    padding-block-end: 96px;
  }

  .chapter--finale {
    padding-block-start: 118px;
    padding-block-end: 108px;
  }
}

@layer components {
  /* Native macOS App Icon (no synthetic box wrapper) */
  .app-icon-hero {
    inline-size: 96px;
    block-size: 96px;
    margin-block-end: 18px;
  }

  .app-icon-finale {
    inline-size: 84px;
    block-size: 84px;
    margin-block-end: 20px;
  }

  /* Icon Wells */
  .icon-well {
    inline-size: 38px;
    block-size: 38px;
    border-radius: var(--r-icon-well);
    background: var(--ch-icon-well-bg);
    color: var(--ch-icon-stroke);
    display: grid;
    place-items: center;
    flex-shrink: 0;
  }

  .chapter--dark .icon-well {
    border: 1px solid rgba(255, 255, 255, 0.07);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.10);
  }

  .icon-well--accent {
    background: rgba(41, 151, 255, 0.13);
    color: var(--dark-accent-azure);
    border-color: rgba(56, 186, 243, 0.24);
  }

  /* Hardware-Framed Screenshots with Forensic 2px DWM Edge Trim */
  .window-bezel {
    padding: 6px;
    border-radius: var(--r-window-outer);
  }

  .window-bezel--hero {
    background: linear-gradient(
      180deg,
      rgba(255, 255, 255, 0.15) 0%,
      rgba(255, 255, 255, 0.04) 40%,
      rgba(255, 255, 255, 0.06) 100%
    );
    box-shadow: var(--shadow-hero-dark);
  }

  .window-bezel--dark {
    background: linear-gradient(
      180deg,
      rgba(255, 255, 255, 0.12) 0%,
      rgba(255, 255, 255, 0.03) 42%,
      rgba(255, 255, 255, 0.05) 100%
    );
    box-shadow: var(--shadow-feature-dark);
  }

  .window-bezel--light {
    background: linear-gradient(180deg, #FFFFFF 0%, #EAECEF 100%);
    box-shadow: var(--shadow-feature-light);
  }

  .shot-viewport {
    position: relative;
    overflow: clip;
    aspect-ratio: 1860 / 1170;
    border-radius: var(--shot-radius, var(--r-window-inner));
    background: var(--shot-bg, #0B0E14);
  }

  .shot-viewport--light {
    --shot-bg: #E8ECF2;
    box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.07);
  }

  .shot-viewport--catppuccin {
    --shot-bg: #181825;
  }

  .shot-viewport--bento {
    --shot-radius: var(--r-card-inner-media);
    border: 1px solid rgba(255, 255, 255, 0.10);
  }

  .shot-viewport--dual {
    --shot-radius: var(--r-card-inner-media);
    box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.07);
  }

  /* Forensic edge trim: removes 2px pure-black DWM L/R/B border strip cleanly */
  .shot-img {
    display: block;
    inline-size: calc(100% + 4px);
    block-size: calc(100% + 2px);
    max-inline-size: none;
    margin: 0 -2px -2px -2px;
    image-rendering: -webkit-optimize-contrast;
  }

  .shot-caption {
    margin-block-start: 16px;
    font-size: 13px;
    line-height: 1.48;
    color: var(--ch-secondary);
    text-wrap: balance;
  }

  .shot-caption--centered {
    text-align: center;
    max-inline-size: 820px;
    margin-inline: auto;
  }

  html[lang="zh-CN"] .shot-caption {
    line-height: 1.56;
  }

  /* ========== CHAPTER 1: HERO ========== */
  .hero-stage {
    margin-block-start: 44px;
  }

  .spec-bar {
    margin-block-start: 44px;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    border-block: 1px solid var(--dark-divider);
    padding-block: 24px;
  }

  .spec-item {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding-inline: 16px;
  }

  .spec-item:not(:last-child) {
    border-inline-end: 1px solid var(--dark-divider);
  }

  .spec-value {
    font-size: 18px;
    line-height: 1.25;
    font-weight: 600;
    letter-spacing: -0.015em;
    color: var(--dark-primary);
  }

  .spec-label {
    margin-block-start: 6px;
    font-size: 12.5px;
    line-height: 1.38;
    color: var(--dark-secondary);
  }

  /* ========== CHAPTER 2: PHILOSOPHY & STATS ========== */
  .stats-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 16px;
  }

  .stat-card {
    background: var(--light-card);
    border-radius: 24px;
    padding: 30px 24px 26px;
    box-shadow: var(--shadow-white-light);
    display: flex;
    flex-direction: column;
  }

  .stat-numeral {
    font-family: var(--font-en-display);
    font-size: 60px;
    line-height: 1;
    font-weight: 700;
    letter-spacing: -0.04em;
    background: var(--light-stat-grad);
    -webkit-background-clip: text;
    background-clip: text;
    color: transparent;
    padding-block-end: 4px;
  }

  .stat-label {
    margin-block-start: 14px;
    font-size: 16px;
    line-height: 1.32;
    font-weight: 600;
    letter-spacing: -0.01em;
    color: var(--light-primary);
  }

  .stat-detail {
    margin-block-start: 6px;
    font-size: 13px;
    line-height: 1.4;
    font-weight: 500;
    color: var(--light-accent-blue-text);
  }

  .pillars-grid {
    margin-block-start: 16px;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 16px;
  }

  .pillar-card {
    background: var(--light-card);
    border-radius: 24px;
    padding: 28px 26px;
    box-shadow: var(--shadow-white-light);
    display: flex;
    flex-direction: column;
  }

  .card-title {
    font-size: 19px;
    line-height: 1.28;
    font-weight: 600;
    letter-spacing: -0.018em;
    color: var(--ch-primary);
    text-wrap: balance;
  }

  html[lang="zh-CN"] .card-title {
    line-height: 1.36;
    letter-spacing: -0.005em;
  }

  .card-body {
    font-size: 14.5px;
    line-height: 1.54;
    letter-spacing: -0.005em;
    color: var(--ch-body);
    text-wrap: pretty;
  }

  .pillar-card .card-body {
    text-wrap: balance;
  }

  html[lang="zh-CN"] .card-body {
    line-height: 1.66;
    letter-spacing: 0.005em;
  }

  .pillar-card .card-title {
    margin-block-start: 18px;
  }

  .pillar-card .card-body {
    margin-block-start: 10px;
  }

  /* ========== CHAPTER 3: WORKSPACE SHOWCASES ========== */
  .showcase-stack {
    display: flex;
    flex-direction: column;
    gap: 64px;
  }

  .showcase-block {
    display: flex;
    flex-direction: column;
  }

  .showcase-subhead {
    font-size: 26px;
    line-height: 1.24;
    font-weight: 600;
    letter-spacing: -0.022em;
    color: var(--dark-primary);
    margin-block-end: 22px;
    text-wrap: balance;
  }

  html[lang="zh-CN"] .showcase-subhead {
    font-size: 25px;
    line-height: 1.34;
    letter-spacing: -0.01em;
  }

  .feature-trio {
    margin-block-start: 22px;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 16px;
  }

  .feature-card-dark {
    background: var(--dark-card);
    border: 1px solid var(--dark-border);
    border-radius: 22px;
    padding: 24px 22px 24px;
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.14);
    display: flex;
    flex-direction: column;
  }

  .feature-card-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-block-end: 16px;
  }

  .subtle-tag {
    font-size: 11.5px;
    line-height: 1;
    font-weight: 500;
    letter-spacing: 0.01em;
    padding: 6px 10px;
    border-radius: 999px;
    white-space: nowrap;
    color: var(--dark-secondary);
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid rgba(255, 255, 255, 0.09);
  }

  .subtle-tag--highlight {
    color: var(--dark-badge-text);
    background: var(--dark-badge-bg);
    border-color: var(--dark-badge-border);
  }

  .feature-card-dark .card-title {
    font-size: 16.5px;
    line-height: 1.28;
  }

  .feature-card-dark .card-body {
    margin-block-start: 8px;
    font-size: 14px;
    line-height: 1.52;
    text-wrap: balance;
  }

  html[lang="zh-CN"] .feature-card-dark .card-body {
    line-height: 1.64;
  }

  /* ========== CHAPTER 4: INFRASTRUCTURE ========== */
  .infra-cards {
    margin-block-start: 28px;
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 16px;
  }

  .infra-card {
    background: var(--light-card);
    border-radius: 24px;
    padding: 28px 28px 26px;
    box-shadow: var(--shadow-white-light);
    display: flex;
    flex-direction: column;
  }

  .infra-card-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-block-end: 18px;
  }

  .infra-micro-spec {
    font-size: 12.5px;
    line-height: 1.3;
    font-weight: 500;
    color: var(--light-accent-blue-text);
    white-space: nowrap;
  }

  .infra-card .card-body {
    margin-block-start: 10px;
  }

  /* ========== CHAPTER 5: APPLE KEYNOTE BENTO GRID ========== */
  .bento-grid {
    display: grid;
    grid-template-columns: repeat(12, 1fr);
    gap: 16px;
    align-items: stretch;
  }

  .bento-tile {
    position: relative;
    background: var(--dark-card);
    border: 1px solid var(--dark-border);
    border-radius: var(--r-card-outer);
    box-shadow: var(--shadow-bento-dark);
    overflow: clip;
    display: flex;
    flex-direction: column;
  }

  /* Top specular 1px rim highlight */
  .bento-tile::before {
    content: "";
    position: absolute;
    inset-block-start: 0;
    inset-inline: 12%;
    block-size: 1px;
    background: linear-gradient(
      90deg,
      transparent 0%,
      rgba(255, 255, 255, 0.24) 50%,
      transparent 100%
    );
    pointer-events: none;
    z-index: 3;
  }

  .bento-span-7 { grid-column: span 7; }
  .bento-span-6 { grid-column: span 6; }
  .bento-span-5 { grid-column: span 5; }
  .bento-span-4 { grid-column: span 4; }

  /* Visual Feature Tiles (span 7) */
  .bento-tile--visual {
    justify-content: space-between;
  }

  .bento-visual-copy {
    padding: 26px 28px 18px;
    display: flex;
    flex-direction: column;
    position: relative;
    z-index: 2;
  }

  .bento-visual-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-block-end: 14px;
  }

  .bento-visual-media {
    padding: 0 10px 10px;
    position: relative;
    z-index: 2;
  }

  /* Accent Titanium Tiles (span 5) */
  .bento-tile--accent {
    padding: 26px 26px 24px;
    justify-content: space-between;
    background-image:
      linear-gradient(
        155deg,
        rgba(14, 16, 22, 0.56) 0%,
        rgba(14, 16, 22, 0.22) 52%,
        rgba(14, 16, 22, 0.58) 100%
      ),
      url("../assets/bento-titanium-ambient.png");
    background-size: cover;
    background-position: right top;
    border-color: rgba(156, 179, 204, 0.20);
  }

  /* Compact (span 4) & Wide (span 6) Tiles */
  .bento-tile--compact {
    padding: 24px 22px 22px;
    justify-content: space-between;
  }

  .bento-tile--wide {
    padding: 26px 26px 24px;
    justify-content: space-between;
  }

  .bento-title-featured {
    font-size: 23px;
    line-height: 1.22;
    font-weight: 600;
    letter-spacing: -0.022em;
    color: var(--dark-display);
    text-wrap: balance;
  }

  html[lang="zh-CN"] .bento-title-featured {
    font-size: 22px;
    line-height: 1.32;
    letter-spacing: -0.008em;
  }

  .bento-title-standard {
    font-size: 19px;
    line-height: 1.26;
    font-weight: 600;
    letter-spacing: -0.018em;
    color: var(--dark-display);
    margin-block-start: 16px;
    text-wrap: balance;
  }

  html[lang="zh-CN"] .bento-title-standard {
    font-size: 18px;
    line-height: 1.35;
    letter-spacing: -0.005em;
  }

  .bento-subtitle {
    margin-block-start: 10px;
    font-size: 14.5px;
    line-height: 1.52;
    color: var(--dark-body);
    text-wrap: pretty;
  }

  html[lang="zh-CN"] .bento-subtitle {
    line-height: 1.64;
  }

  .bento-tile--accent .bento-subtitle {
    color: #C4C8D0;
    text-wrap: balance;
  }

  .bento-tile--compact .bento-subtitle {
    text-wrap: balance;
  }

  .bento-accent-mid {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
  }

  /* Architectural Keynote Spec Stack inside 5-col Accent Tiles */
  .bento-arch-specs {
    margin-block: 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .bento-arch-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 14px;
    border-radius: 12px;
    background: rgba(11, 13, 18, 0.56);
    border: 1px solid rgba(255, 255, 255, 0.09);
  }

  .bento-arch-key {
    font-size: 12.5px;
    line-height: 1.3;
    color: #A9B5C4;
    font-weight: 500;
  }

  .bento-arch-val {
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.3;
    font-weight: 500;
    color: #E8F0F8;
    white-space: nowrap;
  }

  .bento-arch-val--emerald {
    color: var(--dark-accent-emerald);
  }

  .bento-arch-val--azure {
    color: var(--dark-accent-azure);
  }

  .bento-micro-footer {
    margin-block-start: 20px;
    padding-block-start: 14px;
    border-block-start: 1px solid rgba(255, 255, 255, 0.08);
    font-size: 12.5px;
    line-height: 1.35;
    font-weight: 500;
    letter-spacing: 0.005em;
    color: var(--dark-accent-titanium);
    white-space: nowrap;
  }

  .bento-visual-micro {
    font-size: 12.5px;
    line-height: 1.35;
    font-weight: 500;
    color: var(--dark-accent-titanium);
    white-space: nowrap;
  }

  /* ========== CHAPTER 6: THEMES & COLOR STUDIO ========== */
  .dual-showcases {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 20px;
  }

  .dual-card {
    background: var(--light-card);
    border-radius: var(--r-card-outer);
    padding: 10px 10px 26px;
    box-shadow: var(--shadow-white-light);
    display: flex;
    flex-direction: column;
  }

  .dual-card-copy {
    padding: 20px 18px 0;
  }

  .dual-card-copy .card-body {
    margin-block-start: 8px;
    font-size: 14px;
    color: var(--light-secondary);
  }

  .details-strip {
    margin-block-start: 24px;
    background: var(--light-card);
    border-radius: 24px;
    box-shadow: var(--shadow-white-light);
    display: grid;
    grid-template-columns: repeat(4, 1fr);
  }

  .detail-col {
    padding: 26px 22px;
    display: flex;
    flex-direction: column;
  }

  .detail-col:not(:last-child) {
    border-inline-end: 1px solid var(--light-border);
  }

  .detail-icon {
    color: var(--light-accent-blue);
    margin-block-end: 14px;
  }

  .detail-title {
    font-size: 16px;
    line-height: 1.3;
    font-weight: 600;
    letter-spacing: -0.012em;
    color: var(--light-primary);
  }

  .detail-body {
    margin-block-start: 7px;
    font-size: 13.5px;
    line-height: 1.5;
    color: var(--light-body);
    text-wrap: balance;
  }

  html[lang="zh-CN"] .detail-body {
    line-height: 1.62;
  }

  /* ========== CHAPTER 7: RECOMMENDATION FINALE ========== */
  .finale-content {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
  }

  .finale-cta-row {
    margin-block-start: 34px;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 14px;
  }

  .cta-primary {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 13px 26px;
    border-radius: 999px;
    background: #0071E3;
    color: #FFFFFF;
    font-size: 15.5px;
    line-height: 1.2;
    font-weight: 600;
    letter-spacing: -0.01em;
    box-shadow:
      0 10px 28px -8px rgba(0, 113, 227, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.25);
  }

  .cta-repo {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    padding: 13px 22px;
    border-radius: 999px;
    background: rgba(28, 28, 30, 0.78);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.12);
    color: #F5F5F7;
    font-family: var(--font-mono);
    font-size: 13.5px;
    line-height: 1.2;
    font-weight: 500;
  }

  .install-grid {
    margin-block-start: 44px;
    inline-size: 1060px;
    margin-inline: -10px;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 14px;
  }

  .install-card {
    background: rgba(18, 19, 23, 0.82);
    border: 1px solid rgba(255, 255, 255, 0.11);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.12);
    border-radius: 18px;
    padding: 18px 16px 19px;
    text-align: start;
    display: flex;
    flex-direction: column;
    gap: 9px;
  }

  .install-platform {
    font-size: 12px;
    line-height: 1.3;
    font-weight: 500;
    color: var(--dark-accent-titanium);
    letter-spacing: 0.01em;
  }

  .install-cmd {
    font-family: var(--font-mono);
    font-size: 11px;
    line-height: 1.4;
    font-weight: 500;
    color: #F5F5F7;
    white-space: nowrap;
  }

  .install-prompt {
    color: var(--dark-accent-emerald);
    margin-inline-end: 6px;
    user-select: none;
  }

  .footer-meta {
    margin-block-start: 68px;
    padding-block-start: 18px;
    inline-size: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .footer-meta-row {
    display: flex;
    align-items: center;
    justify-content: center;
    flex-wrap: wrap;
    gap: 12px;
    font-size: 13px;
    line-height: 1.4;
    color: #B4B8C0;
  }

  .footer-dot {
    color: rgba(255, 255, 255, 0.28);
  }

  .footer-packages {
    font-size: 12px;
    line-height: 1.45;
    color: #98989D;
  }
}
`;
}
