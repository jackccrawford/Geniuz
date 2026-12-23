import Foundation

/// Claude Desktop's settings file, as far as Geniuz's entry goes: what is at its path,
/// what the settings should hold, and how they are written. Each part takes the path or
/// the bytes it works on, so all of it can be tried on a file made for a test: the app
/// itself only ever names the person's own settings.
///
/// They are Claude's settings, and may be someone's work. Anything Geniuz can't make
/// sense of is left exactly as it is.
///
/// Nothing here belongs to the main actor: it reads and writes a file it is given, and
/// answers with values.
nonisolated enum ClaudeConfig {
    /// The name Geniuz's entry is written under.
    static let name = "Geniuz"

    /// What is at the settings file's path.
    nonisolated enum Found: Equatable {
        /// Nothing at all: Claude has not made its settings yet.
        case nothing
        /// Something that gave no bytes: a file this person may not read, a link that
        /// leads nowhere, a directory. It is not the same as nothing: writing there would
        /// put a new file in its place.
        case unreadable
        case bytes(Data)
    }

    static func found(atPath path: String) -> Found {
        let fm = FileManager.default
        if let data = fm.contents(atPath: path) { return .bytes(data) }
        // Asked of the path itself, not of what a link there leads to.
        return (try? fm.attributesOfItem(atPath: path)) != nil ? .unreadable : .nothing
    }

    /// The settings a file's bytes hold, or nil where they aren't settings by name: not
    /// JSON, or a list, text or a number. A file that holds only `null` holds none yet.
    static func settings(in data: Data) -> [String: Any]? {
        guard let json = try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]) else { return nil }
        if json is NSNull { return [:] }
        return json as? [String: Any]
    }

    /// The servers the settings name, or nil where they aren't of the shape Claude reads
    /// servers from: "mcpServers" is a list, text or a number. Settings that name none,
    /// or have `null` there, have no servers yet. `geniuz mcp install` reads the same
    /// shapes the same way.
    static func servers(in settings: [String: Any]) -> [String: Any]? {
        guard let named = settings["mcpServers"], !(named is NSNull) else { return [:] }
        return named as? [String: Any]
    }

    /// Geniuz's entry among the servers: the one under its own name, or else one an
    /// older version or a person spelled differently. `geniuz mcp install` and
    /// `geniuz mcp status` choose the same way, so with two spellings in one file every
    /// program reads the same entry, every time.
    static func entry(in servers: [String: Any]) -> [String: Any]? {
        if let own = servers[name] as? [String: Any] { return own }
        return servers.keys.sorted()
            .filter { $0.lowercased() == name.lowercased() }
            .compactMap { servers[$0] as? [String: Any] }
            .first
    }

    /// The settings with Geniuz's entry in them, for a file that holds `data` now (nil
    /// where there is no file yet). Nil where the file is to be left as it is: its bytes
    /// aren't settings, or something else is where the servers are named.
    ///
    /// One entry is left, under Geniuz's name, whatever other spellings were there. It
    /// keeps what the entry had (its `env`, which names the data folder) and starts
    /// `command`. Everything else in the file is kept.
    static func withGeniuz(command: String, in data: Data?) -> [String: Any]? {
        var settings: [String: Any] = [:]
        var named: [String: Any] = [:]
        if let data {
            guard let read = self.settings(in: data), let servers = servers(in: read) else { return nil }
            settings = read
            named = servers
        }
        var entry = entry(in: named) ?? [:]
        for key in named.keys where key.lowercased() == name.lowercased() {
            named.removeValue(forKey: key)
        }
        entry["command"] = command
        entry["args"] = ["mcp", "serve"]
        named[name] = entry
        settings["mcpServers"] = named
        return settings
    }

    /// Put `data` where the settings file is, in one step: it is written beside the file
    /// and renamed over it, so nothing ever reads half a file and a write cut off leaves
    /// the old one whole. A link there stays a link: the file it leads to is the one
    /// replaced. The file keeps the permissions it had, so one only its owner could read
    /// stays that way; it holds whatever keys the other servers were given.
    static func write(_ data: Data, toPath path: String) -> Bool {
        let fm = FileManager.default
        let target = URL(fileURLWithPath: path).resolvingSymlinksInPath().path
        let had = (try? fm.attributesOfItem(atPath: target))?[.posixPermissions] as? NSNumber
        let beside = "\(target).geniuz-\(ProcessInfo.processInfo.processIdentifier).tmp"
        try? fm.removeItem(atPath: beside)
        // For its owner alone until it has the permissions of the file it replaces.
        guard fm.createFile(atPath: beside, contents: data, attributes: [.posixPermissions: 0o600]) else { return false }
        try? fm.setAttributes([.posixPermissions: had ?? NSNumber(value: 0o644)], ofItemAtPath: beside)
        guard rename(beside, target) == 0 else {
            try? fm.removeItem(atPath: beside)
            return false
        }
        return true
    }

    /// What became of an attempt to put Geniuz's entry into the settings file.
    nonisolated enum Outcome: Equatable {
        case connected
        /// The file is there and Geniuz can't make sense of it, so nothing was written.
        case leftAlone
        /// The settings were fine and couldn't be written.
        case failed
    }

    /// Put Geniuz's entry into the settings file at `path`, starting `command`. Makes
    /// the file, and its directory, where Claude has made none yet.
    static func connect(command: String, atPath path: String) -> Outcome {
        let existing: Data?
        switch found(atPath: path) {
        case .unreadable: return .leftAlone
        case .nothing: existing = nil
        case .bytes(let data): existing = data
        }
        guard let settings = withGeniuz(command: command, in: existing) else { return .leftAlone }
        if existing == nil {
            let dir = (path as NSString).deletingLastPathComponent
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        }
        guard let data = try? JSONSerialization.data(withJSONObject: settings, options: [.prettyPrinted, .sortedKeys]),
              write(data, toPath: path) else { return .failed }
        return .connected
    }
}
