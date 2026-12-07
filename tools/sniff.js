#!/usr/bin/env node
'use strict';
// Enregistre le flux brut de la Stats API (diagnostic) : node tools/sniff.js [secondes] [fichier.jsonl] [port]
// Lecture seule : ne fait qu'écouter ce que le jeu diffuse.

const net = require('net');
const fs = require('fs');
const { StringDecoder } = require('string_decoder');

// Le jeu envoie des objets JSON collés sans séparateur : découpe par profondeur d'accolades, hors chaînes
// (même règle que le découpeur de crates/rlui-core, en plus simple : outil de diagnostic).
function framer() {
  const decoder = new StringDecoder('utf8');
  let buf = '';
  return (chunk) => {
    buf += decoder.write(chunk);
    const out = [];
    let start = -1, depth = 0, inStr = false, esc = false;
    for (let i = 0; i < buf.length; i++) {
      const c = buf[i];
      if (start < 0) {
        if (c === '{') (start = i), (depth = 1), (inStr = false), (esc = false);
        continue;
      }
      if (inStr) {
        if (esc) esc = false;
        else if (c === '\\') esc = true;
        else if (c === '"') inStr = false;
      } else if (c === '"') inStr = true;
      else if (c === '{' || c === '[') depth++;
      else if ((c === '}' || c === ']') && --depth === 0) {
        out.push(buf.slice(start, i + 1));
        start = -1;
      }
    }
    buf = start >= 0 ? buf.slice(start) : '';
    if (buf.length > 8 * 1024 * 1024) buf = '';
    return out;
  };
}

// Enveloppe { Event, Data } : Data est souvent une chaîne JSON (double encodage)
function decodeEnvelope(obj) {
  const event = obj && (obj.Event ?? obj.event);
  if (typeof event !== 'string' || !event) return null;
  let data = obj.Data ?? obj.data ?? {};
  if (typeof data === 'string') {
    try {
      data = data.trim() ? JSON.parse(data) : {};
    } catch {
      data = {};
    }
  }
  return { event, data: data && typeof data === 'object' ? data : {} };
}

const secs = Number(process.argv[2]) || 60;
const out = process.argv[3] || 'statsapi-sniff.jsonl';
const port = Number(process.argv[4]) || 49123;
const push = framer();
const counts = {};
let first = true;
const stream = fs.createWriteStream(out);

const sock = net.connect({ host: '127.0.0.1', port }, () => console.log(`connecté au port ${port}, écoute ${secs} s…`));
sock.on('data', (chunk) => {
  if (first) {
    first = false;
    stream.write(JSON.stringify({ _rawStart: chunk.toString('utf8', 0, Math.min(chunk.length, 300)) }) + '\n');
  }
  for (const raw of push(chunk)) {
    let obj;
    try {
      obj = JSON.parse(raw);
    } catch {
      continue;
    }
    const env = decodeEnvelope(obj);
    if (!env) continue;
    counts[env.event] = (counts[env.event] || 0) + 1;
    stream.write(JSON.stringify({ t: Date.now(), event: env.event, dataType: typeof obj.Data, data: env.data }) + '\n');
  }
});
sock.on('error', (e) => {
  console.error('erreur :', e.message);
  process.exit(1);
});
setTimeout(() => {
  console.log('événements :', counts);
  stream.end();
  sock.destroy();
}, secs * 1000);
