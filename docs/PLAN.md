# VoiceMe: product and technical plan

Status: design approved 2026-12-25. The Mac app is built; see section 5 for what is left.
Facts about third-party projects were checked on 2026-12-25.

## 1. What it does

| Mode | Summary |
|---|---|
| Voice Recording | Record audio from a built-in or external microphone with live filters. |
| Voice Over | Import a video and narrate while it plays. Pause, then continue from the same point. |

### Client decisions (2026-12-25)

- Mac first. The design must be uniform, professional and production quality.
- Black macOS look (dark mode). Design: `docs/design/mac-01` to `mac-08`, approved.
- One workspace. Microphone, input level, effects, recording and editing are all on the same page, using sidebars.
  Only naming/starting a project is a separate page.
- Every effect can be adjusted by hand (compressor, noise suppression and all others), not only through presets.
- A "Mac input volume" slider (0-100%) sits directly below the input level meter. It controls the macOS input volume
  of the selected microphone (CoreAudio device volume), so it stays in step with System Settings. It is separate from
  the Input Gain effect. Some audio interfaces do not offer this control; then the slider is disabled with a note to
  use the knob on the device.

- **Preview** plays only the most recent recording (the part since the last pause), in both modes.
- **Editing the video:** Cut removes a part of the video together with its voice, so both stay in step. Trim, Split,
  Fade and Delete voice (keeps the video) are also there. The imported file itself is never changed.
- **Record and Edit views** for voice recordings, on the same page. Edit opens a timeline where blocks from any take can
  be moved, trimmed at their edges, split, duplicated, faded and given their own volume. Long pauses can be removed in
  one step. The effects apply to the whole edit. The takes themselves stay as recorded.
- **Devices:** the MacBook's own microphone is the default input, external microphones can be chosen, and headphones are
  the default output. Virtual devices such as BlackHole are never listed or used.

### Refinements to the original idea

1. **Keep two versions of every take.** The untouched microphone signal is saved, and filters are stored as
   settings. A bad filter setting never ruins a take, and Original/Processed can be compared at any time.
2. **Punch-in.** Re-record one sentence without redoing the rest. A short pre-roll plays first.
3. **Ducking.** The original video audio can be kept, lowered under the voice, or muted.
4. **Mic check, inside the workspace sidebar.** Speak, then stay quiet for a few seconds. The app measures level and room noise and suggests
   gain, gate and noise settings.
5. **Presets first, details on demand.** One click for a good sound, full controls for each filter underneath.
6. **Crash safety.** Audio is written to disk continuously, so a crash loses at most the last moment.

## 2. Voice chain

Input Gain > High-pass > Noise Suppression > Noise Gate > Equalizer > Compressor > De-esser > Limiter

- Noise is removed before the compressor, because a compressor would make remaining noise louder.
- The limiter is last, so nothing after it can clip.
- Each stage can be switched off. The same code runs live, in the editor and on export.

**Noise suppression** uses DPDFNet, a small neural network that keeps speech and removes everything else: mouse
clicks, typing, traffic, breaths and fans. It runs inside the Rust engine at 48 kHz, live, in playback and on export.
It replaced RNNoise in December 2026, which mostly removed steady sounds. In our test with 13 real noises the loudest
moments drop by 34 to 91 dB, where RNNoise reached 2 to 47 dB. A barking dog is the exception, with 12 dB.

- The model treats every voice as speech. A second step, **Background voices**, lowers speech that is much quieter
  than the main speaker. It works in the pauses only and cannot separate two people who talk at the same time.
- It needs 60 ms, so the effects run on their own thread and never touch the recording. Monitoring offers **Clean**
  (same sound as the recording) or **Fast** (RNNoise, about 20 ms).
- It uses about 13 % of one processor core at full speed, and only runs during playback, export and Clean monitoring.
  While recording without monitoring, the meters use the light RNNoise path. The take is cleaned when it is played.
- It runs on the CPU on purpose. Through Core ML with the GPU or Neural Engine allowed (Apple M2, December 2026), a
  step took 3.8 ms against 3.5 ms on the CPU, and processor use did not go down: the model is small and must answer
  every 10 ms.

## 3. Tech stack

| Part | Choice | Reason |
|---|---|---|
| App shell | Tauri 2 (stable; v3 is still alpha) | Small app, and the audio engine lives in the same Rust process. |
| Interface | React, TypeScript, canvas/WebGL for waveforms and meters | Fast to build, and the approved mockups are already HTML/CSS. |
| Audio engine | Rust with `cpal` | CoreAudio on macOS, WASAPI on Windows, optional ASIO for audio interfaces. |
| Filters | Own Rust DSP code | Small, testable, no licence cost. |
| Noise suppression | DPDFNet by Ceva (Apache 2.0) through `tract`; RNNoise (BSD-3) for fast monitoring | Free for commercial use, pure Rust, nothing to install. |
| Video import/export | Small Swift helper using Apple's AVFoundation | No FFmpeg to ship or license. Reads what the Mac reads (MP4, MOV, ProRes); WebM is refused with a message. |
| MP3 export | LAME (LGPL) in its own helper program | Kept separate, so its licence does not reach the app. |
| Project file | Folder with JSON plus WAV files | Easy to back up and recover. |

Audio never passes through the web interface. The interface only sends commands and receives meter values.

### Alternatives considered

- **Electron:** same browser engine on every OS, so video playback is more predictable. Larger app, and the audio
  engine needs an extra native bridge. Not needed: Tauri passed the video test in step 1.
- **JUCE (C++):** the strongest audio framework. Needs AGPLv3 or a commercial licence (free up to $20,000 revenue,
  then from $40 per user per month), and the interface takes longer to build.
- **Browser audio only:** rejected. Too little control over devices, delay and dropouts.

## 4. Main risks

| Risk | Plan |
|---|---|
| Seeking in long videos can hang through Tauri's file protocol (reported by a third party) | Solved with our own `media:` protocol. A 40-minute, 1.8 GB video seeks in about 30 ms. |
| Voice drifts from video, since microphone and speakers can run on different clocks | The audio engine is the master clock. Measure delay per device and correct drift. |
| Speakers leak into the microphone | Headphone hint, and the video is muted when speakers are used without headphones. |
| Built-in microphone and speaker delay is taken from Apple's figures | Tested with a digital loopback only. Check with real devices. |
| Bluetooth microphones: low quality and long delay | Not handled yet: detect and warn. |

## 5. Progress

1. **Risk test:** done. 25 pause/continue cycles in a digital loopback: 0.00 ms error, no dropouts.
2. **Voice Recording:** done.
3. **Voice chain:** done.
4. **Voice Over:** done.
5. **Editor and export:** done (WAV, MP3, M4A, MP4).
6. **Release:** automatic from `main`, see section 6. Signing with an Apple Developer account is open. Windows comes after.

## 6. Building

Needs Rust, Node and the Xcode Command Line Tools.

- `npm run app` starts a development build.
- `npm run bundle` makes `target/release/bundle/macos/VoiceMe.app`.
- `npm test` runs the engine tests.

### Releases

`.github/workflows/release.yml` runs on every push to `main`. It tests the engine and builds `VoiceMe.dmg` side by side, then publishes it
as release `v0.1.<run number>`. The first two numbers come from `src-tauri/tauri.conf.json`. A push that only
touches `site/`, `docs/` or Markdown files shows a check, but makes no release. `.github/workflows/pages.yml` publishes `site/`.
When GitHub has no free Mac and drops the job, `.github/workflows/retry.yml` starts it again, up to four times.

Until the app is signed with an Apple Developer account, macOS warns on the first start. To sign and notarise it, add
these repository secrets: `APPLE_CERTIFICATE` (the .p12 file as Base64), `APPLE_CERTIFICATE_PASSWORD`,
`APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password) and `APPLE_TEAM_ID`.
