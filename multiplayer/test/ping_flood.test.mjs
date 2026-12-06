/**
 * Regression test for GHSA-37g9-w4hg-h9qr.
 *
 * `ws` answers every Ping with a Pong on its own. A peer that floods Pings while
 * never reading its socket makes those Pongs queue in the server's memory without
 * bound, until the process dies of OOM — and with it every document and client.
 * `ws` >= 8.23.0 caps the unsent automatic Pongs (`maxPendingAutoPongs`, 60 by
 * default) and terminates the offending connection instead. server.mjs relies on
 * that default, so a `ws` downgrade or a `maxPendingAutoPongs: 0` reopens this.
 */

import assert from 'node:assert/strict'
import test from 'node:test'

import { mintToken, startJwksServer, startMultiplayerServer, waitFor } from './helpers.mjs'
import { hasSyncType, openClient, syncStep1, syncStep1Message, syncStep2 } from './protocol.mjs'

const WORKSPACE = 'test_workspace'
const DOC_PATH = `${WORKSPACE}/f/foo/bar`
// What a `ws` client reports when the peer drops the TCP connection without a
// close frame, which is what `terminate()` does.
const ABNORMAL_CLOSURE = 1006

test('a peer flooding pings without reading the pongs is disconnected, and the server survives', { timeout: 60000 }, async (t) => {
  const jwks = await startJwksServer()
  const server = await startMultiplayerServer({ WINDMILL_BASE_URL: jwks.baseUrl })
  t.after(async () => {
    await server.close()
    await jwks.close()
  })

  const token = mintToken(jwks.privateKey, { workspaceId: WORKSPACE })

  const offender = openClient(`${server.url}/${DOC_PATH}?token=${token}`)
  t.after(() => offender.ws.terminate())
  await waitFor(() => hasSyncType(offender, syncStep1), { message: 'the server to send sync step 1' })

  const payload = Buffer.alloc(125) // the largest a control frame may carry
  let pingsSent = 0
  offender.ws.pause()
  ;(function ping() {
    offender.ws.ping(payload, true, (err) => {
      if (err) return
      pingsSent++
      ping()
    })
  })()

  await waitFor(() => offender.closeCode !== undefined || server.exitStatus !== null, {
    message: 'the flooding connection to be dropped'
  })
  assert.equal(server.exitStatus, null, `server died: ${server.output}`)
  assert.equal(offender.closeCode, ABNORMAL_CLOSURE)
  assert.ok(pingsSent > 60, `only ${pingsSent} pings were sent before the drop`)

  const healthy = openClient(`${server.url}/${DOC_PATH}?token=${token}`, {
    onOpen: (ws) => ws.send(syncStep1Message())
  })
  t.after(() => healthy.ws.close())
  await waitFor(() => hasSyncType(healthy, syncStep2) || server.exitStatus !== null, {
    message: 'the server to answer a new client with sync step 2'
  })
  assert.equal(server.exitStatus, null, `server died: ${server.output}`)
})
