// Rows that change place glide there: each row's place is taken before a change and after it, and
// the row is drawn from the old place to the new one (the FLIP technique). A row new to the page
// fades in. Rows are found by `data-flip` on them, under `root`.
import { nextTick } from 'vue'

function places(root: HTMLElement) {
  return new Map([...root.querySelectorAll<HTMLElement>('[data-flip]')].map((el) => [el.dataset.flip!, el.getBoundingClientRect()]))
}

function token(name: string) {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim()
}

export async function flip(root: HTMLElement | null, change: () => Promise<void> | void) {
  if (!root || matchMedia('(prefers-reduced-motion: reduce)').matches) return change()
  const before = places(root)
  await change()
  await nextTick()
  const duration = Number.parseFloat(token('--oc-duration-layout')) || 0
  const easing = token('--oc-ease') || 'ease'
  const moves: { el: HTMLElement; dx: number; dy: number }[] = []
  for (const el of root.querySelectorAll<HTMLElement>('[data-flip]')) {
    const was = before.get(el.dataset.flip!)
    const now = el.getBoundingClientRect()
    if (!was) {
      el.animate([{ opacity: 0 }, { opacity: 1 }], { duration, easing })
      continue
    }
    const dx = was.left - now.left
    const dy = was.top - now.top
    if (dx || dy) moves.push({ el, dx, dy })
  }
  // The row travelling furthest passes over the rest, whatever its place in the page.
  const far = moves.reduce((a, m) => (Math.hypot(m.dx, m.dy) > Math.hypot(a?.dx ?? 0, a?.dy ?? 0) ? m : a), moves[0])
  for (const m of moves) {
    m.el.style.zIndex = m === far ? '2' : '1'
    const run = m.el.animate([{ transform: `translate(${m.dx}px, ${m.dy}px)` }, { transform: 'none' }], { duration, easing })
    run.finished.finally(() => (m.el.style.zIndex = '')).catch(() => {})
  }
}
