// What the window shows, and the work behind it.
import AVFoundation
import SwiftUI
import UniformTypeIdentifiers

struct Look {
    var before: [CGImage] = [], after: [CGImage] = []
    var rate = 30.0
    var changed = 0
}

@MainActor
final class Work: ObservableObject {
    static let shared = Work()
    /// how much of the video is tried out
    nonisolated static let sample = 3.0

    @Published var film: Film?
    @Published var look: Look?
    @Published var trying = false
    @Published var saving: Double?
    @Published var saved: (url: URL, count: Count)?
    @Published var trouble: String?
    @Published var at = 0.0
    @Published var protect = false
    @Published var format = Format.h264
    private var task: Task<Void, Never>?

    var busy: Bool { saving != nil }

    func choose() {
        let p = NSOpenPanel()
        p.allowedContentTypes = [.movie, .video]
        if p.runModal() == .OK, let u = p.url { open(u) }
    }

    func open(_ url: URL) {
        guard !busy else { return }
        stop()
        (film, look, saved, trouble, at) = (nil, nil, nil, nil, 0)
        trying = true
        task = Task {
            do {
                let f = try await Film(url)
                try Task.checkCancellation()
                film = f
                try_out()
            } catch is CancellationError {} catch {
                trouble = error.localizedDescription
                trying = false
            }
        }
    }

    /// correct a few seconds and show them
    func try_out() {
        guard let film, !busy else { return }
        task?.cancel()
        trying = true
        saved = nil
        let (from, protect) = (min(at, max(0, film.seconds - Self.sample)), protect)
        task = Task {
            let r = await Self.away { () -> Look in
                var l = Look(rate: film.rate)
                let part = CMTimeRange(start: CMTime(seconds: from, preferredTimescale: 60000), duration: CMTime(seconds: Self.sample, preferredTimescale: 60000))
                let small = Small(film)
                let c = try correct(film, part: part, protect: protect) { was, made, _ in
                    if let a = small.picture(was), let b = small.picture(made) { l.before.append(a); l.after.append(b) }
                }
                l.changed = c.changed
                return l
            }
            guard !Task.isCancelled else { return }
            trying = false
            switch r {
            case .success(let l): look = l
            case .failure(let e): trouble = e.localizedDescription
            }
        }
    }

    func save() {
        guard let film, !busy else { return }
        let p = NSSavePanel()
        let mp4 = film.url.pathExtension.lowercased() == "mp4" && format != .prores
        p.allowedContentTypes = [mp4 ? .mpeg4Movie : .quickTimeMovie]
        p.nameFieldStringValue = film.url.deletingPathExtension().lastPathComponent + "-deflickered"
        p.directoryURL = film.url.deletingLastPathComponent()
        guard p.runModal() == .OK, let target = p.url else { return }
        task?.cancel()
        (saving, saved, trouble, trying) = (0, nil, nil, false)
        let (format, protect) = (format, protect)
        task = Task {
            let r = await Self.away {
                try export(film, to: target, format: format, protect: protect) { v in Task { @MainActor in if self.saving != nil { self.saving = v } } }
            }
            saving = nil
            switch r {
            case .success(let c): saved = (target, c)
            case .failure(is CancellationError): break
            case .failure(let e): trouble = e.localizedDescription
            }
        }
    }

    func stop() { task?.cancel() }

    /// long work, off the main thread, that stops when its task is cancelled
    private nonisolated static func away<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async -> Result<T, Error> {
        let t = Task.detached(priority: .userInitiated) { try work() }
        return await withTaskCancellationHandler { await t.result } onCancel: { t.cancel() }
    }
}

/// small, upright pictures for the preview
private final class Small {
    private let context = CIContext(options: [.cacheIntermediates: false])
    private let turn: CGImagePropertyOrientation
    private let scale: Double
    init(_ film: Film) {
        let angle = (Int((atan2(film.turn.b, film.turn.a) * 180 / .pi).rounded()) + 360) % 360
        turn = [90: .right, 180: .down, 270: .left][angle] ?? .up
        scale = min(1, 960 / Double(max(film.width, film.height)))
    }
    func picture(_ b: CVPixelBuffer) -> CGImage? {
        let i = CIImage(cvPixelBuffer: b).oriented(turn).transformed(by: CGAffineTransform(scaleX: scale, y: scale))
        return context.createCGImage(i, from: i.extent.integral)
    }
}
