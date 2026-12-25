import { CircleCheck, FileAudio, FileVideo, Folder, TriangleAlert, Volume2 } from 'lucide-react'
import { open } from '@tauri-apps/plugin-dialog'
import { useEffect, useState } from 'react'
import { call, type Exported, on, type Project, SR, takeName, type VideoAudio } from './api'
import { clock, signed } from './format'
import { Dialog, Segments, Select, Slider, Switch } from './ui'

type Kind = 'mp4' | 'wav' | 'mp3' | 'm4a'
const OTHER = '…other'

export function ExportSheet(p: {
  project: Project
  processed: boolean
  onProject: (x: Project) => void
  onClose: () => void
}) {
  const { video } = p.project
  const [what, setWhat] = useState<'video' | 'audio'>(video ? 'video' : 'audio')
  const [name, setName] = useState(p.project.name)
  const [folders, setFolders] = useState<{ name: string; path: string }[]>([])
  const [folder, setFolder] = useState('')
  const [kind, setKind] = useState<Exclude<Kind, 'mp4'>>('wav')
  const [loudness, setLoudness] = useState(video ? -14 : -16)
  const [mix, setMix] = useState({ voice: p.project.voiceGain, video: p.project.videoGain })
  const [progress, setProgress] = useState<number | null>(null)
  const [done, setDone] = useState<Exported | null>(null)
  const [error, setError] = useState('')

  useEffect(() => {
    void call<{ name: string; path: string }[]>('export_folders').then(list => {
      setFolders(list)
      setFolder(list[0]?.path ?? '')
    })
    return on<number>('exporting', x => setProgress(now => (now === null ? now : x)))
  }, [])

  const asVideo = what === 'video'
  const gap = video ? p.project.len - p.project.end : 0
  const working = progress !== null
  const close = () => {
    if (working) void call('cancel')
    else p.onClose()
  }

  const start = async () => {
    setError('')
    setProgress(0)
    try {
      p.onProject(await call<Project>('set_mix', { voice: mix.voice, video: mix.video }))
      setDone(
        await call<Exported>('export', {
          options: { name, folder, kind: asVideo ? 'mp4' : kind, loudness: loudness === 0 ? null : loudness },
        }),
      )
    } catch (e) {
      if (e !== 'cancelled') setError(String(e))
    }
    setProgress(null)
  }

  if (done) {
    const place = folders.find(f => done.path.startsWith(`${f.path}/`))?.name ?? 'the chosen folder'
    return (
      <Dialog title="Export finished" onClose={p.onClose}>
        <div className="row"><CircleCheck size={20} className="teal" /><span className="fill clip-text">{done.path.split('/').pop()}</span></div>
        <small>Saved in {place}{done.lufs !== null && ` · ${signed(done.lufs, 1)} LUFS`}</small>
        <div className="row end">
          <button onClick={() => call('reveal', { path: done.path })}>Show in Finder</button>
          <button className="primary" autoFocus onClick={p.onClose}>Done</button>
        </div>
      </Dialog>
    )
  }

  if (working)
    return (
      <Dialog title={`Exporting ${name}`} onClose={close}>
        <div className="progress" role="progressbar" aria-valuenow={Math.round(progress * 100)}><i style={{ width: `${progress * 100}%` }} /></div>
        <div className="between">
          <small className="num">{Math.round(progress * 100)}%</small>
          <button onClick={close}>Cancel</button>
        </div>
      </Dialog>
    )

  return (
    <Dialog title={`Export ${p.project.name}`} onClose={close}>
      {video && (
        <Segments label="Export" value={what} onChange={setWhat} options={[['video', 'Finished video'], ['audio', 'Audio only']]} />
      )}
      {asVideo && gap > SR * 2 && (
        <div className="notice">
          <span className="row">
            <TriangleAlert size={16} />
            {p.project.end ? `Your narration ends at ${clock(p.project.end)}. The last ${clock(gap)} has none.` : 'There is no narration yet.'}
          </span>
        </div>
      )}
      <label className="between">File name<input className="name" value={name} onChange={e => setName(e.target.value)} /></label>
      <div className="between">
        Save to
        <Select
          label="Save to" icon={Folder} value={folder}
          options={[...folders.map(f => ({ value: f.path, text: f.name })), { value: OTHER, text: 'Other folder…' }]}
          onChange={async v => {
            if (v !== OTHER) return setFolder(v)
            const picked = await open({ directory: true, title: 'Save exports to' })
            if (typeof picked !== 'string') return
            setFolders(list => (list.some(f => f.path === picked) ? list : [...list, { name: picked.split('/').pop() || picked, path: picked }]))
            setFolder(picked)
          }}
        />
      </div>
      <div className="between">
        Format
        {asVideo ? (
          <Select
            label="Format" icon={FileVideo} value="mp4" onChange={() => {}}
            options={[{ value: 'mp4', text: `MP4 · ${video!.width} × ${video!.height}` }]}
          />
        ) : (
          <Select
            label="Format" icon={FileAudio} value={kind} onChange={setKind}
            options={[{ value: 'wav', text: 'WAV · best quality' }, { value: 'mp3', text: 'MP3 · small file' }, { value: 'm4a', text: 'M4A · AAC' }]}
          />
        )}
      </div>
      <hr />
      <b>Audio mix</b>
      <Slider label={video ? 'Narration' : 'Voice'} unit="dB" min={-30} max={6} step={1} value={mix.voice} onChange={v => setMix({ ...mix, voice: v })} />
      {video && (
        <Slider
          label="Video audio" unit="dB" min={-30} max={6} step={1} value={mix.video}
          disabled={!video.audio || p.project.videoMode === 'mute'} onChange={v => setMix({ ...mix, video: v })}
        />
      )}
      {video?.audio && p.project.videoMode !== 'mute' && (
        <div className="between">
          Lower video audio during narration
          <Switch
            on={p.project.videoMode === 'duck'} label="Lower video audio during narration"
            onChange={duck => void call<Project>('set_video_mode', { mode: (duck ? 'duck' : 'keep') satisfies VideoAudio }).then(p.onProject)}
          />
        </div>
      )}
      {video?.audio && p.project.videoMode === 'mute' && <small>Video audio is muted in the timeline.</small>}
      <div className="between">
        Loudness target
        <Select
          label="Loudness target" icon={Volume2} value={loudness} onChange={setLoudness}
          options={[
            { value: -14, text: '−14 LUFS · YouTube' }, { value: -16, text: '−16 LUFS · Podcast' },
            { value: -20, text: '−20 LUFS · Quiet' }, { value: 0, text: 'Keep as recorded' },
          ]}
        />
      </div>
      <hr />
      {error && <div className="notice"><span className="row"><TriangleAlert size={16} />{error}</span></div>}
      <div className="row">
        <small className="fill">{video ? '' : p.project.editing ? 'Your edit · ' : `${takeName(p.project.active)} · `}{p.processed && p.project.chain.enabled ? 'Processed' : 'Original'} voice · {clock(p.project.len)}</small>
        <button onClick={close}>Cancel</button>
        <button className="primary" disabled={!name.trim() || !folder || !p.project.len} onClick={start}>
          Export {asVideo ? 'video' : 'audio'}
        </button>
      </div>
    </Dialog>
  )
}
