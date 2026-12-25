import {
  AudioLinesOff, BookmarkPlus, ChartSpline, ChevronDown, ChevronRight, FoldHorizontal, Gauge, type LucideIcon,
  ShieldCheck, SlidersHorizontal, SlidersVertical, Trash2, Volume1, Waves,
} from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { type Band, call, type Chain, type Preset } from './api'
import { signed } from './format'
import { useTick } from './live'
import { Dialog, Segments, Select, Slider, Switch } from './ui'

type Key = Exclude<keyof Chain, 'enabled'>
type Spec = { key: string; label: string; unit: string; min: number; max: number; step: number; log?: boolean }
type Stage = { key: Key; title: string; icon: LucideIcon; params: Spec[]; hint?: string }

const spec = (key: string, label: string, unit: string, min: number, max: number, step: number, log?: boolean): Spec => ({
  key, label, unit, min, max, step, log,
})

const STAGES: Stage[] = [
  { key: 'gain', title: 'Input gain', icon: Volume1, params: [spec('gain', 'Gain', 'dB', -24, 24, 0.5)] },
  {
    key: 'highpass', title: 'High-pass', icon: ChartSpline, hint: 'Removes rumble below the voice.',
    params: [spec('cutoff', 'Cutoff', 'Hz', 20, 240, 5), spec('slope', 'Slope', 'dB/oct', 6, 24, 6)],
  },
  {
    key: 'noise', title: 'Noise suppression', icon: AudioLinesOff, hint: 'Removes clicks, typing, traffic, breaths and fans. Background voices lowers people further away while you are silent.',
    params: [spec('amount', 'Amount', '%', 0, 100, 1), spec('voices', 'Background voices', '%', 0, 100, 1)],
  },
  {
    key: 'gate', title: 'Noise gate', icon: FoldHorizontal, hint: 'Silences the pauses between words.',
    params: [
      spec('threshold', 'Threshold', 'dB', -80, 0, 1), spec('attack', 'Attack', 'ms', 1, 80, 1),
      spec('hold', 'Hold', 'ms', 0, 500, 5), spec('release', 'Release', 'ms', 10, 900, 5),
    ],
  },
  {
    key: 'eq', title: 'Equalizer', icon: SlidersVertical,
    params: [
      spec('freq', 'Frequency', 'Hz', 30, 20000, 1, true), spec('gain', 'Gain', 'dB', -12, 12, 0.5),
      spec('q', 'Width (Q)', '', 0.2, 5, 0.1),
    ],
  },
  {
    key: 'compressor', title: 'Compressor', icon: Gauge,
    params: [
      spec('threshold', 'Threshold', 'dB', -36, 0, 1), spec('ratio', 'Ratio', ':1', 1, 10, 0.5),
      spec('attack', 'Attack', 'ms', 1, 100, 1), spec('release', 'Release', 'ms', 10, 500, 5),
      spec('makeup', 'Makeup', 'dB', -12, 12, 0.5),
    ],
  },
  {
    key: 'deesser', title: 'De-esser', icon: Waves, hint: 'Softens sharp “s” sounds.',
    params: [
      spec('freq', 'Frequency', 'Hz', 3000, 10000, 100), spec('threshold', 'Threshold', 'dB', -60, 0, 1),
      spec('range', 'Range', 'dB', 0, 15, 0.5),
    ],
  },
  {
    key: 'limiter', title: 'Limiter', icon: ShieldCheck, hint: 'Stops loud peaks from distorting.',
    params: [spec('ceiling', 'Ceiling', 'dB', -12, 0, 0.1), spec('release', 'Release', 'ms', 10, 500, 5)],
  },
]

function summary(c: Chain, key: Key): string {
  if (!c[key].on) return 'Off'
  const db = (v: number) => `${v > 0 ? '+' : ''}${signed(v, v % 1 ? 1 : 0)} dB`
  switch (key) {
    case 'gain': return db(c.gain.gain)
    case 'highpass': return `${c.highpass.cutoff} Hz`
    case 'noise': return `${c.noise.amount}%`
    case 'gate': return db(c.gate.threshold)
    case 'eq': return '3 bands'
    case 'compressor': return `${c.compressor.ratio}:1`
    case 'deesser': return `${(c.deesser.freq / 1000).toFixed(1)} kHz`
    case 'limiter': return db(c.limiter.ceiling)
  }
}

export function Effects(p: {
  chain: Chain
  preset: string
  presets: Preset[]
  processed: boolean
  onProcessed: (on: boolean) => void
  onChain: (c: Chain, done: boolean, preset?: string) => void
  onPresets: (list: Preset[]) => void
  onError: (e: unknown) => void
}) {
  const [open, setOpen] = useState<Key | null>('noise')
  const [band, setBand] = useState(0)
  const [naming, setNaming] = useState<string | null>(null)
  const c = p.chain
  const preset = p.presets.find(x => x.name === p.preset)
  const edited = !preset || JSON.stringify(preset.chain) !== JSON.stringify(c)

  useEffect(() => {
    void call('watch_spectrum', { on: open === 'eq' })
  }, [open])

  const setStage = (key: Key, change: object, done: boolean) => p.onChain({ ...c, [key]: { ...c[key], ...change } }, done)
  const setBandValue = (i: number, change: Partial<Band>, done: boolean) => {
    const bands = c.eq.bands.map((b, k) => (k === i ? { ...b, ...change } : b)) as Chain['eq']['bands']
    setStage('eq', { bands }, done)
  }

  const save = () => {
    const name = naming!.trim()
    call<Preset[]>('save_preset', { name, chain: c })
      .then(list => {
        p.onPresets(list)
        p.onChain(c, true, name)
        setNaming(null)
      })
      .catch(p.onError)
  }

  return (
    <aside className="effects">
      <div className="between">
        <h2>Voice chain</h2>
        <Switch on={c.enabled} label="Voice chain" onChange={on => p.onChain({ ...c, enabled: on }, true)} />
      </div>
      <Segments
        label="Listen to" value={p.processed ? 'processed' : 'original'} onChange={v => p.onProcessed(v === 'processed')}
        options={[['original', 'Original'], ['processed', 'Processed']]}
      />
      <div className="row">
        <Select
          className="fill" label="Voice preset" icon={SlidersHorizontal} value={edited ? null : p.preset}
          text={edited ? `${p.preset} · Edited` : p.preset}
          options={p.presets.map(x => ({
            value: x.name, text: x.name,
            action: x.builtin ? undefined : {
              icon: Trash2, label: `Delete preset ${x.name}`,
              run: () => void call<Preset[]>('delete_preset', { name: x.name }).then(p.onPresets).catch(p.onError),
            },
          }))}
          onChange={name => p.onChain(p.presets.find(x => x.name === name)!.chain, true, name)}
        />
        <button className="square" title="Save as preset" aria-label="Save as preset" onClick={() => setNaming(preset?.builtin === false ? p.preset : `${p.preset} copy`)}>
          <BookmarkPlus size={18} />
        </button>
      </div>
      <div className={c.enabled && p.processed ? 'chain scrollable' : 'chain scrollable bypassed'}>
        {STAGES.map(s => {
          const isOpen = open === s.key
          const values = (s.key === 'eq' ? c.eq.bands[band] : c[s.key]) as unknown as Record<string, number>
          return (
            <div key={s.key} className={isOpen ? 'stage open' : 'stage'}>
              <div className="stageTitle">
                <button className="plain" aria-expanded={isOpen} onClick={() => setOpen(isOpen ? null : s.key)}>
                  <s.icon size={17} /> {s.title}
                  <small>{summary(c, s.key)}</small>
                  {isOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                </button>
                <Switch on={c[s.key].on} label={s.title} onChange={on => setStage(s.key, { on }, true)} />
              </div>
              {isOpen && (
                <div className="parameters">
                  {s.key === 'eq' && (
                    <>
                      <EqGraph bands={c.eq.bands} band={band} onBand={setBand} onChange={setBandValue} />
                      <Segments
                        label="Equalizer band" value={String(band)} onChange={v => setBand(Number(v))}
                        options={[['0', 'Low'], ['1', 'Mid'], ['2', 'High']]}
                      />
                    </>
                  )}
                  {s.key === 'compressor' && <CompressorGraph c={c.compressor} />}
                  {s.params.map(({ key, ...x }) => (
                    <Slider
                      key={key + (s.key === 'eq' ? band : '')} {...x} value={round(values[key], x.step)}
                      onChange={(v, done) =>
                        s.key === 'eq' ? setBandValue(band, { [key]: v }, done) : setStage(s.key, { [key]: v }, done)
                      }
                    />
                  ))}
                  {s.hint && <small>{s.hint}</small>}
                </div>
              )}
            </div>
          )
        })}
      </div>
      <small className="row bottom">
        <ShieldCheck size={16} />
        {!p.processed ? 'Listening to the original' : !c.enabled ? 'All effects bypassed' : 'Original recording always kept'}
      </small>
      {naming !== null && (
        <Dialog title="Save voice preset" onClose={() => setNaming(null)}>
          <label className="stack">
            <b>Name</b>
            <input
              className="name" autoFocus maxLength={40} value={naming} onFocus={e => e.target.select()}
              onChange={e => setNaming(e.target.value)} onKeyDown={e => e.key === 'Enter' && naming.trim() && save()}
            />
          </label>
          <div className="row end">
            <button onClick={() => setNaming(null)}>Cancel</button>
            <button className="primary" disabled={!naming.trim()} onClick={save}>Save</button>
          </div>
        </Dialog>
      )}
    </aside>
  )
}

/** Values pass through 32-bit floats and come back as 2.4000000953. */
const round = (v: number, step: number) => Number(v.toFixed(step < 1 ? 1 : 0))

const W = 284
const H = 110
const X = (f: number) => (W * Math.log10(f / 20)) / 3
const F = (x: number) => 20 * 1000 ** (x / W)
const Y = (g: number) => H / 2 - g * 4

/** The same filter formula as the audio engine uses. */
function response(b: Band, f: number): number {
  const a = 10 ** (b.gain / 40)
  const w0 = (2 * Math.PI * Math.min(b.freq, 23520)) / 48000
  const alpha = Math.sin(w0) / (2 * b.q)
  const w = (2 * Math.PI * f) / 48000
  const power = (c0: number, c1: number, c2: number) => {
    const re = c0 + c1 * Math.cos(w) + c2 * Math.cos(2 * w)
    const im = c1 * Math.sin(w) + c2 * Math.sin(2 * w)
    return re * re + im * im
  }
  const mid = -2 * Math.cos(w0)
  return 10 * Math.log10(power(1 + alpha * a, mid, 1 - alpha * a) / power(1 + alpha / a, mid, 1 - alpha / a))
}

function EqGraph(p: {
  bands: Band[]
  band: number
  onBand: (i: number) => void
  onChange: (i: number, b: Partial<Band>, done: boolean) => void
}) {
  const box = useRef<SVGSVGElement>(null)
  const spectrum = useRef<SVGPathElement>(null)
  const drag = useRef<{ i: number; last: Partial<Band> | null } | null>(null)
  useTick(t => {
    if (!t.spectrum || !spectrum.current) return
    const n = t.spectrum.length
    const y = (db: number) => H - Math.max(0, Math.min(1, (db + 84) / 78)) * (H - 6)
    const points = t.spectrum.map((db, i) => `${(((i + 0.5) / n) * W).toFixed(1)} ${y(db).toFixed(1)}`)
    spectrum.current.setAttribute('d', `M0 ${H}L${points.join('L')}L${W} ${H}Z`)
  })
  const total = (f: number) => p.bands.reduce((s, b) => s + response(b, f), 0)
  const curve = Array.from({ length: 143 }, (_, i) => `${i * 2} ${Y(total(F(i * 2))).toFixed(2)}`).join('L')
  const move = (e: React.PointerEvent) => {
    const d = drag.current
    if (!d) return
    const r = box.current!.getBoundingClientRect()
    const f = F(Math.max(0, Math.min(W, ((e.clientX - r.left) / r.width) * W)))
    const g = (H / 2 - ((e.clientY - r.top) / r.height) * 132) / 4
    d.last = {
      freq: Math.round(Math.max(30, Math.min(20000, f))),
      gain: Math.max(-12, Math.min(12, Math.round(g * 2) / 2)),
    }
    p.onChange(d.i, d.last, false)
  }
  const up = () => {
    if (drag.current?.last) p.onChange(drag.current.i, drag.current.last, true)
    drag.current = null
  }
  return (
    <svg ref={box} className="plot eq" viewBox={`0 0 ${W} 132`} onPointerMove={move} onPointerUp={up} onPointerCancel={up}>
      <defs><clipPath id="eq"><rect width={W} height={H} rx="5" /></clipPath></defs>
      <g clipPath="url(#eq)">
        <rect width={W} height={H} fill="var(--plot)" />
        <path stroke="var(--grid)" d={`M0 ${Y(0)}H${W}M0 ${Y(10)}H${W}M0 ${Y(-10)}H${W}${[100, 1000, 10000].map(f => `M${X(f)} 0v${H}`).join('')}`} />
        <path ref={spectrum} fill="#25425f" />
        <path stroke="var(--accent)" strokeWidth="2.3" fill="none" d={`M${curve}`} />
      </g>
      {p.bands.map((b, i) => (
        <circle
          key={i} cx={Math.max(6, Math.min(W - 6, X(b.freq)))} cy={Math.max(6, Math.min(H - 6, Y(total(b.freq))))} r="5.5"
          stroke="var(--accent)" strokeWidth="2" fill={i === p.band ? 'var(--accent)' : 'var(--plot)'}
          onPointerDown={e => {
            box.current!.setPointerCapture(e.pointerId)
            drag.current = { i, last: null }
            p.onBand(i)
          }}
        />
      ))}
      <g fill="var(--sub)" fontSize="12">
        <text x="1" y="127">20</text><text x="55" y="127">100</text><text x="183" y="127">1k</text><text x="240" y="127">10k Hz</text>
      </g>
    </svg>
  )
}

function CompressorGraph({ c }: { c: Chain['compressor'] }) {
  const bar = useRef<SVGRectElement>(null)
  const shown = useRef(0)
  useTick(t => {
    shown.current = Math.max(t.reduction, shown.current - 0.5, 0)
    const w = (Math.min(12, shown.current) * 173) / 12
    bar.current?.setAttribute('x', String(272 - w))
    bar.current?.setAttribute('width', String(w))
  })
  const k = (c.threshold + 36) * 3
  const y = (x: number) => Math.max(0, Math.min(108, 108 - 3 * c.makeup - (x > k ? k + (x - k) / c.ratio : x)))
  return (
    <svg className="plot" viewBox="0 0 284 83">
      <g transform="translate(3 3) scale(.70)">
        <path d="M0 0H108V108H0ZM0 36H108M0 72H108M36 0V108M72 0V108" fill="var(--plot)" stroke="var(--grid)" />
        <path stroke="#81818a" strokeDasharray="4 4" d="M0 108L108 0" />
        <path
          fill="none" stroke="var(--accent)" strokeWidth="3"
          d={`M${Array.from({ length: 109 }, (_, i) => `${i} ${y(i)}`).join('L')}`}
        />
        <circle cx={k} cy={y(k)} r="5" fill="var(--accent)" />
      </g>
      <g fontSize="12" fill="var(--sub)">
        <text x="99" y="21">Gain reduction</text><text x="99" y="68">12</text><text x="175" y="68">6</text><text x="248" y="68">0 dB</text>
      </g>
      <rect x="99" y="34" width="173" height="10" rx="3" fill="#414752" />
      <rect ref={bar} y="34" height="10" rx="3" fill="var(--accent)" x="272" width="0" />
    </svg>
  )
}
