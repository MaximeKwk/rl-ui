#!/usr/bin/env node
'use strict';
// Installeur Windows (build/installer.nsi, NSIS 3) et latest.yml de la mise à jour automatique.
//   node tools/installer.js        → dist/RL-UI-Setup-x.y.z.exe + dist/latest.yml (après cargo build --release)
//
// latest.yml (format electron-builder) est lu par la v2 (electron-updater) et par la v3 installée
// (crates/rlui-app/src/desktop/updater.rs, parse_latest) : publier la release avec ce fichier met à jour les deux.
//
// Options :
//   --exe <fichier>    exécutable à installer (défaut : target/release/RL-UI.exe)
//   --out <dossier>    dossier de sortie (défaut : dist)
//   --makensis <exe>   makensis (sinon : variable MAKENSIS, PATH, Program Files, cache d'electron-builder)
//   -DNOM=valeur       !define passé à makensis (tests : dossier, clés du registre, raccourcis et caches de test)

const crypto = require('crypto');
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');
const { version } = require('./release-notes');

const root = path.join(__dirname, '..');
const argv = process.argv.slice(2);

function opt(name, def) {
  const i = argv.indexOf(name);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : def;
}

function makensis() {
  const given = opt('--makensis', process.env.MAKENSIS);
  if (given) return given;
  try {
    const found = execFileSync('where', ['makensis'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).split(/\r?\n/)[0].trim();
    if (found) return found;
  } catch {
    // pas dans le PATH
  }
  const candidates = [
    path.join(process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)', 'NSIS', 'makensis.exe'),
    path.join(process.env.ProgramFiles || 'C:\\Program Files', 'NSIS', 'makensis.exe'),
  ];
  const cache = path.join(process.env.LOCALAPPDATA || '', 'electron-builder', 'Cache', 'nsis');
  if (fs.existsSync(cache)) for (const d of fs.readdirSync(cache)) if (d.startsWith('nsis-3')) candidates.push(path.join(cache, d, 'makensis.exe'));
  const hit = candidates.find((c) => fs.existsSync(c));
  if (!hit) throw new Error('makensis introuvable : installer NSIS 3 (https://nsis.sourceforge.io, ou choco install nsis), ou passer --makensis / MAKENSIS');
  return hit;
}

// Icône de l'installeur : le PNG 256 px de l'application dans un .ico (une image PNG, comme celle de l'exe, build.rs)
function ico(png) {
  const w = png.readUInt32BE(16);
  const h = png.readUInt32BE(20);
  const head = Buffer.alloc(22);
  head.writeUInt16LE(1, 2); // type : icône
  head.writeUInt16LE(1, 4); // une image
  head.writeUInt8(w >= 256 ? 0 : w, 6);
  head.writeUInt8(h >= 256 ? 0 : h, 7);
  head.writeUInt16LE(1, 10); // plans
  head.writeUInt16LE(32, 12); // bits par pixel
  head.writeUInt32LE(png.length, 14);
  head.writeUInt32LE(22, 18);
  return Buffer.concat([head, png]);
}

// x.y.z[-pré] → x.y.z.0 (VIProductVersion n'accepte que quatre nombres)
function version4(v) {
  const n = v.split(/[-+]/)[0].split('.').map((x) => parseInt(x, 10) || 0);
  while (n.length < 4) n.push(0);
  return n.slice(0, 4).join('.');
}

function main() {
  const exe = path.resolve(opt('--exe', path.join(root, 'target', 'release', 'RL-UI.exe')));
  const outDir = path.resolve(opt('--out', path.join(root, 'dist')));
  if (!fs.existsSync(exe)) throw new Error(`${exe} introuvable : lancer d'abord cargo build --release -p rlui-app`);

  const work = path.join(root, 'target', 'installer');
  fs.mkdirSync(work, { recursive: true });
  fs.mkdirSync(outDir, { recursive: true });
  const icon = path.join(work, 'rl-ui.ico');
  fs.writeFileSync(icon, ico(fs.readFileSync(path.join(root, 'web', 'assets', 'icon.png'))));

  const name = `RL-UI-Setup-${version}.exe`;
  const out = path.join(outDir, name);
  const defines = { VERSION: version, VERSION4: version4(version), EXE: exe, ICON: icon, OUT: out };
  const extra = argv.filter((a) => a.startsWith('-D')).map((a) => `/D${a.slice(2)}`);
  const args = ['/V2', '/INPUTCHARSET', 'UTF8', ...Object.entries(defines).map(([k, v]) => `/D${k}=${v}`), ...extra, path.join(root, 'build', 'installer.nsi')];
  execFileSync(makensis(), args, { stdio: 'inherit' });

  const setup = fs.readFileSync(out);
  const sha512 = crypto.createHash('sha512').update(setup).digest('base64');
  const yml = [
    `version: ${version}`,
    'files:',
    `  - url: ${name}`,
    `    sha512: ${sha512}`,
    `    size: ${setup.length}`,
    `path: ${name}`,
    `sha512: ${sha512}`,
    `releaseDate: '${new Date().toISOString()}'`,
    '',
  ].join('\n');
  fs.writeFileSync(path.join(outDir, 'latest.yml'), yml);
  console.log(`${out} (${(setup.length / 1024 / 1024).toFixed(2)} Mo)\n${path.join(outDir, 'latest.yml')}`);
}

main();
