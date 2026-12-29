//
//  GeniuzTests.swift
//  GeniuzTests
//
//  Created by Jack C Crawford 2 on 3/30/26.
//

import AppKit
import Foundation
import SwiftUI
import Testing
@testable import Geniuz

/// When the menu offers to restart Claude so My memory can move (FirstFolderNotice).
struct FirstFolderNoticeTests {
    /// A data directory of its own, with a My memory at its root unless told not to.
    func dataDir(memory: Bool = true) throws -> String {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("geniuz-notice-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if memory {
            FileManager.default.createFile(atPath: dir.appendingPathComponent("memory.db").path, contents: Data([1, 2, 3]))
        }
        return dir.path
    }

    // MARK: worth asking

    @Test func worthAskingForAPlainFileNotYetAnswered() throws {
        let dir = try dataDir()
        #expect(FirstFolderNotice.worthAsking(dataDir: dir, answeredFor: nil, version: "5.3.3"))
        #expect(FirstFolderNotice.worthAsking(dataDir: dir, answeredFor: "5.3.2", version: "5.3.3"))
        #expect(!FirstFolderNotice.worthAsking(dataDir: dir, answeredFor: "5.3.3", version: "5.3.3"), "answered for this version")
    }

    @Test func notWorthAskingForNothingALinkOrAGuard() throws {
        #expect(!FirstFolderNotice.worthAsking(dataDir: try dataDir(memory: false), answeredFor: nil, version: "5.3.3"))
        let linked = try dataDir(memory: false)
        try FileManager.default.createSymbolicLink(atPath: (linked as NSString).appendingPathComponent("memory.db"), withDestinationPath: "ED4D2B12/memory.db")
        #expect(!FirstFolderNotice.worthAsking(dataDir: linked, answeredFor: nil, version: "5.3.3"), "the link a move leaves")
        let guarded = try dataDir(memory: false)
        try FileManager.default.createDirectory(atPath: (guarded as NSString).appendingPathComponent("memory.db"), withIntermediateDirectories: true)
        #expect(!FirstFolderNotice.worthAsking(dataDir: guarded, answeredFor: nil, version: "5.3.3"), "a guard directory")
    }

    // MARK: Geniuz's answer

    /// Claude (100) started 200, which started 300; 400 was started by launchd (1).
    let parents: [Int32: Int32] = [300: 200, 200: 100, 100: 1, 400: 1]
    func parent(_ pid: Int32) -> Int32? { parents[pid] }
    func answer(_ json: String) -> Data { Data(json.utf8) }
    func waits(_ pids: [Int32], why: String = "older") -> Data {
        answer(#"{"state":"waits_for_programs","programs":["# + pids.map { #"{"pid":\#($0),"program":"geniuz mcp serve","why":"\#(why)"}"# }.joined(separator: ",") + "]}")
    }

    @Test func shownWhenEveryProgramInTheWayIsClaudes() {
        #expect(FirstFolderNotice.shouldShow(check: waits([300]), claudes: [100], parent: parent))
        #expect(FirstFolderNotice.shouldShow(check: waits([300, 200]), claudes: [100], parent: parent))
    }

    @Test func notShownWhenAnotherProgramIsInTheWayToo() {
        #expect(!FirstFolderNotice.shouldShow(check: waits([300, 400]), claudes: [100], parent: parent), "a Claude Code session or a dashboard: a restart of Claude wouldn't do")
        #expect(!FirstFolderNotice.shouldShow(check: waits([400]), claudes: [100], parent: parent))
        #expect(!FirstFolderNotice.shouldShow(check: waits([999]), claudes: [100], parent: parent), "a process whose parent can't be told")
    }

    @Test func notShownForAnotherInstallOrOneNotKnown() {
        #expect(!FirstFolderNotice.shouldShow(check: waits([300], why: "elsewhere"), claudes: [100], parent: parent), "a restart starts it again as it was")
        #expect(!FirstFolderNotice.shouldShow(check: waits([300], why: "unknown"), claudes: [100], parent: parent))
    }

    @Test func notShownForAnyOtherAnswer() {
        for json in [#"{"state":"ready"}"#, #"{"state":"nothing"}"#, #"{"state":"stays","why":"there isn't room"}"#,
                     #"{"state":"waits_for_programs","programs":[]}"#, #"{"state":"waits_for_programs","programs":[{"program":"x"}]}"#, "not json"] {
            #expect(!FirstFolderNotice.shouldShow(check: answer(json), claudes: [100], parent: parent), "\(json)")
        }
        #expect(!FirstFolderNotice.shouldShow(check: waits([300]), claudes: [], parent: parent), "no Claude open")
    }

    @Test func aLoopInParentsEnds() {
        #expect(!FirstFolderNotice.descends(from: [100], 5, parent: { $0 == 5 ? 6 : 5 }))
    }

    @Test func theKernelGivesThisProcessItsParent() {
        let me = ProcessInfo.processInfo.processIdentifier
        #expect(FirstFolderNotice.parentPID(me) == getppid())
    }
}

/// The copy of the app these tests run inside.
struct TestHostTests {
    /// The app tells that it was started to host tests, and then starts nothing of its
    /// own (AppDelegate.startedByTests). If Xcode stops saying so the way the app
    /// listens for, this fails, and the app would again run as Geniuz during tests.
    @Test @MainActor func theAppKnowsItIsHostingTestsAndStartsNothing() {
        #expect(AppDelegate.startedByTests)
        #expect(!AppDelegate.startedGeniuz, "no service and no menu bar item: nothing reads or writes a data directory")
    }

    /// Each of the four names says it alone: Xcode's three for the copy hosting unit
    /// tests, and the one a UI test sets when it launches the app.
    @Test func anyOneOfFourNamesSaysTestsStartedIt() {
        #expect(!AppDelegate.startedByTests([:]))
        #expect(!AppDelegate.startedByTests(["HOME": "/Users/someone", "GENIUZ_HOME": "/somewhere"]))
        for name in ["XCTestConfigurationFilePath", "XCTestBundlePath", "XCTestSessionIdentifier", "GENIUZ_STARTED_BY_TESTS"] {
            #expect(AppDelegate.startedByTests([name: "1"]), "\(name)")
        }
    }
}

/// What the menu's Recent list is made of when it shows every folder (MenuRecent).
/// Claude Desktop's settings are Claude's, and may be someone's work: where the servers
/// should be named and something else is, Geniuz leaves the file as it is.
struct ClaudeConfigTests {
    private func settings(_ json: String) -> [String: Any] {
        (try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any]) ?? [:]
    }

    /// Any JSON value as text with its keys in order, so two can be compared.
    private func text(_ value: Any?) -> String {
        guard let value, let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) else { return "nothing" }
        return String(decoding: data, as: UTF8.self)
    }

    private func written(_ file: String?) -> String {
        text(ClaudeConfig.withGeniuz(command: "/Applications/Geniuz.app/geniuz", in: file.map { Data($0.utf8) }))
    }

    private let entry = #"{"args":["mcp","serve"],"command":"\/Applications\/Geniuz.app\/geniuz"}"#

    @Test func aFileThatNamesNoServersHasNoneYet() {
        #expect(ClaudeConfig.servers(in: settings(#"{}"#))?.isEmpty == true)
        #expect(ClaudeConfig.servers(in: settings(#"{"theme": "dark"}"#))?.isEmpty == true)
        #expect(ClaudeConfig.servers(in: settings(#"{"mcpServers": null}"#))?.isEmpty == true)
        #expect(ClaudeConfig.servers(in: settings(#"{"mcpServers": {}}"#))?.isEmpty == true)
    }

    @Test func theServersNamedAreRead() {
        let servers = ClaudeConfig.servers(in: settings(#"{"mcpServers": {"Geniuz": {"command": "/x"}, "other": {"command": "y"}}}"#))
        #expect(servers?.keys.sorted() == ["Geniuz", "other"])
    }

    @Test func anythingElseWhereTheServersBelongIsNotRead() {
        for odd in [#"{"mcpServers": []}"#, #"{"mcpServers": ["Geniuz"]}"#, #"{"mcpServers": "Geniuz"}"#,
                    #"{"mcpServers": 3}"#, #"{"mcpServers": true}"#] {
            #expect(ClaudeConfig.servers(in: settings(odd)) == nil, "\(odd)")
        }
    }

    @Test func theEntryIsGeniuzsOwnNameBeforeAnotherSpelling() {
        let both = settings(#"{"GENIUZ": {"command": "/shout"}, "Geniuz": {"command": "/own"}, "geniuz": {"command": "/older"}, "other": {"command": "x"}}"#)
        #expect(ClaudeConfig.entry(in: both)?["command"] as? String == "/own")
        // With only other spellings, the same one every time: the first in order.
        let others = settings(#"{"geniuz": {"command": "/older"}, "GENIUZ": {"command": "/shout"}, "other": {"command": "x"}}"#)
        for _ in 0..<20 {
            #expect(ClaudeConfig.entry(in: others)?["command"] as? String == "/shout")
        }
        #expect(ClaudeConfig.entry(in: settings(#"{"other": {"command": "x"}, "geniuz-team": {"command": "y"}}"#)) == nil)
        #expect(ClaudeConfig.entry(in: settings(#"{"Geniuz": "not an entry"}"#)) == nil)
    }

    @Test func aFirstConnectionMakesTheSettings() {
        #expect(written(nil) == #"{"mcpServers":{"Geniuz":\#(entry)}}"#)
        #expect(written(#"{}"#) == #"{"mcpServers":{"Geniuz":\#(entry)}}"#)
        #expect(written(#"{"mcpServers": null}"#) == #"{"mcpServers":{"Geniuz":\#(entry)}}"#)
        // A file that holds only `null` holds no settings yet, as `geniuz mcp install` takes it.
        #expect(written("null") == #"{"mcpServers":{"Geniuz":\#(entry)}}"#)
    }

    @Test func whatWasInTheSettingsIsKept() {
        let file = #"{"theme": "dark", "mcpServers": {"other": {"command": "x", "env": {"KEY": "kept"}}}}"#
        #expect(written(file) == #"{"mcpServers":{"Geniuz":\#(entry),"other":{"command":"x","env":{"KEY":"kept"}}},"theme":"dark"}"#)
    }

    @Test func everySpellingBecomesOneEntryThatKeepsItsOwnDataFolder() {
        let file = #"""
        {"mcpServers": {
          "GENIUZ": {"command": "/shout", "env": {"GENIUZ_HOME": "/data/shout"}},
          "Geniuz": {"command": "/gone", "env": {"GENIUZ_HOME": "/data/own"}},
          "geniuz": {"command": "/older"}
        }}
        """#
        let own = #"{"args":["mcp","serve"],"command":"\/Applications\/Geniuz.app\/geniuz","env":{"GENIUZ_HOME":"\/data\/own"}}"#
        for _ in 0..<20 {
            #expect(written(file) == #"{"mcpServers":{"Geniuz":\#(own)}}"#)
        }
    }

    /// An entry of this name that leads to a Geniuz somewhere else is the person's own. The
    /// app used to take it out, and its env with it, when it repaired another beside it.
    @Test func anEntryThatLeadsElsewhereIsLeft() {
        let start = #""command":"\/Applications\/Geniuz.app\/geniuz""#
        for entry in [#"{"args":["box","geniuz","mcp","serve"],"command":"ssh","env":{"GENIUZ_HOME":"x"}}"#,
                      #"{"command":"\/bin\/sh"}"#, #"{"url":"https:\/\/example.org\/mcp"}"#, #"{"command":"\/Volumes\/Not Here\/notes.sh"}"#] {
            for name in ["geniuz", "Geniuz"] {
                #expect(written(#"{"mcpServers": {"\#(name)": \#(entry)}}"#) == "nothing", "\(entry)")
            }
            // Beside one of ours, ours is brought up to date, with its own env and no other's.
            #expect(written(#"{"mcpServers": {"geniuz": \#(entry), "Geniuz": {"command": "/gone/geniuz", "env": {"OTHER": "y"}}}}"#)
                == #"{"mcpServers":{"geniuz":\#(entry),"Geniuz":{"args":["mcp","serve"],\#(start),"env":{"OTHER":"y"}}}}"#, "\(entry)")
            #expect(written(#"{"mcpServers": {"Geniuz": \#(entry), "geniuz": {"command": "/gone/geniuz"}}}"#)
                == #"{"mcpServers":{"geniuz":{"args":["mcp","serve"],\#(start)},"Geniuz":\#(entry)}}"#, "\(entry)")
        }
        // Another copy on this Mac, one whose program is gone, and one that starts nothing make way.
        for entry in [#"{"command": "/usr/local/bin/geniuz"}"#, #"{"command": "geniuz"}"#, #"{"command": "/x/geniuz.bin"}"#, #"{"command": "/x/clawmark"}"#, #"{"command": "/gone/notes.sh"}"#, #"{"command": ""}"#, "{}", "null", "3"] {
            #expect(written(#"{"mcpServers": {"geniuz": \#(entry)}}"#) == #"{"mcpServers":{"Geniuz":{"args":["mcp","serve"],\#(start)}}}"#, "\(entry)")
        }
    }

    @Test func settingsThatCantBeReadAreLeftAsTheyAre() {
        for file in ["", "not json", #"{"mcpServers": {"#, "[]", #"["Geniuz"]"#, #""text""#, "3", "true"] {
            #expect(written(file) == "nothing", "\(file)")
        }
    }

    @Test func somethingElseWhereTheServersBelongIsLeftAsItIs() {
        for file in [#"{"mcpServers": []}"#, #"{"mcpServers": ["Geniuz"], "theme": "dark"}"#,
                     #"{"mcpServers": "Geniuz"}"#, #"{"mcpServers": 3}"#, #"{"mcpServers": false}"#] {
            #expect(written(file) == "nothing", "\(file)")
        }
    }
}

/// The same, on files: made in a directory of the test's own, never the person's settings.
struct ClaudeConfigFileTests {
    private let fm = FileManager.default
    private let program = "/Applications/Geniuz.app/geniuz"
    private let others = #"{"mcpServers": {"other": {"command": "x", "env": {"KEY": "kept"}}}, "theme": "dark"}"#

    /// A new, empty directory, removed when the test is done with it.
    private func scratch(_ body: (String) throws -> Void) rethrows {
        let dir = fm.temporaryDirectory.appendingPathComponent("geniuz-claude-config-\(UUID().uuidString)").path
        try? fm.createDirectory(atPath: dir, withIntermediateDirectories: true)
        defer {
            // A file a test made unreadable is made removable again first.
            if let all = try? fm.subpathsOfDirectory(atPath: dir) {
                for one in all { try? fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: "\(dir)/\(one)") }
            }
            try? fm.removeItem(atPath: dir)
        }
        try body(dir)
    }

    private func servers(at path: String) -> [String] {
        guard let data = fm.contents(atPath: path), let settings = ClaudeConfig.settings(in: data),
              let servers = ClaudeConfig.servers(in: settings) else { return ["unreadable"] }
        return servers.keys.sorted()
    }

    private func mode(_ path: String) -> Int {
        ((try? fm.attributesOfItem(atPath: path))?[.posixPermissions] as? NSNumber)?.intValue ?? -1
    }

    private func isLink(_ path: String) -> Bool {
        (try? fm.attributesOfItem(atPath: path))?[.type] as? FileAttributeType == .typeSymbolicLink
    }

    @Test func nothingThereIsToldFromSomethingThatCantBeRead() throws {
        try scratch { dir in
            #expect(ClaudeConfig.found(atPath: "\(dir)/none.json") == .nothing)

            let file = "\(dir)/config.json"
            fm.createFile(atPath: file, contents: Data(others.utf8))
            #expect(ClaudeConfig.found(atPath: file) == .bytes(Data(others.utf8)))
            fm.createFile(atPath: "\(dir)/empty.json", contents: Data())
            #expect(ClaudeConfig.found(atPath: "\(dir)/empty.json") == .bytes(Data()))

            try fm.setAttributes([.posixPermissions: 0o000], ofItemAtPath: file)
            #expect(ClaudeConfig.found(atPath: file) == .unreadable, "there, and gives no bytes")

            try fm.createDirectory(atPath: "\(dir)/a-directory", withIntermediateDirectories: false)
            #expect(ClaudeConfig.found(atPath: "\(dir)/a-directory") == .unreadable)

            try fm.createSymbolicLink(atPath: "\(dir)/link-to-nothing", withDestinationPath: "\(dir)/not-made")
            #expect(ClaudeConfig.found(atPath: "\(dir)/link-to-nothing") == .unreadable)
        }
    }

    @Test func aFirstConnectionMakesTheFileAndItsDirectory() {
        scratch { dir in
            let file = "\(dir)/Claude/claude_desktop_config.json"
            #expect(ClaudeConfig.connect(command: program, atPath: file) == .connected)
            #expect(servers(at: file) == ["Geniuz"])
            #expect((try? fm.contentsOfDirectory(atPath: "\(dir)/Claude")) == ["claude_desktop_config.json"], "nothing is left beside it")
            // And again over its own file: one entry still.
            #expect(ClaudeConfig.connect(command: program, atPath: file) == .connected)
            #expect(servers(at: file) == ["Geniuz"])
        }
    }

    @Test func whatWasInTheFileIsKept() {
        scratch { dir in
            let file = "\(dir)/config.json"
            fm.createFile(atPath: file, contents: Data(others.utf8))
            #expect(ClaudeConfig.connect(command: program, atPath: file) == .connected)
            #expect(servers(at: file) == ["Geniuz", "other"])
            let settings = fm.contents(atPath: file).flatMap { ClaudeConfig.settings(in: $0) }
            #expect(settings?["theme"] as? String == "dark")
        }
    }

    /// A file the person may not read is there all the same. Taken for no file, it was
    /// replaced by one that held Geniuz alone, and every other server in it was lost.
    @Test func aFileThatCantBeReadIsLeftAsItIs() throws {
        try scratch { dir in
            let file = "\(dir)/config.json"
            fm.createFile(atPath: file, contents: Data(others.utf8))
            try fm.setAttributes([.posixPermissions: 0o000], ofItemAtPath: file)

            #expect(ClaudeConfig.connect(command: program, atPath: file) == .leftAlone)
            #expect(mode(file) == 0o000)
            #expect((try? fm.contentsOfDirectory(atPath: dir)) == ["config.json"])
            try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file)
            #expect(fm.contents(atPath: file) == Data(others.utf8), "not a byte of it changed")
        }
    }

    @Test func aFileOfAnotherShapeIsLeftAsItIs() {
        scratch { dir in
            for odd in [#"{"mcpServers": ["Geniuz"], "theme": "dark"}"#, "[]", "not json", ""] {
                let file = "\(dir)/config.json"
                fm.createFile(atPath: file, contents: Data(odd.utf8))
                #expect(ClaudeConfig.connect(command: program, atPath: file) == .leftAlone, "\(odd)")
                #expect(fm.contents(atPath: file) == Data(odd.utf8), "\(odd)")
                #expect((try? fm.contentsOfDirectory(atPath: dir)) == ["config.json"], "\(odd)")
            }
        }
    }

    /// Some people keep the settings elsewhere and a link in their place. The link stays
    /// a link, and the file it leads to keeps the permissions it had.
    @Test func aLinkStaysALinkAndItsFileKeepsItsPermissions() throws {
        try scratch { dir in
            try fm.createDirectory(atPath: "\(dir)/kept-elsewhere", withIntermediateDirectories: false)
            try fm.createDirectory(atPath: "\(dir)/Claude", withIntermediateDirectories: false)
            let real = "\(dir)/kept-elsewhere/claude.json"
            let link = "\(dir)/Claude/claude_desktop_config.json"
            fm.createFile(atPath: real, contents: Data(others.utf8), attributes: [.posixPermissions: 0o600])
            try fm.createSymbolicLink(atPath: link, withDestinationPath: real)

            #expect(ClaudeConfig.connect(command: program, atPath: link) == .connected)
            #expect(isLink(link), "the link is still a link")
            #expect(!isLink(real))
            #expect(servers(at: real) == ["Geniuz", "other"])
            #expect(servers(at: link) == ["Geniuz", "other"])
            #expect(mode(real) == 0o600, "still its owner's alone")
            #expect((try? fm.contentsOfDirectory(atPath: "\(dir)/kept-elsewhere")) == ["claude.json"])
            #expect((try? fm.contentsOfDirectory(atPath: "\(dir)/Claude")) == ["claude_desktop_config.json"])
        }
    }

    @Test func aLinkThatLeadsNowhereIsLeftAsItIs() throws {
        try scratch { dir in
            let link = "\(dir)/claude_desktop_config.json"
            try fm.createSymbolicLink(atPath: link, withDestinationPath: "\(dir)/not-made.json")
            #expect(ClaudeConfig.connect(command: program, atPath: link) == .leftAlone)
            #expect(isLink(link))
            #expect(!fm.fileExists(atPath: "\(dir)/not-made.json"))
        }
    }

    @Test func aNewFileIsReadableLikeAnyOther_andOneThatWasPrivateStaysPrivate() {
        scratch { dir in
            let new = "\(dir)/new.json"
            #expect(ClaudeConfig.connect(command: program, atPath: new) == .connected)
            #expect(mode(new) == 0o644)
            let own = "\(dir)/private.json"
            fm.createFile(atPath: own, contents: Data("{}".utf8), attributes: [.posixPermissions: 0o600])
            #expect(ClaudeConfig.connect(command: program, atPath: own) == .connected)
            #expect(mode(own) == 0o600)
        }
    }
}

struct MenuRecentTests {
    func folder(_ id: String, written: String? = nil) -> FolderOption {
        FolderOption(uuid: id, name: "F-\(id)", path: "/nowhere/\(id)/memory.db", memories: 1, inUse: false, pinned: nil, lastWritten: written)
    }
    func memory(_ id: String, at: String?, in folder: String? = nil) -> GeniuzService.RecentMemory {
        GeniuzService.RecentMemory(id: id, gist: "gist \(id)", parentUuid: nil, createdAt: at, folderID: folder)
    }
    func ids(_ folders: [FolderOption]) -> [String] { folders.map(\.uuid) }
    let never: (FolderOption) -> Date? = { _ in nil }

    // MARK: one folder or all of them

    @Test func allFoldersNeedsTwoAndNoPick() {
        #expect(!MenuRecent.showsAll([], picked: nil))
        #expect(!MenuRecent.showsAll([folder("A")], picked: nil), "one folder is just shown")
        #expect(MenuRecent.showsAll([folder("A"), folder("B")], picked: nil))
        #expect(!MenuRecent.showsAll([folder("A"), folder("B")], picked: "B"))
        #expect(MenuRecent.showsAll([folder("A"), folder("B")], picked: "GONE"), "a pick that names no folder is no pick")
    }

    // MARK: which folders to open

    @Test func theFoldersWrittenLastAreTaken() {
        let folders = [folder("A", written: "2026-12-01 10:00:00"), folder("B", written: "2026-12-20 10:00:00"),
                       folder("C", written: "2026-12-10 10:00:00"), folder("D", written: "2026-12-19 10:00:00")]
        #expect(ids(MenuRecent.candidates(folders, keep: 2, modified: never)) == ["B", "D"])
        #expect(ids(MenuRecent.candidates(folders, keep: 0, modified: never)) == ["B"], "never none")
        #expect(ids(MenuRecent.candidates(folders, keep: 9, modified: never)) == ["B", "D", "C", "A"])
    }

    @Test func foldersWrittenInTheLastOnesSecondAreTakenToo() {
        let folders = [folder("A", written: "2026-12-20 10:00:00"), folder("B", written: "2026-12-19 10:00:00"),
                       folder("C", written: "2026-12-19 10:00:00"), folder("D", written: "2026-12-18 10:00:00")]
        #expect(ids(MenuRecent.candidates(folders, keep: 2, modified: never)) == ["A", "B", "C"])
        #expect(ids(MenuRecent.candidates(folders, keep: 1, modified: never)) == ["A"])
    }

    @Test func aFolderWhoseFileChangedSinceTheListIsTakenToo() {
        // The list says A and B were written last; C's file has changed since the list was read.
        let folders = [folder("A", written: "2026-12-20 10:00:00"), folder("B", written: "2026-12-19 10:00:00"),
                       folder("C", written: "2026-11-01 10:00:00"), folder("D", written: "2026-10-01 10:00:00")]
        let changed: [String: Date] = ["C": Date(timeIntervalSince1970: 300), "A": Date(timeIntervalSince1970: 200), "D": Date(timeIntervalSince1970: 100)]
        let picked = MenuRecent.candidates(folders, keep: 2) { changed[$0.uuid] }
        #expect(ids(picked) == ["A", "B", "C"], "the two written last, then the changed one not already there; A once")
    }

    @Test func aFolderNeverWrittenEntersOnlyByItsFile() {
        let folders = [folder("A", written: "2026-12-20 10:00:00"), folder("NEW")]
        #expect(ids(MenuRecent.candidates(folders, keep: 5, modified: never)) == ["A"])
        #expect(ids(MenuRecent.candidates(folders, keep: 5) { $0.uuid == "NEW" ? Date() : nil }) == ["A", "NEW"])
    }

    // MARK: one list from several

    @Test func severalFoldersBecomeOneListNewestFirst() {
        let a = [memory("a3", at: "2026-12-20 11:24:00", in: "A"), memory("a1", at: "2026-12-18 08:00:00", in: "A")]
        let b = [memory("b2", at: "2026-12-20 09:00:00", in: "B"), memory("b0", at: "2026-12-01 09:00:00", in: "B")]
        #expect(MenuRecent.newest([a, b], keep: 3).map(\.id) == ["a3", "b2", "a1"])
        #expect(MenuRecent.newest([a, b], keep: 9).map(\.id) == ["a3", "b2", "a1", "b0"])
        #expect(MenuRecent.newest([a, b], keep: 0).isEmpty)
        #expect(MenuRecent.newest([], keep: 5).isEmpty)
    }

    @Test func memoriesOfOneMomentKeepTheirFoldersOrder() {
        // A folder hands over its own order for one second's memories (the later row first).
        let a = [memory("a-later", at: "2026-12-20 11:24:00"), memory("a-earlier", at: "2026-12-20 11:24:00")]
        let b = [memory("b", at: "2026-12-20 11:24:00")]
        #expect(MenuRecent.newest([a, b], keep: 9).map(\.id) == ["a-later", "a-earlier", "b"])
        #expect(MenuRecent.newest([b, a], keep: 9).map(\.id) == ["b", "a-later", "a-earlier"])
    }

    @Test func aMemoryWithNoTimeGoesLast() {
        let list = [memory("timeless", at: nil), memory("dated", at: "2020-01-01 00:00:00")]
        #expect(MenuRecent.newest([list], keep: 9).map(\.id) == ["dated", "timeless"])
    }

    @Test func theSameMemoryInTwoFoldersIsTwoRows() {
        let one = memory("SAME", at: nil, in: "A"), other = memory("SAME", at: nil, in: "B")
        #expect(one.rowID != other.rowID)
    }

    // MARK: the link a row opens

    @Test func aLinkCarriesTwoIDsAndNothingElse() {
        let folder = "6E29C04F-E1F1-40A8-8191-FB76596CB50C", memory = "FE2A3782-0B1C-4D5E-8F90-A1B2C3D4E5F6"
        #expect(MenuRecent.link(folder: folder, memory: memory)?.absoluteString == "geniuz://memory/\(folder)/\(memory)")
        #expect(MenuRecent.link(folder: "6e29c04f", memory: "fe2a3782") != nil, "the first eight, in either case")
        for bad in ["", "6E29C04", "6E29C04G", "6E29C04F/x", "6E29C04F?x", "6E29 C04F", "../../etc", "6E29C04F-E1F1-40A8-8191-FB76596CB50C0", "６Ｅ２９Ｃ０４Ｆ"] {
            #expect(MenuRecent.link(folder: bad, memory: memory) == nil, "folder \(bad)")
            #expect(MenuRecent.link(folder: folder, memory: bad) == nil, "memory \(bad)")
        }
    }

    // MARK: the time a row shows

    /// Noon on 20 December 2026 in Los Angeles, read in US English.
    var calendar: Calendar {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: "America/Los_Angeles")!
        return c
    }
    func at(_ year: Int, _ month: Int, _ day: Int, _ hour: Int, _ minute: Int) -> Date {
        calendar.date(from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute))!
    }
    func when(_ date: Date) -> String {
        MenuRecent.when(date, now: at(2026, 12, 20, 12, 0), calendar: calendar, locale: Locale(identifier: "en_US"))
    }

    @Test func todayIsTheTimeAlone() {
        let text = when(at(2026, 12, 20, 11, 24))
        #expect(text.contains("11:24"))
        #expect(!text.contains("Dec") && !text.lowercased().contains("today"))
    }

    @Test func yesterdaySaysSoWithTheTime() {
        // The system decides what "yesterday" is by the clock, whatever day it is handed, so
        // this one is asked about the real yesterday. With a day written in, it passed on
        // that day and no other.
        let here = Calendar.current
        let now = Date()
        let yesterday = here.date(byAdding: .day, value: -1, to: now)!
        let evening = here.date(bySettingHour: 21, minute: 16, second: 0, of: yesterday)!
        let text = MenuRecent.when(evening, now: now, calendar: here, locale: Locale(identifier: "en_US"))
        #expect(text.lowercased().contains("yesterday"))
        #expect(text.contains("9:16"))
    }

    @Test func earlierThisYearIsTheDayAndBeforeThatTheYearToo() {
        let thisYear = when(at(2026, 12, 3, 9, 0))
        #expect(thisYear.contains("Dec") && thisYear.contains("3") && !thisYear.contains("2026") && !thisYear.contains(":"))
        let lastYear = when(at(2025, 11, 18, 9, 0))
        #expect(lastYear.contains("Nov") && lastYear.contains("18") && lastYear.contains("2025"))
    }

    @Test func aStampAheadOfThisClockReadsAsNow() {
        #expect(when(at(2026, 12, 20, 12, 5)) == when(at(2026, 12, 20, 12, 0)))
        #expect(when(at(2027, 1, 1, 0, 0)) == when(at(2026, 12, 20, 12, 0)))
    }

    @Test func aRowReadsTheTimeAsItIsStored() {
        #expect(memory("m", at: "2026-12-20 19:24:00").when != nil)
        #expect(memory("m", at: "2026-12-20T19:24:00Z").when != nil, "the other way Geniuz writes it")
        #expect(memory("m", at: "not a time").when == nil)
        #expect(memory("m", at: nil).when == nil)
    }
}

/// Pictures of the menu in the states it can be in, drawn off screen: nothing is shown,
/// nothing is read from any data directory, and no pointer moves. Only when asked for,
/// with a directory to put them in:
///
///     TEST_RUNNER_GENIUZ_SNAPSHOT_DIR=/some/dir xcodebuild test ... -only-testing:GeniuzTests
///
/// They are for looking at, by a person or an agent; nothing is compared.
@MainActor
struct MenuSnapshotTests {
    nonisolated static var dir: String? {
        let d = ProcessInfo.processInfo.environment["GENIUZ_SNAPSHOT_DIR"] ?? ""
        return d.isEmpty ? nil : d
    }

    func folder(_ id: String, _ name: String, _ memories: Int, pinned: Bool = false) -> FolderOption {
        FolderOption(uuid: id, name: name, path: "/nowhere/\(id)/memory.db", memories: memories, inUse: false, pinned: pinned, lastWritten: nil)
    }
    /// A memory kept `ago` seconds before now, as the store would hand it over.
    func memory(_ id: String, _ gist: String, ago: TimeInterval, in folder: (String, String)? = nil, replyTo parent: String? = nil) -> GeniuzService.RecentMemory {
        GeniuzService.RecentMemory(id: id, gist: gist, parentUuid: parent ?? id,
                                   createdAt: storedTime.string(from: Date().addingTimeInterval(-ago)),
                                   folderID: folder?.0, folderName: folder?.1)
    }
    /// A service that reads nothing, connected and settled, to be given a state.
    func service() -> GeniuzService {
        let s = GeniuzService(live: false)
        s.foldersKnown = true
        s.folderExists = true
        s.mcpInstalled = true
        s.claudeFound = true
        s.cliOnPath = true
        s.cliChecked = true
        return s
    }

    func draw(_ s: GeniuzService, as name: String) throws {
        let dir = try #require(MenuSnapshotTests.dir)
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        for (scheme, appearance, ground) in [("dark", NSAppearance.Name.darkAqua, NSColor(calibratedWhite: 0.14, alpha: 1)),
                                             ("light", NSAppearance.Name.aqua, NSColor(calibratedWhite: 0.93, alpha: 1))] {
            let view = ZStack { Color(nsColor: ground); GeniuzMenu(service: s) }
                .environment(\.colorScheme, scheme == "dark" ? .dark : .light)
                .fixedSize()
            let host = NSHostingView(rootView: view)
            // A window that is never put on screen: controls drawn by AppKit need one to draw in.
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 360, height: 100), styleMask: [.borderless], backing: .buffered, defer: true)
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            let size = host.fittingSize
            window.setContentSize(size)
            host.frame = NSRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: rep)
            let png = try #require(rep.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: "\(dir)/menu-\(name)-\(scheme).png"))
        }
    }

    @Test(.enabled(if: MenuSnapshotTests.dir != nil)) func everyFolderExpanded() throws {
        let s = service()
        s.folders = [folder("A", "Workshop", 242, pinned: true), folder("B", "Garden", 3), folder("C", "Reading notes", 2)]
        s.memoryCount = 247
        s.recentExpanded = true
        s.recentMemories = [
            memory("1", "bench: flattened the top again, 0.4 mm out after a year", ago: 16 * 60, in: ("A", "Workshop")),
            memory("2", "slugs: copper tape around the raised beds held all season", ago: 7 * 3600, in: ("B", "Garden")),
            memory("3", "tomatoes: first ripe fruit 2 August, 82 days from planting", ago: 27 * 3600, in: ("B", "Garden"), replyTo: "0"),
            memory("4", "How Buildings Learn: shearing layers age at different speeds, so design for the fast ones to change", ago: 17 * 86400, in: ("C", "Reading notes")),
            memory("5", "The Timeless Way of Building: a pattern is a relation, not a thing", ago: 400 * 86400, in: ("C", "Reading notes")),
        ]
        try draw(s, as: "all-folders-expanded")
    }

    @Test(.enabled(if: MenuSnapshotTests.dir != nil)) func everyFolderCollapsed() throws {
        let s = service()
        s.folders = [folder("A", "Workshop", 242), folder("B", "Garden", 3)]
        s.memoryCount = 245
        s.recentMemories = [memory("3", "tomatoes: first ripe fruit 2 August, 82 days from planting", ago: 40, in: ("B", "Garden"), replyTo: "0")]
        try draw(s, as: "all-folders-collapsed-reply")
    }

    @Test(.enabled(if: MenuSnapshotTests.dir != nil)) func oneFolderAsANewcomerHasIt() throws {
        let s = service()
        s.folders = [folder("A", "My memory", 12)]
        s.memoryCount = 12
        s.recentExpanded = true
        s.recentMemories = [
            memory("1", "Prefers short answers with the reason first", ago: 5 * 60, in: ("A", "")),
            memory("2", "The kitchen quote: went with the second contractor, start 12 January", ago: 26 * 3600, in: ("A", "")),
        ]
        try draw(s, as: "one-folder")
        s.versionToShow = "5.4.2 test3"
        try draw(s, as: "a-test-build")
    }

    @Test(.enabled(if: MenuSnapshotTests.dir != nil)) func nothingKeptYet() throws {
        let s = service()
        s.folderExists = false
        try draw(s, as: "no-memories-yet")
    }

    @Test(.enabled(if: MenuSnapshotTests.dir != nil)) func somethingToDo() throws {
        let s = service()
        s.folders = [folder("A", "My memory", 143)]
        s.memoryCount = 143
        s.mcpInstalled = false
        s.availableUpdate = AvailableUpdate(version: "5.4.1", url: URL(string: "https://example.invalid/")!)
        s.firstFolderWaitsOnClaude = true
        s.cliOnPath = false
        s.recentMemories = [memory("1", "Thank you. Great job.", ago: 30 * 86400, in: ("A", ""))]
        try draw(s, as: "things-to-do")
    }
}

/// The version the menu shows: with a test build's name, and a release's alone.
struct ShownVersionTests {
    @Test func aBuildMadeToBeTriedNamesItself() {
        let shown = { (name: Any?) in GeniuzService.shownVersion(["CFBundleShortVersionString": "5.4.2", "GeniuzTestBuild": name as Any]) }
        #expect(shown("test3") == "5.4.2 test3")
        #expect(shown(" ") == "5.4.2")
        #expect(shown("") == "5.4.2")
        #expect(GeniuzService.shownVersion(["CFBundleShortVersionString": "5.4.2"]) == "5.4.2", "a release")
    }

    /// As it is on screen, with this copy's own Info.plist: no test name put there.
    @Test func theCopyBuiltHereIsNoTestBuild() {
        #expect(Bundle.main.infoDictionary?["GeniuzTestBuild"] == nil)
    }
}

/// Whether the program Claude Desktop starts answers (ClaudeCommand).
struct ClaudeCommandTests {
    /// A program called geniuz, in a directory of its own.
    func program(_ body: String) throws -> String {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("geniuz-command-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let path = dir.appendingPathComponent("geniuz").path
        try "#!/bin/sh\n\(body)\n".write(toFile: path, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: path)
        return path
    }

    @Test func oneThatFailsIsBrokenAndOneThatAnswersIsNot() throws {
        #expect(ClaudeCommand.works(try program("echo geniuz 5.4.2"), probe: true))
        #expect(!ClaudeCommand.works(try program("exit 3"), probe: true))
        #expect(!ClaudeCommand.works("/nowhere/geniuz", probe: true))
    }

    @Test func oneThatNeverAnswersIsNotWaitedForAndNotCalledBroken() throws {
        let began = Date()
        #expect(ClaudeCommand.answers(try program("exec sleep 60"), within: 0.5))
        #expect(Date().timeIntervalSince(began) < 20)
    }
}
