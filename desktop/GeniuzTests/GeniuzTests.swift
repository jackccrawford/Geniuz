//
//  GeniuzTests.swift
//  GeniuzTests
//
//  Created by Jack C Crawford 2 on 3/30/26.
//

import Foundation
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
