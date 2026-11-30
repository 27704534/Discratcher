// Reordering a vertical list by dragging its rows, as the position tabs are: the held row follows
// the pointer, the others glide to their new places as the order changes, and on release the held
// one settles into its own. Rows picked together move together: they first close up round the held
// one, then go as a block. Alt with Up or Down moves the focused row, or its group, one place.
import { nextTick, ref, type Ref } from 'vue'

export interface ListDrag {
  /** The rows being dragged, by id. */
  dragging: Ref<string[]>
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

/** `list` with the `group` rows gathered in order, `id` among them landing at index `to`. */
export function placedGroup<T extends { id: string }>(list: T[], group: string[], id: string, to: number): T[] {
  const rest = list.filter((x) => !group.includes(x.id))
  const moving = group.map((g) => list.find((x) => x.id === g)!).filter(Boolean)
  const at = Math.max(0, Math.min(rest.length, to - group.indexOf(id)))
  return [...rest.slice(0, at), ...moving, ...rest.slice(at)]
}

/**
 * `list` holds rows marked `data-drag-id`, and must be their offset parent. `ids` is the order now;
 * `group` names the rows that move with `id`, in list order (just `id` when it is not picked with
 * others); `place` sets the order to `placedGroup`'s. `begin` is called once a drag (or key) is about
 * to change the order, and `finish` once it is over, told whether the order did change: one step
 * of history.
 */
export function useListDrag(opts: {
  list: Ref<HTMLElement | null>
  ids: () => string[]
  group?: (id: string) => string[]
  place: (group: string[], id: string, to: number) => void
  begin: () => void
  finish: (changed: boolean) => void
}): ListDrag {
  const dragging = ref<string[]>([])
  let drag: { id: string; group: string[]; pointer: number; y: number; grabY: number; order: string; moved: boolean } | null = null
  let dragged = false
  const row = (id: string) => opts.list.value?.querySelector<HTMLElement>(`[data-drag-id="${CSS.escape(id)}"]`) ?? null
  const groupOf = (id: string) => {
    const g = opts.group?.(id) ?? [id]
    return g.includes(id) ? g : [id]
  }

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
      // Added to a held row's own offset, so it can glide and follow at once.
      el.animate([{ transform: `translateY(${dy}px)` }, { transform: 'translateY(0px)' }], { duration: ms, easing: motionEase(), composite: 'add' })
    }
  }

  /** Move the held rows, all by the held one's offset from its slot, so the group keeps together. */
  function follow(d: NonNullable<typeof drag>, y: number) {
    const el = row(d.id)
    const list = opts.list.value
    if (!el || !list) return
    const t = `translateY(${y - d.grabY - list.getBoundingClientRect().top - el.offsetTop}px)`
    for (const g of d.group) {
      const r = row(g)
      if (r) r.style.transform = t
    }
  }

  function start(e: PointerEvent, id: string) {
    dragged = false
    // Buttons in the row do their own thing; Shift and Ctrl/Cmd pick, they do not drag.
    if (e.button !== 0 || opts.ids().length < 2 || e.shiftKey || e.metaKey || e.ctrlKey || (e.target as HTMLElement).closest('button')) return
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
    drag = { id, group: [id], pointer: e.pointerId, y: e.clientY, grabY: e.clientY - r.top, order: opts.ids().join(), moved: false }
  }

  async function move(e: PointerEvent) {
    const d = drag
    if (!d || e.pointerId !== d.pointer) return
    if (!d.moved) {
      if (Math.abs(e.clientY - d.y) < 4) return
      d.moved = true
      d.group = groupOf(d.id)
      dragging.value = d.group
      opts.begin()
      try {
        ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
      } catch {
        // A pointer that is already gone cannot be held; the drag still follows its moves.
      }
      // A picked group closes up round the held row before it goes anywhere.
      if (d.group.length > 1) {
        await glide(() => opts.place(d.group, d.id, opts.ids().indexOf(d.id)), () => drag === d && follow(d, e.clientY))
        return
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
    await glide(() => opts.place(d.group, d.id, to), () => drag === d && follow(d, e.clientY))
  }

  function end(e: PointerEvent) {
    const d = drag
    if (!d || e.pointerId !== d.pointer) return
    drag = null
    dragging.value = []
    dragged = d.moved
    const ms = motionMs()
    for (const g of d.group) {
      const el = row(g)
      if (!el?.style.transform) continue
      const held = el.style.transform
      el.style.transform = ''
      if (ms) el.animate([{ transform: held }, { transform: 'translateY(0px)' }], { duration: ms, easing: motionEase(), composite: 'add' })
    }
    if (d.moved) opts.finish(opts.ids().join() !== d.order)
  }

  function key(e: KeyboardEvent, id: string) {
    if (!e.altKey || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return
    e.preventDefault()
    const ids = opts.ids()
    const group = groupOf(id)
    const first = ids.indexOf(group[0])
    const last = ids.indexOf(group[group.length - 1])
    const step = e.key === 'ArrowUp' ? -1 : 1
    // A scattered group first closes up; a gathered one moves past its neighbour.
    const gathered = last - first === group.length - 1
    if (gathered && (step < 0 ? first === 0 : last === ids.length - 1)) return
    const to = ids.indexOf(id) + (gathered ? step : 0)
    opts.begin()
    void glide(() => opts.place(group, id, to), () => row(id)?.focus()).then(() => opts.finish(opts.ids().join() !== ids.join()))
  }

  function swallowClick() {
    const was = dragged
    dragged = false
    return was
  }

  return { dragging, start, move, end, key, swallowClick }
}
