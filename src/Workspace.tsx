import {
  AudioLines, Blend, ChevronDown, CircleCheck, Crop, Ear, Headphones, Magnet, Mic, PanelLeft, Pause, Play, Redo2, ScanLine, Scissors, Share, SkipBack,
  ScissorsLineDashed, SkipForward, SlidersHorizontal, Square, Trash2, Undo2, Volume2, ZoomIn, ZoomOut,
} from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import {
  call, type Chain, type Devices, type Finished, lastRecording, on, type Opened, type Preset, type Project, SR, type Stopped, takeName as nameOf, type VideoAudio,
} from './api'
import { BlockBar } from './BlockBar'
import { Effects } from './Effects'
import { ExportSheet } from './ExportSheet'
import { clock, length, level, tenth } from './format'
import { Brand } from './Home'
import { InputRail } from './InputRail'
import { live, useFrame, useTick } from './live'
import { Player } from './Player'
import { type Range, Timeline, useView } from './Timeline'
import { Menu, Plain, Segments, Select, useMeter } from './ui'
import { adopt, forgetWaves } from './waves'

type State = 'stopped' | 'playing' | 'countdown' | 'recording'
type Section = Range | null

export function Workspace(p: {
  opened: Opened
  presets: Preset[]
  onPresets: (x: Preset[]) => void
  monitor: boolean
  monitorFast: boolean
  onMonitor: (on: boolean, fast: boolean) => void
  countdown: number
  onCountdown: (s: number) => void
  onHome: () => void
  notify: (text: unknown) => void
}) {
  const [project, setProject] = useState(p.opened.project)
  const [state, setStateNow] = useState<State>('stopped')
  /** A paused voice recording can go on. "Stop" ends it and opens editing. */
  const [paused, setPaused] = useState(false)
  const [position, setPosition] = useState(p.opened.project.mode === 'voiceOver' ? p.opened.project.end % p.opened.project.len : 0)
  const [selection, setSelection] = useState<Section>(null)
  const [count, setCount] = useState(0)
  const [processed, setProcessed] = useState(true)
  const [exporting, setExporting] = useState(false)
  const [devices, setDevices] = useState<Devices>({ list: [], current: null, volume: null, outputs: [], output: null })
  /** The part that plays when only a part is played, and where to go back to. */
  const [part, setPart] = useState<{ range: Range; back: number; preview: boolean } | null>(null)
  const partRef = useRef(part)
  partRef.current = part
  const pending = useRef<Section>(null)
  const stateRef = useRef(state)
  const setState = (s: State) => {
    stateRef.current = s
    setStateNow(s)
  }

  const over = project.mode === 'voiceOver'
  /** Voice recordings are recorded in one view and edited in the other. */
  const editing = project.editing
  const clips = (editing ? project.edit?.clips : project.takes.find(t => t.id === project.active)?.clips) ?? []
  const recent = editing ? null : lastRecording(clips)
  // The edit timeline has some room at the end to move blocks into.
  const view = useView(editing && project.len ? project.len * 1.08 + SR : project.len)
  const [picked, setPicked] = useState<number | null>(null)
  const [ripple, setRipple] = useState(() => localStorage.getItem('ripple') !== 'off')
  const busy = state === 'recording' || state === 'countdown'
  const empty = project.end === 0
  const chainRef = useRef(project.chain)
  chainRef.current = project.chain

  const moveTo = (at: number) => {
    live.rest = at
    setPosition(at)
  }

  useEffect(() => {
    live.rest = position
    live.clear()
    void call<Devices>('list_devices').then(setDevices)
    if (p.opened.recovered) p.notify('A recording that was interrupted has been recovered.')
    else if (p.opened.micAllowed && p.opened.micProblem) p.notify(p.opened.micProblem)
    const offs = [
      on<Devices>('devices', setDevices),
      on<Stopped>('stopped', s => {
        if (s.project) {
          adopt(s.project.takes.flatMap(t => t.clips))
          setProject(s.project)
          setPaused(s.project.mode === 'voice')
        }
        setState('stopped')
        const back = partRef.current?.back
        setPart(null)
        const section = pending.current
        pending.current = null
        if (s.reason === 'sectionDone' && section) {
          moveTo(section.from)
          setSelection(null)
          p.notify('Section recorded again. Press Undo to bring back the old one.')
        } else if (s.reason === 'sectionDone') p.notify('You have reached the end of the video.')
        if (s.reason !== 'sectionDone' || !section) moveTo(back ?? s.position)
        if (s.message) p.notify(s.message)
      }),
    ]
    return () => {
      offs.forEach(off => off())
      forgetWaves()
      live.clear()
    }
  }, [])

  // ------------------------------------------------------- play and record

  const start = async (from: number, to: number | null) => {
    live.restart(from)
    setPosition(from)
    try {
      await call('play', { from: Math.round(from), to: to === null ? null : Math.round(to) })
      setState('playing')
    } catch (e) {
      setPart(null)
      p.notify(e)
    }
  }
  /** Plays the selection when there is one, or on from the playhead. */
  const play = async (from?: number) => {
    if (busy || !project.len) return
    if (from === undefined && selection) {
      setPart({ range: selection, back: selection.from, preview: false })
      return start(selection.from, selection.to)
    }
    setPart(null)
    const at = from ?? live.rest
    await start(at >= project.len - SR / 50 ? 0 : at, null)
  }
  const stop = async () => {
    if (stateRef.current !== 'playing') return
    const at = await call<number | null>('stop')
    const back = partRef.current?.back
    setPart(null)
    if (at !== null || back !== undefined) moveTo(back ?? at!)
    setState('stopped')
  }
  /** Plays only what was recorded last. The playhead then returns, so that
   *  "Continue recording" still goes on from the same place. */
  const preview = async () => {
    if (busy) return
    const again = part?.preview
    const back = part?.back ?? live.position(state === 'playing')
    if (state === 'playing') await stop()
    if (again || !recent) return again ? undefined : p.notify('Record something first.')
    setPart({ range: recent, back, preview: true })
    await start(recent.from, recent.to)
  }
  const seek = (at: number) => {
    if (busy) return
    if (state === 'playing') void play(at)
    else moveTo(at)
  }

  const begin = async () => {
    const section = pending.current
    live.clear()
    live.restart(section ? Math.max(0, section.from - 3 * SR) : over ? live.rest : project.end)
    try {
      if (section) await call('record_section', { from: section.from, to: section.to })
      else await call('record', { at: Math.round(live.rest) })
      setState('recording')
    } catch (e) {
      pending.current = null
      setState('stopped')
      p.notify(e)
    }
  }
  const record = async (section: Section = null) => {
    if (busy) return
    if (editing) return newTake()
    if (!p.opened.micAllowed) return p.notify('Allow VoiceMe to use the microphone in System Settings, then open the app again.')
    if (!devices.current) return p.notify('No microphone is connected.')
    await stop()
    if (over && !section && live.rest >= project.len - SR / 10)
      return p.notify('This is the end of the video. Move the playhead back to record.')
    pending.current = section
    if (!section) setSelection(null)
    if (p.countdown) {
      setCount(p.countdown)
      setState('countdown')
    } else void begin()
  }
  useEffect(() => {
    if (state !== 'countdown') return
    if (count === 0) return void begin()
    const t = setTimeout(() => setCount(count - 1), 1000)
    return () => clearTimeout(t)
  }, [state, count])

  const pause = async (finish = false) => {
    if (stateRef.current === 'countdown') {
      pending.current = null
      return setState('stopped')
    }
    if (stateRef.current === 'recording') {
      try {
        const done = await call<Finished>('finish_recording')
        adopt(done.project.takes.flatMap(t => t.clips))
        setProject(done.project)
        moveTo(done.position)
        if (done.warning) p.notify(done.warning)
      } catch (e) {
        p.notify(e)
      }
      pending.current = null
      setState('stopped')
      live.clear()
    }
    setPaused(!finish)
  }

  // --------------------------------------------------------------- editing

  const apply = async (command: string, args?: Record<string, unknown>, after?: (x: Project) => void) => {
    if (busy) return
    await stop()
    try {
      const next = await call<Project>(command, args)
      setProject(next)
      setPaused(false)
      setPicked(null)
      after?.(next)
      if (live.rest > next.len) moveTo(next.len)
    } catch (e) {
      p.notify(e)
    }
  }
  const range = selection && { from: Math.round(selection.from), to: Math.round(selection.to) }
  const block = editing && picked !== null ? clips[picked] : undefined
  /** Takes are only listened to while recording. Editing has its own view. */
  const editable = over || editing
  const remove = () => {
    const r = range ?? (block && { from: block.start, to: block.start + block.len })
    if (r && editable) void apply('delete_range', { ...r, ripple }, () => (moveTo(r.from), setSelection(null)))
  }
  const trim = () =>
    range && editable &&
    apply('trim', range, () => {
      setSelection(null)
      moveTo(0)
      view.reset()
    })
  const cut = () => range && apply('cut', range, () => (moveTo(range.from), setSelection(null)))
  const split = async () => {
    if (!editable) return
    await stop()
    await apply('split', { at: Math.round(live.rest) })
  }
  const fade = (kind: 'in' | 'out') => {
    if (!editable) return
    const first = block?.start ?? clips[0]?.start ?? 0
    const last = block ? block.start + block.len : project.end
    const second = Math.min(SR, (last - first) / 2)
    const r = range ?? (kind === 'in' ? { from: first, to: first + second } : { from: last - second, to: last })
    void apply('fade', { kind, from: Math.round(r.from), to: Math.round(r.to) }, () => setSelection(null))
  }
  const undo = () => apply('undo', undefined, () => setSelection(null))
  const redo = () => apply('redo', undefined, () => setSelection(null))
  const fresh = () => (moveTo(0), setSelection(null), view.reset())
  const newTake = () => apply('new_take', undefined, fresh)

  /** Opens the edit timeline. What was recorded since then is added to it. */
  const showEdit = async () => {
    if (over || editing) return
    if (busy) await pause(true)
    await stop()
    try {
      const [next, added] = await call<[Project, boolean]>('open_edit')
      setProject(next)
      setPaused(false)
      setPicked(null)
      fresh()
      if (added) p.notify(`${nameOf(next.active)} was added at the end of the timeline.`)
    } catch (e) {
      p.notify(e)
    }
  }
  const showRecord = () => editing && apply('close_edit', undefined, fresh)
  const duplicate = () => block && apply('duplicate_clip', { index: picked }, () => setPicked(picked! + 1))
  const closeGaps = () => editing && apply('close_gaps', undefined, () => setSelection(null))
  const removePauses = async () => {
    if (!editing) return
    await stop()
    try {
      const [next, gone] = await call<[Project, number]>('remove_pauses')
      setProject(next)
      setPicked(null)
      setSelection(null)
      if (live.rest > next.len) moveTo(next.len)
      p.notify(gone ? `Long pauses are out. The voice is ${length(gone)} shorter.` : 'There are no long pauses.')
    } catch (e) {
      p.notify(e)
    }
  }

  // Slider moves send only the newest value, one at a time.
  const sending = useRef<{ busy: boolean; next: (() => Promise<Project>) | null }>({ busy: false, next: null })
  const setChain = (chain: Chain, done: boolean, preset = project.preset) => {
    chainRef.current = chain
    setProject(x => ({ ...x, chain, preset }))
    const q = sending.current
    q.next = () => call<Project>('set_chain', { chain, preset, done })
    if (q.busy) return
    q.busy = true
    void (async () => {
      while (q.next) {
        const run = q.next
        q.next = null
        try {
          const r = await run()
          setProject(x => ({ ...x, canUndo: r.canUndo, canRedo: r.canRedo }))
        } catch (e) {
          p.notify(e)
        }
      }
      q.busy = false
    })()
  }
  const compare = (on: boolean) => {
    setProcessed(on)
    call('set_processed', { on }).catch(p.notify)
  }

  const openExport = async () => {
    if (busy) await pause(true)
    await stop()
    setExporting(true)
  }
  const goHome = async () => {
    if (busy) await pause(true)
    await call('close_project')
    p.onHome()
  }

  // ------------------------------------------------- keyboard and menu bar

  const typing = () => {
    const el = document.activeElement
    return el instanceof HTMLInputElement && el.type !== 'range'
  }
  const toggle = () => (busy ? pause() : state === 'playing' ? stop() : play())
  useEffect(() =>
    on<string>('menu', id => {
      if (id === 'undo' || id === 'redo') {
        if (typing()) document.execCommand(id)
        else if (!exporting) void (id === 'undo' ? undo() : redo())
        return
      }
      if (exporting || document.querySelector('dialog[open]')) return
      if (id === 'new' || id === 'open') void goHome()
      if (id === 'reveal') call('reveal_project').catch(p.notify)
      if (id === 'export') void openExport()
      if (id === 'trim') void trim()
      if (id === 'split') void split()
      if (id === 'cut' && over) void cut()
      if (id === 'preview') void preview()
      if (id === 'fade') fade(range && range.to >= project.end ? 'out' : 'in')
      if (id === 'record') void (busy ? pause() : record())
      if (id === 'newTake') void newTake()
      if (id === 'edit') void (editing ? showRecord() : showEdit())
      if (id === 'duplicate') void duplicate()
      if (id === 'closeGaps') void closeGaps()
      if (id === 'pauses') void removePauses()
      if (id === 'monitor') p.onMonitor(!p.monitor, p.monitorFast)
      if (id === 'compare') compare(!processed)
    }),
  )
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (exporting || typing() || e.metaKey || e.ctrlKey || e.altKey) return
      const by = (e.shiftKey ? 5 : 1) * SR
      const act: Record<string, () => void> = {
        ' ': toggle,
        p: () => void preview(),
        s: () => void split(),
        Escape: () => (state === 'countdown' ? void pause() : (setSelection(null), setPicked(null))),
        Backspace: () => void remove(),
        Delete: () => void remove(),
        ArrowLeft: () => seek(Math.max(0, live.position(state === 'playing') - by)),
        ArrowRight: () => seek(Math.min(project.len, live.position(state === 'playing') + by)),
        Home: () => seek(0),
        End: () => seek(over ? project.end : project.len),
      }
      const run = act[e.key]
      if (!run) return
      e.preventDefault()
      run()
    }
    // Space must not also press the button that was clicked last.
    const release = (e: KeyboardEvent) => e.key === ' ' && !typing() && e.preventDefault()
    window.addEventListener('keydown', key)
    window.addEventListener('keyup', release)
    return () => {
      window.removeEventListener('keydown', key)
      window.removeEventListener('keyup', release)
    }
  })

  // ---------------------------------------------------------------- screen

  const zoom = (
    <>
      <Plain icon={ZoomOut} label="Zoom out" disabled={!view.zoomed || busy} onClick={() => view.zoom(2)} />
      <Plain icon={ZoomIn} label="Zoom in" disabled={!project.len || busy} onClick={() => view.zoom(0.5, live.position(state === 'playing'))} />
    </>
  )
  const transport = (
    <>
      <Plain icon={SkipBack} label="Go to start" disabled={busy} onClick={() => seek(0)} />
      <Plain
        icon={state === 'playing' ? Pause : Play} label={state === 'playing' ? 'Pause' : 'Play'} disabled={busy || !project.len}
        onClick={() => (state === 'playing' ? stop() : play())}
      />
      <Plain icon={SkipForward} label={over ? 'Go to end of narration' : 'Go to end'} disabled={busy} onClick={() => seek(over ? project.end : project.len)} />
    </>
  )
  const tools = (
    <Tools
      hasRange={!!range} hasBlock={!!block} disabled={busy || !project.len} over={over} noVoice={empty}
      onCut={cut} onTrim={trim} onSplit={split} onDelete={remove} onFade={fade}
      more={[
        { value: 'duplicate', text: 'Duplicate block', run: () => (block ? void duplicate() : p.notify('Click a block first.')) },
        { value: 'pauses', text: 'Remove long pauses', run: () => void removePauses() },
        { value: 'gaps', text: 'Close all gaps', run: () => void closeGaps() },
      ]}
    />
  )
  const views = (
    <Segments
      label="View" value={editing ? 'edit' : 'record'} options={[['record', 'Record'], ['edit', 'Edit']]}
      onChange={v => void (v === 'edit' ? showEdit() : showRecord())}
    />
  )
  const previewing = !!part?.preview && state === 'playing'
  const previewButton = !empty && !busy && recent && (
    <button
      className={previewing ? 'previewOn' : ''} onClick={preview}
      title={`Listen to your last recording only (${clock(recent.from)} – ${clock(recent.to)}). Shortcut: P`}
    >
      {previewing ? <Square size={15} /> : <Ear size={17} />} {previewing ? 'Stop preview' : 'Preview'}
    </button>
  )
  const timeline = (
    <Timeline
      clips={clips} view={view} len={project.len} playing={state === 'playing' || (over && state === 'recording')}
      recording={state === 'recording'} selection={selection} onSelect={busy ? () => {} : setSelection} onSeek={seek}
      video={over ? { sound: !!project.video?.audio, dim: project.videoMode === 'mute', parts: project.videoParts } : undefined}
      preview={previewing ? part.range : null}
      edit={editing ? {
        picked, ripple, onPick: setPicked,
        onMove: (index, to, start) => void apply('move_clip', { index, to, start, ripple }, () => (setPicked(to), setSelection(null))),
        onResize: (index, from, to) => void apply('resize_clip', { index, from, to, ripple }, () => (setPicked(index), setSelection(null))),
      } : undefined}
    />
  )
  const mic = devices.list.find(d => d.id === devices.current)?.name ?? 'No microphone'
  const takeName = nameOf(project.active)
  const chosen = selection && `Selected ${clock(selection.from)} – ${clock(selection.to)}  ·  ${length(selection.to - selection.from)}`

  return (
    <div className="work">
      <header className="lead" data-tauri-drag-region>
        <Brand />
        <Plain icon={PanelLeft} label="Projects" onClick={goHome} />
      </header>
      <header className="title" data-tauri-drag-region>
        <div className="row">
          <Plain icon={Undo2} label="Undo" disabled={busy || !project.canUndo} onClick={undo} />
          <Plain icon={Redo2} label="Redo" disabled={busy || !project.canRedo} onClick={redo} />
        </div>
        <div className="names" data-tauri-drag-region>
          <Rename name={project.name} onRename={name => call<Project>('rename_project', { name }).then(setProject).catch(p.notify)} />
          <small data-tauri-drag-region>{over ? 'Voice Over' : 'Voice Recording'}</small>
        </div>
        <button className="right" disabled={!project.len || (!over && empty)} onClick={openExport}><Share size={16} /> Export</button>
      </header>
      <header data-tauri-drag-region><SlidersHorizontal size={18} /><b data-tauri-drag-region>Voice effects</b></header>

      <InputRail
        project={project} devices={devices} busy={busy} recording={state === 'recording'} micAllowed={p.opened.micAllowed}
        monitor={p.monitor} monitorFast={p.monitorFast} countdown={p.countdown} onMonitor={p.onMonitor} onCountdown={p.onCountdown}
        onMic={id => {
          void stop().then(() => call<Devices>('set_mic', { id }).then(setDevices).catch(p.notify))
        }}
        onOutput={id => {
          void stop().then(() => call<Devices>('set_output', { id }).then(setDevices).catch(p.notify))
        }}
        onChain={setChain}
        onTake={id => apply('select_take', { id }, x => (moveTo(x.mode === 'voiceOver' ? Math.min(x.end, x.len) : 0), setSelection(null), view.reset()))}
        onNewTake={newTake} onAddTake={id => apply('add_take', { id }, () => setSelection(null))} onDeleteTake={id => apply('delete_take', { id }, () => setSelection(null))}
      />

      {over ? (
        <main>
          <Player
            src={`media://localhost/video?${encodeURIComponent(project.dir)}`} position={position} parts={project.videoParts} onError={p.notify}
            playing={state === 'playing' || state === 'recording'}
            badge={state === 'countdown' ? <div className="count center">{count}</div> : undefined}
          />
          <div className="videoBar row">
            {state === 'recording' ? <Pill kind="live" /> : state === 'countdown' ? <Pill kind="ready" /> : state === 'playing' ? <Pill kind={previewing ? 'preview' : 'play'} /> : empty ? <Pill kind="ready" /> : <Pill kind="paused" />}
            <b className="num time"><Clock state={state} position={position} over /> <small>/ {clock(project.len)}.{tenth(project.len)}</small></b>
            <div className="center fill">{transport}</div>
            {busy ? (
              <button className="primary" onClick={() => pause()}><Pause size={17} />{state === 'countdown' ? 'Cancel' : 'Pause'}</button>
            ) : (
              <button className="primary record" onClick={() => record()}>
                <Mic size={17} />
                {empty ? 'Start recording' : <span>Continue recording<span className="wide"> from here</span></span>}
              </button>
            )}
            {previewButton}
            <button disabled={empty && !busy} onClick={openExport}>Finish</button>
          </div>
          <div className="toolbar row over">
            <h2>Timeline</h2>
            {tools}
            <div className="fill" />
            <button
              disabled={busy} title="Drag over the narration to choose the part to record again"
              onClick={() => (range ? record(range) : p.notify('Drag over the narration to choose the part to record again.'))}
            >
              <ScanLine size={17} /> Re-record<span className="wide"> section</span>
            </button>
            {zoom}
          </div>
          <div className="lanesBox">
            <div className="laneNames">
              <div>
                <b className="row"><Volume2 size={17} />Video audio</b>
                {project.video?.audio ? (
                  <Select<VideoAudio>
                    label="Video audio" value={project.videoMode}
                    options={[{ value: 'duck', text: 'Auto-duck' }, { value: 'keep', text: 'Keep' }, { value: 'mute', text: 'Mute' }]}
                    onChange={mode => call<Project>('set_video_mode', { mode }).then(setProject).catch(p.notify)}
                  />
                ) : (
                  <small>No sound</small>
                )}
              </div>
              <b className="row"><Mic size={17} />Narration</b>
            </div>
            {timeline}
          </div>
          <small className="center caption">
            {state === 'recording'
              ? pending.current ? 'Recording this section again. It stops by itself.' : 'Video and narration recording together'
              : previewing ? `Playing your last recording  ·  ${length(part.range.to - part.range.from)}`
              : chosen ?? (empty ? 'Press Start recording and speak while the video plays' : 'Video and narration paused together')}
          </small>
          <Status monitor={p.monitor} processed={processed && project.chain.enabled} />
        </main>
      ) : editing ? (
        <main>
          <div className="row toolbar">
            {views}
            {tools}
            <span className="right" />
            <Plain
              icon={Magnet} className={ripple ? 'on' : ''}
              label={ripple ? 'Blocks stay together. Click to move them freely.' : 'Blocks move freely. Click to keep them together.'}
              onClick={() => {
                localStorage.setItem('ripple', ripple ? 'off' : 'on')
                setRipple(!ripple)
              }}
            />
            {zoom}
          </div>
          <div className="graph editor">{timeline}</div>
          <div className="editorBar row">
            <span className="wide"><Pill kind={state === 'playing' ? 'play' : 'edit'} /></span>
            <b className="num time"><Clock state={state} position={position} /> <small>/ {clock(project.len)}.{tenth(project.len)}</small></b>
            <div className="center fill">{transport}</div>
            <button onClick={newTake} title="Record another take. It joins the timeline when you come back to Edit."><Mic size={17} /> New take</button>
            <button className="primary" disabled={empty} onClick={openExport}><Share size={16} /> Export</button>
          </div>
          <BlockBar
            clip={block ?? null} empty={empty}
            onChange={(gain, fadeIn, fadeOut) => apply('set_clip', { index: picked, gain, fadeIn, fadeOut }, () => setPicked(picked))}
          />
          <small className="center caption">{chosen ?? ''}</small>
          <OutputMeter playing={state === 'playing'} processed={processed && project.chain.enabled} />
          <Status monitor={p.monitor} processed={processed && project.chain.enabled} />
        </main>
      ) : (
        <main>
          <div className="row toolbar">
            {views}
            <b>{empty && !busy ? 'New take' : takeName}</b>
            <span className="right" />
            {zoom}
          </div>
          <div className="liveHead">
            {state === 'recording' ? <Pill kind="live" /> : state === 'playing' ? <Pill kind={previewing ? 'preview' : 'play'} /> : empty || state === 'countdown' ? <Pill kind="ready" /> : paused ? <Pill kind="paused" /> : <Pill kind="done" />}
            <time className="clock">
              {state === 'countdown' ? <>{count}</> : <Clock state={state} position={paused && state === 'stopped' ? project.end : position} />}
            </time>
          </div>
          <div className="graph">
            {timeline}
            {empty && !busy && (
              <div className="welcome center stack"><Mic size={30} /><b>Speak to check your level</b><Advice /></div>
            )}
          </div>
          <div className="center transport">
            {busy ? (
              <>
                <button className="primary" onClick={() => pause()}><Pause size={17} /> {state === 'countdown' ? 'Cancel' : 'Pause'}</button>
                {state === 'recording' && <button onClick={() => pause(true)}><Square size={15} /> Stop</button>}
              </>
            ) : empty ? (
              <button className="primary record" onClick={() => record()}><i className="dot" /> Start recording</button>
            ) : (
              <>
                {transport}
                <button className={paused ? 'primary record' : ''} onClick={() => record()}><Mic size={17} /> <span>Continue<span className="wide"> recording</span></span></button>
                {previewButton}
                <button onClick={newTake}><Mic size={17} /> New take</button>
                <button className="primary" title="Trim, split, combine and fade your takes on a timeline" onClick={showEdit}><Scissors size={17} /> Edit</button>
              </>
            )}
          </div>
          <small className="center caption">
            {previewing ? `Playing your last recording  ·  ${length(part.range.to - part.range.from)}` : busy || paused ? `${takeName}  ·  ${mic}` : empty ? (p.countdown ? `${p.countdown}-second countdown` : 'No countdown') : chosen ?? `Duration ${clock(project.len)}`}
          </small>
          <OutputMeter playing={state === 'playing'} processed={processed && project.chain.enabled} />
          <Status monitor={p.monitor} processed={processed && project.chain.enabled} />
        </main>
      )}

      <Effects
        chain={project.chain} preset={project.preset} presets={p.presets} processed={processed} onProcessed={compare}
        onChain={setChain} onPresets={p.onPresets} onError={p.notify}
      />
      {exporting && (
        <ExportSheet project={project} processed={processed} onProject={setProject} onClose={() => setExporting(false)} />
      )}
    </div>
  )
}

function Pill(p: { kind: 'live' | 'paused' | 'ready' | 'done' | 'edit' | 'play' | 'preview' }) {
  const [text, icon]: [string, ReactNode] = {
    live: ['Recording', <i className="dot" />],
    paused: ['Paused', <Pause size={14} />],
    ready: ['Ready', <Mic size={15} />],
    done: ['Recorded', <CircleCheck size={14} />],
    edit: ['Editing', <Scissors size={14} />],
    play: ['Playing', <Play size={14} />],
    preview: ['Preview', <Ear size={14} />],
  }[p.kind] as [string, ReactNode]
  return <div className={`pill ${p.kind}`} role="status">{icon}{text}</div>
}

/** The running time. Written straight to the page 60 times a second. */
function Clock(p: { state: State; position: number; over?: boolean }) {
  const main = useRef<HTMLSpanElement>(null)
  const rest = useRef<HTMLSpanElement>(null)
  useFrame(() => {
    let at = p.position
    if (p.state === 'recording') at = p.over ? live.position(true) : live.recLen ? live.recStart + live.recLen : live.rest
    else if (p.state === 'playing') at = live.position(true)
    const [a, b] = [clock(at), `.${tenth(at)}`]
    if (main.current!.textContent !== a) main.current!.textContent = a
    if (rest.current!.textContent !== b) rest.current!.textContent = b
  })
  return <><span ref={main} className="whole">00:00</span><span ref={rest}>.0</span></>
}

function Advice() {
  const text = useRef<HTMLElement>(null)
  const top = useRef({ db: -120, at: 0 })
  useTick(t => {
    const now = performance.now()
    if (t.mic > top.current.db || now - top.current.at > 1500) top.current = { db: t.mic, at: now }
    const db = top.current.db
    const [say, warn] =
      db > -0.5 ? ['Clipping. Lower Mac input volume.', true]
      : db < -110 ? ['No sound from this microphone.', true]
      : db < -36 ? ['Speak now. If the bar stays short, raise Mac input volume.', false]
      : db < -6 ? ['Good level.', false]
      : ['A little loud. Lower Mac input volume.', true]
    if (text.current && text.current.textContent !== say) {
      text.current.textContent = say as string
      text.current.style.color = warn ? 'var(--warning)' : ''
    }
  })
  return <small ref={text}>Keep the meter in the green range.</small>
}

function OutputMeter(p: { playing: boolean; processed: boolean }) {
  const meter = useMeter()
  const text = useRef<HTMLElement>(null)
  const top = useRef({ db: -120, at: 0 })
  useTick(t => {
    const db = p.playing ? t.output : t.voice
    meter.set(db)
    const now = performance.now()
    if (db > top.current.db || now - top.current.at > 900) {
      top.current = { db, at: now }
      if (text.current) text.current.textContent = level(db)
    }
  })
  return (
    <div className="output">
      <div className="between">
        <span className="row"><Volume2 size={17} />{p.processed ? 'Processed level' : 'Original level'}</span>
        <b ref={text} className="num teal">−∞ dB</b>
      </div>
      <div className="meter" ref={meter.bar} />
      <div className="between">{['−60', '−50', '−40', '−30', '−20', '−10', '0 dB'].map(x => <small key={x}>{x}</small>)}</div>
    </div>
  )
}

function Tools(p: {
  hasRange: boolean
  hasBlock: boolean
  disabled: boolean
  /** Voice-over: the tools also edit the video. */
  over: boolean
  noVoice: boolean
  onCut: () => void
  onTrim: () => void
  onSplit: () => void
  onDelete: () => void
  onFade: (k: 'in' | 'out') => void
  /** Shown in a menu when editing a voice recording. */
  more: { value: string; text: string; run: () => void }[]
}) {
  const [open, setOpen] = useState(false)
  const [openMore, setOpenMore] = useState(false)
  const moreButton = useRef<HTMLButtonElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  const need = p.hasRange ? '' : ' Drag over the timeline first.'
  return (
    <>
      <button className="plain" aria-label="Trim" disabled={p.disabled || !p.hasRange} title={`Keep only the selected part${p.over ? ' of video and voice' : ''}.${need}`} onClick={p.onTrim}><Crop size={17} /><span className="label">Trim</span></button>
      <button className="plain" aria-label="Split" disabled={p.disabled} title={`Split ${p.over ? 'video and voice ' : ''}at the playhead. Double-click a piece to select it.`} onClick={p.onSplit}><Scissors size={17} /><span className="label">Split</span></button>
      {p.over && (
        <button className="plain" aria-label="Cut" disabled={p.disabled || !p.hasRange} title={`Remove the selected part from the video, with the voice over it.${need}`} onClick={p.onCut}><ScissorsLineDashed size={17} /><span className="label">Cut</span></button>
      )}
      <button
        className="plain" aria-label={p.over ? 'Delete voice' : 'Delete'} disabled={p.disabled || p.noVoice || (!p.hasRange && !p.hasBlock)} onClick={p.onDelete}
        title={`${p.over ? 'Delete the voice in the selected part. The video stays.' : 'Delete the selected part or block.'}${p.hasBlock ? '' : need}`}
      >
        <Trash2 size={17} /><span className="label">{p.over ? 'Delete voice' : 'Delete'}</span>
      </button>
      <button ref={button} className="plain" disabled={p.disabled || p.noVoice} title="Fade the voice in or out" aria-label="Fade" aria-haspopup="listbox" onClick={() => setOpen(!open)}><Blend size={17} /><span className="label">Fade</span></button>
      {open && (
        <Menu
          anchor={button} label="Fade" value={null} onClose={() => setOpen(false)}
          options={[{ value: 'in', text: 'Fade in' }, { value: 'out', text: 'Fade out' }]}
          onPick={k => {
            setOpen(false)
            p.onFade(k as 'in' | 'out')
          }}
        />
      )}
      {!p.over && (
        <button ref={moreButton} className="plain" disabled={p.disabled} title="More tools" aria-label="More tools" aria-haspopup="listbox" onClick={() => setOpenMore(!openMore)}><AudioLines size={17} /><span className="label">More</span><ChevronDown size={14} /></button>
      )}
      {openMore && (
        <Menu
          anchor={moreButton} label="More tools" value={null} options={p.more} onClose={() => setOpenMore(false)}
          onPick={k => {
            setOpenMore(false)
            p.more.find(m => m.value === k)?.run()
          }}
        />
      )}
    </>
  )
}

function Rename(p: { name: string; onRename: (name: string) => void }) {
  const [text, setText] = useState<string | null>(null)
  if (text === null)
    return <button className="plain nameButton" title="Rename project" onClick={() => setText(p.name)}><b className="clip-text">{p.name}</b></button>
  const done = (save: boolean) => {
    if (save && text.trim() && text !== p.name) p.onRename(text)
    setText(null)
  }
  return (
    <input
      className="name renaming" aria-label="Project name" autoFocus value={text} maxLength={80} onFocus={e => e.target.select()}
      onChange={e => setText(e.target.value)} onBlur={() => done(true)}
      onKeyDown={e => {
        e.stopPropagation()
        if (e.key === 'Enter') done(true)
        if (e.key === 'Escape') done(false)
      }}
    />
  )
}

function Status(p: { monitor: boolean; processed: boolean }) {
  return (
    <div className="status between">
      <div className="row"><Headphones size={15} /> {p.monitor ? `Monitoring ${p.processed ? 'processed' : 'original'} audio` : 'Monitoring off'}</div>
      <span className="row"><CircleCheck size={15} /> Saved on this Mac</span>
    </div>
  )
}
