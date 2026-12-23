import Foundation

/// What the menu's Recent list is made of when it shows every folder: which folders
/// to read, how their newest memories become one list, the link a row opens, and the
/// time a row shows. Values in, values out, so each can be tested alone.
enum MenuRecent {
    typealias Memory = GeniuzService.RecentMemory

    /// Whether the menu shows every folder's newest memories rather than one folder's:
    /// when there are two folders or more and none of them is picked in the menu. A
    /// pick that names a folder no longer there is no pick.
    static func showsAll(_ folders: [FolderOption], picked: String?) -> Bool {
        if let id = picked, folders.contains(where: { $0.uuid == id }) { return false }
        return folders.count >= 2
    }

    /// The folders worth opening to find the `keep` newest memories of them all.
    ///
    /// The newest `keep` memories anywhere are in the `keep` folders written last, so
    /// those are taken by the time the folder list gives. That list is read at most
    /// once a minute, so the `keep` folders whose files changed last are taken too
    /// (`modified`, a look at a file's date and nothing more): a memory kept since the
    /// list was read is in one of them. A file can change with no memory kept, which
    /// is why this half only adds to the first and never stands in for it.
    ///
    /// Folders written in the same second as the last one taken are taken too: any of
    /// them can hold a memory that belongs on the list.
    static func candidates(_ folders: [FolderOption], keep: Int, modified: (FolderOption) -> Date?) -> [FolderOption] {
        let k = max(keep, 1)
        let written = folders
            .filter { $0.lastWritten != nil }
            .sorted { a, b in
                let (x, y) = (a.lastWritten ?? "", b.lastWritten ?? "")
                return x != y ? x > y : a.uuid < b.uuid
            }
        let last = written.prefix(k).last?.lastWritten ?? ""
        let changed = folders
            .compactMap { f in modified(f).map { (folder: f, at: $0) } }
            .sorted { a, b in a.at != b.at ? a.at > b.at : a.folder.uuid < b.folder.uuid }
            .prefix(k)
            .map { $0.folder }
        var seen = Set<String>()
        return (written.prefix { ($0.lastWritten ?? "") >= last } + changed).filter { seen.insert($0.uuid).inserted }
    }

    /// One list from several folders' lists, newest first, the first `keep` of it.
    /// Each list comes newest first already; memories of one moment keep the order
    /// their own folder gave them, and between folders the earlier list goes first.
    static func newest(_ lists: [[Memory]], keep: Int) -> [Memory] {
        let all = lists.enumerated().flatMap { (list, memories) in
            memories.enumerated().map { (place, memory) in (memory: memory, list: list, place: place) }
        }
        return all
            .sorted { a, b in
                let (x, y) = (a.memory.createdAt ?? "", b.memory.createdAt ?? "")
                if x != y { return x > y }
                return a.list != b.list ? a.list < b.list : a.place < b.place
            }
            .prefix(max(keep, 0))
            .map { $0.memory }
    }

    /// The link that shows one memory in the dashboard, or nil where an ID isn't one
    /// the dashboard takes in a link (desktop/dashboard/src/lib.rs, `link_id`): 8 to 36
    /// characters, each a hexadecimal digit or a hyphen.
    static func link(folder: String, memory: String) -> URL? {
        guard isLinkID(folder), isLinkID(memory) else { return nil }
        return URL(string: "geniuz://memory/\(folder)/\(memory)")
    }

    static func isLinkID(_ id: String) -> Bool {
        let bytes = Array(id.utf8)
        return (8...36).contains(bytes.count) && bytes.allSatisfy { byte in
            switch byte {
            case UInt8(ascii: "0")...UInt8(ascii: "9"), UInt8(ascii: "a")...UInt8(ascii: "f"),
                 UInt8(ascii: "A")...UInt8(ascii: "F"), UInt8(ascii: "-"):
                return true
            default:
                return false
            }
        }
    }

    /// When a memory was kept, as a row says it: the time for today, "Yesterday" with
    /// the time, the day for earlier this year, the day and the year before that. A
    /// stamp a little ahead of this clock reads as now.
    static func when(_ kept: Date, now: Date = Date(), calendar: Calendar = .current, locale: Locale = .current) -> String {
        let date = min(kept, now)
        let fmt = DateFormatter()
        fmt.locale = locale
        fmt.calendar = calendar
        fmt.timeZone = calendar.timeZone
        if calendar.isDate(date, inSameDayAs: now) {
            fmt.dateStyle = .none
            fmt.timeStyle = .short
        } else if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(date, inSameDayAs: yesterday) {
            fmt.dateStyle = .medium
            fmt.timeStyle = .short
            fmt.doesRelativeDateFormatting = true
        } else if calendar.component(.year, from: date) == calendar.component(.year, from: now) {
            fmt.setLocalizedDateFormatFromTemplate("MMMd")
        } else {
            fmt.setLocalizedDateFormatFromTemplate("yMMMd")
        }
        return fmt.string(from: date)
    }
}
