import SwiftUI

@main
enum Main {
    static func main() async {
        // Deflickerfy --export in.mov out.mov [h264|hevc|prores] [--protect]: the same work without a window, for the tests
        let words = CommandLine.arguments
        guard let at = words.firstIndex(of: "--export"), words.count > at + 2 else { return await MainActor.run { DeflickerfyApp.main() } }
        do {
            let film = try await Film(URL(fileURLWithPath: words[at + 1]))
            let format = Format.allCases.first { "\($0)" == words.dropFirst(at + 3).first } ?? .h264
            let n = try export(film, to: URL(fileURLWithPath: words[at + 2]), format: format, protect: words.contains("--protect")) { _ in }
            print("\(n.changed) of \(n.frames) frames corrected")
        } catch {
            FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            exit(1)
        }
    }
}

struct DeflickerfyApp: App {
    @NSApplicationDelegateAdaptor(Delegate.self) private var delegate
    @StateObject private var work = Work.shared
    var body: some Scene {
        Window("Deflickerfy", id: "main") { Screen(work: work).frame(minWidth: 720, minHeight: 520) }
            .commands {
                CommandGroup(replacing: .newItem) { Button("Open Video…") { work.choose() }.keyboardShortcut("o").disabled(work.busy) }
                CommandGroup(replacing: .help) { Link("Deflickerfy Help", destination: URL(string: "https://magna-nz.github.io/Deflickerfy/")!) }
            }
    }
}

final class Delegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { true }
    func application(_: NSApplication, open urls: [URL]) {
        if let u = urls.first { Task { @MainActor in Work.shared.open(u) } }
    }
}
