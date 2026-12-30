/**
 * Bespoke Apple SF-Symbol-inspired SVG glyph library for Pawsh posters.
 * Strict 1.5px stroke, round caps/joins, 24x24 optical grid, currentColor inheritance.
 * Mapped 1:1 to every icon_hint in brief-and-copy.json. Zero emojis anywhere.
 */

const PATHS = {
  // Architecture & Core
  cpu: `<rect x="6" y="6" width="12" height="12" rx="2.5"/><rect x="9.5" y="9.5" width="5" height="5" rx="0.8"/><path d="M9.5 3v3M14.5 3v3M9.5 18v3M14.5 18v3M3 9.5h3M3 14.5h3M18 9.5h3M18 14.5h3"/>`,
  "shield-check": `<path d="M12 3l7.5 3v5.4c0 4.6-3.1 8.4-7.5 9.8-4.4-1.4-7.5-5.2-7.5-9.8V6L12 3z"/><path d="M8.8 12.2l2.2 2.2 4.4-4.5"/>`,
  "layout-panel-left": `<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/><path d="M5.5 8.5h1M5.5 12h1M5.5 15.5h1"/>`,

  // Spatial Workspace & Intelligence
  "columns-2": `<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M12 4v16"/><path d="M12 12h9"/>`,
  terminal: `<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M7.5 9.8l3 2.4-3 2.4"/><path d="M12.5 14.8h4"/>`,
  "sparkles-code": `<path d="M9.5 5l1.2 3.8L14.5 10l-3.8 1.2L9.5 15l-1.2-3.8L4.5 10l3.8-1.2L9.5 5z"/><path d="M16.5 13l.9 2.5 2.6.9-2.6.9-.9 2.5-.9-2.5-2.6-.9 2.6-.9.9-2.5z"/><path d="M17.5 4.5l.6 1.5 1.4.5-1.4.5-.6 1.5-.6-1.5-1.4-.5 1.4-.5.6-1.5z"/>`,
  command: `<path d="M18 6a2.5 2.5 0 1 0-2.5 2.5H18V6zM6 6a2.5 2.5 0 1 1 2.5 2.5H6V6zM6 18a2.5 2.5 0 1 0 2.5-2.5H6V18zM18 18a2.5 2.5 0 1 1-2.5-2.5H18V18z"/><path d="M8.5 8.5h7v7h-7z"/>`,
  "book-open": `<path d="M3.5 6.5A2.5 2.5 0 0 1 6 4h4.5A2.5 2.5 0 0 1 12 5.6 2.5 2.5 0 0 1 13.5 4H18a2.5 2.5 0 0 1 2.5 2.5v11A1.5 1.5 0 0 1 19 19h-5a2.5 2.5 0 0 0-2 1 2.5 2.5 0 0 0-2-1H5a1.5 1.5 0 0 1-1.5-1.5v-11z"/><path d="M12 5.6V20"/>`,
  "cpu-node": `<circle cx="12" cy="12" r="3"/><circle cx="12" cy="4.5" r="1.5"/><circle cx="19" cy="9" r="1.5"/><circle cx="19" cy="16" r="1.5"/><circle cx="12" cy="19.5" r="1.5"/><circle cx="5" cy="16" r="1.5"/><circle cx="5" cy="9" r="1.5"/><path d="M12 6v3M12 15v3M14.6 10.6l3-1.1M14.6 13.4l3 1.7M9.4 10.6l-3-1.1M9.4 13.4l-3 1.7"/>`,

  // Infrastructure & Security
  "key-round": `<circle cx="8.2" cy="14.2" r="4"/><path d="M11.2 11.2L19.5 3"/><path d="M16.5 6l2.5 2.5"/><path d="M14 8.5l2 2"/>`,
  "folder-sync": `<path d="M3.5 7.5A2 2 0 0 1 5.5 5.5h3.8l2 2h7.2a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-10z"/><path d="M9 12.2h6M13.2 10.4l1.8 1.8-1.8 1.8M15 15.6H9M10.8 13.8L9 15.6l1.8 1.8"/>`,
  boxes: `<path d="M12 3l7.5 4.2v9.6L12 21l-7.5-4.2V7.2L12 3z"/><path d="M12 12l7.5-4.8M12 12v9M12 12L4.5 7.2"/><path d="M8.25 5.1L15.75 9.4"/>`,
  "shield-lock": `<path d="M12 3l7.5 3v5.4c0 4.6-3.1 8.4-7.5 9.8-4.4-1.4-7.5-5.2-7.5-9.8V6L12 3z"/><rect x="9" y="11" width="6" height="4.8" rx="1.2"/><path d="M10.3 11V9.7a1.7 1.7 0 0 1 3.4 0V11"/>`,

  // Bento Grid
  puzzle: `<path d="M9.5 4.2a2 2 0 1 1 4 0V6h3A2.5 2.5 0 0 1 19 8.5v2.8h-1.4a2 2 0 1 0 0 4H19v2.2A2.5 2.5 0 0 1 16.5 20h-10A2.5 2.5 0 0 1 4 17.5v-2.7h1.4a2 2 0 1 0 0-4H4V8.5A2.5 2.5 0 0 1 6.5 6h3V4.2z"/>`,
  monitor: `<rect x="3" y="4" width="18" height="12.5" rx="2.5"/><path d="M8.5 20h7"/><path d="M12 16.5V20"/>`,
  "shield-alert": `<path d="M12 3l7.5 3v5.4c0 4.6-3.1 8.4-7.5 9.8-4.4-1.4-7.5-5.2-7.5-9.8V6L12 3z"/><path d="M12 8.5v4.2"/><circle cx="12" cy="15.7" r="0.9" fill="currentColor" stroke="none"/>`,
  "box-code": `<path d="M12 3.2l7.5 4.2v9.2L12 20.8l-7.5-4.2V7.4L12 3.2z"/><path d="M9.5 10l-2 2 2 2M14.5 10l2 2-2 2"/>`,
  "cloud-lock": `<path d="M6.8 18h10.7a3.8 3.8 0 0 0 .7-7.54 5.3 5.3 0 0 0-10.1-1.6A4 4 0 0 0 6.8 18z"/><rect x="9.3" y="13.2" width="5.4" height="4.2" rx="1"/><path d="M10.5 13.2V12a1.5 1.5 0 0 1 3 0v1.2"/>`,
  globe: `<circle cx="12" cy="12" r="8.5"/><ellipse cx="12" cy="12" rx="3.8" ry="8.5"/><path d="M4 9.2h16M4 14.8h16"/>`,
  accessibility: `<circle cx="12" cy="5.5" r="1.75"/><path d="M5.5 9.5h13"/><path d="M12 9.5v5"/><path d="M9 20l3-5.5 3 5.5"/>`,
  sliders: `<path d="M4 7h16M4 12h16M4 17h16"/><circle cx="9" cy="7" r="2" fill="var(--icon-dot-bg, #141416)"/><circle cx="15" cy="12" r="2" fill="var(--icon-dot-bg, #141416)"/><circle cx="11" cy="17" r="2" fill="var(--icon-dot-bg, #141416)"/>`,

  // Themes & Craft
  layers: `<path d="M12 3.5L3.5 8 12 12.5 20.5 8 12 3.5z"/><path d="M3.5 12L12 16.5 20.5 12"/><path d="M3.5 16L12 20.5 20.5 16"/>`,
  download: `<path d="M12 4v11"/><path d="M7.8 11.2L12 15.4l4.2-4.2"/><path d="M4.5 17.5v1a1.5 1.5 0 0 0 1.5 1.5h12a1.5 1.5 0 0 0 1.5-1.5v-1"/>`,
  "sparkles-glass": `<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M4 12.5c3-2 6 2 9 0s5-2 7-.5"/><path d="M9 8h6"/>`,
  eye: `<path d="M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6z"/><circle cx="12" cy="12" r="2.75"/>`,

  // Footer & Utility
  github: `<path d="M9 19c-4.3 1.4-4.3-2.2-6-2.8m12 5v-3.5c0-1 .1-1.4-.5-2 2.8-.3 5.5-1.4 5.5-6a4.6 4.6 0 0 0-1.3-3.2 4.2 4.2 0 0 0-.1-3.2s-1.1-.3-3.5 1.3a12.3 12.3 0 0 0-6.2 0C6.5 2.8 5.4 3.1 5.4 3.1a4.2 4.2 0 0 0-.1 3.2A4.6 4.6 0 0 0 4 9.5c0 4.6 2.7 5.7 5.5 6-.6.6-.6 1.2-.5 2V21"/>`,
  "arrow-up-right": `<path d="M7 17L17 7M9 7h8v8"/>`,
  check: `<path d="M5.5 12.5l4.2 4.2 8.8-9.2"/>`,
  "pawsh-glyph": `<path d="M2.5 14.5l1.7-5.7c.3-.9 1.4-1.1 2-.4l2.9 3.3c1.4.3 2.7.9 3.8 1.8l3.8-1.5c.9-.3 1.7.5 1.4 1.4l-1.9 5.3c-.2.8-.6 1.6-1.1 2.3"/><circle cx="6.2" cy="15.4" r="1.2" fill="currentColor" stroke="none"/><circle cx="10.8" cy="17.8" r="1.2" fill="currentColor" stroke="none"/><polyline points="13.2 4.2 16.4 6.8 13.2 9.4"/><line x1="17.4" y1="9.8" x2="21.2" y2="9.8"/>`,
};

export function icon(name, { size = 22, strokeWidth = 1.5, className = "" } = {}) {
  const inner = PATHS[name] || PATHS.terminal;
  const cls = className ? ` class="${className}"` : "";
  return `<svg${cls} xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${strokeWidth}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${inner}</svg>`;
}
