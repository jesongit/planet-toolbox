const search = document.querySelector('.window input')
const categories = document.querySelectorAll('.tabs button')
const rows = document.querySelectorAll('[data-category]')
const dialog = document.querySelector('dialog')
let category = '生物'

function filterExamples() {
  const query = search.value.trim()
  let count = 0
  for (const button of categories) {
    button.setAttribute('aria-pressed', String(!query && button.textContent === category))
  }
  for (const row of rows) {
    row.hidden = query ? !row.dataset.name.includes(query) : row.dataset.category !== category
    if (!row.hidden) count++
  }
  document.querySelector('.list p').hidden = count > 0
  document.querySelector('.float').hidden = Boolean(query) || category !== '生物'
}

for (const button of categories) {
  button.disabled = false
  button.addEventListener('click', () => {
    search.value = ''
    category = button.textContent
    filterExamples()
  })
}
search.disabled = false
search.addEventListener('input', filterExamples)
document.addEventListener('keydown', event => {
  if (event.ctrlKey && event.key.toLowerCase() === 'k' && !dialog.open && !event.isComposing) {
    event.preventDefault()
    search.focus()
    search.select()
  }
})

// 保留原生链接和折叠内容，支持对话框的浏览器再增强为弹窗。
if (dialog.showModal) {
  const content = dialog.querySelector('article')
  function openDialog(nodes) {
    content.replaceChildren(...Array.from(nodes, node => node.cloneNode(true)))
    content.querySelector('h2').id = 'dialog-title'
    dialog.showModal()
    dialog.scrollTop = 0
  }

  document.querySelector('[data-download]').addEventListener('click', event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    openDialog(document.querySelector('#download').content.children)
  })
  document.querySelector('[data-quick]').addEventListener('click', event => {
    event.preventDefault()
    openDialog(document.querySelector('#keys').children)
  })
  for (const card of document.querySelectorAll('.cards details')) {
    card.querySelector('summary').addEventListener('click', event => {
      event.preventDefault()
      const heading = document.createElement('h2')
      heading.append(card.querySelector('img').cloneNode(), card.querySelector('strong').textContent)
      const guide = document.createElement('a')
      guide.href = document.querySelector('.outline').href
      guide.className = 'primary'
      guide.textContent = '查看使用说明'
      openDialog([heading, ...card.querySelectorAll('p'), guide])
    })
  }
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return
    const box = dialog.getBoundingClientRect()
    if (event.clientX < box.left || event.clientX > box.right ||
        event.clientY < box.top || event.clientY > box.bottom) dialog.close()
  })
}

function markSection() {
  for (const link of document.querySelectorAll('nav a')) {
    if (link.hash === (location.hash || '#top')) link.setAttribute('aria-current', 'location')
    else link.removeAttribute('aria-current')
  }
}
window.addEventListener('hashchange', markSection)
markSection()
