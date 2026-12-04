'use strict';
// Node.js binding for the claykit WebAssembly module.
const fs = require('fs');
const path = require('path');

let inst = null;

function wasm() {
  if (inst) return inst;
  const bytes = fs.readFileSync(path.join(__dirname, 'claykit.wasm'));
  inst = new WebAssembly.Instance(new WebAssembly.Module(bytes), {}).exports;
  return inst;
}

function put(data) {
  const w = wasm();
  const buf = typeof data === 'string' ? Buffer.from(data, 'utf8') : Buffer.from(data);
  const ptr = w.ck_alloc(buf.length);
  new Uint8Array(w.memory.buffer, ptr, buf.length).set(buf);
  return [ptr, buf.length];
}

function take(ptr) {
  const w = wasm();
  const head = new Uint8Array(w.memory.buffer, ptr, 5);
  const status = head[0];
  const len = head[1] | (head[2] << 8) | (head[3] << 16) | (head[4] * 16777216);
  const data = Buffer.from(new Uint8Array(w.memory.buffer, ptr + 5, len));
  w.ck_free_result(ptr);
  return { status, data };
}

function call(fn, ...args) {
  const w = wasm();
  const owned = [];
  const flat = [];
  for (const a of args) {
    if (typeof a === 'number') {
      flat.push(a);
    } else {
      const [p, n] = put(a);
      owned.push([p, n]);
      flat.push(p, n);
    }
  }
  try {
    return take(w[fn](...flat));
  } finally {
    for (const [p, n] of owned) w.ck_free(p, n);
  }
}

class ClaykitError extends Error {
  constructor(info) {
    super((info && (info.text || (info.error && info.error.message))) || 'claykit error');
    this.info = info;
  }
}

function json(r) {
  const j = JSON.parse(r.data.toString('utf8'));
  if (r.status !== 0) throw new ClaykitError(j);
  return j;
}

/** Evaluate a script (or JSON graph). `files` maps import() names to bytes. */
function evaluate(source, files) {
  for (const [name, data] of Object.entries(files || {})) {
    const [np, nl] = put(name);
    const [dp, dl] = put(data);
    wasm().ck_add_file(np, nl, dp, dl);
    wasm().ck_free(np, nl);
    wasm().ck_free(dp, dl);
  }
  return json(call('ck_eval', source));
}

/** Load a mesh file (stl, obj, glb) as the current model. */
function loadMesh(bytes, ext, repair) {
  return json(call('ck_load_mesh', bytes, ext, repair ? 1 : 0));
}

/** Bytes of the current model in a format: stl obj glb 3mf step png svg. */
function output(format, opts) {
  const r = call('ck_output', format, JSON.stringify(opts || {}));
  if (r.status !== 0) throw new ClaykitError(JSON.parse(r.data.toString('utf8')));
  return r.data;
}

/** One turntable frame (PNG), or the animated PNG when index === count. */
function turntable(index, count, width, height, elevation, delayMs) {
  const r = call('ck_turntable', index, count, width, height, elevation, delayMs);
  if (r.status !== 0) throw new ClaykitError(JSON.parse(r.data.toString('utf8')));
  return r.data;
}

function lint(source) {
  return json(call('ck_lint', source));
}

function toJson(source) {
  return json(call('ck_to_json', source));
}

function spec() {
  return call('ck_spec').data.toString('utf8');
}

/**
 * Handle one MCP JSON-RPC message (the protocol and tools of `claykit mcp`).
 * `files` maps paths to bytes the tools may read (imports, meshes to
 * inspect). Returns the response line ('' for a notification) and the files
 * the tools asked to write, as [path, bytes] pairs.
 */
function mcpHandle(message, files) {
  for (const [name, data] of Object.entries(files || {})) {
    const [np, nl] = put(name);
    const [dp, dl] = put(data);
    wasm().ck_add_file(np, nl, dp, dl);
    wasm().ck_free(np, nl);
    wasm().ck_free(dp, dl);
  }
  const response = call('ck_mcp', message).data.toString('utf8');
  const raw = call('ck_mcp_writes').data;
  const writes = [];
  for (let i = 0; i < raw.length;) {
    const nl = raw.readUInt32LE(i); i += 4;
    const name = raw.subarray(i, i + nl).toString('utf8'); i += nl;
    const dl = raw.readUInt32LE(i); i += 4;
    writes.push([name, Buffer.from(raw.subarray(i, i + dl))]); i += dl;
  }
  return { response, writes };
}

function version() {
  return call('ck_version').data.toString('utf8');
}

module.exports = { evaluate, loadMesh, output, turntable, lint, toJson, spec, version, mcpHandle, ClaykitError };
