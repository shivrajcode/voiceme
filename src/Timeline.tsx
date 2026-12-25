import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { BLOCK, type Clip, clipTake, type Part, SR, toSource } from './api'
import { clock } from './format'
import { live, useFrame, useTick } from './live'
import { bars, drawBlock, drawClips, loudest, prepare, STRIP, useWaves, wave } from './waves'

export type Range = { from: number; to: number }

/** Blocks can be moved by their title and trimmed at their edges. */
export type Editing = {
  picked: number | null
  /** Blocks stay together: the others close up or make room. */
  ripple: boolean
  onPick: (i: number | null) => void
  onMove: (i: number, to: number, start: number) => void
  onResize: (i: number, from: number, to: number) => void
}
type Grab = { kind: 'move' | 'left' | 'right'; i: number; x: number; at: number; moved: boolean; clip: Clip; to: number }

const STEPS = [0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 30, 60, 120, 300, 600, 1200, 1800, 3600]
const MIN_VIEW = SR / 2

/** Zoom and scroll position. `null` shows everything. */
export function useView(len: number) {
  const [view, setView] = useState<Range | null>(null)
  const full = { from: 0, to: len ? Math.max(len, SR) : 50 * SR }
  const shown = view ?? full
  const zoom = useCallback(
    (factor: number, around?: number) => {
      setView(v => {
        const now = v ?? full
        const size = now.to - now.from
        const next = Math.max(MIN_VIEW, size * factor)
        if (next >= full.to) return null
        const mid = Math.min(now.to, Math.max(now.from, around ?? live.rest))
        const share = (mid - now.from) / size
        const from = Math.min(full.to - next, Math.max(0, mid - next * share))
        return { from, to: from + next }
      })
    },
    [full.to],
  )
  const pan = useCallback(
    (by: number) =>
      setView(v => {
        if (!v) return v
        const from = Math.min(full.to - (v.to - v.from), Math.max(0, v.from + by))
        return { from, to: from + v.to - v.from }
      }),
    [full.to],
  )
  // An edit can make the take shorter than the part on screen.
  useEffect(() => {
    if (view && view.to > full.to) zoom(1)
  }, [full.to])
  return { view: shown, zoomed: view !== null, zoom, pan, reset: () => setView(null), setView }
}

export type View = ReturnType<typeof useView>

export function Timeline(p: {
  clips: Clip[]
  view: View
  /** Length that can be played and selected. */
  len: number
  playing: boolean
  recording: boolean
  selection: Range | null
  onSelect: (r: Range | null) => void
  onSeek: (at: number) => void
  /** Voice-over shows the video's sound above the narration. */
  video?: { sound: boolean; dim: boolean; parts: Part[] }
  /** The part being previewed. */
  preview?: Range | null
  height?: number
  edit?: Editing
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const head = useRef<HTMLDivElement>(null)
  const area = useRef<HTMLDivElement>(null)
  const grab = useRef<Grab | null>(null)
  const drag = useRef<{ x: number; at: number; moved: boolean; edge?: number } | null>(null)
  const [width, setWidth] = useState(0)
  const waves = useWaves()

  // While a voice recording runs, the view grows with it, then scrolls.
  const [grown, setGrown] = useState(0)
  const following = p.recording && !p.video
  const window50 = 50 * SR
  const liveView = following
    ? grown < window50 * 0.84
      ? { from: 0, to: window50 }
      : { from: grown - window50 * 0.84, to: grown + window50 * 0.16 }
    : null
  const view = liveView ?? p.view.view
  const size = view.to - view.from

  const draw = () => {
    if (!canvas.current) return
    const { g, w, h } = prepare(canvas.current)
    const recording = p.recording && live.recLen > 0
    const rec = { from: live.recStart, to: live.recStart + live.recLen }
    const lane = p.video ? 7 : 0
    const laneH = p.video ? (h - lane) / 2 : h
    const top = p.video ? laneH + lane : 0
    const at = (x: number) => view.from + (x / w) * size
    const px = (s: number) => ((s - view.from) / size) * w

    if (p.video) {
      g.fillStyle = '#2d2d34'
      let start = 0
      for (const part of p.video.parts) {
        const a = Math.max(0, px(start))
        const b = Math.min(w, px(start + part.len))
        start += part.len
        if (b <= a) continue
        g.beginPath()
        g.roundRect(a, 0, Math.max(1, b - a - (b < w ? 2 : 0)), laneH, 6)
        g.fill()
      }
      g.fillStyle = '#212124'
      g.beginPath()
      g.roundRect(0, top, w, laneH, 6)
      g.fill()
      const sound = p.video.sound ? wave('') : null
      if (sound)
        bars(g, 2, w - 2, laneH / 2, laneH, p.video.dim ? '#62646e' : '#b8bbce', (x, n) => {
          const { src } = toSource(p.video!.parts, at(x))
          return loudest(sound, src, src + (n / w) * size)
        })
    } else {
      g.fillStyle = '#ffffff12'
      const step = tick(size, w).major
      for (let t = Math.ceil(view.from / step) * step; t < view.to; t += step) g.fillRect(px(t), 0, 1, h)
      g.fillStyle = '#44444c'
      g.fillRect(0, h / 2 - 0.5, w, 1)
    }
    if (p.edit) {
      const g0 = grab.current?.moved ? grab.current : null
      p.clips.forEach((c, i) => i !== g0?.i && drawBlock(g, c, clipTake(c), i === p.edit!.picked, view, w, h))
      if (!g0) return
      if (g0.kind === 'move' && p.edit.ripple && g0.to !== g0.i) {
        // Where the block will go.
        const rest = p.clips.filter((_, i) => i !== g0.i)
        const x = px(g0.to ? rest[g0.to - 1].start + rest[g0.to - 1].len : 0)
        g.fillStyle = '#f5f5f7'
        g.fillRect(Math.max(0, Math.min(w - 3, x - 1.5)), 0, 3, h)
      }
      g.globalAlpha = g0.kind === 'move' ? 0.8 : 1
      drawBlock(g, g0.clip, clipTake(g0.clip), true, view, w, h)
      g.globalAlpha = 1
      return
    }
    const color = '#65b7ff'
    const block = p.video ? '#183856' : null
    g.save()
    if (p.video) {
      g.beginPath()
      g.roundRect(0, top, w, laneH, 6)
      g.clip()
    }
    drawClips(g, p.clips, view, w, top, laneH, color, block, recording ? rec : undefined)
    if (recording) {
      const x0 = Math.max(0, px(rec.from))
      const x1 = Math.min(w, px(rec.to))
      if (p.video) {
        g.fillStyle = '#4a1822'
        g.fillRect(x0, top, x1 - x0, laneH)
      }
      const peaks = live.peaks
      bars(g, x0, x1, top + laneH / 2, laneH, p.video ? '#ff7889' : color, (x, n) => {
        let v = 0
        const a = Math.floor((at(x) - rec.from) / BLOCK)
        const b = Math.max(a + 1, Math.ceil((at(x + n) - rec.from) / BLOCK))
        for (let i = Math.max(0, a); i < Math.min(b, peaks.length); i++) v = Math.max(v, peaks[i])
        return v
      })
    }
    g.restore()
  }

  useLayoutEffect(() => {
    const watch = new ResizeObserver(() => setWidth(canvas.current?.clientWidth ?? 0))
    watch.observe(canvas.current!)
    return () => watch.disconnect()
  }, [])
  useLayoutEffect(draw, [p.clips, view.from, view.to, width, p.recording, waves, p.video?.dim, p.video?.sound, p.video?.parts, p.edit?.picked, p.edit?.ripple])
  useTick(() => {
    if (!p.recording) return
    if (following) setGrown(live.recStart + live.recLen)
    draw()
  })

  useFrame(() => {
    if (!head.current || !width) return
    let at = live.position(p.playing)
    if (following) at = live.recLen ? live.recStart + live.recLen : p.len
    else if (p.playing && p.view.zoomed && (at > view.to || at < view.from) && at <= p.len) {
      const from = Math.min(Math.max(0, p.view.view.to), Math.max(0, p.len - size))
      const start = at > view.to && at < view.to + size ? from : Math.max(0, at - size * 0.1)
      p.view.setView({ from: start, to: start + size })
    }
    const x = ((Math.min(at, Math.max(p.len, at * Number(following))) - view.from) / size) * width
    head.current.style.transform = `translateX(${x}px)`
    head.current.style.visibility = x < -1 || x > width + 1 ? 'hidden' : 'visible'
  })

  const freeAt = (clientX: number) => {
    const r = area.current!.getBoundingClientRect()
    return Math.round(view.from + ((clientX - r.left) / r.width) * size)
  }
  const sampleAt = (clientX: number) => Math.min(p.len, Math.max(0, freeAt(clientX)))

  /** What the pointer would take hold of on the edit timeline. */
  const hit = (e: React.PointerEvent): Omit<Grab, 'x' | 'at' | 'moved' | 'to'> | null => {
    const at = freeAt(e.clientX)
    const near = (7 / width) * size
    const i = p.clips.findIndex(c => at >= c.start - near / 2 && at < c.start + c.len + (near / 2))
    // Next to each other, the block under the pointer wins.
    const exact = p.clips.findIndex(c => at >= c.start && at < c.start + c.len)
    const n = exact >= 0 ? exact : i
    if (n < 0) return null
    const clip = p.clips[n]
    // Very short blocks still need a middle to hold them by.
    const edge = Math.min(near, clip.len / 4)
    if (at < clip.start + edge) return { kind: 'left', i: n, clip }
    if (at > clip.start + clip.len - edge) return { kind: 'right', i: n, clip }
    return e.clientY - area.current!.getBoundingClientRect().top < STRIP ? { kind: 'move', i: n, clip } : null
  }
  /** Pulls a position to a nearby edge, the playhead or the start. */
  const snap = (at: number, others: Clip[]) => {
    const marks = [0, live.rest, ...others.flatMap(c => [c.start, c.start + c.len])]
    const best = marks.reduce((a, b) => (Math.abs(b - at) < Math.abs(a - at) ? b : a))
    return Math.abs(best - at) < (8 / width) * size ? best : at
  }
  const dragBlock = (g: Grab, clientX: number) => {
    const old = p.clips[g.i]
    const others = p.clips.filter((_, i) => i !== g.i)
    const at = freeAt(clientX)
    const by = at - g.at
    if (g.kind === 'move') {
      g.to = others.filter(c => c.start + c.len / 2 < at).length
      let start = old.start + by
      if (!p.edit!.ripple) {
        const end = snap(start + old.len, others) - old.len
        start = snap(start, others) !== start ? snap(start, others) : end
        const before = others[g.to - 1]
        start = Math.max(start, before ? before.start + before.len : 0)
      }
      g.clip = { ...old, start }
      return
    }
    // Trimmed audio can be pulled out again, as far as the recording goes.
    const recorded = (wave(old.file)?.[0].length ?? 0) * BLOCK || old.offset + old.len
    let low = old.start - old.offset
    let high = low + recorded
    if (!p.edit!.ripple) {
      const [before, after] = [p.clips[g.i - 1], p.clips[g.i + 1]]
      if (before) low = Math.max(low, before.start + before.len)
      if (after) high = Math.min(high, after.start)
    }
    const end = old.start + old.len
    if (g.kind === 'left') {
      const from = Math.max(low, Math.min(end - SR / 20, snap(old.start + by, others)))
      g.clip = { ...old, start: from, offset: old.offset + from - old.start, len: end - from }
    } else {
      const to = Math.min(high, Math.max(old.start + SR / 20, snap(end + by, others)))
      g.clip = { ...old, len: to - old.start }
    }
  }

  // Wheel must be able to stop the page from scrolling, so not a React prop.
  useEffect(() => {
    const el = area.current!
    const wheel = (e: WheelEvent) => {
      if (p.recording) return
      e.preventDefault()
      if (e.ctrlKey) p.view.zoom(Math.exp(e.deltaY * 0.012), sampleAt(e.clientX))
      else p.view.pan(((Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY) / width) * size)
    }
    el.addEventListener('wheel', wheel, { passive: false })
    return () => el.removeEventListener('wheel', wheel)
  })

  const marks = tick(size, width || 600)
  const labels = []
  for (let t = Math.ceil(view.from / marks.major - 1e-6) * marks.major; t <= view.to + 1; t += marks.major) labels.push(t)
  const share = (s: number) => ((s - view.from) / size) * 100
  const sel = p.selection

  return (
    <div className="timelineBox">
      <div
        className="ruler"
        onPointerDown={e => {
          if (p.recording || e.button !== 0) return
          e.currentTarget.setPointerCapture(e.pointerId)
          p.onSeek(sampleAt(e.clientX))
        }}
        onPointerMove={e => {
          // Dragging along the ruler shows the video at that point.
          if (e.currentTarget.hasPointerCapture(e.pointerId) && !p.playing) p.onSeek(sampleAt(e.clientX))
        }}
        style={{ '--step': `${(marks.minor / size) * 100}%`, '--shift': `${-(((view.from % marks.minor) / size) * width)}px` } as React.CSSProperties}
      >
        {labels.map(t => {
          const x = share(t)
          return (
            <small key={t} style={{ left: `${x}%`, transform: x < 3 ? 'none' : x > 97 ? 'translateX(-100%)' : undefined }}>
              {clock(t)}
              {marks.major < SR ? `.${Math.round((t / SR) * 10) % 10}` : ''}
            </small>
          )
        })}
      </div>
      <div
        ref={area} className={p.video ? 'waveArea lanes' : 'waveArea'} style={{ height: p.height }}
        onPointerDown={e => {
          if (p.recording || e.button !== 0) return
          e.currentTarget.setPointerCapture(e.pointerId)
          const block = p.edit && hit(e)
          if (block) {
            p.edit!.onPick(block.i)
            grab.current = { ...block, x: e.clientX, at: freeAt(e.clientX), moved: false, to: block.i }
            return
          }
          const at = sampleAt(e.clientX)
          // Dragging an edge of the selection moves that edge.
          let edge: number | undefined
          if (sel) {
            const near = (6 / width) * size
            if (Math.abs(at - sel.from) < near) edge = sel.to
            else if (Math.abs(at - sel.to) < near) edge = sel.from
          }
          drag.current = { x: e.clientX, at: edge ?? at, moved: edge !== undefined, edge }
        }}
        onPointerMove={e => {
          const held = grab.current
          if (held) {
            if (!held.moved && Math.abs(e.clientX - held.x) < 4) return
            held.moved = true
            const r = e.currentTarget.getBoundingClientRect()
            if (e.clientX < r.left || e.clientX > r.right) p.view.pan(size * (e.clientX < r.left ? -0.02 : 0.02))
            dragBlock(held, e.clientX)
            draw()
            return
          }
          const d = drag.current
          const block = !d && p.edit && hit(e)
          if (block) {
            e.currentTarget.style.cursor = block.kind === 'move' ? 'grab' : 'col-resize'
            return
          }
          if (!d) {
            const near = sel && [sel.from, sel.to].some(s => Math.abs(sampleAt(e.clientX) - s) < (6 / width) * size)
            e.currentTarget.style.cursor = near ? 'ew-resize' : ''
            return
          }
          if (!d.moved && Math.abs(e.clientX - d.x) < 4) return
          d.moved = true
          const to = sampleAt(e.clientX)
          if (to !== d.at) p.onSelect({ from: Math.min(d.at, to), to: Math.max(d.at, to) })
        }}
        onPointerUp={e => {
          const held = grab.current
          grab.current = null
          if (held) {
            if (!held.moved) return
            const c = held.clip
            if (held.kind === 'move') p.edit!.onMove(held.i, held.to, c.start)
            else p.edit!.onResize(held.i, c.start, c.start + c.len)
            return
          }
          const d = drag.current
          drag.current = null
          if (!d) return
          if (!d.moved) {
            const at = sampleAt(e.clientX)
            const under = p.clips.findIndex(c => at >= c.start && at < c.start + c.len)
            p.edit?.onPick(under < 0 ? null : under)
            p.onSelect(null)
            p.onSeek(at)
          } else if (!p.playing && sel) p.onSeek(sel.from)
        }}
        onPointerCancel={() => {
          drag.current = grab.current = null
          draw()
        }}
        onDoubleClick={e => {
          if (p.recording) return
          // Selects the piece under the pointer, as left by Split.
          const at = sampleAt(e.clientX)
          const r = area.current!.getBoundingClientRect()
          let pieces: Range[] = p.clips.map(c => ({ from: c.start, to: c.start + c.len }))
          if (p.video && e.clientY < r.top + r.height / 2) {
            let start = 0
            pieces = p.video.parts.map(x => ({ from: start, to: (start += x.len) }))
          }
          const piece = pieces.find(x => at >= x.from && at <= x.to)
          if (piece) p.onSelect({ from: piece.from, to: Math.min(piece.to, p.len) })
        }}
      >
        <canvas ref={canvas} />
        {p.preview && (
          <div
            className="selection previewing"
            style={{ left: `${Math.max(0, share(p.preview.from))}%`, right: `${Math.max(0, 100 - share(p.preview.to))}%` }}
          />
        )}
        {sel && !p.recording && !p.preview && (
          <div
            className="selection"
            style={{ left: `${Math.max(0, share(sel.from))}%`, right: `${Math.max(0, 100 - share(sel.to))}%` }}
          />
        )}
      </div>
      <div ref={head} className="playhead" />
    </div>
  )
}

/** Label and tick spacing in samples, so labels never touch. */
function tick(size: number, width: number) {
  const seconds = size / SR
  const major = STEPS.find(s => (s / seconds) * width >= 76) ?? 7200
  return { major: major * SR, minor: (major * SR) / 5 }
}
