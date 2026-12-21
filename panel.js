// The control panel: a small web page served by the bot, for this PC only.
// GET /state returns what the bot is doing; POST /command tells it what to do.

const http = require('http')
const fs = require('fs')
const path = require('path')

const PAGE = path.join(__dirname, 'panel.html')

function startPanel ({ port, state, command, log }) {
  const hosts = new Set([`localhost:${port}`, `127.0.0.1:${port}`])

  const server = http.createServer(async (req, res) => {
    const send = (code, body, type = 'application/json') => {
      res.writeHead(code, {
        'content-type': `${type}; charset=utf-8`,
        'cache-control': 'no-store',
        'x-content-type-options': 'nosniff',
        'x-frame-options': 'DENY'
      })
      res.end(typeof body === 'string' ? body : JSON.stringify(body))
    }
    // Other websites open in the same browser can reach this PC's ports. The
    // host check stops them reading the panel under another name, and the
    // custom header can't be sent from another site, so they can't give orders.
    if (!hosts.has(req.headers.host)) return send(403, { error: 'Wrong address' })
    const url = req.url.split('?')[0]
    if (req.method === 'GET' && url === '/') return send(200, fs.readFileSync(PAGE, 'utf8'), 'text/html')
    if (req.method === 'GET' && url === '/state') return send(200, state())
    if (req.method === 'POST' && url === '/command') {
      if (req.headers['x-panel'] !== '1') return send(403, { error: 'Not from the panel' })
      let body = ''
      for await (const chunk of req) {
        body += chunk
        if (body.length > 2000) return send(413, { error: 'Too long' })
      }
      try {
        const { name, args = [] } = JSON.parse(body)
        if (typeof name !== 'string' || !Array.isArray(args)) throw new Error('Bad command')
        return send(200, { reply: command(name, args.map(String)) })
      } catch (e) {
        return send(400, { error: e.message })
      }
    }
    send(404, { error: 'Not found' })
  })
  server.on('error', (e) => log(`Control panel not available: ${e.code === 'EADDRINUSE' ? `port ${port} is already in use` : e.message}`))
  server.listen(port, '127.0.0.1', () => log(`Control panel: http://localhost:${port}`))
  return server
}

module.exports = { startPanel }
