# claykit (WebAssembly build)

Headless 3D modeling for scripts and agents. Write a short `.clay` script,
get a checked, closed solid, a preview image and standard files
(STL, OBJ, GLB, 3MF, STEP, PNG, SVG drawing). No GPU, no native code: the
engine is a single WebAssembly module.

```sh
npx claykit run part.clay -o part.stl -o part.png
npx claykit spec          # the language reference
npx claykit mcp           # MCP server on stdin/stdout
```

```js
const ck = require('claykit');
const info = ck.evaluate('part plate = box(40, 30, 5) - cyl(4, 20).move(z=-5)');
console.log(info.parts[0].volume, info.parts[0].closed);
require('fs').writeFileSync('plate.3mf', ck.output('3mf'));
```

The command-line tool has the same commands as the native binary,
including the MCP server (`mcp`, the same five tools, run in the
WebAssembly engine). Full documentation:
https://github.com/OuterSpacee/claykit

Apache-2.0 licence; see LICENSE and NOTICE.
