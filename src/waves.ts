import { useSyncExternalStore } from 'react'
import { BLOCK, call, type Clip } from './api'
import { live } from './live'

/** Loudest value per 1, 2, 4… blocks, so any zoom level draws quickly. */
export type Wave = Float32Array[]

function pyramid(base: Float32Array): Wave {
  const levels = [base]
  while (levels[levels.length - 1].length > 64) {
    const from = levels[levels.length - 1]
    const to = new Float32Array(Math.ceil(from.length / 2))
    for (let i = 0; i < to.length; i++) to[i] = Math.max(from[i * 2], from[i * 2 + 1] ?? 0)
    levels.push(to)
  }
  return levels
}

/** Loudest value between two samples of a file. */
export function loudest(wave: Wave, from: number, to: number): number {
  let a = from / BLOCK
  let b = to / BLOCK
  let k = 0
  while (b - a > 4 && k < wave.length - 1) {
    a /= 2
    b /= 2
    k++
  }
  const level = wave[k]
  let top = 0
  for (let i = Math.max(0, Math.floor(a)); i < Math.min(level.length, Math.max(Math.ceil(b), Math.floor(a) + 1)); i++)
    top = Math.max(top, level[i])
  return top
}

const files = new Map<string, Wave | 'loading' | 'missing'>()
const listeners = new Set<() => void>()
let version = 0
let epoch = 0

/** The waveform of a recording, or of the video's sound for ''. */
export function wave(file: string): Wave | null {
  const w = files.get(file)
  if (!w) {
    files.set(file, 'loading')
    const mine = epoch
    call<ArrayBuffer>('peaks', { file })
      .then(data => pyramid(new Float32Array(data)))
      .catch(() => 'missing' as const)
      .then(result => {
        if (mine !== epoch) return
        files.set(file, result)
        version++
        listeners.forEach(f => f())
      })
    return null
  }
  return typeof w === 'string' ? null : w
}

/** Keeps a just finished recording on screen while its file is being read. */
export function adopt(clips: Clip[]) {
  const fresh = clips.find(c => !files.has(c.file))
  if (fresh && live.peaks.length) files.set(fresh.file, pyramid(new Float32Array(live.peaks)))
}

export function forgetWaves() {
  files.clear()
  epoch++
}

export const useWaves = () =>
  useSyncExternalStore(
    f => {
      listeners.add(f)
      return () => void listeners.delete(f)
    },
    () => version,
  )

/** Bars like in the design: thin, rounded, mirrored around the middle. */
export function bars(
  g: CanvasRenderingContext2D, x0: number, x1: number, mid: number, height: number, color: string,
  value: (x: number, width: number) => number,
) {
  const step = 3
  g.beginPath()
  // Bars sit on a fixed grid, so they do not flicker when the view grows.
  for (let x = Math.ceil(x0 / step) * step; x < x1; x += step) {
    // Heights follow decibels, as the ear does. Normal speech fills about half.
    const db = 20 * Math.log10(Math.max(1e-6, value(x, step)))
    const h = Math.max(0.6, Math.min(1, Math.max(0, (db + 50) / 50)) ** 1.3 * height * 0.47)
    g.moveTo(x + 1, mid - h)
    g.lineTo(x + 1, mid + h)
  }
  g.strokeStyle = color
  g.lineWidth = 1.9
  g.lineCap = 'round'
  g.stroke()
}

/** Draws the clips of a take. `hide` is the part being recorded over. */
export function drawClips(
  g: CanvasRenderingContext2D, clips: Clip[], view: { from: number; to: number }, width: number, top: number,
  height: number, color: string, blocks: string | null, hide?: { from: number; to: number },
) {
  const px = (s: number) => ((s - view.from) / (view.to - view.from)) * width
  const at = (x: number) => view.from + (x / width) * (view.to - view.from)
  for (const c of clips) {
    const parts = hide
      ? [
          { from: c.start, to: Math.min(c.start + c.len, hide.from) },
          { from: Math.max(c.start, hide.to), to: c.start + c.len },
        ]
      : [{ from: c.start, to: c.start + c.len }]
    for (const p of parts) {
      if (p.to <= p.from || p.to < view.from || p.from > view.to) continue
      const x0 = Math.max(0, px(p.from))
      const x1 = Math.min(width, px(p.to))
      if (blocks) {
        g.fillStyle = blocks
        g.beginPath()
        g.roundRect(x0, top, Math.max(1, x1 - x0 - 1.5), height, 4)
        g.fill()
      }
      const w = wave(c.file)
      if (!w) continue
      const volume = 10 ** (c.gain / 20)
      bars(g, x0, x1 - 1.5, top + height / 2, height, color, (x, n) => {
        const t = at(x) - c.start
        const fade = Math.min(c.fadeIn ? t / c.fadeIn : 1, c.fadeOut ? (c.len - t) / c.fadeOut : 1, 1)
        return loudest(w, c.offset + t, c.offset + at(x + n) - c.start) * Math.max(0, fade) * volume
      })
    }
  }
}

/** Height of the title strip of a block, which is used to move it. */
export const STRIP = 22

/** Draws one block of the edit timeline. */
export function drawBlock(
  g: CanvasRenderingContext2D, c: Clip, name: string, picked: boolean, view: { from: number; to: number }, width: number, height: number,
) {
  const px = (s: number) => ((s - view.from) / (view.to - view.from)) * width
  const [a, b] = [px(c.start), px(c.start + c.len)]
  if (b < 0 || a > width) return
  // Far outside the screen, exact edges do not matter, but huge numbers do.
  const x0 = Math.max(-20, a)
  const x1 = Math.min(width + 20, b)
  g.save()
  g.beginPath()
  g.roundRect(x0 + 0.5, 0.5, Math.max(2, x1 - x0 - 1), height - 1, 7)
  g.fillStyle = picked ? '#1d456b' : '#183856'
  g.fill()
  g.clip()
  g.fillStyle = picked ? '#2f7fd6' : '#265479'
  g.fillRect(x0, 0, x1 - x0, STRIP)
  g.fillStyle = '#f5f5f7'
  g.font = '600 12px -apple-system, system-ui'
  g.textBaseline = 'middle'
  if (x1 - x0 > 30) g.fillText(name, Math.max(0, x0) + 9, STRIP / 2 + 0.5)
  drawClips(g, [c], view, width, STRIP, height - STRIP, '#65b7ff', null)
  // Fades are shown as a dark corner.
  const corner = (from: number, to: number) => {
    g.beginPath()
    g.moveTo(px(from), STRIP)
    g.lineTo(px(to), STRIP)
    g.lineTo(px(from), height)
    g.fillStyle = '#0c0c0e8c'
    g.fill()
  }
  if (c.fadeIn) corner(c.start, c.start + c.fadeIn)
  if (c.fadeOut) corner(c.start + c.len, c.start + c.len - c.fadeOut)
  g.restore()
  g.beginPath()
  g.roundRect(x0 + 1, 1, Math.max(1, x1 - x0 - 2), height - 2, 6.5)
  g.strokeStyle = picked ? '#80baff' : '#0c0c0e'
  g.lineWidth = picked ? 2 : 1
  g.stroke()
}

/** Fits a canvas to its box at the screen's resolution and clears it. */
export function prepare(canvas: HTMLCanvasElement) {
  const w = canvas.clientWidth
  const h = canvas.clientHeight
  const r = devicePixelRatio
  if (canvas.width !== Math.round(w * r) || canvas.height !== Math.round(h * r)) {
    canvas.width = Math.round(w * r)
    canvas.height = Math.round(h * r)
  }
  const g = canvas.getContext('2d')!
  g.setTransform(r, 0, 0, r, 0, 0)
  g.clearRect(0, 0, w, h)
  return { g, w, h }
}
