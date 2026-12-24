import Foundation

/// Whether the program a Claude Desktop entry for Geniuz starts can be counted on.
enum ClaudeCommand {
    /// For an entry whose command is an absolute path. `probe` runs it with --version,
    /// but only when it is a geniuz: any other program (`/usr/bin/env` with a home in its
    /// arguments, a wrapper script) was put there by the person, may refuse --version and
    /// still work, and is not ours to replace. A program that is gone never works.
    static func works(_ command: String, probe: Bool) -> Bool {
        guard FileManager.default.isExecutableFile(atPath: command) else { return false }
        guard probe, (command as NSString).lastPathComponent == "geniuz" else { return true }
        return answers(command)
    }

    /// How long a program has to say its version. The first start of one macOS hasn't seen
    /// yet takes seconds, while it is checked.
    static let timeLimit: TimeInterval = 10

    /// False only for a program that couldn't be run, or said it had failed. One that hasn't
    /// answered in time is stopped, and its entry left as it is: slow is not known to be
    /// broken, and the entry may be the person's own.
    static func answers(_ command: String, within limit: TimeInterval = timeLimit) -> Bool {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: command)
        process.arguments = ["--version"]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        let ended = DispatchSemaphore(value: 0)
        process.terminationHandler = { _ in ended.signal() }
        do {
            try process.run()
        } catch {
            return false
        }
        guard ended.wait(timeout: .now() + limit) == .success else {
            kill(process.processIdentifier, SIGKILL)
            return true
        }
        return process.terminationStatus == 0
    }
}
