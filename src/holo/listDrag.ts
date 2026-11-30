// Reordering a vertical list by dragging its rows, as the position tabs are: the held row follows
// the pointer, the others glide to their new places as the order changes, and on release the held
// one settles into its own. Alt with Up or Down moves the focused row one place.
import { nextTick, ref, type Ref } from 'vue'

export interface ListDrag {
  /** The row being dragged, by id. */
  dragging: Ref<string | null>
  start: (e: PointerEvent, id: string) => void
  move: (e: PointerEvent) => void
  end: (e: PointerEvent) => void
  key: (e: KeyboardEvent, id: string) => void
  /** True once for the click that ends a drag, which should pick nothing. */
  swallowClick: () => boolean
}

const motionMs = () =>
  matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--oc-duration-layout')) || 0
const motionEase = () => getComputedStyle(document.documentElement).getPropertyValue('--oc-ease').trim() || 'ease'

/**
 * `list` holds rows marked `data-drag-id`, and must be their offset parent. `ids` is the order now;
 * `place` puts `id` at index `to`. `begin` is called once a drag (or key) is about to change the
 * order, and `finish` once it is over, told whether the order did change: one step of history.
 */
export function useListDrag(opts: {
  list: Ref<HTMLElement | null>
  ids: () => string[]
  place: (id: string, to: number) => void
  begin: () => void
  finish: (changed: boolean) => void
}): ListDrag {
  const dragging = ref<string | null>(null)
  let drag: { id: string; pointer: number; y: number; grabY: number; order: string; moved: boolean } | null = null
  let dragged = false
  const row = (id: string) => opts.list.value?.querySelector<HTMLElement>(`[data-drag-id="${CSS.escape(id)}"]`) ?? null

  /** Run `change` to the order, then glide every row from where it was seen to where it now is. */
  async function glide(change: () => void, after?: () => void) {
    const rows = [...(opts.list.value?.querySelectorAll<HTMLElement>('[data-drag-id]') ?? [])]
    const seen = new Map(rows.map((el) => [el, el.getBoundingClientRect().top]))
    change()
    await nextTick()
    after?.()
    const ms = motionMs()
    if (!ms) return
    for (const el of rows) {
      const dy = seen.get(el)! - el.getBoundingClientRect().top
      if (Math.abs(dy) < 0.5) continue
      // Added to the held row's own offset, so it can glide and follow at once.
      el.animate([{ transform: `translateY(${dy}px)` }, { transform: 'translateY(0px)' }], { duration: ms, easing: motionEase(), composite: 'add' })
    }
  }

  function follow(d: NonNullable<typeof drag>, y: number) {
    const el = row(d.id)
    const list = opts.list.value
    if (!el || !list) return
    el.style.transform = `translateY(${y - d.grabY - list.getBoundingClientRect().top - el.offsetTop}px)`
  }

  function start(e: PointerEvent, id: string) {
    dragged = false
    // Buttons in the row do their own thing.
    if (e.button !== 0 || opts.ids().length < 2 || (e.target as HTMLElement).closest('button')) return
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
    drag = { id, pointer: e.pointerId, y: e.clientY, grabY: e.clientY - r.top, order: opts.ids().join(), moved: false }
  }

  async function move(e: PointerEvent) {
    const d = drag
    if (!d || e.pointerId !== d.pointer) return
    if (!d.moved) {
      if (Math.abs(e.clientY - d.y) < 4) return
      d.moved = true
      dragging.value = d.id
      opts.begin()
      try {
        ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
      } catch {
        // A pointer that is already gone cannot be held; the drag still follows its moves.
      }
    }
    follow(d, e.clientY)
    // The slot whose middle is nearest the held row's middle is where it goes.
    const list = opts.list.value
    const held = row(d.id)
    if (!list || !held) return
    const top = list.getBoundingClientRect().top
    const mid = e.clientY - d.grabY + held.offsetHeight / 2
    let to = -1
    let best = Infinity
    for (const el of list.querySelectorAll<HTMLElement>('[data-drag-id]')) {
      const dist = Math.abs(mid - (top + el.offsetTop + el.offsetHeight / 2))
      if (dist < best) {
        best = dist
        to = opts.ids().indexOf(el.dataset.dragId!)
      }
    }
    if (to < 0 || to === opts.ids().indexOf(d.id)) return
    await glide(() => opts.place(d.id, to), () => drag === d && follow(d, e.clientY))
  }

  function end(e: PointerEvent) {
    const d = drag
    if (!d || e.pointerId !== d.pointer) return
    drag = null
    dragging.value = null
    dragged = d.moved
    const el = row(d.id)
    if (el?.style.transform) {
      const held = el.style.transform
      el.style.transform = ''
      const ms = motionMs()
      if (ms) el.animate([{ transform: held }, { transform: 'translateY(0px)' }], { duration: ms, easing: motionEase(), composite: 'add' })
    }
    if (d.moved) opts.finish(opts.ids().join() !== d.order)
  }

  function key(e: KeyboardEvent, id: string) {
    if (!e.altKey || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return
    e.preventDefault()
    const ids = opts.ids()
    const to = ids.indexOf(id) + (e.key === 'ArrowUp' ? -1 : 1)
    if (to < 0 || to >= ids.length) return
    opts.begin()
    void glide(() => opts.place(id, to), () => row(id)?.focus()).then(() => opts.finish(true))
  }

  function swallowClick() {
    const was = dragged
    dragged = false
    return was
  }

  return { dragging, start, move, end, key, swallowClick }
}
