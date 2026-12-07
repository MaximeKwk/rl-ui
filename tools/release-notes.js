#!/usr/bin/env node
'use strict';
// Notes de la release GitHub : la section de CHANGELOG.md qui correspond à la version du workspace Cargo.
//   node tools/release-notes.js > release-notes.md

const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
// [workspace.package] version = "x.y.z" (Cargo.toml à la racine)
const cargo = fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8');
const ws = cargo.slice(cargo.indexOf('[workspace.package]'));
const version = (ws.match(/^version\s*=\s*"([^"]+)"/m) || [])[1];
if (!version) throw new Error('version introuvable dans Cargo.toml ([workspace.package])');

function notes() {
  const log = fs.readFileSync(path.join(root, 'CHANGELOG.md'), 'utf8');
  const lines = log.split(/\r?\n/);
  const start = lines.findIndex((l) => l.startsWith(`## ${version}`));
  let section = [];
  if (start >= 0) {
    const end = lines.findIndex((l, i) => i > start && l.startsWith('## '));
    section = lines.slice(start + 1, end < 0 ? undefined : end);
  }
  return [
    `**Download:** \`RL-UI-${version}.exe\`: a single file, nothing to install (put it wherever you like and run it). Windows 10 / 11.`,
    '',
    '> The app is not code-signed yet: Windows SmartScreen may show a warning on first launch (*More info → Run anyway*).',
    '',
    `## What's new in ${version}`,
    ...section,
  ].join('\n');
}

// --version : la version seule (nom du fichier publié par la CI)
process.stdout.write(process.argv.includes('--version') ? `${version}\n` : `${notes().trim()}\n`);
