'use strict';
// Build the WebAssembly module and copy it (and the licence and notice) into this
// package: node build.js  (needs cargo and the wasm32-unknown-unknown target)
const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
execFileSync('cargo', ['build', '--release', '-p', 'claykit-wasm', '--target', 'wasm32-unknown-unknown'], { cwd: root, stdio: 'inherit' });
fs.copyFileSync(path.join(root, 'target', 'wasm32-unknown-unknown', 'release', 'claykit_wasm.wasm'), path.join(__dirname, 'claykit.wasm'));
fs.copyFileSync(path.join(root, 'LICENSE'), path.join(__dirname, 'LICENSE'));
fs.copyFileSync(path.join(root, 'NOTICE'), path.join(__dirname, 'NOTICE'));
console.log('claykit.wasm:', fs.statSync(path.join(__dirname, 'claykit.wasm')).size, 'bytes');
