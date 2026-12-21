# Pawsh Release Notes & Manifest Contract (`larou.io` Integration)

This document defines the canonical release metadata published by `.github/workflows/release.yml` for:

- **GitHub Releases** (formatted bilingual release body with `<!-- pawsh:notes:{en,zh-CN}:{start,end} -->` markers)
- **Pawsh Desktop App** (build-time embedded "What's New" notes + live updater notes from `release-manifest.json`)
- **`larou.io` (`laolarou_blog`) Release Page** (latest release notes + full historical archive)

---

## Canonical Endpoints

| Artifact | Latest URL | Tagged URL |
| :--- | :--- | :--- |
| Manifest + current notes + 14 assets | `https://github.com/laolarou726/Pawsh/releases/latest/download/release-manifest.json` | `https://github.com/laolarou726/Pawsh/releases/download/<tag>/release-manifest.json` |
| Full bilingual changelog archive | `https://github.com/laolarou726/Pawsh/releases/latest/download/release-notes.json` | `https://github.com/laolarou726/Pawsh/releases/download/<tag>/release-notes.json` |
| Binary SHA-256 checksums | `https://github.com/laolarou726/Pawsh/releases/latest/download/SHA256SUMS.txt` | `https://github.com/laolarou726/Pawsh/releases/download/<tag>/SHA256SUMS.txt` |

> **Backward Compatibility**: `release-manifest.json` keeps `"schemaVersion": 1` intentionally. Installed Pawsh `v0.2.0`–`v0.4.0` clients reject any `schemaVersion != 1`, so all release-notes fields are additive.

---

## `release-manifest.json` Schema (v1, extended)

```ts
export interface LocalizedText {
  en: string;
  "zh-CN": string;
}

export interface ReleaseAsset {
  os: "macos" | "windows" | "linux";
  arch: "arm64" | "x86_64";
  target: string;
  format: "dmg" | "exe" | "zip" | "appimage" | "deb" | "rpm" | "tar.gz";
  filename: string;
  primary: boolean;
  size: number;
  sha256: string;
  url: string;
}

export interface ReleaseManifest {
  schemaVersion: 1;
  name: "Pawsh";
  version: string;          // e.g. "0.4.0"
  tag: string;              // e.g. "v0.4.0"
  prerelease: boolean;
  publishedAt: string;      // ISO-8601 UTC
  releaseUrl: string;
  checksumsUrl: string;
  releaseNotesUrl?: string; // URL to companion release-notes.json
  compareUrl?: string;      // GitHub compare URL from previous SemVer tag
  releaseNotes?: string;    // Primary English Markdown release notes
  releaseNotesI18n?: LocalizedText;
  summary?: string;         // Single-line plain-text summary (English)
  summaryI18n?: LocalizedText;
  assets: ReleaseAsset[];   // Canonical 14-asset matrix
}
```

---

## `release-notes.json` Schema (v1)

```ts
export interface ReleaseNoteEntry {
  version: string;
  tag: string;
  date: string;             // YYYY-MM-DD (empty string if unknown)
  releaseUrl: string;
  notes: LocalizedText;     // Markdown body per locale
}

export interface ReleaseNotesArchive {
  schemaVersion: 1;
  name: "Pawsh";
  latestVersion: string;
  latestTag: string;
  generatedAt: string;      // ISO-8601 UTC
  current: ReleaseNoteEntry & {
    prerelease: boolean;
    compareUrl: string | null;
    previousTag: string | null;
    summary: LocalizedText;
    source: {
      en: "changelog" | "custom" | "git-log";
      "zh-CN": "changelog" | "custom" | "git-log" | "fallback-en";
    };
  };
  releases: ReleaseNoteEntry[]; // Sorted newest-first by SemVer
}
```

---

## Consuming in `larou.io` (`laolarou_blog`)

1. **Latest Release Card / Hero Summary**
   - Fetch `release-manifest.json`.
   - Pick localized notes with:
     ```ts
     const notes = manifest.releaseNotesI18n?.[locale] ?? manifest.releaseNotes ?? "";
     const summary = manifest.summaryI18n?.[locale] ?? manifest.summary ?? "";
     ```
2. **Full Release History Page**
   - Fetch `manifest.releaseNotesUrl` (or the stable `.../releases/latest/download/release-notes.json` endpoint).
   - Render `archive.releases` in order (already sorted newest-first by SemVer), using `entry.notes[locale] ?? entry.notes.en`.
3. **Optional Fallback**
   - If parsing a GitHub Release body directly instead of the JSON files, extract content between:
     - `<!-- pawsh:notes:en:start -->` and `<!-- pawsh:notes:en:end -->`
     - `<!-- pawsh:notes:zh-CN:start -->` and `<!-- pawsh:notes:zh-CN:end -->`

---

## Optional Auto-Rebuild Notification from Pawsh CI

After publishing a non-draft GitHub Release (when `notify_website` is `true`, the default), `.github/workflows/release.yml` can optionally notify `larou.io` to rebuild/revalidate immediately:

| GitHub Setting | Type | Purpose |
| :--- | :--- | :--- |
| `LAROU_BLOG_REPO` | Variable | Target repo (`owner/repo`) to receive `repository_dispatch` |
| `LAROU_BLOG_DISPATCH_TOKEN` | Secret | Fine-grained PAT / token with `contents: write` on `LAROU_BLOG_REPO` |
| `LAROU_DEPLOY_HOOK_URL` | Secret | Generic HTTPS POST deploy hook (e.g. Cloudflare Pages / Vercel) |

Both targets receive the same JSON payload:

```json
{
  "repo": "laolarou726/Pawsh",
  "version": "0.4.0",
  "tag": "v0.4.0",
  "prerelease": false,
  "published_at": "2026-12-21T08:00:00Z",
  "release_url": "https://github.com/laolarou726/Pawsh/releases/tag/v0.4.0",
  "manifest_url": "https://github.com/laolarou726/Pawsh/releases/download/v0.4.0/release-manifest.json",
  "release_notes_url": "https://github.com/laolarou726/Pawsh/releases/download/v0.4.0/release-notes.json"
}
```

For `repository_dispatch`, the event type is `pawsh-release` and the JSON above is passed in `client_payload`.
The notification step uses `continue-on-error: true`, so a missing secret or transient webhook error will never fail a Pawsh release.

---

## Release Checklist

1. Update `CHANGELOG.md` and `CHANGELOG_CN.md` with a `## [X.Y.Z] - YYYY-MM-DD` section (if omitted, CI automatically falls back to Conventional Commits since the previous tag).
2. Bump `[workspace.package].version` in `Cargo.toml` to `X.Y.Z`.
3. Push tag `vX.Y.Z` (or run the `Release` workflow manually via `workflow_dispatch`).
