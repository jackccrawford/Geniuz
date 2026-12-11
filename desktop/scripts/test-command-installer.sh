#!/bin/bash
# Runs CommandInstaller against scratch homes, with no app launched and nothing
# real touched:  desktop/scripts/test-command-installer.sh
set -euo pipefail
cd "$(dirname "$0")/.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
cat > "$T/main.swift" <<'SWIFT'
import Foundation
import SQLite3
var failed = 0
func check(_ ok: Bool, _ what: String) { if ok { print("ok   \(what)") } else { print("FAIL \(what)"); failed += 1 } }
let fm = FileManager.default
let root = CommandLine.arguments[1]
func home(_ name: String) -> String { let h = "\(root)/\(name)"; try! fm.createDirectory(atPath: h, withIntermediateDirectories: true); return h }
let bundled = "\(root)/Geniuz.app/geniuz"
try! fm.createDirectory(atPath: "\(root)/Geniuz.app", withIntermediateDirectories: true)
fm.createFile(atPath: bundled, contents: Data("#!/bin/sh\necho geniuz test\n".utf8), attributes: [.posixPermissions: 0o755])
func read(_ p: String) -> String { (try? String(contentsOfFile: p, encoding: .utf8)) ?? "" }
func dest(_ p: String) -> String? { try? fm.destinationOfSymbolicLink(atPath: p) }

// 1. ~/.local/bin already on the PATH: a link is all, no file is written.
do {
    let h = home("onpath"); try! fm.createDirectory(atPath: "\(h)/.local/bin", withIntermediateDirectories: true)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin", "\(h)/.local/bin"], systemDirs: [])
    check(!i.alreadyInstalled(), "on PATH: not installed before")
    check(i.install() == .linked(dir: "\(h)/.local/bin"), "on PATH: linked")
    check(dest("\(h)/.local/bin/geniuz") == bundled, "on PATH: link points at the app's geniuz")
    check(!fm.fileExists(atPath: "\(h)/.zshenv"), "on PATH: no startup file written")
    check(i.alreadyInstalled(), "on PATH: installed after")
}
// 2. A plain Mac with zsh and nothing set up: folder made, link made, one marked line added, once.
do {
    let h = home("fresh")
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin", "/bin"], systemDirs: [])
    check(i.install() == .linkedAndPathAdded(dir: "\(h)/.local/bin", file: "\(h)/.zshenv"), "fresh zsh: linked and PATH added")
    let text = read("\(h)/.zshenv")
    check(text.contains(CommandInstaller.marker) && text.contains(CommandInstaller.pathLine), "fresh zsh: marker and line in .zshenv")
    check(i.alreadyInstalled(), "fresh zsh: installed after (by the marker, PATH not yet reread)")
    check(i.install() == .linkedPathAlreadyAdded(dir: "\(h)/.local/bin", file: "\(h)/.zshenv"), "fresh zsh: second run adds nothing")
    check(read("\(h)/.zshenv") == text, "fresh zsh: file unchanged by the second run")
}
// 3. An existing .zshenv keeps every line, including one with no newline at its end.
do {
    let h = home("existing"); try! "export EDITOR=vim".write(toFile: "\(h)/.zshenv", atomically: true, encoding: .utf8)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: nil, systemDirs: [])
    check(i.install() == .linkedAndPathAdded(dir: "\(h)/.local/bin", file: "\(h)/.zshenv"), "existing .zshenv: added (PATH unknown)")
    check(read("\(h)/.zshenv").hasPrefix("export EDITOR=vim\n\n" + CommandInstaller.marker), "existing .zshenv: old line kept, ours on its own lines")
}
// 4. bash writes .bash_profile.
do {
    let h = home("bash")
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/bash", pathDirs: ["/usr/bin"], systemDirs: [])
    check(i.install() == .linkedAndPathAdded(dir: "\(h)/.local/bin", file: "\(h)/.bash_profile"), "bash: .bash_profile")
}
// 4b. bash reads only the first of .bash_profile, .bash_login and .profile: the line goes
// into the one it already reads, and no new file hides it.
for name in [".profile", ".bash_login"] {
    let h = home("bash\(name)"); try! "export FOO=1\n".write(toFile: "\(h)/\(name)", atomically: true, encoding: .utf8)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/bash", pathDirs: ["/usr/bin", "/bin"], systemDirs: [])
    check(i.install() == .linkedAndPathAdded(dir: "\(h)/.local/bin", file: "\(h)/\(name)"), "bash with only \(name): the line goes there")
    check(!fm.fileExists(atPath: "\(h)/.bash_profile"), "bash with only \(name): no .bash_profile made")
    check(read("\(h)/\(name)").hasPrefix("export FOO=1\n\n" + CommandInstaller.marker), "bash with only \(name): its own lines kept")
    check(i.alreadyInstalled(), "bash with only \(name): installed after")
}
do {
    let h = home("bashboth"); try! "export FOO=1\n".write(toFile: "\(h)/.profile", atomically: true, encoding: .utf8)
    try! "export BAR=1\n".write(toFile: "\(h)/.bash_profile", atomically: true, encoding: .utf8)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/bash", pathDirs: ["/usr/bin"], systemDirs: [])
    check(i.install() == .linkedAndPathAdded(dir: "\(h)/.local/bin", file: "\(h)/.bash_profile"), "bash with .bash_profile and .profile: .bash_profile, which bash reads")
    check(read("\(h)/.profile") == "export FOO=1\n", "bash with .bash_profile and .profile: .profile untouched")
}
// 5. A shell we don't know: nothing is touched.
do {
    let h = home("fish")
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/opt/homebrew/bin/fish", pathDirs: ["/usr/bin"], systemDirs: [])
    check(i.install() == .notPossible, "fish: not possible")
    check(!fm.fileExists(atPath: "\(h)/.local"), "fish: nothing created")
}
// 6. A real file called geniuz is never replaced.
do {
    let h = home("realfile"); try! fm.createDirectory(atPath: "\(h)/.local/bin", withIntermediateDirectories: true)
    try! "mine".write(toFile: "\(h)/.local/bin/geniuz", atomically: true, encoding: .utf8)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["\(h)/.local/bin"], systemDirs: [])
    check(i.install() == .notPossible, "real file: not possible")
    check(read("\(h)/.local/bin/geniuz") == "mine", "real file: left as it was")
    check(!fm.fileExists(atPath: "\(h)/.zshenv"), "real file: no startup file written")
}
// 7. A startup file that is itself a link (a dotfiles setup) is left alone.
do {
    let h = home("dotfiles"); try! "".write(toFile: "\(h)/real-zshenv", atomically: true, encoding: .utf8)
    try! fm.createSymbolicLink(atPath: "\(h)/.zshenv", withDestinationPath: "\(h)/real-zshenv")
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin"], systemDirs: [])
    check(i.install() == .notPossible, "linked .zshenv: not possible")
    check(read("\(h)/real-zshenv").isEmpty, "linked .zshenv: target untouched")
}
// 8. An old link is replaced (the app moved).
do {
    let h = home("oldlink"); try! fm.createDirectory(atPath: "\(h)/.local/bin", withIntermediateDirectories: true)
    try! fm.createSymbolicLink(atPath: "\(h)/.local/bin/geniuz", withDestinationPath: "/nowhere/geniuz")
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["\(h)/.local/bin"], systemDirs: [])
    check(!i.alreadyInstalled(), "old link: a dead link is not 'installed'")
    check(i.install() == .linked(dir: "\(h)/.local/bin") && dest("\(h)/.local/bin/geniuz") == bundled, "old link: replaced")
}
// 9. Our comment left behind without the PATH line is not "installed", and the line is added again.
do {
    let h = home("markeronly"); try! "\(CommandInstaller.marker)\n".write(toFile: "\(h)/.zshenv", atomically: true, encoding: .utf8)
    try! fm.createDirectory(atPath: "\(h)/.local/bin", withIntermediateDirectories: true)
    try! fm.createSymbolicLink(atPath: "\(h)/.local/bin/geniuz", withDestinationPath: bundled)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin"], systemDirs: [])
    check(!i.alreadyInstalled(), "comment only: not installed")
    check(i.install() == .linkedAndPathAdded(dir: "\(h)/.local/bin", file: "\(h)/.zshenv"), "comment only: line added")
}
// 10. The person removed our line after we added it once: it is not put back, and nothing is created.
do {
    let h = home("removed")
    var i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin"], systemDirs: [])
    i.mayAddPathLine = false
    check(i.install() == .notPossible, "line removed by the person: not possible")
    check(!fm.fileExists(atPath: "\(h)/.zshenv") && !fm.fileExists(atPath: "\(h)/.local"), "line removed by the person: nothing written")
}
// 11. A startup file that can't be read as text is left byte for byte.
do {
    let h = home("binary"); let bytes = Data([0xFF, 0xFE, 0x00, 0xC3, 0x28])
    fm.createFile(atPath: "\(h)/.zshenv", contents: bytes)
    let i = CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin"], systemDirs: [])
    check(i.install() == .notPossible, "unreadable startup file: not possible")
    check(fm.contents(atPath: "\(h)/.zshenv") == bytes, "unreadable startup file: unchanged")
    check(!fm.fileExists(atPath: "\(h)/.local"), "unreadable startup file: no link made")
}
// 12. A system-wide link counts only if its folder is on the PATH.
do {
    let h = home("system"); let sys = "\(h)/sysbin"; try! fm.createDirectory(atPath: sys, withIntermediateDirectories: true)
    try! fm.createSymbolicLink(atPath: "\(sys)/geniuz", withDestinationPath: bundled)
    check(!CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin"], systemDirs: [sys]).alreadyInstalled(), "system link off the PATH: not installed")
    check(CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: ["/usr/bin", sys], systemDirs: [sys]).alreadyInstalled(), "system link on the PATH: installed")
    check(CommandInstaller(home: h, bundled: bundled, shell: "/bin/zsh", pathDirs: nil, systemDirs: [sys]).alreadyInstalled(), "system link, PATH unknown: taken at its word")
}
// 13. The link made with a password: the app's path reaches the shell as it is, whatever
// folder the app was put in. Run here without the password, into a scratch folder.
for folder in ["Sam's Apps", "say \"hi\"", "back\\slash", "x'; exit 7; 'y", "plain"] {
    let app = "\(root)/apps/\(folder)"; try! fm.createDirectory(atPath: app, withIntermediateDirectories: true)
    let target = "\(root)/admin/\(folder.count)/bin/geniuz"
    var args = CommandInstaller.adminLinkArguments(bundled: "\(app)/geniuz", target: target)
    check(args.contains { $0.hasSuffix(" with administrator privileges") }, "admin link in \"\(folder)\": asks for a password")
    args = args.map { $0.replacingOccurrences(of: " with administrator privileges", with: "") }
    let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/osascript"); p.arguments = args; p.currentDirectoryURL = URL(fileURLWithPath: root)
    p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
    try! p.run(); p.waitUntilExit()
    check(p.terminationStatus == 0 && dest(target) == "\(app)/geniuz", "admin link in \"\(folder)\": linked to the app's geniuz")
}
do {
    let target = "\(root)/admin/realfile/geniuz"; try! fm.createDirectory(atPath: "\(root)/admin/realfile", withIntermediateDirectories: true)
    try! "mine".write(toFile: target, atomically: true, encoding: .utf8)
    let args = CommandInstaller.adminLinkArguments(bundled: bundled, target: target).map { $0.replacingOccurrences(of: " with administrator privileges", with: "") }
    let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/osascript"); p.arguments = args; p.currentDirectoryURL = URL(fileURLWithPath: root)
    p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
    try! p.run(); p.waitUntilExit()
    check(p.terminationStatus != 0 && read(target) == "mine", "admin link: a real file is never replaced")
}
// --- AppCopies: two copies of Geniuz in Applications ("Keep Both") ---
do {
    let id = "com.managedventures.Geniuz"
    func ask(_ path: String, _ mine: String, _ home: String?, homeID: String? = id) -> Bool {
        AppCopies.shouldReplaceHome(myPath: path, myVersion: mine, myBundleID: id, homeVersion: home, homeBundleID: homeID)
    }
    check(ask("/Applications/Geniuz 2.app", "5.1.3", "5.1.2"), "keep both: the newer copy offers to replace the older")
    check(!ask("/Applications/Geniuz.app", "5.1.3", "5.1.3"), "keep both: the real one never asks")
    check(!ask("/Applications/Geniuz 2.app", "5.1.2", "5.1.3"), "keep both: an older duplicate doesn't replace a newer one")
    check(!ask("/Applications/Geniuz 2.app", "5.1.3", "5.1.3"), "keep both: same version, nothing to gain")
    check(!ask("/Applications/Geniuz 2.app", "5.1.3", nil), "keep both: no Geniuz.app there")
    check(!ask("/Applications/Geniuz 2.app", "5.1.3", "5.1.2", homeID: "com.other.App"), "keep both: a different app called Geniuz.app")
    check(!ask("/Users/x/Library/Developer/Xcode/DerivedData/G/Build/Products/Debug/Geniuz.app", "5.1.4", "5.1.2"), "keep both: a build run from Xcode is left alone")
    check(AppCopies.isOlder("5.1.2", than: "5.1.10") && !AppCopies.isOlder("5.1.10", than: "5.1.2"), "versions compare by number, not by text")
    check(AppCopies.isOlder("5.1", than: "5.1.1") && !AppCopies.isOlder("5.1.0", than: "5.1"), "a missing part counts as zero")
    let app = "\(root)/Fake.app"; try! fm.createDirectory(atPath: "\(app)/Contents", withIntermediateDirectories: true)
    (["CFBundleShortVersionString": "5.1.2", "CFBundleIdentifier": id] as NSDictionary).write(toFile: "\(app)/Contents/Info.plist", atomically: true)
    let got = AppCopies.identity(ofAppAt: app)
    check(got.version == "5.1.2" && got.bundleID == id, "an app's version and ID are read from its Info.plist")
    check(AppCopies.identity(ofAppAt: "\(root)/Missing.app").version == nil, "a missing app has no version")
}
// --- FolderURI: a folder anywhere opens, whatever its path holds ---
for dir in ["plain", "Client #3", "what?", "50%41off", "100%", "a b"] {
    let d = "\(root)/folders/\(dir)"; try! fm.createDirectory(atPath: d, withIntermediateDirectories: true)
    let path = "\(d)/memory.db"
    var w: OpaquePointer?
    sqlite3_open(path, &w)
    sqlite3_exec(w, "CREATE TABLE memories (x); INSERT INTO memories VALUES (1), (2);", nil, nil, nil)
    sqlite3_close(w)
    var count = -1
    for query in ["mode=ro", "mode=ro&immutable=1"] {
        var db: OpaquePointer?
        if sqlite3_open_v2(FolderURI.uri(path, query: query), &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, nil) == SQLITE_OK {
            var stmt: OpaquePointer?
            if sqlite3_prepare_v2(db, "SELECT COUNT(*) FROM memories", -1, &stmt, nil) == SQLITE_OK, sqlite3_step(stmt) == SQLITE_ROW {
                count = Int(sqlite3_column_int(stmt, 0))
            }
            sqlite3_finalize(stmt)
        }
        sqlite3_close(db)
        check(count == 2, "folder in \"\(dir)\" (\(query)): its 2 memories are read")
        count = -1
    }
}
// --- ClaudeCommand: Claude Desktop's entry is repaired only when it is our program that fails ---
do {
    let d = "\(root)/claude"; try! fm.createDirectory(atPath: d, withIntermediateDirectories: true)
    func script(_ name: String, exit code: Int) -> String {
        let p = "\(d)/\(name)"; fm.createFile(atPath: p, contents: Data("#!/bin/sh\nexit \(code)\n".utf8), attributes: [.posixPermissions: 0o755]); return p
    }
    let good = script("geniuz", exit: 0)
    try! fm.createDirectory(atPath: "\(d)/old", withIntermediateDirectories: true)
    let bad = "\(d)/old/geniuz"; fm.createFile(atPath: bad, contents: Data("#!/bin/sh\nexit 1\n".utf8), attributes: [.posixPermissions: 0o755])
    let wrapper = script("my-wrapper", exit: 2)
    check(ClaudeCommand.works(good, probe: true), "claude entry: a geniuz that answers works")
    check(!ClaudeCommand.works(bad, probe: true), "claude entry: a geniuz that fails is repaired")
    check(!ClaudeCommand.works("\(d)/missing/geniuz", probe: true), "claude entry: a program that is gone is repaired")
    check(ClaudeCommand.works("/usr/bin/env", probe: true), "claude entry: /usr/bin/env with the home in its arguments is the person's own, left as written")
    check(ClaudeCommand.works(wrapper, probe: true), "claude entry: a wrapper that refuses --version is the person's own, left as written")
    check(ClaudeCommand.works(bad, probe: false), "claude entry: without the probe, a program that is there counts")
}
// --- SettingsFile: launch at login put right at launch, from what macOS says ---
do {
    func json(_ d: Data?) -> [String: Any]? { d.flatMap { (try? JSONSerialization.jsonObject(with: $0)) as? [String: Any] } }
    let theirs = Data(#"{"version":1,"launch_at_login":false,"autoupdate_enabled":false,"update_check_frequency":"manual","recent_memories_count":12,"autocorrect":false}"#.utf8)
    check(SettingsFile.settingLaunchAtLogin(false, in: theirs) == nil, "settings: a file that already says off is not written")
    let on = json(SettingsFile.settingLaunchAtLogin(true, in: theirs))
    check(on?["launch_at_login"] as? Bool == true, "settings: off in the file, on in macOS: the file says on")
    check(on?["autoupdate_enabled"] as? Bool == false && on?["update_check_frequency"] as? String == "manual"
          && on?["recent_memories_count"] as? Int == 12 && on?["autocorrect"] as? Bool == false,
          "settings: every other choice in the file is kept")
    let saysOn = Data(#"{"version":1,"launch_at_login":true,"autoupdate_enabled":false,"update_check_frequency":"weekly","recent_memories_count":3}"#.utf8)
    let off = json(SettingsFile.settingLaunchAtLogin(false, in: saysOn))
    check(off?["launch_at_login"] as? Bool == false && off?["autoupdate_enabled"] as? Bool == false
          && off?["update_check_frequency"] as? String == "weekly" && off?["recent_memories_count"] as? Int == 3,
          "settings: on in the file, off in macOS: only launch_at_login changes")
    check(SettingsFile.settingLaunchAtLogin(true, in: saysOn) == nil, "settings: a file that already says on is not written")
    let newer = Data(#"{"version":2,"recent_memories_count":3}"#.utf8)
    check(json(SettingsFile.settingLaunchAtLogin(false, in: newer))?["version"] as? Int == 2, "settings: a newer file's version is kept")
    check(SettingsFile.settingLaunchAtLogin(false, in: Data("not json".utf8)) == nil, "settings: a file that isn't settings is left alone")
}
print(failed == 0 ? "ALL PASSED" : "\(failed) FAILED"); exit(failed == 0 ? 0 : 1)
SWIFT
swiftc -O -o "$T/t" Geniuz/CommandInstaller.swift Geniuz/AppCopies.swift Geniuz/SettingsFile.swift Geniuz/FolderURI.swift Geniuz/ClaudeCommand.swift "$T/main.swift"
"$T/t" "$T/homes"
# And for real: a new zsh with that scratch home finds and runs the command.
H="$T/homes/fresh"; out=$(env -i HOME="$H" PATH=/usr/bin:/bin /bin/zsh -c 'command -v geniuz && geniuz')
echo "$out" | grep -q "geniuz test" && echo "ok   a new zsh in the scratch home runs geniuz" || { echo "FAIL zsh did not find geniuz: $out"; exit 1; }
# And a bash login shell whose setup is in .profile still reads it, and finds geniuz.
H="$T/homes/bash.profile"; out=$(env -i HOME="$H" PATH=/usr/bin:/bin /bin/bash -lc 'echo "FOO=$FOO"; command -v geniuz && geniuz')
echo "$out" | grep -q "FOO=1" && echo "$out" | grep -q "geniuz test" && echo "ok   a bash login shell still reads .profile, and runs geniuz" || { echo "FAIL bash login shell: $out"; exit 1; }
