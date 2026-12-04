#!/usr/bin/env node
'use strict';
// Node command-line wrapper around the claykit WebAssembly module.
// Mirrors the native `claykit` commands, including the `mcp` server.
const fs = require('fs');
const path = require('path');
const ck = require('..');

const HELP = `claykit (WebAssembly build) - headless 3D modeling for scripts and agents

usage: claykit <command> [options]

commands:
  run <model> [-o out.ext]...   evaluate a .clay script or .json graph and write
                                outputs: .stl .obj .glb .3mf .step .png .svg
  check <model>                 evaluate and report parts, asserts and problems
  lint <model>                  static checks, then evaluation errors and
                                overlapping parts; prints nothing when clean
  render <model> -o out.png     preview image (--view iso|front|back|left|right|top|bottom|4)
  turntable <model> -o dir      numbered PNG frames plus an animated PNG
  drawing <model> -o out.svg    dimensioned front/top/right drawing
  convert <mesh> -o out.ext     convert or repair a mesh (.stl .obj .glb in)
  info <mesh>                   report on a mesh file
  to-json <model.clay>          print the model as a JSON operation graph
  spec                          print the language reference
  mcp                           MCP server on stdin/stdout

options: -o PATH, --part NAME, --json, --sandbox, --view NAME, --size WxH,
         --no-edges, --frames N, --elevation DEG, --delay MS, --repair, --version`;

function parse(argv) {
  const a = { cmd: '', input: null, outs: [], parts: [], json: false, sandbox: false, view: 'iso', w: 800, h: 600, edges: true, frames: 24, elevation: 25, delay: 80, repair: false, sizeSet: false };
  for (let i = 0; i < argv.length; i++) {
    const s = argv[i];
    const need = () => {
      if (i + 1 >= argv.length) throw new Error(`${s} needs a value`);
      return argv[++i];
    };
    switch (s) {
      case '-o': case '--out': a.outs.push(need()); break;
      case '--part': a.parts.push(need()); break;
      case '--json': a.json = true; break;
      case '--sandbox': a.sandbox = true; break;
      case '--no-edges': a.edges = false; break;
      case '--repair': a.repair = true; break;
      case '--view': a.view = need(); break;
      case '--size': {
        const m = /^(\d+)[xX](\d+)$/.exec(need());
        if (!m) throw new Error('--size must look like 800x600');
        a.w = +m[1]; a.h = +m[2]; a.sizeSet = true; break;
      }
      case '--frames': a.frames = parseInt(need(), 10); break;
      case '--elevation': a.elevation = parseFloat(need()); break;
      case '--delay': a.delay = parseInt(need(), 10); break;
      case '-h': case '--help': case '-V': case '--version':
        if (!a.cmd) { a.cmd = s; break; }
      // falls through
      default:
        if (s.startsWith('-') && s !== '-') throw new Error(`unknown option \`${s}\` (see \`claykit help\`)`);
        if (!a.cmd) a.cmd = s;
        else if (a.input === null) a.input = s;
        else throw new Error(`unexpected argument \`${s}\``);
    }
  }
  return a;
}

class Fail extends Error {
  constructor(text, json) { super(text); this.text = text; this.json = json; }
}

const extOf = (p) => { const b = path.basename(p); const i = b.lastIndexOf('.'); return i < 0 ? '' : b.slice(i + 1).toLowerCase(); };
const titleOf = (p) => { const b = path.basename(p); const i = b.lastIndexOf('.'); return i < 0 ? b : b.slice(0, i); };

function readInput(p) {
  try { return p === '-' ? fs.readFileSync(0, 'utf8') : fs.readFileSync(p, 'utf8'); }
  catch (e) { throw new Fail(`error: cannot read ${p}: ${e.message}\n`, { ok: false, error: { message: `cannot read ${p}` } }); }
}

// Write all files or none.
function writeAll(files) {
  const temps = [];
  try {
    for (const [p, data] of files) {
      fs.mkdirSync(path.dirname(path.resolve(p)), { recursive: true });
      const t = p + '.claykit-tmp';
      fs.writeFileSync(t, data);
      temps.push([t, p]);
    }
  } catch (e) {
    for (const [t] of temps) { try { fs.unlinkSync(t); } catch (_) { /* ignore */ } }
    throw new Fail(`error: ${e.message}\n`, { ok: false, error: { message: e.message } });
  }
  for (const [t, p] of temps) fs.renameSync(t, p);
}

function evaluate(a) {
  if (!a.input) throw new Fail(`error: \`${a.cmd}\` needs a model file\n`, { ok: false, error: { message: 'missing model file' } });
  const src = readInput(a.input);
  const files = {};
  if (!a.sandbox) {
    const base = a.input === '-' ? process.cwd() : path.dirname(a.input);
    for (const m of src.matchAll(/import\(\s*"([^"]+)"\s*\)/g)) {
      const full = path.isAbsolute(m[1]) ? m[1] : path.join(base, m[1]);
      if (fs.existsSync(full)) files[m[1]] = fs.readFileSync(full);
    }
  }
  try {
    return ck.evaluate(src, files);
  } catch (e) {
    if (e instanceof ck.ClaykitError) {
      let msg = e.info.text || (e.info.error && e.info.error.message) || 'error';
      if (a.sandbox && /was not provided/.test(msg)) msg = msg.replace(/was not provided to the WebAssembly module/, 'cannot be read: file access is disabled (--sandbox)');
      const prints = (e.info.prints || []).map((p) => p + '\n').join('');
      throw new Fail(prints + msg, { ok: false, error: e.info.error, prints: e.info.prints || [] });
    }
    throw e;
  }
}

function summary(info) {
  const { text, ...rest } = info;
  return [text, rest];
}

const opts = (a, title) => ({ view: a.view, width: a.w, height: a.h, edges: a.edges, parts: a.parts, title });

function writeOutputs(a, outs, title) {
  const files = outs.map((o) => {
    try { return [o, ck.output(extOf(o), opts(a, title))]; }
    catch (e) { throw new Fail(`error: ${o}: ${e.info ? e.info.error.message : e.message}\n`, { ok: false, error: { message: `${o}: ${e.info ? e.info.error.message : e.message}` } }); }
  });
  writeAll(files);
  return files;
}

const commands = {
  run(a) {
    const info = evaluate(a);
    const files = writeOutputs(a, a.outs, titleOf(a.input));
    const [text, j] = summary(info);
    const prints = (info.prints || []).map((p) => p + '\n').join('');
    if (files.length) j.outputs = files.map((f) => f[0]);
    return [prints + text + files.map(([p, b]) => `wrote ${p} (${b.length} bytes)\n`).join(''), j];
  },
  check(a) {
    const info = evaluate(a);
    const [text, j] = summary(info);
    const prints = (info.prints || []).map((p) => p + '\n').join('');
    const bad = info.parts.filter((p) => !p.empty && !p.closed).map((p) => p.name);
    if (bad.length) throw new Fail(prints + text + `error: not closed: ${bad.join(', ')}\n`, { ...j, ok: false });
    return [prints + text, j];
  },
  lint(a) {
    if (!a.input) throw new Fail('error: `lint` needs a model file\n', { ok: false });
    const r = ck.lint(readInput(a.input));
    if (r.ok) return ['', r];
    const text = r.findings.map((f) => `line ${f.line}, col ${f.col}: ${f.message}${f.hint ? ` (hint: ${f.hint})` : ''}\n`).join('');
    throw new Fail(text, r);
  },
  render(a) {
    evaluate(a);
    const out = a.outs[0] || titleOf(a.input) + '.png';
    if (extOf(out) !== 'png') throw new Fail('error: render writes .png files\n', { ok: false });
    writeOutputs(a, [out], '');
    return [`wrote ${out}\n`, { ok: true, outputs: [out] }];
  },
  drawing(a) {
    evaluate(a);
    const out = a.outs[0] || titleOf(a.input) + '.svg';
    writeOutputs(a, [out], titleOf(a.input));
    return [`wrote ${out}\n`, { ok: true, outputs: [out] }];
  },
  turntable(a) {
    evaluate(a);
    if (a.outs.length !== 1) throw new Fail('error: turntable needs -o <folder>\n', { ok: false });
    const dir = a.outs[0];
    const [w, h] = a.sizeSet ? [a.w, a.h] : [480, 360];
    const files = [];
    for (let i = 0; i < a.frames; i++) files.push([path.join(dir, `frame_${String(i).padStart(3, '0')}.png`), ck.turntable(i, a.frames, w, h, a.elevation, a.delay)]);
    files.push([path.join(dir, 'turntable.png'), ck.turntable(a.frames, a.frames, w, h, a.elevation, a.delay)]);
    writeAll(files);
    return [`wrote ${a.frames} frames and ${path.join(dir, 'turntable.png')} (animated)\n`, { ok: true, outputs: files.map((f) => f[0]) }];
  },
  info(a) {
    if (!a.input) throw new Fail('error: `info` needs a mesh file\n', { ok: false });
    let info;
    try { info = ck.loadMesh(fs.readFileSync(a.input), extOf(a.input), a.repair); }
    catch (e) { throw new Fail(`error: ${a.input}: ${e.info ? e.info.error.message : e.message}\n`, { ok: false }); }
    return summary(info);
  },
  convert(a) {
    const [text, j] = commands.info(a);
    if (!a.outs.length) throw new Fail('error: convert needs -o output\n', { ok: false });
    const files = writeOutputs(a, a.outs, titleOf(a.outs[0]));
    return [text + files.map(([p, b]) => `wrote ${p} (${b.length} bytes)\n`).join(''), j];
  },
  'to-json'(a) {
    if (!a.input) throw new Fail('error: `to-json` needs a .clay file\n', { ok: false });
    try {
      const j = ck.toJson(readInput(a.input));
      return [JSON.stringify(j) + '\n', j];
    } catch (e) {
      throw new Fail(e.info.text || e.message, e.info);
    }
  },
};

// Files a tool call may read: imports named in the source, or the mesh to
// inspect. Paths are relative to the working directory, as in the native
// server.
function mcpFiles(line) {
  const files = {};
  let msg;
  try { msg = JSON.parse(line); } catch (_) { return files; }
  const args = (msg && msg.method === 'tools/call' && msg.params && msg.params.arguments) || {};
  const want = [];
  if (typeof args.source === 'string') for (const m of args.source.matchAll(/import\(\s*"([^"]+)"\s*\)/g)) want.push(m[1]);
  if (typeof args.path === 'string') want.push(args.path);
  for (const p of want) {
    try { files[p] = fs.readFileSync(p); } catch (_) { /* reported by the tool */ }
  }
  return files;
}

function mcpServe() {
  const rl = require('readline').createInterface({ input: process.stdin, terminal: false });
  rl.on('line', (line) => {
    if (!line.trim()) return;
    const { response, writes } = ck.mcpHandle(line, mcpFiles(line));
    let out = response.replace(/file `([^`]*)` was not provided to the WebAssembly module/g, 'cannot read $1');
    if (writes.length) {
      try {
        writeAll(writes);
      } catch (e) {
        // Report a failed write as a tool error, as the native server does.
        const r = JSON.parse(out);
        r.result = { content: [{ type: 'text', text: e.text || String(e.message) }], isError: true };
        out = JSON.stringify(r);
      }
    }
    if (out) process.stdout.write(out + '\n');
  });
}

function main() {
  let a;
  try { a = parse(process.argv.slice(2)); }
  catch (e) { process.stderr.write(`error: ${e.message}\n`); return 2; }
  if (['', 'help', '-h', '--help'].includes(a.cmd)) { process.stdout.write(HELP + '\n'); return 0; }
  if (['-V', '--version', 'version'].includes(a.cmd)) { process.stdout.write(`claykit ${ck.version()} (wasm)\n`); return 0; }
  if (a.cmd === 'spec') { process.stdout.write(ck.spec()); return 0; }
  if (a.cmd === 'mcp') { mcpServe(); return 0; }
  const f = commands[a.cmd];
  try {
    if (!f) throw new Fail(`error: unknown command \`${a.cmd}\` (see \`claykit help\`)\n`, { ok: false, error: { message: `unknown command ${a.cmd}` } });
    const [text, j] = f(a);
    process.stdout.write(a.json ? JSON.stringify(j) + '\n' : text);
    return 0;
  } catch (e) {
    if (!(e instanceof Fail)) throw e;
    if (a.json) process.stdout.write(JSON.stringify(e.json) + '\n');
    else process.stderr.write(e.text);
    return 1;
  }
}

process.exitCode = main();
