// Copies a frontend build into the folder the backend embeds, with each file that compresses
// well stored only as `<name>.gz`. The server (static_assets.rs) looks for both names.
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { gzipSync } from 'node:zlib'

const [src, dest] = process.argv.slice(2)
if (!src || !dest) {
	console.error('usage: node compress_for_embed.mjs <build dir> <output dir>')
	process.exit(1)
}

// Proxies in front of an instance may rewrite the app's HTML, which they can't do to a compressed
// response. The generated SDK references, 98% of the HTML, don't need that.
const keepPlain = (file) => file.endsWith('.html') && !/^(tsdocs|pydocs)[\\/]/.test(file)

let raw = 0
let stored = 0
for (const entry of readdirSync(src, { recursive: true, withFileTypes: true })) {
	// The backend leaves source maps out of the binary too.
	if (!entry.isFile() || entry.name.endsWith('.map')) continue
	const file = path.relative(src, path.join(entry.parentPath, entry.name))
	const data = readFileSync(path.join(src, file))
	const gz = keepPlain(file) ? data : gzipSync(data, { level: 9 })
	const worthIt = gz.length < data.length * 0.95
	const out = path.join(dest, worthIt ? `${file}.gz` : file)
	mkdirSync(path.dirname(out), { recursive: true })
	writeFileSync(out, worthIt ? gz : data)
	raw += data.length
	stored += worthIt ? gz.length : data.length
}
const mb = (n) => (n / 1e6).toFixed(1)
console.log(`frontend for embedding: ${mb(raw)} MB stored as ${mb(stored)} MB`)
