import Foundation

/// Whether the menu offers to restart Claude Desktop so My memory can move into a
/// folder of its own.
///
/// From 5.3.2, a Geniuz started after an update moves My memory (a `memory.db` at the
/// root of the data directory) into a folder of its own, but only once no older Geniuz
/// is running. A Claude Desktop that was already open keeps the Geniuz it started with
/// until it restarts. The menu says so once per version, with a choice of Restart
/// Claude or Later, and only when a restart is what the move waits for. It never
/// restarts Claude by itself.
///
/// What the move waits for is asked of Geniuz itself (`geniuz folder move-first
/// --check --json`), which applies the very checks its move does: size, guards,
/// tries, free space, and which other Geniuz programs are older. This side only
/// decides whether every program in the way was started by Claude Desktop.
enum FirstFolderNotice {
    /// Worth asking Geniuz at all: a plain `memory.db` file at the root (not the link a
    /// move leaves, nor a guard directory), and the notice not yet answered for this
    /// version. Cheap enough for every refresh.
    static func worthAsking(dataDir: String, answeredFor: String?, version: String) -> Bool {
        guard answeredFor != version else { return false }
        let root = (dataDir as NSString).appendingPathComponent("memory.db")
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: root) else { return false }
        return attrs[.type] as? FileAttributeType == .typeRegular
    }

    /// From Geniuz's answer: show the notice only when the move waits for programs, and
    /// every one of them descends from a running Claude Desktop, so restarting it is
    /// what lets the move happen.
    /// - Parameters:
    ///   - check: the JSON `geniuz folder move-first --check --json` printed.
    ///   - claudes: the process IDs of the running Claude Desktop apps.
    ///   - parent: a process's parent, or nil when it can't be told (or at the top).
    static func shouldShow(check: Data, claudes: Set<Int32>, parent: (Int32) -> Int32?) -> Bool {
        guard !claudes.isEmpty,
              let answer = try? JSONSerialization.jsonObject(with: check) as? [String: Any],
              answer["state"] as? String == "waits_for_programs",
              let programs = answer["programs"] as? [[String: Any]], !programs.isEmpty else { return false }
        // Only an older program of this install is helped by a restart: another install
        // ("elsewhere") starts again as it was.
        guard programs.allSatisfy({ $0["why"] as? String == "older" }) else { return false }
        let pids = programs.compactMap { ($0["pid"] as? NSNumber)?.int32Value }
        guard pids.count == programs.count else { return false }
        // Claude Desktop starts its servers through a helper of its own (on 19 Dec 2026,
        // one called "disclaimer"), so the walk goes up more than one step. Should that
        // change so the servers aren't below Claude at all, the row simply never shows.
        return pids.allSatisfy { descends(from: claudes, $0, parent: parent) }
    }

    /// Whether `pid`, or a process it was started by, is one of `ancestors`.
    static func descends(from ancestors: Set<Int32>, _ pid: Int32, parent: (Int32) -> Int32?) -> Bool {
        var current = pid
        // A chain this long is a loop or a mistake; Claude's servers are a step or two down.
        for _ in 0..<32 {
            if ancestors.contains(current) { return true }
            guard let up = parent(current), up > 1, up != current else { return false }
            current = up
        }
        return false
    }

    /// A process's parent, from the kernel. Nil when it has gone or can't be read.
    static func parentPID(_ pid: Int32) -> Int32? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0, size > 0 else { return nil }
        let ppid = info.kp_eproc.e_ppid
        return ppid > 0 ? ppid : nil
    }
}
