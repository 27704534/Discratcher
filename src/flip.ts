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
  for (const el of root.querySelectorAll<HTMLElement>('[data-flip]')) {
    const was = before.get(el.dataset.flip!)
    const now = el.getBoundingClientRect()
    if (!was) {
      el.animate([{ opacity: 0 }, { opacity: 1 }], { duration, easing })
      continue
    }
    const dx = was.left - now.left
    const dy = was.top - now.top
    if (!dx && !dy) continue
    // The one travelling furthest passes over the rest.
    el.animate([{ transform: `translate(${dx}px, ${dy}px)`, zIndex: 1 }, { transform: 'none', zIndex: 1 }], { duration, easing })
  }
}
