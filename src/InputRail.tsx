import {
  AudioLines, AudioWaveform, Cable, CircleCheck, Headphones, Laptop, ListPlus, Mic, Plus, Speaker, Timer, Trash2, TriangleAlert,
} from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { call, type Chain, type Devices, type Project, type Take, takeName } from './api'
import { clock, signed } from './format'
import { live, useTick } from './live'
import { Segments, Select, Slider, Switch, useMeter } from './ui'
import { drawClips, prepare, useWaves } from './waves'

const DEVICE_ICONS = { builtin: Laptop, external: Mic, interface: Cable }
const OUTPUT_ICONS = { headphones: Headphones, builtin: Laptop, speaker: Speaker }
/** The menu's value for "headphones when there are any". */
const AUTO = ''

/** What the measured room noise means, and settings that suit it. */
function room(db: number) {
  if (db < -65) return { text: 'Quiet room', amount: 60 }
  if (db < -55) return { text: 'Some room noise', amount: 75 }
  if (db < -45) return { text: 'Noisy room', amount: 90 }
  return { text: 'Very noisy room', amount: 100 }
}

export function InputRail(p: {
  project: Project
  devices: Devices
  busy: boolean
  recording: boolean
  micAllowed: boolean
  monitor: boolean
  monitorFast: boolean
  countdown: number
  onMonitor: (on: boolean, fast: boolean) => void
  onCountdown: (s: number) => void
  onMic: (id: string) => void
  onOutput: (id: string | null) => void
  onChain: (c: Chain, done: boolean) => void
  onTake: (id: number) => void
  onNewTake: () => void
  /** Adds a take to the edit timeline, while that is open. */
  onAddTake: (id: number) => void
  onDeleteTake: (id: number) => void
}) {
  const meter = useMeter()
  const text = useRef<HTMLElement>(null)
  const hold = useRef({ db: -120, at: 0, clip: 0, shown: 0 })
  const [advice, setAdvice] = useState<'clip' | null>(null)
  const [volume, setVolume] = useState(p.devices.volume)
  const moved = useRef(0)
  const [noise, setNoise] = useState<{ state: 'none' | 'listening' | 'done'; db: number; applied: boolean }>({
    state: 'none', db: 0, applied: false,
  })

  // Follow System Settings, but not while the slider here is in use.
  useEffect(() => {
    if (performance.now() - moved.current > 1200) setVolume(p.devices.volume)
  }, [p.devices.volume, p.devices.current])
  useEffect(() => setNoise(n => (n.state === 'none' ? n : { state: 'none', db: 0, applied: false })), [p.devices.current])

  useTick(t => {
    meter.set(t.mic)
    const now = performance.now()
    const h = hold.current
    if (t.mic >= h.db || now - h.at > 900) Object.assign(h, { db: t.mic, at: now })
    if (t.mic > -0.2) h.clip = now
    const clipping = h.clip > 0 && now - h.clip < 2500
    if (clipping !== (advice === 'clip')) setAdvice(clipping ? 'clip' : null)
    if (text.current && now - h.shown > 120) {
      h.shown = now
      text.current.textContent = clipping ? 'Clipping' : h.db <= -100 ? 'No signal' : `${signed(Math.round(h.db))} dB`
    }
    if (t.noise !== undefined) setNoise({ state: 'done', db: t.noise, applied: false })
  })

  const used = p.project.takes.filter(t => t.clips.length || t.id === p.project.active)
  const current = p.devices.list.find(d => d.id === p.devices.current)
  const auto = p.devices.outputs.find(d => d.isDefault)
  const output = p.devices.outputs.find(d => d.id === p.devices.output) ?? auto
  const risky = p.monitor && output && output.kind !== 'headphones'
  const suggestion = room(noise.db)
  return (
    <aside className="rail">
      <div className="scroll">
        <h2>Microphone</h2>
        <Select
          className="full" label="Microphone" icon={Mic} value={p.devices.current} disabled={p.busy}
          text={current?.name ?? 'No microphone'}
          options={p.devices.list.map(d => ({ value: d.id, text: d.name, icon: DEVICE_ICONS[d.kind] }))}
          onChange={p.onMic}
        />
        <h2 className="second">Headphones or speaker</h2>
        <Select
          className="full" label="Headphones or speaker" icon={output ? OUTPUT_ICONS[output.kind] : Speaker}
          value={p.devices.output ?? AUTO} disabled={p.busy} text={output?.name ?? 'No output'}
          options={[
            { value: AUTO, text: 'Automatic (headphones first)', icon: auto ? OUTPUT_ICONS[auto.kind] : Speaker },
            ...p.devices.outputs.map(d => ({ value: d.id, text: d.name, icon: OUTPUT_ICONS[d.kind] })),
          ]}
          onChange={id => p.onOutput(id === AUTO ? null : id)}
        />
        {!p.micAllowed && (
          <div className="notice">
            <span className="row"><TriangleAlert size={16} /> VoiceMe may not use the microphone.</span>
            <button onClick={() => call('open_mic_settings')}>Open System Settings</button>
          </div>
        )}
        <div>
          <div className="between">
            <b>Input level</b>
            <b className="num teal" ref={text} style={advice ? { color: 'var(--warning)' } : undefined}>−∞ dB</b>
          </div>
          <div className="meter" ref={meter.bar} />
          <div className="scale small"><span>Too quiet</span><span>Good</span><span>Clip</span></div>
          <div className="tall">
            <Slider
              label="Mac input volume" unit="%" min={0} max={100} step={1} disabled={volume === null}
              value={volume === null ? 100 : Math.round(volume * 100)}
              onChange={v => {
                moved.current = performance.now()
                setVolume(v / 100)
                void call('set_input_volume', { volume: v / 100 })
              }}
            />
          </div>
          {volume === null && current && <small>This microphone has no Mac volume. Use its own dial, or Input gain.</small>}
          {advice === 'clip' && <small className="warn">Too loud. Lower Mac input volume.</small>}
        </div>
        <div>
          <div className="between">
            <span className="row"><Headphones size={17} /> Monitor</span>
            <Switch on={p.monitor} label="Monitor" onChange={on => p.onMonitor(on, p.monitorFast)} />
          </div>
          <small className={risky ? 'hint warn' : 'hint'}>
            {risky ? 'This may be a speaker. Use headphones, or it can howl.' : !p.monitor ? 'Wear headphones to avoid feedback.'
              : p.monitorFast ? 'Almost no delay, but you hear more noise. Recordings stay fully clean.'
              : 'Full noise removal. Your voice arrives slightly late.'}
          </small>
          {p.monitor && (
            <Segments
              label="Monitor sound" value={p.monitorFast ? 'fast' : 'clean'} onChange={v => p.onMonitor(true, v === 'fast')}
              options={[['clean', 'Clean'], ['fast', 'Fast']]}
            />
          )}
        </div>
        <div className="between">
          <span className="row"><Timer size={17} /> Countdown</span>
          <Select
            className="short" label="Countdown" value={p.countdown} onChange={p.onCountdown}
            options={[0, 3, 5, 10].map(s => ({ value: s, text: s ? `${s} sec` : 'Off' }))}
          />
        </div>
        <hr />
        <div className="between">
          <h3>Room noise</h3>
          <small className="num">{noise.state === 'done' ? `${signed(Math.round(noise.db))} dB` : noise.state === 'listening' ? 'Listening…' : 'No sample'}</small>
        </div>
        <div className="stack">
          {noise.state === 'done' ? (
            <small className="row teal"><CircleCheck size={15} /> {suggestion.text}{noise.applied ? ' · Settings applied' : ''}</small>
          ) : (
            <small>Stay quiet for five seconds.</small>
          )}
          {noise.state === 'done' && !noise.applied && (
            <button
              className="full"
              onClick={() => {
                const c = p.project.chain
                p.onChain({ ...c, enabled: true, noise: { ...c.noise, on: true, amount: suggestion.amount } }, true)
                setNoise({ ...noise, applied: true })
              }}
            >
              Use suggested settings
            </button>
          )}
          <button
            className="full" disabled={noise.state === 'listening' || p.busy || !current}
            onClick={() => {
              setNoise({ state: 'listening', db: 0, applied: false })
              void call('sample_noise')
            }}
          >
            <AudioLines size={17} /> {noise.state === 'done' ? 'Sample again' : 'Sample room noise'}
          </button>
        </div>
        <hr />
        <div className="between">
          <h2>Takes</h2>
          <span className="row">
            <small>{used.filter(t => t.clips.length).length}</small>
            <button
              className="plain" title="New take" aria-label="New take" onClick={p.onNewTake}
              disabled={p.busy || !p.project.takes.find(t => t.id === p.project.active)?.clips.length}
            >
              <Plus size={16} />
            </button>
          </span>
        </div>
        <div className="takes">
          {used.every(t => !t.clips.length) && !p.recording ? (
            <small>Your recordings will appear here.</small>
          ) : (
            [...used].reverse().map(t => (
              <TakeRow
                key={t.id} take={t} active={t.id === p.project.active && !p.project.editing} recording={p.recording && t.id === p.project.active}
                busy={p.busy} onSelect={() => p.onTake(t.id)} onDelete={() => p.onDeleteTake(t.id)}
                onAdd={p.project.editing ? () => p.onAddTake(t.id) : undefined}
              />
            ))
          )}
        </div>
      </div>
      <div className="foot"><AudioWaveform size={16} /> 48 kHz · 24-bit · Mono</div>
    </aside>
  )
}

function TakeRow(p: { take: Take; active: boolean; recording: boolean; busy: boolean; onSelect: () => void; onDelete: () => void; onAdd?: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const time = useRef<HTMLSpanElement>(null)
  const waves = useWaves()
  const last = p.take.clips[p.take.clips.length - 1]
  const end = last ? last.start + last.len : 0
  useLayoutEffect(() => {
    const { g, w, h } = prepare(canvas.current!)
    if (end) drawClips(g, p.take.clips, { from: 0, to: end }, w, 0, h, p.active ? '#80baff' : '#9296a2', null)
  }, [p.take.clips, p.active, waves])
  useTick(() => {
    if (p.recording && time.current) time.current.textContent = clock(Math.max(end, live.recStart + live.recLen))
  })
  const name = takeName(p.take.id)
  return (
    <div className={p.active ? 'take active' : 'take'}>
      <button className="takeMain" aria-pressed={p.active} disabled={p.busy} title={`Open ${name}`} onClick={p.onSelect}>
        <span className="between">
          <b>{name}</b>
          <small className="row">
            {p.recording && <i className="dot" style={{ color: 'var(--red)' }} />}
            <span ref={time} className="num">{clock(end)}</span>
          </small>
        </span>
        <canvas ref={canvas} />
      </button>
      {p.onAdd && !p.busy && p.take.clips.length > 0 && (
        <button className="takeAdd" title={`Add ${name} to the end of the timeline`} aria-label={`Add ${name} to the timeline`} onClick={p.onAdd}>
          <ListPlus size={15} /> Add
        </button>
      )}
      {!p.busy && p.take.clips.length > 0 && (
        <button className="plain takeDelete" title={`Delete ${name}`} aria-label={`Delete ${name}`} onClick={p.onDelete}>
          <Trash2 size={15} />
        </button>
      )}
    </div>
  )
}
