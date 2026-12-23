// Reads a video, corrects it and writes it, with the frameworks of macOS.
import AVFoundation
import CoreImage
import VideoToolbox

struct Trouble: LocalizedError {
    let errorDescription: String?
    init(_ why: String) { errorDescription = why }
}

enum Format: String, CaseIterable, Identifiable {
    case h264 = "H.264", hevc = "HEVC", prores = "ProRes"
    var id: Self { self }
}

/// what is known about a video before it is worked on
struct Film {
    let url: URL
    let asset: AVURLAsset
    let video: AVAssetTrack
    let audio: AVAssetTrack?
    let seconds: Double
    let rate: Double
    let bits: Double
    let turn: CGAffineTransform
    /// nil for ordinary video; otherwise whether it is PQ, not HLG
    let hdr: Bool?
    /// even numbers, because most formats need them
    let width: Int
    let height: Int

    /// as it is shown, which for a phone held upright is not as it is stored
    var shown: (Int, Int) { abs(turn.b) > 0.5 ? (height, width) : (width, height) }

    init(_ url: URL) async throws {
        self.url = url
        asset = AVURLAsset(url: url, options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
        let tracks: [AVAssetTrack]
        do { tracks = try await asset.loadTracks(withMediaType: .video) } catch {
            throw Trouble("“\(url.lastPathComponent)” could not be opened. macOS reads .mov and .mp4 files; for others, use the deflickerfy command.")
        }
        guard let v = tracks.first else { throw Trouble("There is no video in “\(url.lastPathComponent)”.") }
        video = v
        audio = try await asset.loadTracks(withMediaType: .audio).first
        let (size, t, r, b) = try await v.load(.naturalSize, .preferredTransform, .nominalFrameRate, .estimatedDataRate)
        seconds = try await asset.load(.duration).seconds
        turn = t
        let kind = try await v.load(.formatDescriptions).first
        let light = kind.flatMap { CMFormatDescriptionGetExtension($0, extensionKey: kCMFormatDescriptionExtension_TransferFunction) } as? String
        let pq = kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ as String, hlg = kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG as String
        hdr = light == pq ? true : light == hlg ? false : nil
        rate = r > 0 ? Double(r) : 30
        bits = Double(b)
        width = Int(size.width) & ~1
        height = Int(size.height) & ~1
        guard (64...8192).contains(width), (64...8192).contains(height) else {
            throw Trouble("This video is \(width)x\(height). Sizes from 64 to 8192 work.")
        }
    }
}

/// frames of a part of a video, one after another, in ordinary (Rec. 709) colours
private final class Source {
    private let reader: AVAssetReader
    private let out: AVAssetReaderTrackOutput
    private let hdr: OpaquePointer?
    private let pool: CVPixelBufferPool
    init(_ film: Film, _ part: CMTimeRange?) throws {
        hdr = film.hdr.map { df_hdr_new($0) }
        pool = frames(film)
        reader = try AVAssetReader(asset: film.asset)
        out = AVAssetReaderTrackOutput(track: film.video, outputSettings: hdr != nil ? [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_64RGBALE] : [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            AVVideoColorPropertiesKey: colours,
        ])
        out.alwaysCopiesSampleData = false
        if let part { reader.timeRange = part }
        reader.add(out)
        guard reader.startReading() else { throw reader.error ?? Trouble("The video could not be read.") }
    }
    func next() throws -> (CVPixelBuffer, CMTime)? {
        while let s = out.copyNextSampleBuffer() {
            if let b = CMSampleBufferGetImageBuffer(s) { return (try ordinary(b), CMSampleBufferGetPresentationTimeStamp(s)) }
        }
        if reader.status == .failed { throw reader.error ?? Trouble("The video could not be read to the end.") }
        return nil
    }
    /// HDR frames are made ordinary the way the command does it, because macOS would make them too dark
    private func ordinary(_ b: CVPixelBuffer) throws -> CVPixelBuffer {
        guard let hdr else { return b }
        let o = try frame(pool)
        CVPixelBufferLockBaseAddress(b, .readOnly)
        CVPixelBufferLockBaseAddress(o, [])
        df_hdr_frame(hdr, CVPixelBufferGetBaseAddress(b)!.assumingMemoryBound(to: UInt8.self), CVPixelBufferGetBytesPerRow(b),
                     CVPixelBufferGetBaseAddress(o)!.assumingMemoryBound(to: UInt8.self), CVPixelBufferGetBytesPerRow(o), CVPixelBufferGetWidth(o), CVPixelBufferGetHeight(o))
        CVPixelBufferUnlockBaseAddress(o, [])
        CVPixelBufferUnlockBaseAddress(b, .readOnly)
        return o
    }
    deinit {
        reader.cancelReading()
        if let hdr { df_hdr_free(hdr) }
    }
}

private let colours = [
    AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
    AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
    AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
]

/// room for frames, used again and again
private func frames(_ film: Film) -> CVPixelBufferPool {
    var pool: CVPixelBufferPool?
    CVPixelBufferPoolCreate(nil, nil, [
        kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey: film.width, kCVPixelBufferHeightKey: film.height,
        kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
    ] as CFDictionary, &pool)
    return pool!
}
private func frame(_ pool: CVPixelBufferPool) throws -> CVPixelBuffer {
    var b: CVPixelBuffer?
    CVPixelBufferPoolCreatePixelBuffer(nil, pool, &b)
    guard let b else { throw Trouble("There is not enough memory.") }
    for (k, v) in colourTags { CVBufferSetAttachment(b, k, v, .shouldPropagate) }
    return b
}

private final class Held {
    var frames: [(CVPixelBuffer, CMTime)] = []
    var first = 0
    var source: Source?
    var error: Error?
}

struct Count { var frames = 0, changed = 0 }

/// Corrects a part of a video, or all of it.  each: the original, the result and when it is shown.  Runs on the thread that calls it.
func correct(_ film: Film, part: CMTimeRange? = nil, protect: Bool, each: (CVPixelBuffer, CVPixelBuffer, CMTime) throws -> Void) throws -> Count {
    var why = [CChar](repeating: 0, count: 400)
    guard let engine = df_new(film.width, film.height, protect, &why, why.count) else { throw Trouble(String(cString: why)) }
    defer { df_free(engine) }
    // read twice: once ahead, to learn how the light behaves, and once behind, to correct the frames
    let ahead = try Source(film, part)
    let held = Held()
    held.source = try Source(film, part)
    let pool = frames(film)
    var count = Count(), seen = 0, ended = false

    let get: DfGet = { context, frame, stride in
        let held = Unmanaged<Held>.fromOpaque(context!).takeUnretainedValue()
        do {
            while held.first + held.frames.count <= frame, let f = try held.source?.next() {
                CVPixelBufferLockBaseAddress(f.0, .readOnly)
                held.frames.append(f)
            }
        } catch { held.error = error }
        let f = held.frames[min(frame - held.first, held.frames.count - 1)].0
        stride.pointee = CVPixelBufferGetBytesPerRow(f)
        return UnsafePointer(CVPixelBufferGetBaseAddress(f)!.assumingMemoryBound(to: UInt8.self))
    }
    func let_go(_ keep: Int) {
        while held.first < keep, !held.frames.isEmpty {
            CVPixelBufferUnlockBaseAddress(held.frames.removeFirst().0, .readOnly)
            held.first += 1
        }
    }
    defer { let_go(.max) }

    while !ended {
        try autoreleasepool {
            if let (b, _) = try ahead.next() {
                CVPixelBufferLockBaseAddress(b, .readOnly)
                df_look(engine, CVPixelBufferGetBaseAddress(b)!.assumingMemoryBound(to: UInt8.self), CVPixelBufferGetBytesPerRow(b))
                CVPixelBufferUnlockBaseAddress(b, .readOnly)
                seen += 1
            } else {
                df_end(engine)
                ended = true
            }
        }
        repeat {
            while count.frames < min(df_ready(engine), seen) {
                try autoreleasepool {
                    let made = try frame(pool)
                    CVPixelBufferLockBaseAddress(made, [])
                    let changed = df_make(engine, count.frames, get, Unmanaged.passUnretained(held).toOpaque(),
                                          CVPixelBufferGetBaseAddress(made)!.assumingMemoryBound(to: UInt8.self), CVPixelBufferGetBytesPerRow(made))
                    CVPixelBufferUnlockBaseAddress(made, [])
                    if let e = held.error { throw e }
                    guard count.frames - held.first < held.frames.count else { throw Trouble("The video could not be read a second time.") }
                    let (was, time) = held.frames[count.frames - held.first]
                    try each(was, made, time)
                    count.changed += changed ? 1 : 0
                    count.frames += 1
                    let_go(count.frames - 8)
                }
            }
            try Task.checkCancellation()
        } while df_step(engine)
    }
    guard count.frames > 0 else { throw Trouble("No frames could be read.") }
    return count
}

private let colourTags: [(CFString, CFString)] = [
    (kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2),
    (kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2),
    (kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2),
]

/// Corrects a whole video and writes it.  Nothing is left behind when it fails or is stopped.
func export(_ film: Film, to target: URL, format: Format, protect: Bool, progress: @escaping (Double) -> Void) throws -> Count {
    guard target.standardizedFileURL != film.url.standardizedFileURL else { throw Trouble("The result cannot replace the original. Choose another name.") }
    let movie = target.pathExtension.lowercased() != "mp4"
    if format == .prores && !movie { throw Trouble("ProRes video goes in a .mov file.") }
    let partial = target.deletingPathExtension().appendingPathExtension("partial.\(target.pathExtension)")
    try? FileManager.default.removeItem(at: partial)
    var finished = false
    defer { if !finished { try? FileManager.default.removeItem(at: partial) } }

    let writer = try AVAssetWriter(outputURL: partial, fileType: movie ? .mov : .mp4)
    var settings: [String: Any] = [AVVideoWidthKey: film.width, AVVideoHeightKey: film.height, AVVideoColorPropertiesKey: colours]
    let need = max(1.5 * film.bits, 0.2 * Double(film.width * film.height) * film.rate)
    switch format {
    case .h264:
        settings[AVVideoCodecKey] = AVVideoCodecType.h264
        settings[AVVideoCompressionPropertiesKey] = [AVVideoAverageBitRateKey: need, AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel]
    case .hevc:
        settings[AVVideoCodecKey] = AVVideoCodecType.hevc
        settings[AVVideoCompressionPropertiesKey] = [AVVideoAverageBitRateKey: 0.7 * need]
    case .prores: settings[AVVideoCodecKey] = AVVideoCodecType.proRes422
    }
    let video = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
    video.transform = film.turn
    video.expectsMediaDataInRealTime = false
    let frames = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: video, sourcePixelBufferAttributes: nil)
    writer.add(video)

    // sound: copied as it is into .mov; made AAC for .mp4
    let sound = try film.audio.map { try Sound($0, film, copy: movie) }
    if let sound { writer.add(sound.input) }
    guard writer.startWriting() else { throw writer.error ?? Trouble("The result could not be written.") }
    writer.startSession(atSourceTime: .zero)
    let copied = DispatchGroup()
    sound?.start(copied)
    do {
        let count = try correct(film, protect: protect) { _, made, time in
            while !video.isReadyForMoreMediaData {
                guard writer.status == .writing else { throw writer.error ?? Trouble("The result could not be written.") }
                try Task.checkCancellation()
                Thread.sleep(forTimeInterval: 0.002)
            }
            guard frames.append(made, withPresentationTime: time) else { throw writer.error ?? Trouble("The result could not be written.") }
            progress(min(1, time.seconds / max(film.seconds, 0.001)))
        }
        video.markAsFinished()
        copied.wait()
        let done = DispatchSemaphore(value: 0)
        writer.finishWriting { done.signal() }
        done.wait()
        guard writer.status == .completed else { throw writer.error ?? Trouble("The result could not be written.") }
        _ = try FileManager.default.replaceItemAt(target, withItemAt: partial)
        finished = true
        return count
    } catch {
        sound?.stop()
        writer.cancelWriting()
        throw error
    }
}

private final class Sound: @unchecked Sendable {
    let input: AVAssetWriterInput
    private let reader: AVAssetReader
    private let out: AVAssetReaderTrackOutput
    private let queue = DispatchQueue(label: "sound")
    private var group: DispatchGroup?

    init(_ track: AVAssetTrack, _ film: Film, copy: Bool) throws {
        reader = try AVAssetReader(asset: film.asset)
        out = AVAssetReaderTrackOutput(track: track, outputSettings: copy ? nil : [AVFormatIDKey: kAudioFormatLinearPCM])
        reader.add(out)
        let kind = track.formatDescriptions.first.map { $0 as! CMFormatDescription }
        if copy {
            input = AVAssetWriterInput(mediaType: .audio, outputSettings: nil, sourceFormatHint: kind)
        } else {
            let was = kind.flatMap { CMAudioFormatDescriptionGetStreamBasicDescription($0)?.pointee }
            let channels = min(2, max(1, Int(was?.mChannelsPerFrame ?? 2)))
            input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
                AVFormatIDKey: kAudioFormatMPEG4AAC, AVNumberOfChannelsKey: channels, AVSampleRateKey: min(48000, was?.mSampleRate ?? 48000), AVEncoderBitRateKey: 96000 * channels,
            ])
        }
        input.expectsMediaDataInRealTime = false
    }
    func start(_ group: DispatchGroup) {
        self.group = group
        group.enter()
        reader.startReading()
        input.requestMediaDataWhenReady(on: queue) { [self] in
            while input.isReadyForMoreMediaData {
                guard let s = out.copyNextSampleBuffer(), input.append(s) else { return end() }
            }
        }
    }
    private func end() {
        guard let g = group else { return }
        group = nil
        input.markAsFinished()
        g.leave()
    }
    func stop() { queue.sync { end() } }
}
