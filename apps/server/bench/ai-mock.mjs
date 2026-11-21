// Fournisseur d'IA factice pour les tests de parité du lot ai : aucun appel à une vraie API payante.
//
//   node bench/ai-mock.mjs [port…]            défaut : 4391 4392 (un port par serveur comparé)
//
// Il répond comme Anthropic (`POST …/v1/messages`, flux SSE de l'API Messages) et comme un
// fournisseur compatible OpenAI (`POST …/chat/completions`, flux `data:`), d'après des mots-clés du
// dernier message de la personne (voir SCRIPTS). Après un résultat d'outil, il répond par un texte
// qui le recopie : le flux SSE du copilote montre donc aussi le texte de chaque outil.
//
// Il garde chaque requête reçue (méthode, chemin, en-têtes, corps), par port :
//   GET /__requests?port=4391   la liste        DELETE /__requests   la vide
import { createServer } from 'node:http'

const ports = process.argv.slice(2).map(Number).filter(Boolean)
const PORTS = ports.length ? ports : [4391, 4392]
const log = []

const SQL = 'SELECT statut, count(*) AS commandes FROM "boutique"."public"."commandes" GROUP BY 1 ORDER BY 2 DESC, 1'

/** What the model does, by keyword of the person's last message. */
const SCRIPTS = [
  ['#erreur500', { status: 500 }],
  ['#erreur', { status: 400 }],
  ['#coupure', { cut: true }],
  ['#refus', { text: 'Je ne peux pas.', stop: 'refusal' }],
  ['#schema', { tools: [['search_schema', { query: 'commandes clients' }]] }],
  ['#vide', { tools: [['search_schema', { query: '' }]] }],
  ['#decrire', { tools: [['describe_table', { table_id: 'boutique.public.commandes' }]] }],
  ['#decrire-id', { tools: [['describe_table', { table_id: '{{table}}' }]] }],
  ['#metriques', { tools: [['list_metrics', {}]] }],
  ['#run', { tools: [['run_query', { sql: SQL }]] }],
  ['#run-faux', { tools: [['run_query', { sql: 'SELECT nope FROM "boutique"."public"."commandes"' }]] }],
  ['#graphique', { text: 'Je trace.', tools: [['show_chart', { title: 'Commandes par statut', sql: SQL + ';', visualization: 'bar' }]] }],
  ['#graphique-vide', { tools: [['show_chart', { title: 'Rien', sql: 'SELECT 1 AS x WHERE 1 = 0', visualization: 'table' }]] }],
  ['#question', { tools: [['propose_question', { name: 'Commandes par statut', description: 'Le volume par statut', sql: SQL, visualization: 'bar' }]] }],
  ['#question-faux', { tools: [['propose_question', { name: 'Fausse', sql: 'SELECT nope FROM "boutique"."public"."commandes"', visualization: 'table' }]] }],
  ['#question-ecrit', { tools: [['propose_question', { name: 'Écrit', sql: 'DELETE FROM x', visualization: 'table' }]] }],
  ['#tableau', { tools: [['propose_dashboard', { name: 'Ventes', cards: [{ title: 'Statuts', sql: SQL, visualization: 'bar' }, { title: 'Total', sql: 'SELECT count(*) AS n FROM "boutique"."public"."commandes"', visualization: 'scalar' }] }]] }],
  ['#metadonnees', { tools: [['propose_metadata', { table_id: '{{table}}', label: 'Commandes', columns: [{ name: 'statut', label: 'Statut', semantic: 'status' }] }]] }],
  ['#filtres', { tools: [['find_filter_values', { filter: 'f1', search: 'web' }], ['set_filters', { values: { f1: ['WEB', 'inconnue'], periode: 'lastquarter', inconnu: 1 }, summary: 'Expédiées' }]] }],
  ['#invalide', { tools: [['run_query', { sql: 5 }], ['propose_dashboard', { name: 'x', cards: [] }]] }],
  ['#inconnu', { tools: [['drop_table', { name: 'x' }]] }],
  ['#modele', { tools: [['describe_table', { table_id: '{{model}}' }]] }],
]

const textOf = (content) =>
  typeof content === 'string' ? content : (content ?? []).map((b) => (b.type === 'text' ? b.text : b.type === 'tool_result' ? (typeof b.content === 'string' ? b.content : '') : '')).join('\n')

/** The turn: the script of the person's last words, or — after tools — their results, read back. */
function plan(body, openai) {
  const messages = body.messages ?? []
  const last = messages[messages.length - 1] ?? {}
  if (openai && last.role === 'tool') {
    const results = []
    for (let i = messages.length - 1; i >= 0 && messages[i].role === 'tool'; i--) results.unshift(messages[i].content)
    return { text: `Vu :\n${results.join('\n---\n')}` }
  }
  if (!openai && Array.isArray(last.content) && last.content.some((b) => b.type === 'tool_result'))
    return { text: `Vu :\n${last.content.map((b) => (typeof b.content === 'string' ? b.content : '')).join('\n---\n')}` }
  const said = openai ? textOf(typeof last.content === 'string' ? last.content : (last.content ?? []).filter((p) => p.type === 'text')) : textOf(last.content)
  const vars = Object.fromEntries([...said.matchAll(/\{\{(\w+)=([^}]*)\}\}/g)].map((m) => [m[1], m[2]]))
  const fill = (v) => JSON.parse(JSON.stringify(v).replace(/\{\{(\w+)\}\}/g, (m, k) => vars[k] ?? m))
  // The longest keyword wins: « #graphique-vide » over « #graphique ».
  const found = SCRIPTS.filter(([k]) => new RegExp(`${k}(?![\\w-])`).test(said)).sort((a, b) => b[0].length - a[0].length)[0]
  if (found) return fill(found[1])
  const images = openai ? (last.content ?? []).filter?.((p) => p.type === 'image_url').length ?? 0 : (last.content ?? []).filter?.((b) => b.type === 'image').length ?? 0
  return { text: `Bonjour ! Réponse simulée (${said.length} caractères lus${images ? `, ${images} image(s)` : ''}).` }
}

const sse = (event, data) => `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`

function chunks(text) {
  const out = []
  for (let i = 0; i < text.length; i += 17) out.push(text.slice(i, i + 17))
  return out.length ? out : ['']
}

function anthropic(body, p) {
  const parts = []
  parts.push(sse('message_start', { type: 'message_start', message: { id: 'msg_mock', type: 'message', role: 'assistant', model: body.model, content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 120, cache_creation_input_tokens: 0, cache_read_input_tokens: 30, output_tokens: 1 } } }))
  parts.push(sse('ping', { type: 'ping' }))
  let index = 0
  parts.push(sse('content_block_start', { type: 'content_block_start', index, content_block: { type: 'thinking', thinking: '', signature: '' } }))
  parts.push(sse('content_block_delta', { type: 'content_block_delta', index, delta: { type: 'thinking_delta', thinking: 'Je réfléchis.' } }))
  parts.push(sse('content_block_delta', { type: 'content_block_delta', index, delta: { type: 'signature_delta', signature: 'c2lnbmF0dXJl' } }))
  parts.push(sse('content_block_stop', { type: 'content_block_stop', index }))
  index++
  if (p.text) {
    parts.push(sse('content_block_start', { type: 'content_block_start', index, content_block: { type: 'text', text: '' } }))
    for (const c of chunks(p.text)) parts.push(sse('content_block_delta', { type: 'content_block_delta', index, delta: { type: 'text_delta', text: c } }))
    parts.push(sse('content_block_stop', { type: 'content_block_stop', index }))
    index++
  }
  for (const [n, [name, input]] of (p.tools ?? []).entries()) {
    parts.push(sse('content_block_start', { type: 'content_block_start', index, content_block: { type: 'tool_use', id: `toolu_mock_${n}`, name, input: {} } }))
    const json = JSON.stringify(input)
    if (json !== '{}') for (let i = 0; i < json.length; i += 11) parts.push(sse('content_block_delta', { type: 'content_block_delta', index, delta: { type: 'input_json_delta', partial_json: json.slice(i, i + 11) } }))
    parts.push(sse('content_block_stop', { type: 'content_block_stop', index }))
    index++
  }
  const stop = p.stop ?? (p.tools?.length ? 'tool_use' : 'end_turn')
  parts.push(sse('message_delta', { type: 'message_delta', delta: { stop_reason: stop, stop_sequence: null }, usage: { output_tokens: 42 } }))
  parts.push(sse('message_stop', { type: 'message_stop' }))
  return parts
}

function openai(body, p) {
  const parts = []
  const data = (d) => `data: ${JSON.stringify(d)}\n\n`
  const base = { id: 'chatcmpl-mock', object: 'chat.completion.chunk', model: body.model }
  parts.push(data({ ...base, choices: [{ index: 0, delta: { role: 'assistant', content: '' }, finish_reason: null }] }))
  for (const c of p.text ? chunks(p.text) : []) parts.push(data({ ...base, choices: [{ index: 0, delta: { content: c }, finish_reason: null }] }))
  for (const [n, [name, input]] of (p.tools ?? []).entries()) {
    parts.push(data({ ...base, choices: [{ index: 0, delta: { tool_calls: [{ index: n, id: `call_mock_${n}`, type: 'function', function: { name, arguments: '' } }] }, finish_reason: null }] }))
    const json = JSON.stringify(input)
    for (let i = 0; i < json.length; i += 11) parts.push(data({ ...base, choices: [{ index: 0, delta: { tool_calls: [{ index: n, function: { arguments: json.slice(i, i + 11) } }] }, finish_reason: null }] }))
  }
  const finish = p.tools?.length ? 'tool_calls' : p.stop === 'refusal' ? 'content_filter' : 'stop'
  parts.push(data({ ...base, choices: [{ index: 0, delta: {}, finish_reason: finish }] }))
  parts.push(data({ ...base, choices: [], usage: { prompt_tokens: 150, completion_tokens: 42, total_tokens: 192 } }))
  parts.push('data: [DONE]\n\n')
  return parts
}

for (const port of PORTS) {
  createServer(async (req, res) => {
    const url = new URL(req.url, `http://localhost:${port}`)
    if (url.pathname === '/__requests') {
      if (req.method === 'DELETE') log.length = 0
      const only = url.searchParams.get('port')
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify(log.filter((r) => !only || String(r.port) === only)))
      return
    }
    let raw = ''
    for await (const c of req) raw += c
    let body = null
    try { body = JSON.parse(raw) } catch {}
    log.push({ port, method: req.method, path: url.pathname + url.search, headers: req.headers, body })
    const isOpenAi = url.pathname.endsWith('/chat/completions')
    if (req.method !== 'POST' || !body || (!isOpenAi && !url.pathname.endsWith('/v1/messages'))) {
      res.writeHead(404, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ type: 'error', error: { type: 'not_found_error', message: 'Not found' } }))
      return
    }
    const p = plan(body, isOpenAi)
    if (p.status) {
      res.writeHead(p.status, { 'content-type': 'application/json', 'request-id': 'req_mock' })
      res.end(JSON.stringify(isOpenAi ? { error: { message: 'Simulated failure', type: 'server_error' } } : { type: 'error', error: { type: p.status === 500 ? 'api_error' : 'invalid_request_error', message: 'Simulated failure' } }))
      return
    }
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache', 'request-id': 'req_mock' })
    const parts = isOpenAi ? openai(body, p) : anthropic(body, p)
    for (const [i, part] of parts.entries()) {
      if (p.cut && i === Math.floor(parts.length / 2)) {
        res.destroy()
        return
      }
      res.write(part)
    }
    res.end()
  }).listen(port, () => console.log(`[ai-mock] fournisseur factice sur http://localhost:${port}`))
}
