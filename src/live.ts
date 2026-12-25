import { useEffect, useRef } from 'react'
import { on, SR, type Tick } from './api'

/**
 * Values that change 30 times a second. They bypass React: components write
 * them straight to the page, so the interface stays light while recording.
 */
class Live {
  tick: Tick | null = null
  /** Position while nothing plays. */
  rest = 0
  /** Waveform of the running recording. */
  peaks: number[] = []
  recStart = 0
  recLen = 0
  private listeners = new Set<(t: Tick) => void>()
  /** Engine position minus our clock, in milliseconds. */
  private offset: number | null = null

  constructor() {
    on<Tick>('tick', t => {
      if (t.playing && t.position > 0) {
        const o = (t.position / SR) * 1000 - performance.now()
        // A tick can only arrive late, so the largest value is the best one.
        // Large steps are a new start, not delay.
        if (this.offset === null || Math.abs(o - this.offset) > 250) this.offset = o
        else this.offset = Math.max(o, this.offset - 0.15)
      } else this.offset = null
      if (t.recording) {
        if (t.peaksAt < this.peaks.length) this.peaks.length = t.peaksAt
        this.peaks.push(...t.peaks)
        this.recStart = t.recStart
        this.recLen = t.recLen
      }
      this.tick = t
      this.listeners.forEach(f => f(t))
    })
  }

  /** Forgets the last recording's waveform. */
  clear() {
    this.peaks = []
    this.recLen = 0
  }

  /** Call before playback starts from a new place. */
  restart(at: number) {
    this.rest = at
    this.offset = null
    if (this.tick) this.tick = { ...this.tick, playing: false, position: 0 }
  }

  /** Position heard right now, in samples. */
  position(playing: boolean): number {
    if (!playing || this.offset === null) return this.rest
    return ((performance.now() + this.offset) / 1000) * SR
  }

  subscribe(f: (t: Tick) => void) {
    this.listeners.add(f)
    return () => void this.listeners.delete(f)
  }
}

export const live = new Live()

export function useTick(f: (t: Tick) => void) {
  const latest = useRef(f)
  latest.current = f
  useEffect(() => live.subscribe(t => latest.current(t)), [])
}

/** Runs `f` before every screen refresh. */
export function useFrame(f: () => void) {
  const latest = useRef(f)
  latest.current = f
  useEffect(() => {
    let id = 0
    const loop = () => {
      latest.current()
      id = requestAnimationFrame(loop)
    }
    id = requestAnimationFrame(loop)
    return () => cancelAnimationFrame(id)
  }, [])
}
