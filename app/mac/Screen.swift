import SwiftUI

struct Screen: View {
    @ObservedObject var work: Work
    @State private var over = false

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                if let look = work.look { Compare(look: look).opacity(work.trying ? 0.4 : 1) } else if work.film == nil && !work.trying { Drop { work.choose() } }
                if work.trying { ProgressView("Trying it on a few seconds…").padding(20).background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10)) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color(nsColor: .underPageBackgroundColor))
            .overlay { if over { RoundedRectangle(cornerRadius: 8).strokeBorder(Color.accentColor, lineWidth: 4).padding(4) } }
            if let t = work.trouble {
                Label(t, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange).padding(10).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
            }
            if let film = work.film { Divider(); controls(film).padding(14) }
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let u = urls.first, !work.busy else { return false }
            work.open(u)
            return true
        } isTargeted: { over = $0 }
    }

    @ViewBuilder private func controls(_ film: Film) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(film.url.lastPathComponent).fontWeight(.medium).lineLimit(1).truncationMode(.middle)
                Text(verbatim: "\(film.shown.0)×\(film.shown.1) · \(clock(film.seconds))").foregroundStyle(.secondary)
                Spacer()
                if let l = work.look, !work.trying, l.changed == 0 { Text("No flicker found in this part").foregroundStyle(.secondary) }
            }
            if film.seconds > Work.sample + 1 {
                HStack {
                    Text("Preview from")
                    Slider(value: $work.at, in: 0...(film.seconds - Work.sample)) { moving in if !moving { work.try_out() } }.accessibilityLabel("Preview from")
                    Text(clock(work.at)).monospacedDigit().foregroundStyle(.secondary).frame(width: 52, alignment: .trailing)
                }
            }
            HStack(spacing: 16) {
                Toggle("Protect moving things", isOn: $work.protect)
                    .help("Less smearing of things that move by themselves, but some shade may stay on them")
                    .onChange(of: work.protect) { _ in work.try_out() }
                Picker("Format", selection: $work.format) { ForEach(Format.allCases) { Text($0.rawValue).tag($0) } }.fixedSize()
                Spacer()
                if let v = work.saving {
                    ProgressView(value: v).frame(width: 160)
                    Text(v, format: .percent.precision(.fractionLength(0))).monospacedDigit().frame(width: 40, alignment: .trailing)
                    Button("Stop") { work.stop() }
                } else {
                    if let s = work.saved {
                        Text(s.count.changed == 0 ? "Saved; no flicker found" : "Saved").foregroundStyle(.secondary)
                        Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([s.url]) }
                    }
                    Button("Save…") { work.save() }.keyboardShortcut("s").buttonStyle(.borderedProminent)
                }
            }
        }
    }
}

func clock(_ s: Double) -> String { String(format: "%d:%02d", Int(s) / 60, Int(s) % 60) }

private struct Drop: View {
    let choose: () -> Void
    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "film").font(.system(size: 46)).foregroundStyle(.secondary)
            Text("Drop a video here").font(.title2)
            Text("Removes LED flicker and rolling bands. Your video stays on this Mac.").foregroundStyle(.secondary)
            Button("Choose…", action: choose)
        }
    }
}

/// both versions playing in step; the line between them can be dragged
private struct Compare: View {
    let look: Look
    @State private var split = 0.5
    @State private var playing = true
    @State private var held = 0
    @State private var began = Date()

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / look.rate, paused: !playing)) { t in
            let n = look.before.count
            let i = n == 0 ? 0 : playing ? (held + Int(max(0, t.date.timeIntervalSince(began)) * look.rate)) % n : held % n
            GeometryReader { g in
                if n > 0 {
                    let a = look.before[i], b = look.after[i]
                    let k = min(g.size.width / Double(a.width), g.size.height / Double(a.height))
                    let r = CGRect(x: (g.size.width - k * Double(a.width)) / 2, y: (g.size.height - k * Double(a.height)) / 2, width: k * Double(a.width), height: k * Double(a.height))
                    let x = r.minX + split * r.width
                    Canvas { c, _ in
                        c.draw(Image(decorative: b, scale: 1), in: r)
                        c.clip(to: Path(CGRect(x: r.minX, y: r.minY, width: x - r.minX, height: r.height)))
                        c.draw(Image(decorative: a, scale: 1), in: r)
                    }
                    Rectangle().fill(.white).frame(width: 2, height: r.height).shadow(radius: 2).position(x: x, y: r.midY)
                    Image(systemName: "arrow.left.and.right.circle.fill").font(.system(size: 26)).foregroundStyle(.white, .black.opacity(0.6)).position(x: x, y: r.midY)
                    if split > 0.12 { tag("Before").position(x: r.minX + 40, y: r.minY + 20) }
                    if split < 0.88 { tag("After").position(x: r.maxX - 36, y: r.minY + 20) }
                    Color.clear.contentShape(Rectangle())
                        .gesture(DragGesture(minimumDistance: 0).onChanged { split = min(1, max(0, ($0.location.x - r.minX) / r.width)) })
                        .accessibilityElement().accessibilityLabel("Before and after").accessibilityValue("\(Int(split * 100)) percent before")
                        .accessibilityAdjustableAction { split = min(1, max(0, split + ($0 == .increment ? 0.1 : -0.1))) }
                    Button { if playing { held = i } else { began = t.date }; playing.toggle() } label: { Image(systemName: playing ? "pause.fill" : "play.fill").frame(width: 18, height: 18) }
                        .keyboardShortcut(.space, modifiers: []).accessibilityLabel(playing ? "Pause" : "Play")
                        .position(x: r.midX, y: r.maxY - 22)
                }
            }
        }
    }
    private func tag(_ s: String) -> some View { Text(s).font(.caption.weight(.medium)).foregroundStyle(.white).padding(.horizontal, 8).padding(.vertical, 3).background(.black.opacity(0.55), in: Capsule()) }
}
