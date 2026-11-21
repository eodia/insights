// E-mails et rendus de la diffusion, Node ↔ Rust, sans rien envoyer au-dehors.
//
// Lance des puits locaux : un SMTP factice par serveur (il accepte tout et garde les messages)
// et un faux Gotenberg par serveur (il garde le formulaire reçu et rend un faux PDF / PNG),
// puis, sur chaque serveur, crée des abonnements et des alertes désactivés, les envoie « à moi
// seulement » / les vérifie, compare les e-mails décodés (sujet, expéditeur, destinataires,
// texte, HTML, pièces jointes) et les formulaires de rendu, et supprime ce qu'il a créé.
//
// Les deux serveurs doivent viser ces puits :
//   Node : API_PORT=4116 INPROCESS_WORKER=0 SMTP_URL=smtp://127.0.0.1:2525 RENDER_URL=http://127.0.0.1:3501
//   Rust : RUST_PORT=4217 INPROCESS_WORKER=0 SMTP_URL=smtp://127.0.0.1:2526 RENDER_URL=http://127.0.0.1:3502
//   node bench/delivery-mail.mjs        (NODE_URL=http://localhost:4116, RUST_URL=http://localhost:4217)
import { createHash } from 'node:crypto'
import { createServer as http } from 'node:http'
import { createServer as tcp } from 'node:net'

const SERVERS = { node: process.env.NODE_URL ?? 'http://localhost:4116', rust: process.env.RUST_URL ?? 'http://localhost:4217' }
const PORTS = { node: { smtp: 2525, render: 3501 }, rust: { smtp: 2526, render: 3502 } }
const PASSWORD = process.env.EODIA_PASSWORD ?? 'eodia-insights'
const VARS = {
  ventes: '9688ab0f-76c5-47d4-9afe-727d5885aa7e',
  ca: 'b7652459-3d1d-4b18-9f02-52d029f95a1e',
  admin: 'cf523523-c1bc-41fd-b0c0-6a5a4ae5a1d7',
}
const PDF = Buffer.from('%PDF-1.4\n% faux rendu\n%%EOF\n')
const PNG = Buffer.from('89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360000002000154a24f5d0000000049454e44ae426082', 'hex')

const mails = { node: [], rust: [] }
const forms = { node: [], rust: [] }

function smtpSink(who, port) {
  const server = tcp((socket) => {
    let buffer = '', data = null, envelope = { from: '', to: [] }
    const say = (line) => socket.write(`${line}\r\n`)
    say('220 puits ESMTP')
    socket.on('data', (chunk) => {
      buffer += chunk.toString('latin1')
      for (;;) {
        if (data !== null) {
          const end = buffer.indexOf('\r\n.\r\n')
          if (end < 0) return
          data += buffer.slice(0, end + 2)
          buffer = buffer.slice(end + 5)
          const raw = Buffer.from(data.replace(/^\.\./gm, '.'), 'latin1').toString('utf8')
          mails[who].push({ envelope, raw })
          envelope = { from: '', to: [] }
          data = null
          say('250 OK')
          continue
        }
        const at = buffer.indexOf('\r\n')
        if (at < 0) return
        const line = buffer.slice(0, at)
        buffer = buffer.slice(at + 2)
        const verb = line.slice(0, 4).toUpperCase()
        if (verb === 'EHLO') say('250-puits\r\n250-8BITMIME\r\n250-SMTPUTF8\r\n250 PIPELINING')
        else if (verb === 'HELO') say('250 puits')
        else if (verb === 'MAIL') { envelope.from = /<([^>]*)>/.exec(line)?.[1] ?? ''; say('250 OK') }
        else if (verb === 'RCPT') { envelope.to.push(/<([^>]*)>/.exec(line)?.[1] ?? ''); say('250 OK') }
        else if (verb === 'DATA') { data = ''; say('354 Fin par <CRLF>.<CRLF>') }
        else if (verb === 'QUIT') { say('221 Au revoir'); socket.end() }
        else say('250 OK')
      }
    })
    socket.on('error', () => {})
  })
  return new Promise((ok) => server.listen(port, '127.0.0.1', () => ok(server)))
}

/** multipart/form-data, field by field (the renderer only gets text fields). */
function fieldsOf(body, type) {
  const boundary = /boundary=(?:"([^"]+)"|([^;]+))/.exec(type ?? '')
  if (!boundary) return { raw: body.toString('utf8') }
  const parts = body.toString('utf8').split(`--${boundary[1] ?? boundary[2]}`).slice(1, -1)
  return parts.map((p) => {
    const [head, ...rest] = p.replace(/^\r\n/, '').split('\r\n\r\n')
    return [/name="([^"]*)"/.exec(head)?.[1], rest.join('\r\n\r\n').replace(/\r\n$/, '')]
  })
}

function renderSink(who, port) {
  const server = http((req, res) => {
    const chunks = []
    req.on('data', (c) => chunks.push(c))
    req.on('end', () => {
      const fields = fieldsOf(Buffer.concat(chunks), req.headers['content-type'])
      forms[who].push({ path: req.url, fields })
      if (JSON.stringify(fields).includes('zz-panne')) {
        res.writeHead(503, { 'content-type': 'text/plain' }).end('rendu en panne : Chromium ne répond pas')
      } else if (req.url.endsWith('/screenshot/url')) {
        res.writeHead(200, { 'content-type': 'image/png' }).end(PNG)
      } else {
        res.writeHead(200, { 'content-type': 'application/pdf' }).end(PDF)
      }
    })
  })
  return new Promise((ok) => server.listen(port, '127.0.0.1', () => ok(server)))
}

// ── MIME, decoded ──

function words(value) {
  return value
    .replace(/\?=\s+=\?/g, '?==?')
    .replace(/=\?([^?]+)\?([bqBQ])\?([^?]*)\?=/g, (_, charset, enc, text) =>
      enc.toUpperCase() === 'B'
        ? Buffer.from(text, 'base64').toString('utf8')
        : Buffer.from(text.replace(/_/g, ' ').replace(/=([0-9A-F]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16))), 'latin1').toString('utf8'),
    )
}

function headersOf(text) {
  const out = {}
  for (const line of text.replace(/\r\n[ \t]+/g, ' ').split('\r\n')) {
    const i = line.indexOf(':')
    if (i > 0) out[line.slice(0, i).trim().toLowerCase()] = line.slice(i + 1).trim()
  }
  return out
}

function param(header, name) {
  if (!header) return undefined
  const star = new RegExp(`${name}\\*=([^;]+)`, 'i').exec(header)
  if (star) {
    const v = star[1].trim().replace(/^"|"$/g, '')
    const m = /^([^']*)'[^']*'(.*)$/.exec(v)
    return decodeURIComponent(m ? m[2] : v)
  }
  const split = [...header.matchAll(new RegExp(`${name}\\*(\\d+)\\*?=([^;]+)`, 'gi'))]
  if (split.length) {
    const joined = split.sort((a, b) => a[1] - b[1]).map((m) => m[2].trim().replace(/^"|"$/g, '')).join('')
    const m = /^([^']*)'[^']*'(.*)$/.exec(joined)
    return decodeURIComponent(m ? m[2] : joined)
  }
  const plain = new RegExp(`${name}=("([^"]*)"|[^;]+)`, 'i').exec(header)
  return plain ? words(plain[2] ?? plain[1].trim()) : undefined
}

function decode(body, encoding) {
  const e = (encoding ?? '7bit').toLowerCase()
  if (e === 'base64') return Buffer.from(body.replace(/\s+/g, ''), 'base64')
  if (e === 'quoted-printable') {
    const bytes = []
    const text = body.replace(/=\r\n/g, '')
    for (let i = 0; i < text.length; i++) {
      if (text[i] === '=' && /^[0-9A-F]{2}$/i.test(text.slice(i + 1, i + 3))) { bytes.push(parseInt(text.slice(i + 1, i + 3), 16)); i += 2 }
      else bytes.push(...Buffer.from(text[i], 'utf8'))
    }
    return Buffer.from(bytes)
  }
  return Buffer.from(body, 'utf8')
}

function parse(raw) {
  const split = raw.indexOf('\r\n\r\n')
  const headers = headersOf(raw.slice(0, split))
  const body = raw.slice(split + 4)
  const type = headers['content-type'] ?? 'text/plain'
  if (/^multipart\//i.test(type)) {
    const boundary = param(type, 'boundary')
    const parts = body.split(`--${boundary}`).slice(1)
    const children = parts.filter((p) => !p.startsWith('--')).map((p) => parse(p.replace(/^\r\n/, '').replace(/\r\n$/, '')))
    return { type: type.split(';')[0].toLowerCase(), headers, children }
  }
  return { type: type.split(';')[0].toLowerCase(), headers, content: decode(body, headers['content-transfer-encoding']) }
}

function summary(mail) {
  const tree = parse(mail.raw)
  // `"eodia insights" <a@b>` and `eodia insights <a@b>` are the same address (RFC 5322).
  const address = (v) => words(v ?? '').replace(/"([^"<>]*)"\s*</g, '$1 <')
  const leaves = []
  const walk = (n) => (n.children ? n.children.forEach(walk) : leaves.push(n))
  walk(tree)
  const shape = (n) => (n.children ? `${n.type}(${n.children.map(shape).join(', ')})` : n.type)
  const text = leaves.find((l) => l.type === 'text/plain' && !/attachment/i.test(l.headers['content-disposition'] ?? ''))
  const html = leaves.find((l) => l.type === 'text/html' && !/attachment/i.test(l.headers['content-disposition'] ?? ''))
  return {
    envelope: mail.envelope,
    from: address(tree.headers.from),
    to: address(tree.headers.to),
    subject: words(tree.headers.subject ?? ''),
    text: text?.content.toString('utf8').replace(/\r\n/g, '\n').replace(/\n$/, ''),
    html: html?.content.toString('utf8').replace(/\r\n/g, '\n').replace(/\n$/, ''),
    attachments: leaves
      .filter((l) => l !== text && l !== html)
      .map((l) => ({
        type: l.type,
        filename: param(l.headers['content-disposition'], 'filename') ?? param(l.headers['content-type'], 'name'),
        cid: l.headers['content-id']?.replace(/^<|>$/g, ''),
        inline: /^inline/i.test(l.headers['content-disposition'] ?? ''),
        size: l.content.length,
        sha256: createHash('sha256').update(l.content).digest('hex').slice(0, 16),
      })),
    mime: shape(tree),
  }
}

// ── The steps ──

async function login(server, email) {
  const r = await fetch(SERVERS[server] + '/api/auth/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email, password: PASSWORD }) })
  const cookie = r.headers.getSetCookie().map((c) => c.split(';')[0]).find((c) => !c.endsWith('='))
  if (!cookie) throw new Error(`${server} : connexion de ${email} impossible (${r.status})`)
  return cookie
}

async function call(server, cookie, method, path, body) {
  const r = await fetch(SERVERS[server] + path, {
    method,
    headers: { cookie, 'x-eodia-csrf': '1', ...(body ? { 'content-type': 'application/json' } : {}) },
    body: body ? JSON.stringify(body) : undefined,
  })
  const text = await r.text()
  let json
  try { json = JSON.parse(text) } catch { json = text }
  return { status: r.status, json }
}

const schedule = { frequency: 'monthly', hour: 6, minute: 0, day: 1, timezone: 'Europe/Paris' }
const STEPS = [
  { name: 'abonnement PDF (rendu)', as: 'admin@eodia.local', kind: 'subscriptions', body: { dashboard: VARS.ventes, name: 'zz-{{run}} PDF', schedule, format: 'pdf', options: { orientation: 'landscape', cover: true, title: 'Ventes « {{run}} »', tabs: ['ventes'] }, values: { periode: 'last12months', canal: ['web'] }, recipients: [VARS.admin], message: 'Bonjour,\nle point mensuel <b>ci-joint</b>.', enabled: false } },
  { name: 'abonnement PNG (image dans le message)', as: 'admin@eodia.local', kind: 'subscriptions', body: { dashboard: VARS.ventes, name: '', schedule, format: 'png', options: { filters: false }, values: {}, recipients: [VARS.admin], enabled: false } },
  { name: 'abonnement PDF, rendu en panne', as: 'admin@eodia.local', kind: 'subscriptions', body: { dashboard: VARS.ventes, name: 'zz-{{run}} panne', schedule, format: 'pdf', options: { title: 'zz-panne' }, recipients: [VARS.admin], enabled: false } },
  { name: 'abonnement résumé (sans IA : les chiffres)', as: 'admin@eodia.local', kind: 'subscriptions', body: { dashboard: VARS.ventes, name: 'zz-{{run}} résumé', schedule, format: 'summary', values: { periode: 'last12months' }, recipients: [VARS.admin], message: 'Les chiffres du mois', enabled: false } },
  { name: 'abonnement résumé, analyste (lignes filtrées)', as: 'analyste@eodia.local', kind: 'subscriptions', body: { dashboard: VARS.ventes, name: 'zz-{{run}} analyste', schedule, format: 'summary', values: { periode: 'last12months' }, recipients: ['064891ed-3582-4511-9456-0718bf6a1481'], enabled: false } },
  { name: 'alerte : des lignes (toujours)', as: 'admin@eodia.local', kind: 'alerts', body: { question: VARS.ca, name: 'zz-{{run}} lignes', condition: { kind: 'rows', test: 'some' }, schedule, mode: 'always', message: 'Il y a du chiffre.', enabled: false } },
  { name: 'alerte : seuil franchi', as: 'admin@eodia.local', kind: 'alerts', body: { question: VARS.ca, name: '', condition: { kind: 'threshold', column: 'sum:montant_total', read: 'first', op: 'gt', value: 1000 }, schedule, mode: 'change', enabled: false } },
  { name: 'alerte : seuil non franchi', as: 'admin@eodia.local', kind: 'alerts', body: { question: VARS.ca, name: 'zz-{{run}} calme', condition: { kind: 'threshold', column: 'sum:montant_total', read: 'max', op: 'lt', value: 0 }, schedule, mode: 'always', enabled: false } },
]

const fill = (v, run) => JSON.parse(JSON.stringify(v).replaceAll('{{run}}', run))
const unrun = (v, runs) => JSON.parse(runs.reduce((s, r) => s.split(r).join('<run>'), JSON.stringify(v)))
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi
const tidy = (v) => JSON.parse(JSON.stringify(v).replace(/render=eor_[A-Za-z0-9_.-]+/g, 'render=<eor>').replace(/\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z/g, '<ts>').replace(/"(duration_ms|checked_at|last_checked_at)":\d+/g, '"$1":0'))

function diffs(a, b, path = '$', out = []) {
  if (out.length >= 10) return out
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) diffs(a[k], b[k], `${path}.${k}`, out)
  } else if (JSON.stringify(a) !== JSON.stringify(b)) out.push(`${path} : ${JSON.stringify(a)?.slice(0, 300)} ≠ ${JSON.stringify(b)?.slice(0, 300)}`)
  return out
}

const sinks = await Promise.all(Object.entries(PORTS).flatMap(([who, p]) => [smtpSink(who, p.smtp), renderSink(who, p.render)]))
const stamp = Date.now().toString(36)
const runs = { node: `node-${stamp}`, rust: `rust-${stamp}` }
const cookies = { node: {}, rust: {} }
let same = 0, total = 0
for (const step of STEPS) {
  const seen = {}
  for (const server of ['node', 'rust']) {
    cookies[server][step.as] ??= await login(server, step.as)
    const cookie = cookies[server][step.as]
    const [m0, f0] = [mails[server].length, forms[server].length]
    const made = await call(server, cookie, 'POST', `/api/v1/${step.kind}`, fill(step.body, runs[server]))
    if (made.status !== 200) throw new Error(`${server} ${step.name} : ${made.status} ${JSON.stringify(made.json)}`)
    const id = made.json.id
    const done = step.kind === 'subscriptions'
      ? await call(server, cookie, 'POST', `/api/v1/subscriptions/${id}/send`, { only_me: true })
      : await call(server, cookie, 'POST', `/api/v1/alerts/${id}/check`, {})
    await new Promise((ok) => setTimeout(ok, 300))
    const gone = await call(server, cookie, 'DELETE', `/api/v1/${step.kind}/${id}`)
    if (gone.status !== 200) console.log(`     ${server} : suppression de ${id} impossible (${gone.status})`)
    seen[server] = {
      answer: { status: done.status, body: done.json },
      mails: mails[server].slice(m0).map(summary),
      renders: forms[server].slice(f0),
    }
  }
  const [n, r] = [seen.node, seen.rust].map((x) => tidy(unrun(JSON.parse(JSON.stringify(x).replace(UUID, '<id>')), Object.values(runs))))
  const shapes = [n, r].map((x) => x.mails.map((m) => m.mime))
  for (const x of [n, r]) for (const m of x.mails) delete m.mime
  const found = diffs(n, r)
  total++
  if (found.length) {
    console.log(`DIFF ${step.name}`)
    for (const d of found) console.log(`     ${d}`)
  } else {
    same++
    console.log(`OK   ${step.name} (${n.mails.length} e-mail(s), ${n.renders.length} rendu(s), réponse ${n.answer.status})`)
  }
  if (JSON.stringify(shapes[0]) !== JSON.stringify(shapes[1])) console.log(`     structure MIME : node ${shapes[0].join(' | ') || '—'} · rust ${shapes[1].join(' | ') || '—'}`)
  if (process.argv.includes('-v')) console.log(JSON.stringify(n, null, 1).slice(0, 6000))
}
for (const s of sinks) s.close()
console.log(`\n${same}/${total} identiques.`)
process.exitCode = same === total ? 0 : 1
