// Packs the parts of three.js that the console's 3D view uses into assets/pages/three.js, with its licence in front, so that the
// page needs nothing from the internet. Only for a new version of three.js, or when assets/pages/solid.js needs more of it:
// npm install --prefix tools && node tools/gen-three.js
const fs = require('fs')
const path = require('path')
const { buildSync } = require('esbuild')

const PARTS = ['BufferAttribute', 'BufferGeometry', 'CanvasTexture', 'ColorManagement', 'DoubleSide', 'LinearSRGBColorSpace', 'LineBasicMaterial', 'LineSegments',
  'Mesh', 'MeshBasicMaterial', 'NearestFilter', 'PerspectiveCamera', 'Plane', 'Scene', 'Sprite', 'SpriteMaterial', 'TextureLoader', 'Vector3', 'WebGLRenderer']
const three = path.join(__dirname, 'node_modules', 'three')
const { version } = JSON.parse(fs.readFileSync(path.join(three, 'package.json')))
const licence = fs.readFileSync(path.join(three, 'LICENSE'), 'utf8').trim()

const { outputFiles } = buildSync({
  stdin: { contents: `export { ${PARTS.join(', ')} } from 'three'\nexport { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js'`, resolveDir: __dirname },
  bundle: true,
  minify: true,
  format: 'esm',
  legalComments: 'none',
  write: false
})
const out = path.join(__dirname, '..', 'assets', 'pages', 'three.js')
fs.writeFileSync(out, `/*\nParts of three.js ${version}, https://threejs.org, packed by tools/gen-three.js\n\n${licence}\n*/\n${outputFiles[0].text}`)
console.log(`three.js ${version}: ${fs.statSync(out).size} bytes`)
