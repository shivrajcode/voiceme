import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

/** Samples per second. All positions and lengths are in samples. */
export const SR = 48000
/** Samples per waveform value. */
export const BLOCK = 256

export type Mode = 'voice' | 'voiceOver'
export type VideoAudio = 'duck' | 'keep' | 'mute'
export type Band = { freq: number; gain: number; q: number }

export type Chain = {
  enabled: boolean
  gain: { on: boolean; gain: number }
  highpass: { on: boolean; cutoff: number; slope: number }
  noise: { on: boolean; amount: number; voices: number }
  gate: { on: boolean; threshold: number; attack: number; hold: number; release: number }
  eq: { on: boolean; bands: [Band, Band, Band] }
  compressor: { on: boolean; threshold: number; ratio: number; attack: number; release: number; makeup: number }
  deesser: { on: boolean; freq: number; threshold: number; range: number }
  limiter: { on: boolean; ceiling: number; release: number }
}

export type Preset = { name: string; chain: Chain; builtin: boolean }
export type Clip = { file: string; offset: number; start: number; len: number; fadeIn: number; fadeOut: number; gain: number }
/** A piece of the video that is kept. `src` is its place in the file. */
export type Part = { src: number; len: number }
export type Take = { id: number; clips: Clip[] }
export type Video = { file: string; width: number; height: number; len: number; audio: string | null }

export type Project = {
  dir: string
  name: string
  mode: Mode
  video: Video | null
  takes: Take[]
  active: number
  chain: Chain
  preset: string
  videoMode: VideoAudio
  videoParts: Part[]
  /** The edit timeline of a voice recording, once editing has started. */
  edit: { clips: Clip[] } | null
  /** The edit timeline is shown, played and exported, not the active take. */
  editing: boolean
  voiceGain: number
  videoGain: number
  canUndo: boolean
  canRedo: boolean
  /** Length of the timeline: the video, the edit, or the active take. */
  len: number
  /** End of the voice. */
  end: number
}

export type Recent = { dir: string; name: string; mode: Mode; modified: number; len: number }
export type Boot = { presets: Preset[]; recents: Recent[]; monitor: boolean; monitorFast: boolean; countdown: number; folder: string }
export type Opened = { project: Project; recovered: boolean; micAllowed: boolean; micProblem: string | null }
export type Device = { id: string; name: string; kind: 'builtin' | 'external' | 'interface'; isDefault: boolean }
export type Output = { id: string; name: string; kind: 'headphones' | 'builtin' | 'speaker'; isDefault: boolean }
export type Devices = {
  list: Device[]
  current: string | null
  volume: number | null
  outputs: Output[]
  /** null uses headphones when there are any. */
  output: string | null
}
export type Finished = { project: Project; position: number; warning: string | null }
export type Exported = { path: string; lufs: number | null }

export type Tick = {
  playing: boolean
  recording: boolean
  position: number
  recStart: number
  recLen: number
  mic: number
  voice: number
  output: number
  reduction: number
  underruns: number
  peaksAt: number
  peaks: number[]
  spectrum?: number[]
  noise?: number
}

export type Stopped = {
  reason: 'ended' | 'sectionDone' | 'micLost' | 'outputLost'
  position: number
  project: Project | null
  message: string | null
}

export const call = <T = void>(command: string, args?: Record<string, unknown>) => invoke<T>(command, args)

/** Subscribes to an event from the audio engine and returns the unsubscribe function. */
export function on<T>(event: string, handler: (payload: T) => void): () => void {
  const pending = listen<T>(event, e => handler(e.payload))
  return () => void pending.then(off => off())
}

/** Where a timeline position is in the video file. */
export function toSource(parts: Part[], at: number): { src: number; index: number } {
  let start = 0
  for (let i = 0; i < parts.length; i++) {
    if (at < start + parts[i].len || i === parts.length - 1)
      return { src: parts[i].src + Math.min(parts[i].len, Math.max(0, at - start)), index: i }
    start += parts[i].len
  }
  return { src: at, index: 0 }
}

export const takeName = (id: number) => `Take ${String(id).padStart(2, '0')}`

/** The take a clip was recorded in. */
export const clipTake = (c: Clip) => takeName(Number(/^take-(\d+)/.exec(c.file)?.[1] ?? 0))

/** The part of the timeline that was recorded last, in one go. */
export function lastRecording(clips: Clip[]): { from: number; to: number } | null {
  const number = (c: Clip) => Number(/^take-\d+-(\d+)/.exec(c.file)?.[1] ?? 0)
  const newest = Math.max(0, ...clips.map(number))
  const mine = clips.filter(c => number(c) === newest)
  if (!mine.length) return null
  return { from: Math.min(...mine.map(c => c.start)), to: Math.max(...mine.map(c => c.start + c.len)) }
}
