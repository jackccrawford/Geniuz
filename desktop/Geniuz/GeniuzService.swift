import Foundation
import SQLite3
import Combine
import AppKit
import SwiftUI
import ServiceManagement

// MARK: - Settings model
//
// Mirrors the Rust schema in src/settings.rs. Both surfaces read and write
// `$GENIUZ_HOME/settings.json` directly. Keep field names (snake_case) and
// defaults synchronized with the Rust struct — drift here causes silent
// preference loss when one side writes and the other reads.

struct GeniuzSettings: Codable, Equatable {
    var version: Int = 1
    var launchAtLogin: Bool = true
    var autoupdateEnabled: Bool = true
    var updateCheckFrequency: String = "daily"   // "daily" | "weekly" | "manual"
    var recentMemoriesCount: Int = 5

    enum CodingKeys: String, CodingKey {
        case version
        case launchAtLogin = "launch_at_login"
        case autoupdateEnabled = "autoupdate_enabled"
        case updateCheckFrequency = "update_check_frequency"
        case recentMemoriesCount = "recent_memories_count"
    }

    init() {}

    /// A field that is missing takes its default; one that is there with the wrong type
    /// makes the file unreadable, as it does for the command line ("false" in quotes
    /// must not read as updates on).
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.version = try c.decodeIfPresent(Int.self, forKey: .version) ?? 1
        self.launchAtLogin = try c.decodeIfPresent(Bool.self, forKey: .launchAtLogin) ?? true
        self.autoupdateEnabled = try c.decodeIfPresent(Bool.self, forKey: .autoupdateEnabled) ?? true
        self.updateCheckFrequency = try c.decodeIfPresent(String.self, forKey: .updateCheckFrequency) ?? "daily"
        self.recentMemoriesCount = try c.decodeIfPresent(Int.self, forKey: .recentMemoriesCount) ?? 5
    }
}

/// One row of `geniuz folder list --json`.
struct FolderOption: Decodable, Identifiable, Equatable {
    let uuid: String
    let name: String
    let path: String
    /// `nil` when the count couldn't be read; the row then says why in `problem`.
    let memories: Int?
    let inUse: Bool
    let pinned: Bool?
    let lastWritten: String?
    var id: String { uuid }

    enum CodingKeys: String, CodingKey {
        case uuid, name, path, memories, pinned
        case inUse = "in_use"
        case lastWritten = "last_written"
    }
}

/// Geniuz stores times as UTC "yyyy-MM-dd HH:mm:ss". A fixed-format parser
/// needs the POSIX locale, or a 12-hour or non-Gregorian setting breaks it.
let storedTime: DateFormatter = {
    let fmt = DateFormatter()
    fmt.locale = Locale(identifier: "en_US_POSIX")
    fmt.calendar = Calendar(identifier: .gregorian)
    fmt.timeZone = TimeZone(identifier: "UTC")
    fmt.dateFormat = "yyyy-MM-dd HH:mm:ss"
    return fmt
}()

/// With many folders, a menu of all of them is a wall. Show the one in use
/// and those written in the last week (newest first, up to
/// ten); the dashboard has the rest.
func shortlist(_ folders: [FolderOption], showing: String? = nil, over limit: Int = 20) -> [FolderOption] {
    guard folders.count > limit else { return folders.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending } }
    let weekAgo = Date().addingTimeInterval(-7 * 86400)
    let recent = folders
        .filter { f in f.lastWritten.flatMap { storedTime.date(from: String($0.prefix(19)).replacingOccurrences(of: "T", with: " ")) }.map { $0 > weekAgo } ?? false }
        .sorted { ($0.lastWritten ?? "") > ($1.lastWritten ?? "") }
        .prefix(10)
    var seen = Set<String>()
    return (folders.filter { $0.uuid == showing } + folders.filter { $0.inUse } + recent)
        .filter { seen.insert($0.uuid).inserted }
}

private struct FolderListing: Decodable {
    let folders: [FolderOption]
}

// MARK: - Updates
//
// "Update available". The app asks
// GitHub for the latest published release (drafts and pre-releases are never
// "latest") and compares versions. It downloads nothing and installs nothing:
// Download opens the disk image in the browser. Installing in place (Sparkle)
// needs an update-signing key, so it isn't done yet.

let releasesAPI = URL(string: "https://api.github.com/repos/jackccrawford/Geniuz/releases/latest")!
let releasesPage = URL(string: "https://github.com/jackccrawford/Geniuz/releases/latest")!
let latestDmg = URL(string: "https://github.com/jackccrawford/Geniuz/releases/latest/download/Geniuz.dmg")!

struct AvailableUpdate: Equatable {
    let version: String
    let url: URL
}

/// "v5.0.10" > "5.0.9": compare numerically, part by part; a missing part is 0.
/// Anything after a "-" (a pre-release tag) is ignored, and a malformed part counts as 0.
func isNewer(_ candidate: String, than current: String) -> Bool {
    func parts(_ v: String) -> [Int] {
        let trimmed: String = v.trimmingCharacters(in: .whitespaces)
        let bare: Substring = trimmed.drop(while: { $0 == "v" || $0 == "V" })
        let core: Substring = bare.split(separator: "-", maxSplits: 1).first ?? ""
        return core.split(separator: ".").map { Int($0) ?? 0 }
    }
    let a = parts(candidate), b = parts(current)
    for i in 0..<max(a.count, b.count) {
        let x = i < a.count ? a[i] : 0, y = i < b.count ? b[i] : 0
        if x != y { return x > y }
    }
    return false
}

private struct GitHubRelease: Decodable {
    struct Asset: Decodable {
        let name: String
        let browserDownloadURL: URL
        enum CodingKeys: String, CodingKey {
            case name
            case browserDownloadURL = "browser_download_url"
        }
    }
    let tagName: String
    let htmlURL: URL
    let draft: Bool
    let prerelease: Bool
    let assets: [Asset]
    enum CodingKeys: String, CodingKey {
        case tagName = "tag_name"
        case htmlURL = "html_url"
        case draft, prerelease, assets
    }
}

class GeniuzService: ObservableObject {
    @Published var folders: [FolderOption] = []
    /// Whether the binary has answered with the folders at least once. Until then, "no
    /// folders yet" would only be a guess.
    @Published var foldersKnown: Bool = false
    private var foldersListed = false
    @Published var memoryCount: Int = 0
    /// Whether some folder's memories couldn't be counted, so that there are more than that.
    @Published var memoryCountIsPart = false
    /// True when the menu shows every folder's newest memories, not one folder's
    /// (`MenuRecent.showsAll`). From the folders and the pick as they are now, so the
    /// menu says what was just picked at once; the rows follow when they have been read.
    var showsAllFolders: Bool { MenuRecent.showsAll(folders, picked: shownFolderID) }
    @Published var recentGists: [String] = []
    @Published var recentMemories: [RecentMemory] = []
    @Published var mcpInstalled: Bool = false
    @Published var claudeFound: Bool = true
    @Published var claudeConfigUnreadable: Bool = false
    @Published var claudeCodeConnected: Bool = false
    @Published var claudeCodeFailed: Bool = false
    @Published var folderExists: Bool = false
    @Published var recentExpanded: Bool = false
    @Published var restartRequired: Bool = false
    private var restartingClaude = false
    /// My memory waits to move until a Claude Desktop opened before this Geniuz restarts.
    @Published var firstFolderWaitsOnClaude: Bool = false
    private let firstFolderNoticeKey = "firstFolderNoticeAnsweredBy"
    /// Geniuz is asked at most this often; between, its last answer stands.
    private var firstFolderAskedAt = Date.distantPast
    private var firstFolderLastAnswer = false
    @Published var cliOnPath: Bool = false
    @Published var cliInstallFailed: Bool = false
    /// True once `cliOnPath` holds an answer rather than its starting value.
    @Published var cliChecked: Bool = false
    /// Set on the refresh queue only: the quiet link is tried once per launch.
    private var triedQuietLink = false
    @Published var settings: GeniuzSettings = GeniuzSettings()
    @Published var availableUpdate: AvailableUpdate?
    /// The result of the last check people asked for, shown under the button.
    @Published var updateCheckMessage: String?
    /// Why the last settings change wasn't saved, shown in Settings; nil once one saves.
    @Published var settingsSaveError: String?
    @Published var checkingForUpdate = false

    /// Optional callback fired after each state refresh so non-SwiftUI surfaces
    /// (the NSStatusItem button tooltip) can re-read derived strings.
    var onStateChange: (() -> Void)?

    /// Closes the menu. Set by whoever shows it; called when a click in it has opened
    /// the dashboard, which is where the person is looking next.
    var closeMenu: (() -> Void)?

    /// Tooltip text shown on hover of the menu-bar icon.
    /// Identity + count, then the
    /// most-recent gist on a second line if any. Connection status is
    /// intentionally excluded — it lives in the popover.
    func tooltipText() -> String {
        let mem = memoryCount == 1 ? "1 memory" : "\(memoryCount) memories"
        let head = memoryCountIsPart ? "Geniuz · at least \(mem)" : "Geniuz · \(mem)"
        guard let g = recentGists.first, !g.isEmpty else { return head }
        let truncated = g.count > 100 ? String(g.prefix(100)) + "…" : g
        return "\(head)\n\(truncated)"
    }

    private var timer: Timer?
    private var claudeAtConfigureTime: Set<pid_t> = []
    private var claudeSeenAfterConfigure: Set<pid_t> = []
    private var verifiedThisLaunch = false
    private var settingsWindowController: NSWindowController?

    private let claudeBundleID = "com.anthropic.claudefordesktop"

    /// Real home directory via getpwuid — not remapped by sandbox
    private var realHome: String {
        if let pw = getpwuid(getuid()), let home = pw.pointee.pw_dir {
            return String(cString: home)
        }
        return NSHomeDirectory()
    }

    /// Geniuz data directory. Mirrors Rust's `geniuz::data_dir()` resolution:
    /// GENIUZ_HOME env var if set and not empty, otherwise ~/.geniuz. Unlike the
    /// Rust programs, which refuse to start with a GENIUZ_HOME that is not a full
    /// path, this takes such a value as it is.
    var dataDir: String {
        if let env = ProcessInfo.processInfo.environment["GENIUZ_HOME"], !env.isEmpty {
            return env
        }
        return "\(realHome)/.geniuz"
    }

    /// The first folder, My memory, where a Geniuz before 5.3.1 made one: what
    /// `status` and other commands about one folder use when none is named. It stays here; a fresh install has none.
    var firstFolderPath: String {
        return "\(dataDir)/memory.db"
    }

    /// Whether anything is at the first folder's place, a link whose file is gone included.
    /// Only where nothing is there does the menu show another folder in its stead: one that
    /// is there and can't be read says so, rather than being passed over.
    var firstFolderIsThere: Bool {
        (try? FileManager.default.attributesOfItem(atPath: firstFolderPath)) != nil
    }

    /// The folder this menu shows: the one picked here, else the one the binary reads when
    /// none is named (My memory, where there is one), else the first in the binary's list
    /// (see `shownFolder`). Picking here only changes what the menu shows. The binary owns
    /// the rules for finding folders, so this never has a second copy of them.
    var folderPath: String { folderPath(shown: shownFolderID) }

    /// The same, for a folder picked in the menu read on the main thread beforehand
    /// (refresh runs its reads on a background queue).
    func folderPath(shown: String?) -> String {
        shownFolder(in: cachedFolders, shown: shown)?.path ?? firstFolderPath
    }

    /// Which of `folders` the menu shows: the one picked here, else the one the binary
    /// reads when none is named, else, only where nothing is at the first folder's place,
    /// the first in the list. `nil` where the first folder is there and can't be read,
    /// or there are no folders. The menu's name and the folder it reads both come from
    /// here, so they can't differ.
    func shownFolder(in folders: [FolderOption], shown: String?) -> FolderOption? {
        if let id = shown, let f = folders.first(where: { $0.uuid == id }) { return f }
        if let f = folders.first(where: { $0.inUse }) ?? folders.first(where: { $0.path == firstFolderPath }) { return f }
        if firstFolderIsThere { return nil }
        return folders.first
    }

    /// The folder picked in this menu, if any (kept for this run of the app).
    @Published var shownFolderID: String?

    // MARK: - Folders

    private var cachedFolders: [FolderOption] = []
    private var folderStamp: String = ""
    private var foldersReadAt = Date.distantPast

    /// Run the bundled binary with this app's idea of the data directory. It runs
    /// from the root so that a project's `.geniuz-folder` can't affect the menu.
    private func runGeniuz(_ arguments: [String]) -> Data? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: geniuzBinaryPath)
        process.arguments = arguments
        process.currentDirectoryURL = URL(fileURLWithPath: "/")
        var env = ProcessInfo.processInfo.environment
        env["GENIUZ_HOME"] = dataDir
        env.removeValue(forKey: "GENIUZ_DB")
        env.removeValue(forKey: "GENIUZ_STATION")
        process.environment = env
        let out = Pipe()
        process.standardOutput = out
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
        } catch {
            NSLog("[geniuz-app] couldn't run geniuz: %@", error.localizedDescription)
            return nil
        }
        // A program that hangs mustn't hold every later refresh behind it.
        let timeout = DispatchWorkItem { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + 10, execute: timeout)
        let data = out.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        timeout.cancel()
        return process.terminationStatus == 0 ? data : nil
    }

    private func fileStamp(_ path: String) -> String {
        let attrs = try? FileManager.default.attributesOfItem(atPath: path)
        return (attrs?[.modificationDate] as? Date).map { "\($0.timeIntervalSince1970)" } ?? "-"
    }

    /// Ask the binary only when something may have changed: the list of added
    /// directories, a folder that has gone from where it was,
    /// or once a minute for what the rest of the app writes.
    private func readFolders() -> [FolderOption] {
        let stamp = fileStamp("\(dataDir)/added-folders")
        let inUseGone = cachedFolders.first(where: { $0.inUse }).map {
            !FileManager.default.fileExists(atPath: $0.path)
        } ?? false
        let fresh = stamp == folderStamp && !inUseGone && Date().timeIntervalSince(foldersReadAt) < 60
        if fresh { return cachedFolders }

        guard let data = runGeniuz(["folder", "list", "--json"]),
              let listing = try? JSONDecoder().decode(FolderListing.self, from: data) else {
            return cachedFolders
        }
        cachedFolders = listing.folders
        foldersListed = true
        folderStamp = stamp
        foldersReadAt = Date()
        return cachedFolders
    }

    /// Show this folder in the menu. Changes nothing anywhere else.
    func showFolder(_ folder: FolderOption) {
        shownFolderID = folder.uuid
        refresh()
    }

    /// Show every folder's newest memories again: no folder is picked.
    func showAllFolders() {
        shownFolderID = nil
        refresh()
    }

    var settingsPath: String {
        return "\(dataDir)/settings.json"
    }

    var geniuzBinaryPath: String {
        Bundle.main.path(forResource: "geniuz", ofType: nil) ?? "/usr/local/bin/geniuz"
    }

    /// macOS runs a quarantined app from a random path that disappears when it quits,
    /// and a disk image disappears when it's ejected. Nothing lasting may point there.
    var runningFromTemporaryLocation: Bool {
        let path = Bundle.main.bundlePath
        return path.contains("/AppTranslocation/") || path.hasPrefix("/Volumes/")
    }

    var claudeConfigPath: String {
        return "\(realHome)/Library/Application Support/Claude/claude_desktop_config.json"
    }

    /// `live: false` makes a service that reads nothing and starts nothing: no data
    /// directory, no timer, no look at Claude or GitHub. Its published state is whatever
    /// it is given, which is how the menu is drawn in a chosen state (the tests' pictures).
    init(live: Bool = true) {
        guard live else { return }
        NSLog("[geniuz-app] init — realHome=%@ folderPath=%@", realHome, folderPath)
        availableUpdate = readUpdateFile()
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 10, repeats: true) { [weak self] _ in
            self?.refresh()
        }

        let nc = NSWorkspace.shared.notificationCenter
        nc.addObserver(self,
                       selector: #selector(appLaunched(_:)),
                       name: NSWorkspace.didLaunchApplicationNotification,
                       object: nil)
        nc.addObserver(self,
                       selector: #selector(appTerminated(_:)),
                       name: NSWorkspace.didTerminateApplicationNotification,
                       object: nil)
    }

    deinit {
        timer?.invalidate()
        NSWorkspace.shared.notificationCenter.removeObserver(self)
    }

    /// Where the menu's background reads run, one at a time.
    private let work = DispatchQueue(label: "geniuz.menu.work", qos: .utility)

    /// `relist` asks the binary for the folders again whatever their age: the menu is
    /// being opened, and what it shows should be what is there now.
    func refresh(relist: Bool = false) {
        // Read on the main thread, where it's written; the reads below run elsewhere.
        let shown = Thread.isMainThread ? shownFolderID : nil
        guard Thread.isMainThread else {
            DispatchQueue.main.async { [weak self] in self?.refresh(relist: relist) }
            return
        }
        // As many as the menu may show, and at least one for the tooltip.
        let keep = min(max(settings.recentMemoriesCount, 1), 20)
        let claudes = Set(NSWorkspace.shared.runningApplications
            .filter { $0.bundleIdentifier == claudeBundleID }
            .map { $0.processIdentifier })
        let answeredFor = UserDefaults.standard.string(forKey: firstFolderNoticeKey)
        // One serial queue for all of this: the folder cache and its stamps are only
        // ever touched there, because concurrent refreshes race.
        work.async { [weak self] in
            guard let self = self else { return }
            if relist { self.foldersReadAt = .distantPast }
            let folders = self.readFolders()
            let listed = self.foldersListed
            let all = MenuRecent.showsAll(folders, picked: shown)
            let folder = all ? self.readAllFolders(folders, keep: keep) : self.readFolder(shown: shown)
            // The full check runs the registered program, so once per launch is enough.
            let entry = self.readClaudeEntry(runIt: !self.verifiedThisLaunch)
            self.verifiedThisLaunch = true
            let claudeCode = self.checkClaudeCodeConnected()
            var onPath = self.checkCliOnPath()
            // The Mac has no installer to do this, so the app does it itself, once per
            // launch and with no password (see CommandInstaller). Only when that isn't
            // possible does the menu offer it, one click.
            if !onPath && !self.triedQuietLink && !self.runningFromTemporaryLocation {
                self.triedQuietLink = true
                if self.installCommandQuietly() { onPath = self.checkCliOnPath() }
            }
            let s = self.loadSettings()
            let waitsOnClaude = self.firstFolderWaitsOnClaude(claudes: claudes, answeredFor: answeredFor)

            DispatchQueue.main.async {
                self.folders = folders
                self.foldersKnown = listed
                // A refresh for the folder shown before a newer pick lands late: keep its
                // folder list, drop its memories.
                guard shown == self.shownFolderID else { return }
                self.folderExists = folder.exists
                self.memoryCount = folder.memories
                self.memoryCountIsPart = folder.memoriesArePart
                self.recentMemories = folder.recentMemories
                self.recentGists = folder.recentGists
                self.settleClaudeConnection(entry)
                self.firstFolderWaitsOnClaude = waitsOnClaude
                self.claudeCodeConnected = claudeCode
                self.cliOnPath = onPath
                self.cliChecked = true
                // A file that is there but can't be read says nothing about the person's
                // choices: the settings known so far stay, launch at login is left as it
                // is, and nothing is asked of GitHub until the file can be read again.
                guard let s = s else {
                    self.onStateChange?()
                    return
                }
                // Launch at login is set in the dashboard's Settings now, which only
                // writes the file: macOS has to be told here, when the file changes.
                // Only from a file that is there: with none, `s` holds the defaults, and
                // the default (on) must not undo a choice the person made.
                if FileManager.default.fileExists(atPath: self.settingsPath), s.launchAtLogin != self.settings.launchAtLogin {
                    self.applyLaunchAtLogin(s.launchAtLogin)
                }
                self.settings = s
                self.onStateChange?()
                self.checkForUpdateIfDue()
            }
        }
    }

    // MARK: - Update check

    private let lastUpdateCheckKey = "geniuz.lastUpdateCheck"
    /// After a failed check: try again at this time, whatever the cadence.
    private let updateRetryKey = "geniuz.updateRetryAt"
    /// The app version whose check failed: its wait holds even before it has had an answer.
    private let updateRetryByKey = "geniuz.updateRetryBy"
    private let updateCheckedByKey = "geniuz.updateCheckedBy"

    var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.0.0"
    }

    /// The version as a person sees it: a build made to be tried has its name beside it, as
    /// the window shows it (GENIUZ_TEST_BUILD, put in Info.plist by ship.sh), since two of
    /// them look the same otherwise. A release has none. For showing only: `appVersion` is
    /// what is compared.
    static func shownVersion(_ info: [String: Any]?) -> String {
        let version = info?["CFBundleShortVersionString"] as? String ?? "0.0.0"
        let name = (info?["GeniuzTestBuild"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return name.isEmpty ? version : "\(version) \(name)"
    }

    lazy var versionToShow = GeniuzService.shownVersion(Bundle.main.infoDictionary)

    /// Where the dashboard reads the last check's answer, so both surfaces agree
    /// without the dashboard asking GitHub too.
    var updateFilePath: String { "\(dataDir)/update.json" }

    /// Runs on the 10-second refresh; does nothing until a check is due. Daily or
    /// weekly as settings say; "manual", or updates turned off, means never.
    private func checkForUpdateIfDue() {
        guard settings.autoupdateEnabled, !checkingForUpdate else { return }
        let interval: TimeInterval
        switch settings.updateCheckFrequency {
        case "daily": interval = 86_400
        case "weekly": interval = 7 * 86_400
        default: return
        }
        let now = Date()
        // A failed check waits its hour (a clock set back can't stretch it).
        var waiting = false
        if let retry = UserDefaults.standard.object(forKey: updateRetryKey) as? Date,
           retry > now, retry.timeIntervalSince(now) <= 3600 {
            waiting = true
        }
        // This version's own failed check waits too, even before it has had an answer:
        // otherwise a new install that can't reach GitHub asks on every refresh.
        if waiting && UserDefaults.standard.string(forKey: updateRetryByKey) == appVersion {
            return
        }
        // An answer from before an upgrade was worked out against the older app,
        // so the first run of a new version asks again, even inside another version's wait.
        if UserDefaults.standard.string(forKey: updateCheckedByKey) != appVersion {
            checkForUpdate(userAsked: false)
            return
        }
        if waiting { return }
        let last = UserDefaults.standard.object(forKey: lastUpdateCheckKey) as? Date ?? .distantPast
        // A clock set back must not stop checks for good.
        guard now.timeIntervalSince(last) >= interval || last > now else { return }
        checkForUpdate(userAsked: false)
    }

    /// Ask GitHub for the latest release. `userAsked` reports the outcome in
    /// Settings, including "up to date" and failures; a background check stays quiet.
    func checkForUpdate(userAsked: Bool) {
        guard !checkingForUpdate else { return }
        checkingForUpdate = true
        if userAsked { updateCheckMessage = "Checking…" }
        var request = URLRequest(url: releasesAPI, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("Geniuz/\(appVersion)", forHTTPHeaderField: "User-Agent")
        URLSession.shared.dataTask(with: request) { [weak self] data, response, error in
            guard let self = self else { return }
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let body = status == 200 ? data : nil
            DispatchQueue.main.async {
                // Decoded here, on the main thread, where the types live (a few KB).
                let release = body.flatMap { try? JSONDecoder().decode(GitHubRelease.self, from: $0) }
                self.checkingForUpdate = false
                guard let release = release, !release.draft, !release.prerelease else {
                    // A failed check doesn't count as a check: try again in an hour,
                    // not every 10 seconds and not a whole day later.
                    UserDefaults.standard.set(Date().addingTimeInterval(3600), forKey: self.updateRetryKey)
                    UserDefaults.standard.set(self.appVersion, forKey: self.updateRetryByKey)
                    if userAsked {
                        self.updateCheckMessage = status == 0
                            ? "Couldn't reach GitHub to check. Try again later."
                            : status == 200
                                ? "GitHub answered, but not with a release Geniuz could read. Try again later."
                                : "GitHub didn't answer the check (HTTP \(status)). Try again later."
                    }
                    NSLog("[geniuz-app] update check failed: status=%d %@", status, error?.localizedDescription ?? "")
                    return
                }
                UserDefaults.standard.set(Date(), forKey: self.lastUpdateCheckKey)
                UserDefaults.standard.set(self.appVersion, forKey: self.updateCheckedByKey)
                UserDefaults.standard.removeObject(forKey: self.updateRetryKey)
                UserDefaults.standard.removeObject(forKey: self.updateRetryByKey)
                let latest = String(release.tagName.drop(while: { $0 == "v" || $0 == "V" }))
                // Download opens GitHub's own "latest" address, which always resolves to
                // the newest release: this answer can be a day old, and a second release
                // can come out in that day.
                let hasDmg = release.assets.contains(where: { $0.name == "Geniuz.dmg" })
                let link = hasDmg ? latestDmg : releasesPage
                if isNewer(latest, than: self.appVersion) {
                    self.availableUpdate = AvailableUpdate(version: latest, url: link)
                    if userAsked { self.updateCheckMessage = "Geniuz \(latest) is available." }
                } else {
                    self.availableUpdate = nil
                    if userAsked { self.updateCheckMessage = "Geniuz \(self.appVersion) is up to date." }
                }
                self.writeUpdateFile()
            }
        }.resume()
    }

    /// {"latest": "5.0.4", "url": "...", "checked_at": "..."} or {"latest": null, ...}.
    private func writeUpdateFile() {
        var out: [String: Any] = ["checked_at": ISO8601DateFormatter().string(from: Date())]
        out["latest"] = availableUpdate?.version ?? NSNull()
        out["url"] = availableUpdate?.url.absoluteString ?? NSNull()
        guard let data = try? JSONSerialization.data(withJSONObject: out, options: [.sortedKeys]) else { return }
        try? FileManager.default.createDirectory(atPath: dataDir, withIntermediateDirectories: true)
        try? data.write(to: URL(fileURLWithPath: updateFilePath), options: .atomic)
    }

    /// The last check's answer, so a found update survives a restart. Only a
    /// release newer than this app, and only a link to the project's releases.
    private func readUpdateFile() -> AvailableUpdate? {
        guard let data = FileManager.default.contents(atPath: updateFilePath),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let latest = obj["latest"] as? String,
              let link = obj["url"] as? String,
              link.hasPrefix("https://github.com/jackccrawford/Geniuz/releases/"),
              let url = URL(string: link),
              isNewer(latest, than: appVersion) else { return nil }
        // Whatever address was recorded, Download opens the latest one.
        return AvailableUpdate(version: latest, url: url.pathExtension == "dmg" ? latestDmg : releasesPage)
    }

    /// Opens the disk image only if it answers: for a few minutes after a release is
    /// published its image may not be uploaded yet. Otherwise the release page.
    func openUpdate() {
        let url = availableUpdate?.url ?? releasesPage
        guard url != releasesPage else {
            NSWorkspace.shared.open(releasesPage)
            return
        }
        var request = URLRequest(url: url, timeoutInterval: 6)
        request.httpMethod = "HEAD"
        URLSession.shared.dataTask(with: request) { _, response, _ in
            let there = (response as? HTTPURLResponse)?.statusCode == 200
            DispatchQueue.main.async { NSWorkspace.shared.open(there ? url : releasesPage) }
        }.resume()
    }

    // MARK: - Settings load/save

    /// Read settings.json from disk. Returns defaults when there is no file, and nil
    /// when there is one that can't be read as settings: its defaults would pass for
    /// the person's choices (updates on, launch at login on).
    func loadSettings() -> GeniuzSettings? {
        let path = settingsPath
        guard let data = FileManager.default.contents(atPath: path) else {
            return GeniuzSettings()
        }
        do {
            return try JSONDecoder().decode(GeniuzSettings.self, from: data)
        } catch {
            NSLog("[geniuz-app] settings parse failed at %@: %@ — keeping the settings known so far",
                  path, error.localizedDescription)
            return nil
        }
    }

    /// Persist settings.json atomically (write tmp, rename). Updates the
    /// in-memory @Published copy on success so observers refresh. Returns whether
    /// it saved; when it didn't, Settings says why.
    @discardableResult
    func saveSettings(_ next: GeniuzSettings) -> Bool {
        let refuse = { (why: String) -> Bool in
            NSLog("[geniuz-app] settings not saved: %@", why)
            DispatchQueue.main.async { [weak self] in self?.settingsSaveError = why }
            return false
        }
        let path = settingsPath
        let dir = (path as NSString).deletingLastPathComponent
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)

        let encoder = JSONEncoder()
        guard let known = try? encoder.encode(next),
              var merged = (try? JSONSerialization.jsonObject(with: known)) as? [String: Any] else {
            return refuse("Geniuz couldn't write your settings.")
        }
        // Keep fields this app doesn't know (written by the command line, another app
        // or a newer Geniuz): only the ones it does know are replaced.
        // A file that exists but can't be read as settings is left alone, as the
        // command line does: saving over it would lose what's in it.
        // "Can't be read" means what it means for loadSettings: a field of the wrong type
        // counts too, or the copy in memory would be saved over the person's own values.
        if let existing = FileManager.default.contents(atPath: path) {
            guard let old = (try? JSONSerialization.jsonObject(with: existing)) as? [String: Any],
                  (try? JSONDecoder().decode(GeniuzSettings.self, from: existing)) != nil else {
                return refuse("Not saved: \(path) can't be read as settings, and saving over it would lose what's in it. Fix it, or move it aside.")
            }
            merged = old.merging(merged) { _, mine in mine }
        }
        guard let data = try? JSONSerialization.data(withJSONObject: merged, options: [.prettyPrinted, .sortedKeys]) else {
            return refuse("Geniuz couldn't write your settings.")
        }

        let tmp = path + ".tmp"
        do {
            try data.write(to: URL(fileURLWithPath: tmp), options: .atomic)
            try FileManager.default.removeItem(atPath: path)
        } catch {
            // First write or rename-source-doesn't-exist — both are fine
        }
        do {
            try FileManager.default.moveItem(atPath: tmp, toPath: path)
        } catch {
            // moveItem fails if destination exists; fall back to direct write
            try? data.write(to: URL(fileURLWithPath: path), options: .atomic)
            try? FileManager.default.removeItem(atPath: tmp)
        }

        DispatchQueue.main.async { [weak self] in
            self?.settings = next
            self?.settingsSaveError = nil
        }
        return true
    }

    // MARK: - CLI on PATH

    /// Is `geniuz` resolvable on the user's actual PATH?
    ///
    /// Matches the shell's `which geniuz` semantics exactly — runs `/usr/bin/which`
    /// as a subprocess against a shell-set PATH and checks the exit code. This is
    /// more honest than iterating a candidate list: if the user's shell can't find
    /// `geniuz`, the menu-bar affordance must appear regardless of whether a stale
    /// binary exists at some path that isn't currently on PATH.
    ///
    /// Previous candidate-list implementation would return true for stale binaries
    /// at `~/.geniuz/bin/geniuz` or similar that a prior install-script wrote but
    /// the user's login-shell PATH doesn't include. That hid the affordance from
    /// users who still needed it — false positive.
    func checkCliOnPath() -> Bool {
        // The app links the command into ~/.local/bin or Homebrew's folder, and an earlier
        // install may have linked it into /usr/local/bin, so these are the only paths worth
        // checking for "did the install work." A `which geniuz` spawn would match shell semantics
        // more broadly but won't inherit the user's login PATH under sandbox.
        // A link in ~/.local/bin only counts if that folder is on the PATH, or our
        // line adding it is in the shell's startup file (CommandInstaller).
        commandInstaller().alreadyInstalled()
    }

    /// The PATH a new Terminal window would have, asked of the shell once per launch.
    private lazy var terminalPath: [String]? = loginShellPath()
    private let terminalPathLock = NSLock()

    private func commandInstaller() -> CommandInstaller {
        terminalPathLock.lock()
        let path = terminalPath
        terminalPathLock.unlock()
        var installer = CommandInstaller(home: realHome, bundled: geniuzBinaryPath, shell: userShell, pathDirs: path)
        installer.mayAddPathLine = !UserDefaults.standard.bool(forKey: Self.addedPathLineKey)
        return installer
    }

    /// Set once this app has added its PATH line to a startup file, so that a person
    /// who removes the line is not given it back at the next launch.
    private static let addedPathLineKey = "addedCommandPathLine"

    /// Run the quiet install and remember if it wrote the PATH line.
    private func installCommandQuietly() -> Bool {
        let outcome = commandInstaller().install()
        if case .linkedAndPathAdded = outcome { UserDefaults.standard.set(true, forKey: Self.addedPathLineKey) }
        return outcome != .notPossible
    }

    private var userShell: String {
        if let pw = getpwuid(getuid()), let sh = pw.pointee.pw_shell { return String(cString: sh) }
        return "/bin/zsh"
    }

    /// The menu's button, for when the quiet install at launch wasn't possible: tries it
    /// again, then /usr/local/bin, for which macOS asks for a password in its own dialog.
    func installCommand() {
        guard !runningFromTemporaryLocation else { return }
        let bundled = geniuzBinaryPath
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }
            let ok = self.installCommandQuietly() || self.linkWithAdminPrompt(bundled)
            DispatchQueue.main.async {
                self.cliInstallFailed = !ok
                self.cliOnPath = self.checkCliOnPath()
            }
        }
    }

    private func linkWithAdminPrompt(_ bundled: String) -> Bool {
        // As without a password: an old link is replaced, a real file that isn't ours never is.
        let fm = FileManager.default
        let target = "/usr/local/bin/geniuz"
        if fm.fileExists(atPath: target) && (try? fm.destinationOfSymbolicLink(atPath: target)) == nil {
            return false
        }
        // The shell checks again as root, in case the file appeared in between.
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = CommandInstaller.adminLinkArguments(bundled: bundled, target: target)
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return false }
        process.waitUntilExit()
        return process.terminationStatus == 0
    }

    /// GUI apps don't read shell profiles, so ask the shell what PATH a terminal would have.
    private func loginShellPath() -> [String]? {
        // Asked of the person's own shell: a bash user's PATH is not what zsh would say.
        // A shell this doesn't know how to ask gives nil, "unknown".
        let shell = userShell
        let process = Process()
        switch (shell as NSString).lastPathComponent {
        case "zsh":
            process.executableURL = URL(fileURLWithPath: shell)
            process.arguments = ["-ilc", "print -r -- $PATH"]
        case "bash":
            process.executableURL = URL(fileURLWithPath: shell)
            process.arguments = ["-lc", "printf '%s\\n' \"$PATH\""]
        default:
            return nil
        }
        let out = Pipe()
        process.standardOutput = out
        process.standardError = FileHandle.nullDevice
        process.standardInput = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return nil }
        let timeout = DispatchWorkItem { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + 3, execute: timeout)
        let data = out.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        timeout.cancel()
        guard process.terminationStatus == 0, let text = String(data: data, encoding: .utf8) else { return nil }
        let lines = text.split(separator: "\n")
        return lines.last.map { $0.split(separator: ":").map(String.init) }
    }

    // MARK: - Direct SQLite folder read

    /// One memory tuple as displayed in the popover.
    /// `parentUuid == uuid` for root memories (the Geniuz convention),
    /// or different for follow-ups; the menu uses this to render threading.
    struct RecentMemory: Identifiable, Equatable {
        let id: String           // memory_uuid
        let gist: String
        let parentUuid: String?  // nil only when the row stored NULL; populated rows match the convention
        let createdAt: String?   // UTC, `YYYY-MM-DD HH:MM:SS`
        /// The folder it is in, where that is known: what a click on its row opens it by.
        var folderID: String? = nil
        /// That folder's name, set only where the list holds more than one folder's
        /// memories, so a row says which.
        var folderName: String? = nil
        /// A row's own identity: a copy of a folder holds memories with the same IDs.
        var rowID: String { "\(folderID ?? ""):\(id)" }
        /// "11:24 AM", "Yesterday at 9:16 PM", "Dec 3" (`MenuRecent.when`).
        var when: String? {
            guard let raw = createdAt, let date = storedTime.date(from: String(raw.prefix(19)).replacingOccurrences(of: "T", with: " ")) else { return nil }
            return MenuRecent.when(date)
        }
        var isThreadFollowup: Bool {
            // A follow-up has a parent and that parent isn't itself.
            guard let p = parentUuid else { return false }
            return p != id
        }
    }

    private struct FolderInfo {
        var exists: Bool = false
        var memories: Int = 0
        var memoriesArePart = false
        var recentMemories: [RecentMemory] = []
        var recentGists: [String] = []  // legacy, kept so existing call sites compile
    }

    /// A folder's file opened to be read and nothing else, or nil where it can't be.
    /// The caller closes it.
    private func openForReading(_ path: String) -> OpaquePointer? {
        // Read through the WAL, or the newest memories wouldn't show until they
        // were flushed to the main file. That needs to touch the -shm file, so
        // a folder this app can't write to falls back to reading the main file
        // alone: slightly behind beats blank.
        var db: OpaquePointer?
        for mode in ["mode=ro", "mode=ro&immutable=1"] {
            if db != nil { sqlite3_close(db); db = nil }
            let uri = FolderURI.uri(path, query: mode)
            let rc = sqlite3_open_v2(uri, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX | SQLITE_OPEN_URI, nil)
            // A failed open still hands back a handle: close it, or it passes for an open folder.
            guard rc == SQLITE_OK else { sqlite3_close(db); db = nil; continue }
            if sqlite3_exec(db, "SELECT 1 FROM memories LIMIT 1", nil, nil, nil) == SQLITE_OK { return db }
        }
        // Opened and not readable is not open: SQLite reads nothing of a file until it is asked.
        sqlite3_close(db)
        return nil
    }

    /// The newest `limit` memories of an open folder, newest first, with the parent
    /// each answers so the menu can mark a reply.
    private func newestMemories(_ db: OpaquePointer?, limit: Int) -> [RecentMemory] {
        var rows: [RecentMemory] = []
        var stmt: OpaquePointer?
        let sql = """
            SELECT memory_uuid,
                   COALESCE(json_extract(payload, '$.gist'),
                            substr(json_extract(payload, '$.content'), 1, 100)),
                   parent_uuid,
                   created_at
            FROM memories
            ORDER BY created_at DESC, rowid DESC
            LIMIT \(max(limit, 0))
        """
        if sqlite3_prepare_v2(db, sql, -1, &stmt, nil) == SQLITE_OK {
            while sqlite3_step(stmt) == SQLITE_ROW {
                let id = sqlite3_column_text(stmt, 0).map { String(cString: $0) } ?? ""
                let gist = sqlite3_column_text(stmt, 1).map { String(cString: $0) } ?? ""
                let parent = sqlite3_column_text(stmt, 2).map { String(cString: $0) }
                let created = sqlite3_column_text(stmt, 3).map { String(cString: $0) }
                rows.append(RecentMemory(id: id, gist: gist, parentUuid: parent, createdAt: created))
            }
        }
        sqlite3_finalize(stmt)
        return rows
    }

    private func readFolder(shown: String?) -> FolderInfo {
        var info = FolderInfo()
        let path = folderPath(shown: shown)

        let fileExists = FileManager.default.fileExists(atPath: path)
        NSLog("[geniuz-app] readFolder path=%@ exists=%d", path, fileExists ? 1 : 0)

        guard fileExists else { return info }
        info.exists = true

        guard let db = openForReading(path) else { return info }
        defer { sqlite3_close(db) }

        // Memory count
        var stmt: OpaquePointer?
        if sqlite3_prepare_v2(db, "SELECT COUNT(*) FROM memories", -1, &stmt, nil) == SQLITE_OK {
            if sqlite3_step(stmt) == SQLITE_ROW {
                info.memories = Int(sqlite3_column_int(stmt, 0))
            }
        }
        sqlite3_finalize(stmt)

        // Fetch up to 20 to give the settings UI headroom (recent_memories_count caps
        // display, not fetch). Each row carries its folder's ID where the binary's list
        // names the folder at this path, so a click on it can open it.
        let folderID = shownFolder(in: cachedFolders, shown: shown)?.uuid
        info.recentMemories = newestMemories(db, limit: 20).map { row in
            var row = row
            row.folderID = folderID
            return row
        }
        info.recentGists = info.recentMemories.map(\.gist)

        NSLog("[geniuz-app] folder: %d memories, %d recent", info.memories, info.recentMemories.count)
        return info
    }

    // MARK: - Every folder's newest memories

    /// What the last read of every folder was made from, and what it gave. On the
    /// refresh queue only, like the folder cache.
    private var allFoldersStamp = ""
    private var allFoldersNewest: [RecentMemory] = []

    /// When a folder's file, or the log beside it that new memories land in first, last changed.
    private func lastChanged(_ path: String) -> Date? {
        let fm = FileManager.default
        let dates = [path, path + "-wal"].compactMap { (try? fm.attributesOfItem(atPath: $0))?[.modificationDate] as? Date }
        return dates.max()
    }

    /// The `keep` newest memories of all the folders together, each with its folder.
    /// Only the few folders that can hold them are opened (`MenuRecent.candidates`),
    /// and only when one of those has changed since the last look: between times this
    /// costs a look at each folder's file date.
    private func readAllFolders(_ folders: [FolderOption], keep: Int) -> FolderInfo {
        var info = FolderInfo()
        info.exists = true
        info.memories = folders.reduce(0) { $0 + ($1.memories ?? 0) }
        info.memoriesArePart = folders.contains { $0.memories == nil }

        let picked = MenuRecent.candidates(folders, keep: keep) { self.lastChanged($0.path) }
        let stamp = "\(keep)|" + picked.map { f in
            "\(f.uuid)|\(f.name)|\(self.lastChanged(f.path)?.timeIntervalSince1970 ?? 0)"
        }.joined(separator: ",")
        if stamp != allFoldersStamp {
            // A folder that couldn't be opened is tried again at the next look, not left out
            // until some folder's file changes.
            var allOpened = true
            let lists: [[RecentMemory]] = picked.map { f in
                guard let db = openForReading(f.path) else { allOpened = false; return [] }
                defer { sqlite3_close(db) }
                return newestMemories(db, limit: keep).map { row in
                    var row = row
                    row.folderID = f.uuid
                    row.folderName = f.name
                    return row
                }
            }
            allFoldersNewest = MenuRecent.newest(lists, keep: keep)
            allFoldersStamp = allOpened ? stamp : ""
            NSLog("[geniuz-app] all folders: read %d of %d, %d recent", picked.count, folders.count, allFoldersNewest.count)
        }
        info.recentMemories = allFoldersNewest
        info.recentGists = allFoldersNewest.map(\.gist)
        return info
    }

    // MARK: - MCP config

    private enum ClaudeEntry {
        case absent, broken, healthy, unreadable
    }

    private var claudeIsPresent: Bool {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: claudeBundleID) != nil
            || FileManager.default.fileExists(atPath: (claudeConfigPath as NSString).deletingLastPathComponent)
    }

    /// Set once Geniuz has connected to Claude Desktop. If the entry is gone after that,
    /// the person removed it, and it stays removed until they ask again.
    private var connectedOnceMarker: String { "\(dataDir)/claude-connected" }
    private var welcomedMarker: String { "\(dataDir)/welcomed" }

    private func writeMarker(_ path: String) {
        try? FileManager.default.createDirectory(atPath: dataDir, withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: path, contents: Data())
    }

    /// An entry isn't a connection: Claude can't start a program that's gone.
    private func readClaudeEntry(runIt: Bool) -> ClaudeEntry {
        let data: Data
        switch ClaudeConfig.found(atPath: claudeConfigPath) {
        case .nothing: return .absent
        // There and not to be read: never taken for a file with no entry, or the next
        // step would write a new one in its place.
        case .unreadable: return .unreadable
        case .bytes(let bytes): data = bytes
        }
        guard let json = ClaudeConfig.settings(in: data),
              let servers = ClaudeConfig.servers(in: json) else { return .unreadable }
        guard let entry = ClaudeConfig.entry(in: servers) else { return .absent }
        // The person's own way to a Geniuz somewhere else is not ours to judge or repair.
        guard ClaudeConfig.makesWay(entry) else { return .healthy }
        let command = entry["command"] as? String ?? ""
        guard command.hasPrefix("/") else { return .healthy }
        return ClaudeCommand.works(command, probe: runIt) ? .healthy : .broken
    }

    /// Connect without asking, repair without asking, and leave alone anything the
    /// person removed themselves. Runs on the main thread after each refresh.
    private func settleClaudeConnection(_ entry: ClaudeEntry) {
        claudeFound = claudeIsPresent
        claudeConfigUnreadable = false
        guard !runningFromTemporaryLocation else { return }
        let fm = FileManager.default
        switch entry {
        case .healthy:
            mcpInstalled = true
            if !fm.fileExists(atPath: connectedOnceMarker) { writeMarker(connectedOnceMarker) }
        case .broken:
            mcpInstalled = false
            connectClaude(thenOfferRestart: true)
        case .absent:
            mcpInstalled = false
            if claudeFound && !fm.fileExists(atPath: connectedOnceMarker) {
                connectClaude(thenOfferRestart: true)
            }
        case .unreadable:
            mcpInstalled = false
            claudeConfigUnreadable = true
        }
    }

    func configureClaudeConnection() {
        connectClaude(thenOfferRestart: false)
    }

    private func connectClaude(thenOfferRestart: Bool) {
        guard !runningFromTemporaryLocation else { return }

        // Never replace settings we can't make sense of: they're Claude's, and may be
        // someone's work. ClaudeConfig decides, and writes; it is tested on files of its own.
        switch ClaudeConfig.connect(command: geniuzBinaryPath, atPath: claudeConfigPath) {
        case .connected:
            break
        case .leftAlone:
            claudeConfigUnreadable = true
            return
        case .failed:
            NSLog("[geniuz-app] couldn't write the Claude Desktop config")
            return
        }
        writeMarker(connectedOnceMarker)
        mcpInstalled = true

        // Snapshot Claude Desktop PIDs at configure time; banner clears when they all exit
        // and at least one replacement has launched. If Claude isn't open, it'll load Geniuz when it opens.
        let runningClaudes = NSWorkspace.shared.runningApplications
            .filter { $0.bundleIdentifier == claudeBundleID }
            .map { $0.processIdentifier }
        claudeAtConfigureTime = Set(runningClaudes)
        claudeSeenAfterConfigure = []
        restartRequired = !runningClaudes.isEmpty

        NSLog("[geniuz-app] configured — Claude PIDs at configure time: %@",
              claudeAtConfigureTime.map(String.init).joined(separator: ","))

        if thenOfferRestart && restartRequired {
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in self?.offerClaudeRestart() }
        }
    }

    private func offerClaudeRestart() {
        guard restartRequired else { return }
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Geniuz is connected to Claude Desktop"
        alert.informativeText = "Restart Claude once to start using it."
        alert.addButton(withTitle: "Restart Claude")
        alert.addButton(withTitle: "Later")
        if alert.runModal() == .alertFirstButtonReturn {
            restartClaude()
        }
    }

    /// On the refresh queue. A plain file at the root and an open Claude are looked at
    /// every time; Geniuz is asked what the move waits for at most once a minute.
    private func firstFolderWaitsOnClaude(claudes: Set<Int32>, answeredFor: String?) -> Bool {
        guard !claudes.isEmpty,
              FirstFolderNotice.worthAsking(dataDir: dataDir, answeredFor: answeredFor, version: appVersion) else {
            firstFolderLastAnswer = false
            return false
        }
        if Date().timeIntervalSince(firstFolderAskedAt) < 60 { return firstFolderLastAnswer }
        firstFolderAskedAt = Date()
        // The check always exits 0 with its answer; nil means it couldn't be run, and
        // then nothing is offered.
        guard let check = runGeniuz(["folder", "move-first", "--check", "--json"]) else {
            firstFolderLastAnswer = false
            return false
        }
        firstFolderLastAnswer = FirstFolderNotice.shouldShow(check: check, claudes: claudes, parent: FirstFolderNotice.parentPID)
        return firstFolderLastAnswer
    }

    /// The first-folder notice is answered once per version, either way. Restarting
    /// asks first: Claude quits, and whatever it is in the middle of stops.
    func answerFirstFolderNotice(restart: Bool) {
        if restart {
            NSApp.activate(ignoringOtherApps: true)
            let alert = NSAlert()
            alert.messageText = "Restart Claude now?"
            alert.informativeText = "Claude quits and opens again, and My memory moves into a folder of its own. Anything Claude is in the middle of, such as an answer being written, stops."
            alert.addButton(withTitle: "Restart Claude")
            alert.addButton(withTitle: "Cancel")
            guard alert.runModal() == .alertFirstButtonReturn else { return }
        }
        UserDefaults.standard.set(appVersion, forKey: firstFolderNoticeKey)
        firstFolderWaitsOnClaude = false
        if restart { restartClaude() }
    }

    func restartClaude() {
        // One at a time: a second press while the first is waited for would wait for the
        // Claude the first one has just opened, and call it one that never ended.
        guard !restartingClaude else { return }
        let running = NSWorkspace.shared.runningApplications.filter { $0.bundleIdentifier == claudeBundleID }
        guard let url = running.first?.bundleURL
                ?? NSWorkspace.shared.urlForApplication(withBundleIdentifier: claudeBundleID) else { return }
        restartingClaude = true
        running.forEach { $0.terminate() }
        reopen(url, once: running, attempts: 40)
    }

    /// Claude may ask to save or take a moment to quit, so wait for it rather than guess:
    /// for the very ones asked to quit, not for one the person has opened since.
    private func reopen(_ url: URL, once closing: [NSRunningApplication], attempts: Int) {
        if closing.contains(where: { !$0.isTerminated }) {
            guard attempts > 0 else {
                restartingClaude = false
                claudeIsStillOpen(url)
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
                self?.reopen(url, once: closing, attempts: attempts - 1)
            }
            return
        }
        restartingClaude = false
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, _ in }
    }

    /// It was asked to quit and hasn't ended: it may be asking the person something, or
    /// macOS keeps it running in the background (macOS 27, seen with Claude: gone from the
    /// screen, its Geniuz servers still the old ones). Bring it back rather than leave
    /// someone without it, and say what ends it.
    private func claudeIsStillOpen(_ url: URL) {
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, _ in }
        // From the run loop, not the main queue, which would stand still until it is answered.
        RunLoop.main.perform {
            NSApp.activate(ignoringOtherApps: true)
            let alert = NSAlert()
            alert.messageText = "Claude hasn\u{2019}t restarted yet"
            alert.informativeText = "If it\u{2019}s asking you something, answer that first. Otherwise quit Claude, and if its icon stays in the Dock, Control-click it and choose Stop Running in Background. Then open Claude again."
            alert.addButton(withTitle: "OK")
            alert.runModal()
        }
    }

    /// A menubar app shows nothing when it opens, so the first launch opens the dashboard.
    func welcomeOnFirstLaunch() {
        guard !runningFromTemporaryLocation else { return }
        // From the file, not the copy in memory: this runs at launch, before the first
        // refresh has read the file, so that copy still holds the defaults. A file that
        // is there but can't be read (nil) is left alone, and so is launch at login.
        let current = loadSettings()
        guard !FileManager.default.fileExists(atPath: welcomedMarker) else {
            // Say what's true: someone may have turned this off in System Settings.
            // Only that one field is written, into the file as it stands, so every
            // other choice in it stays as the person left it.
            guard current != nil else { return }
            let enabled = SMAppService.mainApp.status == .enabled
            if let existing = FileManager.default.contents(atPath: settingsPath) {
                if let data = SettingsFile.settingLaunchAtLogin(enabled, in: existing) {
                    try? data.write(to: URL(fileURLWithPath: settingsPath), options: .atomic)
                }
            } else if !enabled {
                var next = GeniuzSettings()
                next.launchAtLogin = false
                saveSettings(next)
            }
            return
        }
        writeMarker(welcomedMarker)
        if let current = current {
            applyLaunchAtLogin(current.launchAtLogin)
        }
        openDashboard()
    }

    private func applyLaunchAtLogin(_ on: Bool) {
        do {
            if on {
                if SMAppService.mainApp.status != .enabled { try SMAppService.mainApp.register() }
            } else if SMAppService.mainApp.status == .enabled {
                try SMAppService.mainApp.unregister()
            }
        } catch {
            NSLog("[geniuz-app] launch at login: %@", error.localizedDescription)
        }
    }

    // MARK: - Claude Code

    var claudeCodePresent: Bool {
        FileManager.default.fileExists(atPath: "\(realHome)/.claude")
    }

    func checkClaudeCodeConnected() -> Bool {
        guard let data = FileManager.default.contents(atPath: "\(realHome)/.claude.json"),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let servers = json["mcpServers"] as? [String: Any] else { return false }
        return servers.keys.contains { $0.lowercased() == "geniuz" }
    }

    /// Claude Code installs itself outside the PATH a GUI app gets.
    private var claudeCodeBinary: String? {
        let fm = FileManager.default
        return ["\(realHome)/.local/bin/claude", "\(realHome)/.claude/local/claude",
                "/opt/homebrew/bin/claude", "/usr/local/bin/claude"]
            .first { fm.isExecutableFile(atPath: $0) }
    }

    /// Only when asked: this reaches every Claude Code session on the computer.
    func connectClaudeCode() {
        let binary = geniuzBinaryPath
        guard let claude = claudeCodeBinary else {
            NSLog("[geniuz-app] Claude Code: no claude program in the usual places")
            claudeCodeFailed = true
            return
        }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let process = Process()
            process.executableURL = URL(fileURLWithPath: claude)
            process.arguments = ["mcp", "add", "--scope", "user", "Geniuz", "--", binary, "mcp", "serve"]
            process.standardOutput = FileHandle.nullDevice
            let err = Pipe()
            process.standardError = err
            let ran = (try? process.run()) != nil
            let detail = ran ? err.fileHandleForReading.readDataToEndOfFile() : Data()
            if ran { process.waitUntilExit() }
            let ok = ran && process.terminationStatus == 0
            if !ok { NSLog("[geniuz-app] Claude Code connect failed: %@", String(decoding: detail, as: UTF8.self)) }
            DispatchQueue.main.async {
                self?.claudeCodeConnected = self?.checkClaudeCodeConnected() ?? false
                self?.claudeCodeFailed = !ok
            }
        }
    }

    // MARK: - Claude Desktop lifecycle

    @objc private func appLaunched(_ note: Notification) {
        guard restartRequired,
              let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
              app.bundleIdentifier == claudeBundleID else { return }
        let pid = app.processIdentifier
        if !claudeAtConfigureTime.contains(pid) {
            claudeSeenAfterConfigure.insert(pid)
            evaluateRestartState()
        }
    }

    @objc private func appTerminated(_ note: Notification) {
        guard restartRequired,
              let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
              app.bundleIdentifier == claudeBundleID else { return }
        let pid = app.processIdentifier
        claudeAtConfigureTime.remove(pid)
        evaluateRestartState()
    }

    private func evaluateRestartState() {
        // Banner clears when every Claude instance present at configure time has exited
        // AND at least one new Claude instance has launched since.
        if claudeAtConfigureTime.isEmpty && !claudeSeenAfterConfigure.isEmpty {
            DispatchQueue.main.async { [weak self] in
                self?.restartRequired = false
                NSLog("[geniuz-app] restart-required banner cleared — Claude Desktop replaced")
            }
        }

        // Edge case: configure was clicked with no Claude running. First launch counts as "restarted."
        if claudeAtConfigureTime.isEmpty && claudeSeenAfterConfigure.isEmpty {
            // Nothing to do — wait for a launch.
        }
    }

    // MARK: - Settings window + mutation helper

    /// Mutate-and-save a single settings field. Used by the SettingsView's
    /// SwiftUI bindings — each control gets a Binding that calls this in its
    /// setter so changes persist on every flip/edit (Mac convention: save on
    /// change, no apply/cancel).
    func updateSettings(_ mutate: (inout GeniuzSettings) -> Void) {
        var next = settings
        mutate(&next)
        let was = settings.launchAtLogin
        // Launch at login follows only a saved change, so it never disagrees with the file.
        guard saveSettings(next) else { return }
        if next.launchAtLogin != was || next.launchAtLogin {
            applyLaunchAtLogin(next.launchAtLogin)
        }
    }

    /// How the dashboard is opened from here: brought to the front, and, where this
    /// menu was itself started on another data directory (GENIUZ_HOME), started on the
    /// same one. Otherwise the menu would list one directory's memories and open a
    /// window on another's.
    private func dashboardConfiguration() -> NSWorkspace.OpenConfiguration {
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        if let home = ProcessInfo.processInfo.environment["GENIUZ_HOME"], !home.isEmpty {
            config.environment = ["GENIUZ_HOME": home]
        }
        return config
    }

    /// Launch the dashboard nested inside this app. Asking by URL scheme could reach a
    /// stale registration, since macOS remembers every temporary location an app ran from.
    func openDashboard() {
        closeMenu?()
        guard let nested = Bundle.main.url(forResource: "Geniuz", withExtension: "app") else {
            showDashboardError("This copy of Geniuz is missing its dashboard. Download it again from geniuz.life.")
            return
        }
        NSWorkspace.shared.openApplication(at: nested, configuration: dashboardConfiguration()) { [weak self] _, error in
            if let error = error {
                self?.showDashboardError("Try again in a moment. Details: \(error.localizedDescription)")
            }
        }
    }

    /// A row of the menu: the dashboard opens showing that memory, as it shows any
    /// memory, on whatever page it was. Where the row's folder isn't known, or an ID
    /// isn't one a link can carry, the dashboard is opened as it is.
    func openMemory(_ memory: RecentMemory) {
        guard let nested = Bundle.main.url(forResource: "Geniuz", withExtension: "app"),
              let folder = memory.folderID,
              let link = MenuRecent.link(folder: folder, memory: memory.id) else {
            openDashboard()
            return
        }
        closeMenu?()
        // Handed to this copy of the dashboard by path, as Settings is (see openSettings).
        NSWorkspace.shared.open([link], withApplicationAt: nested, configuration: dashboardConfiguration()) { [weak self] _, error in
            if let error = error {
                self?.showDashboardError("Try again in a moment. Details: \(error.localizedDescription)")
            }
        }
    }

    private func showDashboardError(_ detail: String) {
        DispatchQueue.main.async {
            let alert = NSAlert()
            alert.messageText = "Couldn't open the dashboard"
            alert.informativeText = detail
            alert.alertStyle = .warning
            alert.runModal()
        }
    }

    /// Settings live in one place, the dashboard, as on Windows and Linux (Jack,
    /// 10 Nov 2026: "having all settings in one place is preferable"). The gear
    /// opens the dashboard at its Settings page. If the dashboard can't be opened,
    /// the small About window comes up instead: it is what's useful then.
    func openSettings() {
        guard let nested = Bundle.main.url(forResource: "Geniuz", withExtension: "app"),
              let page = URL(string: "geniuz://settings") else {
            openAbout()
            return
        }
        closeMenu?()
        // Handed to this copy of the dashboard by path, not by asking macOS who owns
        // the scheme: it remembers every temporary place an app once ran from.
        NSWorkspace.shared.open([page], withApplicationAt: nested, configuration: dashboardConfiguration()) { [weak self] _, error in
            if error != nil {
                DispatchQueue.main.async { self?.openAbout() }
            }
        }
    }

    /// The About window: what this copy of Geniuz is and whether it is connected,
    /// with the two things worth doing when the dashboard won't open. Lazy-created
    /// and reused. Activates the app so the window receives focus (LSUIElement =
    /// true means we're not normally focusable).
    func openAbout() {
        if settingsWindowController == nil {
            let view = GeniuzAboutView(service: self)
            let hosting = NSHostingController(rootView: view)
            let window = NSWindow(contentViewController: hosting)
            window.styleMask = [.titled, .closable, .resizable]
            window.title = "About Geniuz"
            window.setContentSize(NSSize(width: 420, height: 460))
            window.minSize = NSSize(width: 380, height: 320)
            window.center()
            window.isReleasedWhenClosed = false
            settingsWindowController = NSWindowController(window: window)
        }
        settingsWindowController?.showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
}


// MARK: - Move to Applications

/// macOS runs a downloaded app that hasn't been dragged to Applications from a random
/// path that disappears when it quits. Offer to fix that before anything points there.
enum ApplicationsMover {
    private static let destination = "/Applications/Geniuz.app"

    static var isNeeded: Bool {
        let path = Bundle.main.bundlePath
        return path.contains("/AppTranslocation/") || path.hasPrefix("/Volumes/")
    }

    /// A newer copy beside an older `Geniuz.app` in Applications: Finder's "Keep Both".
    static var olderCopyVersion: String? {
        let home = AppCopies.identity(ofAppAt: destination)
        let mine = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
        let replace = AppCopies.shouldReplaceHome(
            myPath: Bundle.main.bundlePath, myVersion: mine, myBundleID: Bundle.main.bundleIdentifier,
            homeVersion: FileManager.default.fileExists(atPath: destination) ? home.version : nil,
            homeBundleID: home.bundleID)
        return replace ? home.version : nil
    }

    /// Offer to become the one copy. Returns true if this copy should carry on as it
    /// is (the person chose to keep both); otherwise it has moved and is quitting.
    static func offerToReplaceOlderCopy(_ older: String) -> Bool {
        let mine = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Replace the older Geniuz?"
        alert.informativeText = "There are two copies of Geniuz in Applications: this one (\(mine)) and an older one (\(older)). "
            + "Until the older one is replaced, Terminal and your AI go on using it. "
            + "It goes to the Trash; your memories aren't in it and aren't touched."
        alert.addButton(withTitle: "Replace")
        alert.addButton(withTitle: "Keep Both")
        guard alert.runModal() == .alertFirstButtonReturn else { return true }
        // The dialog may have sat open a while. Look again before anything goes to the
        // Trash: if Geniuz.app is no longer that same older copy (replaced by hand,
        // removed, updated), there is nothing here to do.
        guard olderCopyVersion == older else { return true }
        let duplicate = Bundle.main.bundleURL
        do {
            try move()
            // This copy has done its job: one Geniuz in Applications, not two of the same.
            // If it can't be trashed, the replacement still happened, and a second copy
            // of the same version is harmless: it never asks this again.
            try? FileManager.default.trashItem(at: duplicate, resultingItemURL: nil)
            run("/usr/bin/open", ["-n", destination])
        } catch {
            let failed = NSAlert()
            failed.messageText = "Couldn't replace the older Geniuz"
            failed.informativeText = "Quit Geniuz, drag the new one to Applications again and choose Replace. Details: \(error.localizedDescription)"
            failed.runModal()
            return true
        }
        NSApp.terminate(nil)
        return false
    }

    static func offer() {
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Move Geniuz to Applications?"
        alert.informativeText = "Geniuz needs to be in Applications to stay connected to Claude."
        alert.addButton(withTitle: "Move to Applications")
        alert.addButton(withTitle: "Quit")
        guard alert.runModal() == .alertFirstButtonReturn else {
            NSApp.terminate(nil)
            return
        }
        do {
            try move()
            run("/usr/bin/open", ["-n", destination])
        } catch {
            let failed = NSAlert()
            failed.messageText = "Couldn't move Geniuz"
            failed.informativeText = "Drag Geniuz to Applications in Finder, then open it from there. Details: \(error.localizedDescription)"
            failed.runModal()
        }
        NSApp.terminate(nil)
    }

    private static func move() throws {
        let fm = FileManager.default
        if fm.fileExists(atPath: destination) {
            // An older copy goes to the Trash, so it can still be recovered. Memories aren't in it.
            let me = NSRunningApplication.current.processIdentifier
            NSWorkspace.shared.runningApplications
                .filter { $0.bundleIdentifier == Bundle.main.bundleIdentifier && $0.processIdentifier != me }
                .forEach { $0.terminate() }
            try fm.trashItem(at: URL(fileURLWithPath: destination), resultingItemURL: nil)
        }
        guard run("/usr/bin/ditto", [Bundle.main.bundlePath, destination]) == 0 else {
            throw CocoaError(.fileWriteNoPermission)
        }
        run("/usr/bin/xattr", ["-dr", "com.apple.quarantine", destination])
    }

    @discardableResult
    private static func run(_ tool: String, _ arguments: [String]) -> Int32 {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return -1 }
        process.waitUntilExit()
        return process.terminationStatus
    }
}
