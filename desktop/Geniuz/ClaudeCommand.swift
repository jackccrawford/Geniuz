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

    private static func answers(_ command: String) -> Bool {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: command)
        process.arguments = ["--version"]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            process.waitUntilExit()
            return process.terminationStatus == 0
        } catch {
            return false
        }
    }
}
