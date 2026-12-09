#!/usr/bin/env node
// Downloads the pinned sing-box and Xray builds and places them where Tauri
// expects sidecars: src-tauri/binaries/{sing-box,xray}-<target-triple>[.exe]
//
// Usage:
//   node scripts/fetch-core.mjs              # current host (dev)
//   node scripts/fetch-core.mjs --universal  # both macOS arches + lipo (release)

import { execFileSync } from "node:child_process";
import { createWriteStream } from "node:fs";
import { mkdir, rm, chmod, copyFile, access, readFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { pipeline } from "node:stream/promises";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import process from "node:process";

export const CORE_VERSION = "1.14.3";
export const XRAY_VERSION = "26.11.9";

// sing-box asset slug -> Xray asset name
const XRAY_ASSETS = {
  "darwin-arm64": "Xray-macos-arm64-v8a",
  "darwin-amd64": "Xray-macos-64",
  "windows-amd64": "Xray-windows-64",
  "windows-arm64": "Xray-windows-arm64-v8a",
};

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const OUT_DIR = join(ROOT, "src-tauri", "binaries");

// asset slug -> rust target triple
const BUILDS = {
  "darwin-arm64": { triple: "aarch64-apple-darwin", archive: "tar.gz", exe: "" },
  "darwin-amd64": { triple: "x86_64-apple-darwin", archive: "tar.gz", exe: "" },
  "windows-amd64": { triple: "x86_64-pc-windows-msvc", archive: "zip", exe: ".exe" },
  "windows-arm64": { triple: "aarch64-pc-windows-msvc", archive: "zip", exe: ".exe" },
};

function hostSlug() {
  const arch = process.arch === "arm64" ? "arm64" : "amd64";
  if (process.platform === "darwin") return `darwin-${arch}`;
  if (process.platform === "win32") return `windows-${arch}`;
  throw new Error(`unsupported host platform: ${process.platform}`);
}

async function exists(path) {
  try {
    await access(path);
    return true;
  } catch {
    return false;
  }
}

async function fetchBuild(slug) {
  const build = BUILDS[slug];
  if (!build) throw new Error(`unknown build: ${slug}`);

  const dest = join(OUT_DIR, `sing-box-${build.triple}${build.exe}`);
  if (await exists(dest)) {
    console.log(`· sing-box ${CORE_VERSION} ${slug} already present`);
    return dest;
  }

  const name = `sing-box-${CORE_VERSION}-${slug}`;
  const url = `https://github.com/SagerNet/sing-box/releases/download/v${CORE_VERSION}/${name}.${build.archive}`;
  const work = join(tmpdir(), `routeway-core-${slug}-${process.pid}`);
  await mkdir(work, { recursive: true });

  console.log(`↓ ${url}`);
  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) throw new Error(`download failed (${res.status}) for ${url}`);
  const archive = join(work, `core.${build.archive}`);
  await pipeline(res.body, createWriteStream(archive));

  // bsdtar ships with macOS and Windows 10+ and reads both tar.gz and zip.
  // GNU tar from Git Bash often shadows it on PATH and misreads "C:\" as a remote host.
  const tar =
    process.platform === "win32"
      ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe")
      : "tar";
  execFileSync(tar, ["-xf", archive, "-C", work], { stdio: "inherit" });

  await mkdir(OUT_DIR, { recursive: true });
  await copyFile(join(work, name, `sing-box${build.exe}`), dest);
  if (!build.exe) await chmod(dest, 0o755);
  await rm(work, { recursive: true, force: true });

  console.log(`✓ ${dest}`);
  return dest;
}

function extractor() {
  // bsdtar ships with macOS and Windows 10+ and reads both tar.gz and zip.
  return process.platform === "win32"
    ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe")
    : "tar";
}

async function download(url, file) {
  console.log(`↓ ${url}`);
  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) throw new Error(`download failed (${res.status}) for ${url}`);
  await pipeline(res.body, createWriteStream(file));
}

/** Xray publishes `<asset>.zip.dgst` with the archive's SHA2-256 next to it. */
async function verifyDigest(url, file) {
  const res = await fetch(`${url}.dgst`, { redirect: "follow" });
  if (!res.ok) throw new Error(`digest download failed (${res.status}) for ${url}.dgst`);
  const text = await res.text();
  const expected = text.match(/SHA2-256\s*=\s*([0-9a-f]{64})/i)?.[1]?.toLowerCase();
  if (!expected) throw new Error(`no SHA2-256 in ${url}.dgst`);
  const actual = createHash("sha256").update(await readFile(file)).digest("hex");
  if (actual !== expected) throw new Error(`checksum mismatch for ${url}`);
}

async function fetchXray(slug) {
  const build = BUILDS[slug];
  const dest = join(OUT_DIR, `xray-${build.triple}${build.exe}`);
  if (await exists(dest)) {
    console.log(`· xray ${XRAY_VERSION} ${slug} already present`);
    return dest;
  }

  const url = `https://github.com/XTLS/Xray-core/releases/download/v${XRAY_VERSION}/${XRAY_ASSETS[slug]}.zip`;
  const work = join(tmpdir(), `routeway-xray-${slug}-${process.pid}`);
  await mkdir(work, { recursive: true });
  const archive = join(work, "xray.zip");
  await download(url, archive);
  await verifyDigest(url, archive);
  execFileSync(extractor(), ["-xf", archive, "-C", work], { stdio: "inherit" });

  await mkdir(OUT_DIR, { recursive: true });
  await copyFile(join(work, `xray${build.exe}`), dest);
  if (!build.exe) await chmod(dest, 0o755);
  // Xray is MPL-2.0; its license travels with the app.
  await copyFile(join(work, "LICENSE"), join(ROOT, "licenses", "xray-LICENSE.txt"));
  await rm(work, { recursive: true, force: true });

  console.log(`✓ ${dest}`);
  return dest;
}

async function fetchAll(slug) {
  return { singBox: await fetchBuild(slug), xray: await fetchXray(slug) };
}

async function main() {
  const universal = process.argv.includes("--universal");

  if (!universal) {
    await fetchAll(hostSlug());
    return;
  }

  if (process.platform === "darwin") {
    const arm = await fetchAll("darwin-arm64");
    const intel = await fetchAll("darwin-amd64");
    for (const [name, key] of [["sing-box", "singBox"], ["xray", "xray"]]) {
      const fat = join(OUT_DIR, `${name}-universal-apple-darwin`);
      execFileSync("lipo", ["-create", "-output", fat, arm[key], intel[key]], { stdio: "inherit" });
      await chmod(fat, 0o755);
      console.log(`✓ ${fat} (universal)`);
    }
    return;
  }

  // Windows release runners build per-arch, no fat binary exists.
  await fetchAll(hostSlug());
}

main().catch((err) => {
  console.error(`✗ ${err.message}`);
  process.exit(1);
});
