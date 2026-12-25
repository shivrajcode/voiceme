// voiceme-media: reads and writes video with the Mac's own media framework.
//
//   voiceme-media probe <video>
//   voiceme-media audio <video> <out.wav>         48 kHz stereo, starts at video time zero
//   voiceme-media aac   <in.wav> <out.m4a>
//   voiceme-media mux   <video> <mix.wav> <out.mp4> [start:length ...]
//                       pieces of the video to keep, in samples at 48 kHz
//
// Prints "progress 0.5" lines, and one JSON line for probe. Errors go to stderr.

import AVFoundation
import Foundation

struct Failure: Error { let text: String }

func progress(_ value: Double) {
    print("progress \(min(1, max(0, value)))")
    fflush(stdout)
}

func seconds(_ t: CMTime) -> Double { t.isNumeric ? t.seconds : 0 }

let unsupported = Failure(text: "This video type is not supported. Use an MP4 or MOV file.")

func probe(_ url: URL) async throws {
    let asset = AVURLAsset(url: url)
    guard let readable = try? await asset.load(.isReadable), readable, try await asset.load(.isPlayable),
        let track = try await asset.loadTracks(withMediaType: .video).first
    else { throw unsupported }
    if try await asset.load(.hasProtectedContent) {
        throw Failure(text: "This video is copy protected and cannot be used.")
    }
    let (size, transform) = try await track.load(.naturalSize, .preferredTransform)
    let shown = size.applying(transform)
    let duration = seconds(try await asset.load(.duration))
    if duration <= 0 { throw unsupported }
    let info: [String: Any] = [
        "duration": duration,
        "width": Int(abs(shown.width).rounded()),
        "height": Int(abs(shown.height).rounded()),
        "hasAudio": try await !asset.loadTracks(withMediaType: .audio).isEmpty,
    ]
    print(String(data: try JSONSerialization.data(withJSONObject: info), encoding: .utf8)!)
}

/// A plain 16-bit WAV writer. The header is completed at the end.
final class Wav {
    let file: FileHandle
    var bytes = 0

    init(_ url: URL) throws {
        FileManager.default.createFile(atPath: url.path, contents: nil)
        file = try FileHandle(forWritingTo: url)
        try file.write(contentsOf: header())
    }

    func header() -> Data {
        var d = Data()
        func u32(_ v: Int) { withUnsafeBytes(of: UInt32(clamping: v).littleEndian) { d.append(contentsOf: $0) } }
        func u16(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        d.append(contentsOf: Array("RIFF".utf8)); u32(36 + bytes)
        d.append(contentsOf: Array("WAVEfmt ".utf8)); u32(16)
        u16(1); u16(2); u32(48000); u32(48000 * 4); u16(4); u16(16)
        d.append(contentsOf: Array("data".utf8)); u32(bytes)
        return d
    }

    func write(_ d: Data) throws { try file.write(contentsOf: d); bytes += d.count }

    func silence(until frame: Int) throws {
        while bytes / 4 < frame {
            try write(Data(count: min(frame - bytes / 4, 48000) * 4))
        }
    }

    func finish() throws {
        try file.seek(toOffset: 0)
        try file.write(contentsOf: header())
        try file.close()
    }
}

nonisolated(unsafe) let pcm: [String: Any] = [
    AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48000, AVNumberOfChannelsKey: 2,
    AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false,
    AVLinearPCMIsNonInterleaved: false,
]

func extractAudio(_ url: URL, _ out: URL) async throws {
    let asset = AVURLAsset(url: url)
    let tracks = try await asset.loadTracks(withMediaType: .audio)
    let total = seconds(try await asset.load(.duration))
    let reader = try AVAssetReader(asset: asset)
    // Mixes all sound tracks and honours their place on the video's timeline.
    let output = AVAssetReaderAudioMixOutput(audioTracks: tracks, audioSettings: pcm)
    output.alwaysCopiesSampleData = false
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? Failure(text: "The video's sound could not be read.") }
    let wav = try Wav(out)
    var shown = 0.0
    while let sample = output.copyNextSampleBuffer() {
        guard let block = CMSampleBufferGetDataBuffer(sample) else { continue }
        let at = Int((seconds(CMSampleBufferGetPresentationTimeStamp(sample)) * 48000).rounded())
        try wav.silence(until: at)
        var data = Data(count: CMBlockBufferGetDataLength(block))
        let size = data.count
        let status = data.withUnsafeMutableBytes {
            CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: size, destination: $0.baseAddress!)
        }
        guard status == kCMBlockBufferNoErr else { throw Failure(text: "The video's sound could not be read.") }
        // Drop what lies before zero or overlaps the previous part.
        let skip = max(0, wav.bytes / 4 - at) * 4
        if skip < data.count { try wav.write(data.dropFirst(skip)) }
        let now = Double(at) / 48000
        if now - shown > 5 { shown = now; progress(now / max(total, 1)) }
    }
    if reader.status == .failed { throw reader.error ?? Failure(text: "The video's sound could not be read.") }
    try wav.finish()
}

let unwritable = Failure(text: "The file could not be written.")

func soundInput(channels: Int) -> AVAssetWriterInput {
    AVAssetWriterInput(
        mediaType: .audio,
        outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48000, AVNumberOfChannelsKey: channels,
            AVEncoderBitRateKey: channels == 1 ? 128_000 : 256_000,
        ])
}

/// Reads one sound track as plain samples.
func soundOutput(_ track: AVAssetTrack) -> AVAssetReaderTrackOutput {
    AVAssetReaderTrackOutput(
        track: track,
        outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false,
        ])
}

/// Copies every source into its writer input, side by side, until all are done.
/// AVAssetWriter is used on purpose. AVAudioFile and AVAssetExportSession do not
/// store the AAC start-up delay as an edit list, so players other than Apple's
/// would play the voice 44 ms late.
func copy(
    _ pairs: [(AVAssetReader, AVAssetReaderOutput, AVAssetWriterInput)], to writer: AVAssetWriter, length: Double,
    report: @escaping (Double) -> Void
) async throws {
    writer.shouldOptimizeForNetworkUse = true
    for (reader, output, input) in pairs {
        input.expectsMediaDataInRealTime = false
        guard reader.canAdd(output), writer.canAdd(input) else { throw unwritable }
        reader.add(output)
        writer.add(input)
    }
    guard writer.startWriting() else { throw writer.error ?? unwritable }
    writer.startSession(atSourceTime: .zero)
    for (reader, _, _) in pairs {
        guard reader.startReading() else { throw reader.error ?? unwritable }
    }
    var open = Array(pairs.indices)
    var done = pairs.map { _ in 0.0 }
    while !open.isEmpty {
        var idle = true
        for i in open where pairs[i].2.isReadyForMoreMediaData {
            idle = false
            guard let sample = pairs[i].1.copyNextSampleBuffer() else {
                if let e = pairs[i].0.error { throw e }
                pairs[i].2.markAsFinished()
                open.removeAll { $0 == i }
                done[i] = length
                continue
            }
            guard pairs[i].2.append(sample) else { throw writer.error ?? unwritable }
            done[i] = max(done[i], seconds(CMSampleBufferGetPresentationTimeStamp(sample)))
        }
        if writer.status == .failed { throw writer.error ?? unwritable }
        if idle {
            report(done.min()! / max(length, 0.001))
            try await Task.sleep(nanoseconds: 2_000_000)
        }
    }
    writer.endSession(atSourceTime: CMTime(seconds: length, preferredTimescale: 48000))
    await writer.finishWriting()
    if writer.status != .completed { throw writer.error ?? unwritable }
}

func encodeAAC(_ input: URL, _ out: URL) async throws {
    let asset = AVURLAsset(url: input)
    guard let track = try await asset.loadTracks(withMediaType: .audio).first else { throw unwritable }
    let channels = try await track.load(.formatDescriptions).first?.audioStreamBasicDescription?.mChannelsPerFrame ?? 2
    try? FileManager.default.removeItem(at: out)
    try await copy(
        [(try AVAssetReader(asset: asset), soundOutput(track), soundInput(channels: Int(channels)))],
        to: try AVAssetWriter(outputURL: out, fileType: .m4a),
        length: seconds(try await asset.load(.duration)), report: progress)
}

/// Codecs that every MP4 player can show. Others are converted.
let portable: Set<FourCharCode> = [
    kCMVideoCodecType_H264, kCMVideoCodecType_HEVC, FourCharCode(0x6865_7631) /* hev1 */, kCMVideoCodecType_MPEG4Video,
]

func mux(_ video: URL, _ audio: URL, _ out: URL, _ parts: [(Int64, Int64)]) async throws {
    let precise = [AVURLAssetPreferPreciseDurationAndTimingKey: true]
    let source = AVURLAsset(url: video, options: precise)
    let sound = AVURLAsset(url: audio, options: precise)
    guard var v = try await source.loadTracks(withMediaType: .video).first,
        let a = try await sound.loadTracks(withMediaType: .audio).first
    else { throw Failure(text: "The video could not be read.") }
    let full = try await source.load(.duration)
    var length = seconds(full)
    let (transform, formats, size, rate, bits) = try await v.load(
        .preferredTransform, .formatDescriptions, .naturalSize, .nominalFrameRate, .estimatedDataRate)

    // A cut can fall between key frames, so a cut video has to be encoded anew.
    let samples = parts.reduce(0) { $0 + $1.1 }
    let whole = parts.isEmpty || (parts[0].0 == 0 && Double(samples) / 48000 > length - 0.01)
    var picked: AVAsset = source
    if !whole {
        let edited = AVMutableComposition()
        guard let track = edited.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { throw unwritable }
        var at = CMTime.zero
        for (start, len) in parts {
            let duration = CMTime(value: len, timescale: 48000)
            try track.insertTimeRange(CMTimeRange(start: CMTime(value: start, timescale: 48000), duration: duration), of: v, at: at)
            at = at + duration
        }
        length = Double(samples) / 48000
        picked = edited
        v = track
    }

    // Copy the picture without loss whenever MP4 can hold it.
    let codec = formats.first?.mediaSubType.rawValue
    if whole, formats.count == 1, let codec, portable.contains(codec) {
        let picture = AVAssetWriterInput(mediaType: .video, outputSettings: nil, sourceFormatHint: formats[0])
        picture.transform = transform
        do {
            try? FileManager.default.removeItem(at: out)
            try await copy(
                [
                    (try AVAssetReader(asset: source), AVAssetReaderTrackOutput(track: v, outputSettings: nil), picture),
                    (try AVAssetReader(asset: sound), soundOutput(a), soundInput(channels: 2)),
                ], to: try AVAssetWriter(outputURL: out, fileType: .mp4), length: length, report: progress)
            return
        } catch { progress(0) }
    }
    let picture = AVAssetWriterInput(
        mediaType: .video,
        outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: Int(size.width) / 2 * 2,
            AVVideoHeightKey: Int(size.height) / 2 * 2,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: max(
                    Int(size.width * size.height * CGFloat(rate > 0 ? rate : 30) * 0.12), min(Int(Double(bits) * 1.2), 80_000_000))
            ],
        ])
    picture.transform = transform
    let frames = AVAssetReaderTrackOutput(
        track: v,
        outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange])
    try? FileManager.default.removeItem(at: out)
    try await copy(
        [
            (try AVAssetReader(asset: picked), frames, picture),
            (try AVAssetReader(asset: sound), soundOutput(a), soundInput(channels: 2)),
        ], to: try AVAssetWriter(outputURL: out, fileType: .mp4), length: length, report: progress)
}

// Stop when the app that started this helper is gone.
let parent = getppid()
let watchdog = DispatchSource.makeTimerSource(queue: .global())
watchdog.schedule(deadline: .now() + 1, repeating: 1)
watchdog.setEventHandler { if getppid() != parent { exit(2) } }
watchdog.resume()

let args = Array(CommandLine.arguments.dropFirst())
let files = args.dropFirst().prefix(3).map { URL(fileURLWithPath: $0) }
let parts: [(Int64, Int64)] = args.dropFirst(4).compactMap {
    let n = $0.split(separator: ":").compactMap { Int64($0) }
    return n.count == 2 && n[0] >= 0 && n[1] > 0 ? (n[0], n[1]) : nil
}
do {
    switch (args.first, files.count) {
    case ("probe", 1): try await probe(files[0])
    case ("audio", 2): try await extractAudio(files[0], files[1])
    case ("aac", 2): try await encodeAAC(files[0], files[1])
    case ("mux", 3): try await mux(files[0], files[1], files[2], parts)
    default: throw Failure(text: "usage: voiceme-media probe|audio|aac|mux ...")
    }
} catch {
    let text = (error as? Failure)?.text ?? error.localizedDescription
    FileHandle.standardError.write((text + "\n").data(using: .utf8)!)
    exit(1)
}
