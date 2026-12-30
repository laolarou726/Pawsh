#!/usr/bin/env node
/**
 * Pawsh Apple-Grade 2x Retina Poster Renderer (Zero External Dependencies)
 *
 * Drives local Google Chrome via Chrome DevTools Protocol (CDP) using Node's
 * built-in WebSocket, captures exact overlapping 2x DPR viewport tiles (bypassing
 * Chromium/Skia's 16,384px single-texture ceiling), verifies DOM layout & image
 * integrity, and stitches lossless PNGs + per-chapter slices via Python Pillow.
 *
 * Usage:
 *   node render.mjs                          # renders EN & CN posters
 *   node render.mjs --html <path> --out <png> --locale <tag> [--slices-dir <dir>]
 */

import http from "node:http";
import fs from "node:fs";
import fsp from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import net from "node:net";
import { spawn, execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "../..");
const CHROME_PATH = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

const CSS_WIDTH = 1200;
const DPR = 2;
const VIEWPORT_HEIGHT = 2000; // 2400 x 4000 physical px per tile — far below Skia's 16,384px cap
const OVERLAP_CSS = 160;      // 320 physical px overlap verified pixel-for-pixel by stitch.py

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
};

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

function startStaticServer(rootDir) {
  return new Promise((resolve, reject) => {
    const server = http.createServer(async (req, res) => {
      try {
        const urlPath = decodeURIComponent((req.url || "/").split("?")[0]);
        const safePath = path.normalize(urlPath).replace(/^(\.\.(\/|\\|$))+/, "");
        const fullPath = path.join(rootDir, safePath);
        if (!fullPath.startsWith(rootDir)) {
          res.writeHead(403);
          res.end("Forbidden");
          return;
        }
        const stat = await fsp.stat(fullPath);
        if (!stat.isFile()) {
          res.writeHead(404);
          res.end("Not Found");
          return;
        }
        const ext = path.extname(fullPath).toLowerCase();
        res.writeHead(200, {
          "Content-Type": MIME_TYPES[ext] || "application/octet-stream",
          "Cache-Control": "no-store",
        });
        fs.createReadStream(fullPath).pipe(res);
      } catch {
        res.writeHead(404);
        res.end("Not Found");
      }
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({ server, port });
    });
  });
}

class CDPClient {
  constructor(wsUrl) {
    this.wsUrl = wsUrl;
    this.nextId = 1;
    this.pending = new Map();
    this.listeners = new Map();
  }

  async connect() {
    await new Promise((resolve, reject) => {
      this.ws = new WebSocket(this.wsUrl);
      this.ws.addEventListener("open", () => resolve());
      this.ws.addEventListener("error", (err) => reject(err));
      this.ws.addEventListener("message", (event) => {
        const msg = JSON.parse(typeof event.data === "string" ? event.data : event.data.toString());
        if (msg.id && this.pending.has(msg.id)) {
          const { resolve: res, reject: rej } = this.pending.get(msg.id);
          this.pending.delete(msg.id);
          if (msg.error) {
            rej(new Error(`CDP error (${msg.error.code}): ${msg.error.message}`));
          } else {
            res(msg.result);
          }
        } else if (msg.method) {
          const handlers = this.listeners.get(msg.method);
          if (handlers) {
            for (const fn of [...handlers]) fn(msg.params);
          }
        }
      });
    });
  }

  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  once(method, timeoutMs = 30000) {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        off();
        reject(new Error(`Timed out waiting for CDP event ${method}`));
      }, timeoutMs);
      const handler = (params) => {
        clearTimeout(timer);
        off();
        resolve(params);
      };
      const off = () => {
        const set = this.listeners.get(method);
        if (set) set.delete(handler);
      };
      if (!this.listeners.has(method)) this.listeners.set(method, new Set());
      this.listeners.get(method).add(handler);
    });
  }

  async eval(expression) {
    const res = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`Page eval exception: ${res.exceptionDetails.text} ${JSON.stringify(res.exceptionDetails.exception || {})}`);
    }
    return res.result?.value;
  }

  close() {
    if (this.ws && this.ws.readyState <= 1) {
      this.ws.close();
    }
  }
}

async function launchChrome() {
  const debugPort = await getFreePort();
  const userDataDir = await fsp.mkdtemp(path.join(os.tmpdir(), "pawsh-chrome-"));

  const args = [
    "--headless=new",
    `--remote-debugging-port=${debugPort}`,
    `--user-data-dir=${userDataDir}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    "--disable-background-networking",
    "--disable-sync",
    "--disable-gpu-sandbox",
    "--hide-scrollbars",
    "--force-color-profile=srgb",
    `--window-size=${CSS_WIDTH},${VIEWPORT_HEIGHT}`,
    "about:blank",
  ];

  const proc = spawn(CHROME_PATH, args, { stdio: ["ignore", "pipe", "pipe"] });
  let stderrBuf = "";
  proc.stderr.on("data", (d) => {
    stderrBuf += d.toString();
  });

  // Poll /json/list until Chrome CDP is listening
  const deadline = Date.now() + 20000;
  let pageTarget = null;
  while (Date.now() < deadline) {
    try {
      const resp = await fetch(`http://127.0.0.1:${debugPort}/json/list`);
      if (resp.ok) {
        const targets = await resp.json();
        pageTarget = targets.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
        if (pageTarget) break;
      }
    } catch {
      // still booting
    }
    await new Promise((r) => setTimeout(r, 120));
  }

  if (!pageTarget) {
    proc.kill("SIGKILL");
    throw new Error(`Failed to connect to Chrome CDP on port ${debugPort}.\nStderr: ${stderrBuf}`);
  }

  return {
    proc,
    debugPort,
    userDataDir,
    wsUrl: pageTarget.webSocketDebuggerUrl,
    async cleanup() {
      try {
        proc.kill("SIGTERM");
        await new Promise((r) => setTimeout(r, 250));
        if (!proc.killed) proc.kill("SIGKILL");
      } catch {}
      await fsp.rm(userDataDir, { recursive: true, force: true }).catch(() => {});
    },
  };
}

async function renderOnePoster(cdp, baseUrl, job) {
  const relHtml = path.relative(REPO_ROOT, job.htmlPath).split(path.sep).join("/");
  const url = `${baseUrl}/${encodeURI(relHtml)}`;

  await cdp.send("Emulation.setDeviceMetricsOverride", {
    width: CSS_WIDTH,
    height: VIEWPORT_HEIGHT,
    deviceScaleFactor: DPR,
    mobile: false,
    screenWidth: CSS_WIDTH,
    screenHeight: VIEWPORT_HEIGHT,
  });

  const loadPromise = cdp.once("Page.loadEventFired", 30000);
  await cdp.send("Page.navigate", { url });
  await loadPromise;

  // Wait for all fonts, all images, and layout stabilization
  const audit = await cdp.eval(`(async () => {
    await document.fonts.ready;
    const imgs = [...document.querySelectorAll("img")];
    await Promise.all(imgs.map((img) => {
      if (img.complete) return Promise.resolve();
      return new Promise((res) => {
        img.addEventListener("load", res, { once: true });
        img.addEventListener("error", res, { once: true });
      });
    }));
    // Force image decode for crisp 2x painting
    await Promise.all(imgs.map((img) => img.decode ? img.decode().catch(() => {}) : Promise.resolve()));
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));

    const brokenImages = imgs
      .filter((img) => !img.complete || img.naturalWidth === 0)
      .map((img) => img.getAttribute("src"));

    const docEl = document.documentElement;
    const body = document.body;
    const cssHeight = Math.round(docEl.scrollHeight);
    const scrollWidth = Math.ceil(Math.max(docEl.scrollWidth, body.scrollWidth));

    const chapters = [...document.querySelectorAll("[data-chapter]")].map((el, i) => {
      const rect = el.getBoundingClientRect();
      return {
        index: i + 1,
        id: el.getAttribute("data-chapter") || el.id || ("chapter-" + (i + 1)),
        top: Math.max(0, rect.top + window.scrollY),
        bottom: Math.min(cssHeight, rect.bottom + window.scrollY),
        height: rect.height,
      };
    });

    // Detect elements extending past horizontal poster edges (excluding intentional bleeds)
    const overflows = [];
    for (const el of document.querySelectorAll("h1,h2,h3,h4,p,span,li,div.card,div.bento-card,figure,img")) {
      if (el.closest("[data-bleed]")) continue;
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      if (r.right > ${CSS_WIDTH} + 2 || r.left < -2) {
        overflows.push({
          tag: el.tagName.toLowerCase(),
          cls: (el.className && typeof el.className === "string") ? el.className.slice(0, 60) : "",
          left: Math.round(r.left),
          right: Math.round(r.right),
        });
      }
    }

    const sampleFont = (sel) => {
      const el = document.querySelector(sel);
      if (!el) return null;
      const cs = getComputedStyle(el);
      return { fontFamily: cs.fontFamily, fontSize: cs.fontSize, fontWeight: cs.fontWeight, cornerShape: cs.cornerShape || null };
    };

    return {
      cssWidth: ${CSS_WIDTH},
      cssHeight,
      scrollWidth,
      imageCount: imgs.length,
      brokenImages,
      chapters,
      overflowCount: overflows.length,
      overflows: overflows.slice(0, 10),
      fonts: {
        body: sampleFont("body"),
        h1: sampleFont("h1"),
        code: sampleFont("code, .mono"),
      },
      squircleSupported: CSS.supports("corner-shape", "squircle"),
    };
  })()`);

  if (audit.brokenImages.length > 0) {
    throw new Error(`Broken images in ${job.htmlPath}: ${JSON.stringify(audit.brokenImages)}`);
  }

  // Capture overlapping viewport tiles by scrolling the document
  const tmpDir = await fsp.mkdtemp(path.join(os.tmpdir(), `pawsh-tiles-${job.locale}-`));
  const tiles = [];

  try {
    const stepCss = VIEWPORT_HEIGHT - OVERLAP_CSS;
    let coveredCss = 0;
    let tileIndex = 0;

    while (coveredCss < audit.cssHeight) {
      const targetScrollY = tileIndex === 0 ? 0 : Math.max(0, coveredCss - OVERLAP_CSS);
      const actualScrollY = await cdp.eval(`(async () => {
        window.scrollTo(0, ${targetScrollY});
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        return window.scrollY;
      })()`);

      const { data } = await cdp.send("Page.captureScreenshot", {
        format: "png",
        fromSurface: true,
        captureBeyondViewport: false,
      });

      const tilePath = path.join(tmpDir, `tile-${String(tileIndex).padStart(3, "0")}.png`);
      await fsp.writeFile(tilePath, Buffer.from(data, "base64"));

      const visibleBottomCss = Math.min(audit.cssHeight, actualScrollY + VIEWPORT_HEIGHT);
      const copyFromCss = coveredCss;
      const copyToCss = visibleBottomCss;

      if (tileIndex > 0 && visibleBottomCss <= coveredCss) {
        throw new Error(
          `Scroll did not advance on tile ${tileIndex}: targetScrollY=${targetScrollY}, actualScrollY=${actualScrollY}, coveredCss=${coveredCss}, cssHeight=${audit.cssHeight}`
        );
      }

      tiles.push({
        index: tileIndex,
        path: tilePath,
        targetScrollY,
        actualScrollY,
        copyFromCss,
        copyToCss,
      });

      if (visibleBottomCss >= audit.cssHeight) break;
      coveredCss = visibleBottomCss;
      tileIndex += 1;
      if (tileIndex > 40) throw new Error("Too many tiles — possible infinite loop");
    }

    const manifestPath = path.join(tmpDir, "manifest.json");
    await fsp.writeFile(
      manifestPath,
      JSON.stringify(
        {
          locale: job.locale,
          dpr: DPR,
          cssWidth: CSS_WIDTH,
          cssHeight: audit.cssHeight,
          outputPng: job.outPng,
          slicesDir: job.slicesDir || null,
          chapters: audit.chapters,
          tiles,
        },
        null,
        2
      )
    );

    const stitchOut = execFileSync("python3", [path.join(__dirname, "stitch.py"), "stitch", manifestPath], {
      encoding: "utf-8",
    });
    const stitchResult = JSON.parse(stitchOut);

    return {
      locale: job.locale,
      htmlPath: job.htmlPath,
      audit,
      stitch: stitchResult,
    };
  } finally {
    await fsp.rm(tmpDir, { recursive: true, force: true }).catch(() => {});
  }
}

function parseArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith("--")) {
      const k = a.slice(2);
      const next = argv[i + 1];
      if (!next || next.startsWith("--")) {
        opts[k] = true;
      } else {
        opts[k] = next;
        i++;
      }
    }
  }
  return opts;
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const outDir = path.join(__dirname, "output");
  const defaultSlicesDir = path.join(outDir, "slices");

  let jobs = [];
  if (opts.html) {
    jobs.push({
      locale: opts.locale || "test",
      htmlPath: path.resolve(opts.html),
      outPng: path.resolve(opts.out || opts.html.replace(/\.html?$/i, ".png")),
      slicesDir: opts["slices-dir"] ? path.resolve(opts["slices-dir"]) : null,
    });
  } else {
    const locales = opts.locale ? [opts.locale] : ["en", "cn"];
    for (const loc of locales) {
      jobs.push({
        locale: loc,
        htmlPath: path.join(outDir, `pawsh-poster-${loc}.html`),
        outPng: path.join(outDir, `pawsh-poster-${loc}.png`),
        slicesDir: defaultSlicesDir,
      });
    }
  }

  for (const job of jobs) {
    if (!fs.existsSync(job.htmlPath)) {
      throw new Error(`Input HTML not found: ${job.htmlPath}`);
    }
  }

  const { server, port } = await startStaticServer(REPO_ROOT);
  const baseUrl = `http://127.0.0.1:${port}`;
  const chrome = await launchChrome();
  const cdp = new CDPClient(chrome.wsUrl);

  try {
    await cdp.connect();
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDefaultBackgroundColorOverride", {
      color: { r: 0, g: 0, b: 0, a: 1 },
    });

    const results = [];
    for (const job of jobs) {
      const t0 = Date.now();
      const res = await renderOnePoster(cdp, baseUrl, job);
      res.elapsedMs = Date.now() - t0;
      results.push(res);
      console.log(
        `[${res.locale.toUpperCase()}] ${res.stitch.width}x${res.stitch.height}px ` +
          `(${(res.stitch.bytes / 1024 / 1024).toFixed(2)} MB) | ` +
          `tiles=${res.stitch.seamChecks.length + 1} maxSeamDiff=${res.stitch.maxSeamDiff} | ` +
          `imgs=${res.audit.imageCount} overflow=${res.audit.overflowCount} | ` +
          `slices=${res.stitch.slices.length} | ${res.elapsedMs}ms`
      );
      if (res.audit.scrollWidth > CSS_WIDTH) {
        console.warn(`  WARN: scrollWidth=${res.audit.scrollWidth} > ${CSS_WIDTH}`);
      }
      if (res.stitch.maxSeamDiff > 0) {
        console.warn(`  WARN: non-zero seam diff detected:`, JSON.stringify(res.stitch.seamChecks));
      }
    }

    if (opts.json) {
      console.log(JSON.stringify(results, null, 2));
    }
  } finally {
    cdp.close();
    await chrome.cleanup();
    server.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
