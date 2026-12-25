import { ArrowRight, AudioLines, Clapperboard, FileVideo, Folder, FolderOpen, Mic, X } from 'lucide-react'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { open } from '@tauri-apps/plugin-dialog'
import { useEffect, useState } from 'react'
import { type Boot, call, type Mode, on, type Opened, type Recent } from './api'
import { clock, when } from './format'

const VIDEO = ['mp4', 'mov', 'm4v']
const fileName = (path: string) => path.split('/').pop() ?? path

export function Home(p: { boot: Boot; onOpen: (o: Opened) => void; onError: (e: unknown) => void }) {
  const [recents, setRecents] = useState<Recent[]>(p.boot.recents)
  const [name, setName] = useState('')
  const [mode, setMode] = useState<Mode>('voice')
  const [video, setVideo] = useState<string | null>(null)
  const [over, setOver] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)
  const [progress, setProgress] = useState(0)

  const useVideo = (path: string) => {
    if (!VIDEO.includes(path.split('.').pop()!.toLowerCase())) return p.onError('Use an MP4 or MOV video.')
    setMode('voiceOver')
    setVideo(path)
  }

  useEffect(() => {
    const drop = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'drop') {
        setOver(false)
        if (payload.paths[0]) useVideo(payload.paths[0])
      } else setOver(payload.type !== 'leave')
    })
    const progress = on<number>('importing', setProgress)
    return () => {
      progress()
      void drop.then(off => off())
    }
  }, [])

  const run = async (label: string, work: Promise<Opened>) => {
    setBusy(label)
    setProgress(0)
    try {
      p.onOpen(await work)
    } catch (e) {
      if (e !== 'cancelled') p.onError(e)
      setBusy(null)
    }
  }
  const ready = !busy && (mode === 'voice' || video !== null)
  const create = () => {
    if (!ready) return
    const fallback = video && mode === 'voiceOver' ? fileName(video).replace(/\.[^.]+$/, '') : 'Untitled'
    void run(
      mode === 'voiceOver' ? 'Preparing the video…' : 'Creating…',
      call<Opened>('create_project', { name: name.trim() || fallback, mode, video: mode === 'voiceOver' ? video : null }),
    )
  }
  const chooseVideo = async () => {
    const picked = await open({ title: 'Choose a video', filters: [{ name: 'Video', extensions: VIDEO }] })
    if (typeof picked === 'string') useVideo(picked)
  }
  const openFolder = async () => {
    const picked = await open({ directory: true, defaultPath: p.boot.folder, title: 'Open project folder' })
    if (typeof picked === 'string') void run('Opening…', call<Opened>('open_project', { dir: picked }))
  }

  useEffect(() =>
    on<string>('menu', id => {
      if (busy) return
      if (id === 'open') void openFolder()
      if (id === 'new') document.querySelector<HTMLInputElement>('#name')?.focus()
    }),
  )

  return (
    <div className="home">
      <header className="lead" data-tauri-drag-region><Brand /></header>
      <header className="center" data-tauri-drag-region><b data-tauri-drag-region>New project</b></header>
      <aside className="rail">
        <h2>Recent projects</h2>
        <div className="scroll">
          {recents.length === 0 && <small>Projects you create will appear here.</small>}
          {recents.map(r => (
            <div className="recentRow" key={r.dir}>
              <button className="plain recent" disabled={!!busy} onClick={() => run('Opening…', call<Opened>('open_project', { dir: r.dir }))}>
                {r.mode === 'voiceOver' ? <Clapperboard size={21} /> : <AudioLines size={21} />}
                <span className="stack">
                  <b className="clip-text">{r.name}</b>
                  <small>{when(r.modified)} · {clock(r.len)}</small>
                </span>
              </button>
              <button
                className="plain recentRemove" title="Remove from list. The files are kept." aria-label={`Remove ${r.name} from list`}
                onClick={() => {
                  setRecents(list => list.filter(x => x.dir !== r.dir))
                  void call('forget_recent', { dir: r.dir })
                }}
              >
                <X size={15} />
              </button>
            </div>
          ))}
        </div>
        <button className="full" disabled={!!busy} onClick={openFolder}><FolderOpen size={17} /> Open project</button>
      </aside>
      <main className="center">
        <form
          className="stack newProject"
          onSubmit={e => {
            e.preventDefault()
            create()
          }}
        >
          <h1>New project</h1>
          <label className="stack">
            <b>Project name</b>
            <input
              id="name" className="name" autoFocus placeholder="Untitled" maxLength={80} value={name} disabled={!!busy}
              onChange={e => setName(e.target.value)}
            />
          </label>
          <div className="stack">
            <b>Recording mode</b>
            <div className="row">
              {([['voice', 'Voice Recording', Mic], ['voiceOver', 'Voice Over', Clapperboard]] as const).map(([m, text, Icon]) => (
                <button
                  key={m} type="button" className={mode === m ? 'mode fill active' : 'mode fill'} aria-pressed={mode === m}
                  disabled={!!busy} onClick={() => setMode(m)}
                >
                  <Icon size={21} /> {text}
                </button>
              ))}
            </div>
          </div>
          {mode === 'voiceOver' && (
            <button type="button" className={over || video ? 'drop filled' : 'drop'} disabled={!!busy} onClick={chooseVideo}>
              <FileVideo size={34} />
              <h3 className="clip-text">{video ? fileName(video) : 'Drop a video here'}</h3>
              <span className="teal">{video ? 'Choose another…' : 'Choose video…'}</span>
            </button>
          )}
          {busy ? (
            <div className="between">
              <span className="stack fill">
                <small>{busy}</small>
                {mode === 'voiceOver' && <div className="progress"><i style={{ width: `${progress * 100}%` }} /></div>}
              </span>
              <button type="button" onClick={() => call('cancel')}>Cancel</button>
            </div>
          ) : (
            <div className="between">
              <small className="row"><Folder size={17} /> Movies / VoiceMe</small>
              <button className="primary" disabled={!ready}>Create project <ArrowRight size={17} /></button>
            </div>
          )}
        </form>
      </main>
    </div>
  )
}

export function Brand() {
  return <div className="brand" data-tauri-drag-region><div className="mark center">V</div> VoiceMe</div>
}
