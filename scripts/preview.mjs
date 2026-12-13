// Produce an offline, double-clickable preview from the same production bundle.
import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

let page = await readFile('dist/index.html', 'utf8')
for (const [pattern, tag] of [
  [/<script [^>]*src="\.\/(assets\/[^"]+\.js)"[^>]*><\/script>/, 'script'],
  [/<link [^>]*href="\.\/(assets\/[^"]+\.css)"[^>]*>/, 'style'],
]) {
  const match = page.match(pattern)
  if (!match) throw new Error('Missing built ' + tag)
  let text = await readFile(join('dist', match[1]), 'utf8')
  if (tag === 'script') text = text.replace(/<\/script/gi, '<\\/script')
  const opening = tag === 'script' ? '<script type="module">' : '<style>'
  page = page.replace(match[0], () => opening + text + '</' + tag + '>')
}
await writeFile('Edge Dock Preview.html', page)
