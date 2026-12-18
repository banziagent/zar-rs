import AppKit

@main
final class ZargLauncher: NSObject, NSApplicationDelegate {
    private var receivedOpenFiles = false

    static func main() {
        // Launch Services can deliver an open-files event before didFinishLaunching.
        // A mount request must never install the delegate that opens the Zarg GUI.
        let arguments = launchArguments
        if arguments.first == "--mount-helper" {
            runMountHelper(arguments: Array(arguments.dropFirst()))
            return
        }

        let application = NSApplication.shared
        let delegate = ZargLauncher()
        application.delegate = delegate
        application.run()
    }

    private static var launchArguments: [String] {
        CommandLine.arguments.dropFirst().filter { !$0.hasPrefix("-psn_") }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        let arguments = Self.launchArguments
        if !arguments.isEmpty {
            _ = launch(arguments: arguments)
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

    private static func runMountHelper(arguments: [String]) {
        guard arguments.count == 5 else {
            NSLog("Zarg mount helper received an invalid argument list")
            return
        }

        let executableURL = URL(fileURLWithPath: arguments[0])
        let archivePath = arguments[1]
        let mountpoint = URL(fileURLWithPath: arguments[2], isDirectory: true)
        let logURL = URL(fileURLWithPath: arguments[3])
        let pidURL = URL(fileURLWithPath: arguments[4])
        guard let logHandle = FileHandle(forWritingAtPath: logURL.path) else {
            NSLog("Zarg mount helper could not open log file at %@", logURL.path)
            return
        }
        defer { logHandle.closeFile() }

        let process = Process()
        process.executableURL = executableURL
        process.arguments = ["--", archivePath, mountpoint.path]
        process.standardOutput = logHandle
        process.standardError = logHandle

        let originalDevice = device(at: mountpoint)
        do {
            try String(ProcessInfo.processInfo.processIdentifier)
                .write(to: pidURL, atomically: true, encoding: .utf8)
            try process.run()
        } catch {
            logHandle.write(Data("Unable to start zarmount: \(error.localizedDescription)\n".utf8))
            return
        }

        // FSKit can take more than a second to mount. The mounted filesystem
        // has a different device ID from the directory underneath it.
        if let originalDevice {
            while process.isRunning {
                if let mountedDevice = device(at: mountpoint), mountedDevice != originalDevice {
                    _ = NSWorkspace.shared.open(mountpoint)
                    break
                }
                Thread.sleep(forTimeInterval: 0.1)
            }
        }
        process.waitUntilExit()
    }

    private static func device(at url: URL) -> dev_t? {
        var info = stat()
        return stat(url.path, &info) == 0 ? info.st_dev : nil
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
