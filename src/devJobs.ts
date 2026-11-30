// Dev builds only: a pretend job, to look at the process page and its rail entry without
// a drive, a disc or a design. Nothing here calls the backend.
import { CANCELLED } from './api'
import { t } from './i18n'
import { useProcess, type StepContext } from './stores/process'

const TICK_MS = 200

/** Runs `seconds` of pretend work, failing at `failAt` (0..1) when given. */
function pretend(seconds: number, failAt?: number) {
  return async ({ report }: StepContext) => {
    const p = useProcess()
    const ticks = Math.round((seconds * 1000) / TICK_MS)
    for (let i = 0; i <= ticks; i++) {
      if (p.stopping) throw CANCELLED
      if (failAt != null && i / ticks >= failAt) throw 'Simulated failure'
      report((100 * i) / ticks)
      await new Promise((r) => setTimeout(r, TICK_MS))
    }
  }
}

export function startMockJob(fail = false) {
  useProcess().open({
    title: () => t('holo.burnTitle'),
    note: 'Dev mock',
    writes: false,
    steps: [
      { label: () => t('holo.compose'), estimate: () => 4, run: pretend(4) },
      { label: () => t('process.writeDisc'), estimate: () => 20, dangerous: () => true, run: pretend(20, fail ? 0.6 : undefined) },
    ],
  })
}
