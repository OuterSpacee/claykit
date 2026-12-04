'use strict';
// Smoke test of the WebAssembly package: node test.js
const assert = require('assert');
const ck = require('.');

const info = ck.evaluate('set seg = 32\npart plate = box(40, 30, 5) - cyl(4, 20).move(z=-5)\nassert plate.closed\n');
assert.strictEqual(info.ok, true);
assert.strictEqual(info.parts[0].name, 'plate');
assert.ok(info.parts[0].closed);
for (const f of ['stl', 'obj', 'glb', '3mf', 'step', 'png', 'svg']) {
  const b = ck.output(f, { width: 200, height: 150 });
  assert.ok(b.length > 100, f);
}
assert.strictEqual(ck.output('png', { width: 64, height: 48 }).slice(1, 4).toString(), 'PNG');
let threw = false;
try { ck.evaluate('part a = cub(3)\n'); } catch (e) { threw = true; assert.ok(/did you mean `cube`/.test(e.message), e.message); }
assert.ok(threw);
assert.ok(ck.lint('part a = cube(2)\n').ok);
assert.ok(ck.spec().includes('assert'));
const stl = (ck.evaluate('part c = cube(10)\n'), ck.output('stl'));
const m = ck.evaluate('part p = box(30, 30, 5) - import("c.stl").move(z=-2)\n', { 'c.stl': stl });
assert.ok(Math.abs(m.parts[0].volume - (4500 - 500)) < 1e-6);
console.log('npm package ok, claykit', ck.version());
