import AppKit

@main
final class ZargLauncher: NSObject, NSApplicationDelegate {
    private var receivedOpenFiles = false

    static func main() {
        let application = NSApplication.shared
        let delegate = ZargLauncher()
        application.delegate = delegate
        application.run()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        let arguments = CommandLine.arguments.dropFirst().filter {
            !$0.hasPrefix("-psn_")
        }
        if !arguments.isEmpty {
            _ = launch(arguments: Array(arguments))
            NSApp.terminate(nil)
            return
        }

        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(250)) {
            guard !self.receivedOpenFiles else {
                return
            }
            _ = self.launch(arguments: [])
            NSApp.terminate(nil)
        }
    }

    func application(_ sender: NSApplication, openFiles filenames: [String]) {
        receivedOpenFiles = true
        let succeeded = filenames.allSatisfy { launch(arguments: [$0]) }
        sender.reply(toOpenOrPrint: succeeded ? .success : .failure)
        sender.terminate(nil)
    }

    private func launch(arguments: [String]) -> Bool {
        let executable = Bundle.main.bundleURL
            .appendingPathComponent("Contents/MacOS/zarg")
        let process = Process()
        process.executableURL = executable
        process.arguments = arguments

        do {
            try process.run()
            return true
        } catch {
            NSLog("Zarg launcher could not start zarg: %@", error.localizedDescription)
            return false
        }
    }
}
