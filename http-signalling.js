// Connects to 1.26.70+ servers. They still announce themselves on the LAN, but
// only accept the connection handshake over HTTP on the server port:
// POST our WebRTC offer to /v1/join/<our id>, and the reply is the server's answer.
//
// bedrock-protocol 3.62.0 only knows the older LAN handshake. Once a release
// supports this itself (https://github.com/PrismarineJS/bedrock-protocol/pull/831),
// this file and its use in bot.js can go.

const TIMEOUT_MS = 12000
const { isIPv4: net4 } = require('net')
const LOOPBACK = new Set(['127.0.0.1', 'localhost', '::1'])

function useHttpSignalling (client) {
  const setUp = () => {
    if (client.options.transport !== 'nethernet') return
    const { host, port, offline } = client.options
    // We don't check the server's identity, so never send a real Microsoft
    // sign-in token over plain HTTP to another machine.
    if (!offline && !LOOPBACK.has(host)) {
      throw new Error('Online mode over HTTP is only supported for a server on this PC')
    }
    // The server wants a signed identity with the offer; offline ones are self-signed.
    if (offline) client.createClientChain(null, true)

    const abort = new AbortController()
    client.once('close', () => abort.abort(new Error('Client closed')))
    const net = client.connection.nethernet
    net.signalHandler = (signal) => {
      // Network candidates are sent inside the offer, not one by one.
      if (signal.type !== 'CONNECTREQUEST') return
      exchange(net, signal.data, `http://${host}:${port}`, AbortSignal.any([abort.signal, AbortSignal.timeout(TIMEOUT_MS)]))
        .catch((e) => { if (!abort.signal.aborted) client.onConnectionError(e) })
    }
  }
  // "session" fires once our identity is ready, just before connecting. With
  // discovery skipped that has already happened by now, and the library is
  // waiting for a LAN reply that won't come, so start the offer ourselves.
  const net = client.connection?.nethernet
  if (!net) return client.prependOnceListener('session', setUp)
  setUp()
  net.identity = { privateKey: client.ecdhKeyPair.privateKey, token: client.multiplayerToken }
  net._pendingConnect = false
  net.startOffer()
}

async function exchange (net, offer, origin, signal) {
  const rtc = net.rtcConnection
  await iceComplete(rtc, signal)
  const identity = offer.split(/\r?\n/).find(line => line.startsWith('a=identity:'))
  if (!identity) throw new Error('The connection offer has no identity')
  const response = await fetch(`${origin}/v1/join/${net.networkId}`, {
    method: 'POST',
    headers: { 'content-type': 'application/sdp' },
    body: rtc.localDescription.sdp.replace(/^m=/m, `${identity}\r\nm=`),
    redirect: 'error',
    signal
  })
  const answer = await response.text()
  if (!response.ok || !answer.startsWith('v=')) {
    throw new Error(`Server refused the connection (HTTP ${response.status}): ${answer.slice(0, 200)}`)
  }
  signal.throwIfAborted()
  const lines = answer.split(/\r?\n/).filter(line => !line.startsWith('a=identity:'))
  // A server behind a router may only list its private addresses. Try the one
  // we were given as well, on the same UDP port.
  const host = new URL(origin).hostname
  const at = lines.findIndex(line => /^a=candidate:.* udp /i.test(line))
  if (at >= 0 && net4(host) && !LOOPBACK.has(host) && !lines.some(line => line.startsWith('a=candidate:') && line.split(' ')[4] === host)) {
    const parts = lines[at].split(' ')
    parts[0] = 'a=candidate:1'
    parts[4] = host
    lines.splice(at, 0, parts.join(' '))
  }
  const sdp = lines.join('\r\n')
  await net.handleAnswer({ data: sdp, networkId: net.serverNetworkId })
}

// Waits until all our network addresses are in the offer.
function iceComplete (rtc, signal) {
  return new Promise((resolve, reject) => {
    const done = (error) => {
      rtc.removeEventListener('icegatheringstatechange', check)
      signal.removeEventListener('abort', onAbort)
      error ? reject(error) : resolve()
    }
    const check = () => { if (rtc.iceGatheringState === 'complete') done() }
    const onAbort = () => done(signal.reason)
    rtc.addEventListener('icegatheringstatechange', check)
    signal.addEventListener('abort', onAbort, { once: true })
    if (signal.aborted) onAbort()
    else check()
  })
}

module.exports = { useHttpSignalling }
