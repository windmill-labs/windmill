// Copies a frontend build into the folder the backend embeds, with each file that compresses
// well stored only as `<name>.br`. The server (static_assets.rs) looks for both names.
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises'
import { availableParallelism } from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import { brotliCompress, constants } from 'node:zlib'

const [src, dest] = process.argv.slice(2)
if (!src || !dest) {
	console.error('usage: node compress_for_embed.mjs <build dir> <output dir>')
	process.exit(1)
}

const compress = promisify(brotliCompress)
const files = (await readdir(src, { recursive: true, withFileTypes: true }))
	// The backend leaves source maps out of the binary too.
	.filter((e) => e.isFile() && !e.name.endsWith('.map'))
	.map((e) => path.relative(src, path.join(e.parentPath, e.name)))

let raw = 0
let stored = 0
async function worker() {
	for (let file = files.pop(); file !== undefined; file = files.pop()) {
		const data = await readFile(path.join(src, file))
		const br = await compress(data, {
			params: {
				[constants.BROTLI_PARAM_QUALITY]: 11,
				// 256 KiB. The server holds a window per client it decompresses for, so the default
				// (4 MiB) would let a few stalled downloads pin a lot of memory. Costs 4% in size.
				[constants.BROTLI_PARAM_LGWIN]: 18,
				[constants.BROTLI_PARAM_SIZE_HINT]: data.length
			}
		})
		const worthIt = br.length < data.length * 0.95
		const out = path.join(dest, worthIt ? `${file}.br` : file)
		await mkdir(path.dirname(out), { recursive: true })
		await writeFile(out, worthIt ? br : data)
		raw += data.length
		stored += worthIt ? br.length : data.length
	}
}
await Promise.all(Array.from({ length: availableParallelism() }, worker))
const mb = (n) => (n / 1e6).toFixed(1)
console.log(`frontend for embedding: ${mb(raw)} MB stored as ${mb(stored)} MB`)
