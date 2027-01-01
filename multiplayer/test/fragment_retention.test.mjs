/**
 * Regression test for GHSA-rx28-c24h-x234.
 *
 * A peer sends an incomplete message as 1-byte fragments, each sharing a TCP
 * chunk with a run of Pongs. `ws` < 8.23.2 kept every fragment as a view into its
 * ~64 KiB chunk, so only one byte per fragment counted towards `maxPayload` while
 * the whole chunk stayed in memory until the message completed: an authenticated
 * peer could exhaust the server's memory. server.mjs runs `ws` with its defaults
 * (`maxPayload` 100 MiB), so a `ws` downgrade reopens this.
 */

import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import http from 'node:http'
import test from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'

import { mintToken, startJwksServer, startMultiplayerServer, waitFor } from './helpers.mjs'

const WORKSPACE = 'test_workspace'
const DOC_PATH = `${WORKSPACE}/f/foo/bar`
const FRAGMENTS = 4096
const POLL_MS = 200
// Each fragment pins ~64 KiB on a vulnerable `ws`, so 4096 of them retain
// ~256 MiB (measured: +318 MiB on 8.23.0, +42 MiB on 8.23.4).
const MAX_GROWTH_MIB = 128

const rssMiB = (pid) => Number(execFileSync('ps', ['-o', 'rss=', '-p', String(pid)]).toString().trim()) / 1024

// Masked client frames with an all-zero masking key, so the payload goes on the
// wire as is: a non-final binary (then continuation) fragment carrying 'a', and
// a Pong carrying the largest payload a control frame may.
const FIRST_FRAGMENT = Buffer.from('02810000000061', 'hex')
const NEXT_FRAGMENT = Buffer.from('00810000000061', 'hex')
const PONG = Buffer.concat([Buffer.from('8afd00000000', 'hex'), Buffer.alloc(125)])
const PONGS = new Array(500).fill(PONG)

function openRawSocket(port, path) {
  return new Promise((resolve, reject) => {
    const req = http.request({
      host: '127.0.0.1',
      port,
      path,
      headers: {
        Connection: 'Upgrade',
        Upgrade: 'websocket',
        'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==',
        'Sec-WebSocket-Version': '13'
      }
    })
    req.on('upgrade', (_res, socket) => resolve(socket))
    req.on('response', (res) => reject(new Error(`upgrade refused: ${res.statusCode}`)))
    req.on('error', reject)
    req.end()
  })
}

test('fragments of an unfinished message do not pin their whole TCP chunks in memory', { skip: process.platform === 'win32' && 'needs ps', timeout: 60000 }, async (t) => {
  const jwks = await startJwksServer()
  const server = await startMultiplayerServer({ WINDMILL_BASE_URL: jwks.baseUrl })
  t.after(async () => {
    await server.close()
    await jwks.close()
  })

  const token = mintToken(jwks.privateKey, { workspaceId: WORKSPACE })
  const socket = await openRawSocket(new URL(server.url).port, `/${DOC_PATH}?token=${token}`)
  t.after(() => socket.destroy())
  socket.on('data', () => {}) // read the sync step 1 and the Pongs the server answers with
  let closed = false
  socket.on('close', () => { closed = true })
  await waitFor(() => server.output.includes('CONNECT:'), { message: 'the connection to be authenticated' })

  const baseline = rssMiB(server.pid)

  let written = 0
  await new Promise((resolve) => {
    const write = () => {
      while (written < FRAGMENTS && !closed) {
        const fragment = written++ === 0 ? FIRST_FRAGMENT : NEXT_FRAGMENT
        if (!socket.write(Buffer.concat([fragment, ...PONGS]))) return
      }
      resolve()
    }
    socket.on('drain', write)
    socket.on('close', resolve)
    write()
  })
  assert.equal(written, FRAGMENTS)

  // Wait for the server to have read everything: its RSS stops moving.
  let last = rssMiB(server.pid)
  for (let stable = 0; stable < 3; ) {
    await delay(POLL_MS)
    const now = rssMiB(server.pid)
    stable = Math.abs(now - last) < 1 ? stable + 1 : 0
    last = now
  }

  assert.equal(server.exitStatus, null, `server died: ${server.output}`)
  const growth = last - baseline
  assert.ok(growth < MAX_GROWTH_MIB, `server RSS grew by ${Math.round(growth)} MiB for ${FRAGMENTS} one-byte fragments`)
})
