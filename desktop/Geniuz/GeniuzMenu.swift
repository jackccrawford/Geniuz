import SwiftUI

struct GeniuzMenu: View {
    @ObservedObject var service: GeniuzService
    /// The row under the pointer, by its `rowID`: it is lit, since a row is a button.
    @State private var hoveredRow: String?

    var body: some View {
        // Status is quiet in the header; the one action people come here for,
        // Open Dashboard, sits on the folder line it opens. The
        // connection message takes a row only when there's something to do.
        VStack(alignment: .leading, spacing: 0) {
            header
            if let update = service.availableUpdate {
                updateRow(update)
            }
            if service.firstFolderWaitsOnClaude {
                firstFolderRow
            }
            if needsAttention {
                connectionStatus
            }
            Divider()
            folderLine
            Divider()

            if service.folderExists {
                recentMemoriesList
            } else {
                emptyState
            }

            Divider()
            // Only once the launch check has run: before it, "not installed" is just "not known".
            if service.cliChecked && !service.cliOnPath && !service.runningFromTemporaryLocation { commandRow }
            quitRow
        }
        .frame(width: 360)
        .background(.regularMaterial)
    }

    // MARK: - Folders

    /// The folder this menu shows (a picker when there are two or more), and
    /// beside it the way into the dashboard.
    private var folderLine: some View {
        HStack(spacing: 8) {
            folderPicker
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: { service.openDashboard() }) {
                Text("Open Dashboard")
                    .font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.small)
            .fixedSize()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }

    /// The folder this menu shows: picked here, else the default, else the first.
    private var shownFolder: FolderOption? {
        service.shownFolder(in: service.folders, shown: service.shownFolderID)
    }

    private var currentFolderName: String {
        if service.showsAllFolders { return "All folders" }
        if let f = shownFolder { return f.name }
        // My memory, as 5.3.0 named it, where its file is there and can't be read.
        if service.firstFolderIsThere { return "My memory" }
        // "No folders yet" only once the binary has said so: until the list is read, or
        // while it can't be, nothing is claimed.
        return service.foldersKnown ? "No folders yet" : "…"
    }

    /// What this menu is showing, and the way to something else: every folder's newest
    /// memories, which is where it starts, or one folder's. One folder needs no
    /// choosing, so it's just named.
    @ViewBuilder
    private var folderPicker: some View {
        if service.folders.count <= 1 {
            HStack(spacing: 8) {
                Image(systemName: "book").font(.system(size: 12))
                Text(currentFolderName)
                    .font(.system(size: 12, weight: .medium))
                    .lineLimit(1)
            }
        } else {
            Menu {
                // Toggles, because a menu draws the tick beside the one that is on.
                let one = service.showsAllFolders ? nil : shownFolder?.uuid
                Toggle("All folders", isOn: Binding(get: { service.showsAllFolders }, set: { _ in service.showAllFolders() }))
                Divider()
                let picks = shortlist(service.folders, showing: one)
                ForEach(picks) { folder in
                    Toggle(folder.name, isOn: Binding(get: { folder.uuid == one }, set: { _ in service.showFolder(folder) }))
                }
                if picks.count < service.folders.count {
                    Divider()
                    Button("Other Folders…") { service.openDashboard() }
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "book")
                        .font(.system(size: 12))
                    Text(currentFolderName)
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                }
            }
            .menuStyle(.borderlessButton)
        }
    }

    // MARK: - Update available

    /// Shown only when GitHub has a newer release. Download opens the disk
    /// image; installing is the usual drag to Applications.
    private func updateRow(_ update: AvailableUpdate) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "arrow.down.circle.fill")
                .foregroundColor(.accentColor)
                .font(.system(size: 13))
            Text("Geniuz \(update.version) is available")
                .font(.system(size: 12))
                .lineLimit(1)
            Spacer()
            Button("Download") { service.openUpdate() }
                .buttonStyle(.bordered)
                .controlSize(.small)
        }
        .padding(.horizontal, 16)
        .padding(.bottom, 8)
    }

    // MARK: - My memory waiting on Claude

    /// Shown once per version, and only while it's true: My memory moves into a folder
    /// of its own when Claude restarts. Nothing happens unless Restart Claude is chosen.
    private var firstFolderRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "folder.badge.gearshape")
                    .foregroundColor(.accentColor)
                    .font(.system(size: 13))
                Text("My memory moves into a folder of its own the next time Claude restarts.")
                    .font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                Spacer()
                Button("Later") { service.answerFirstFolderNotice(restart: false) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                Button("Restart Claude") { service.answerFirstFolderNotice(restart: true) }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
            }
        }
        .padding(.horizontal, 16)
        .padding(.bottom, 8)
    }

    // MARK: - Connection, quiet when fine

    /// Something to do about the connection: not connected, or a restart owed.
    /// An unreadable Claude config counts too, so its message row shows.
    private var needsAttention: Bool {
        (!service.mcpInstalled && service.claudeFound)
            || (service.mcpInstalled && service.restartRequired)
    }

    /// The header's small status mark: a check only when connected; orange when
    /// the row below asks for something; a plain circle otherwise (Claude Desktop
    /// not installed), never a check that looks like "connected".
    private var statusMark: some View {
        Image(systemName: needsAttention ? "exclamationmark.circle.fill"
              : service.mcpInstalled ? "checkmark.circle" : "circle")
            .font(.system(size: 13))
            .foregroundColor(needsAttention ? .orange : .secondary)
            .help(service.restartRequired && service.mcpInstalled ? "Restart Claude to finish connecting" : connectionText)
            .accessibilityLabel(connectionText)
    }

    // MARK: - Header

    /// How much the folder shown holds, with its name: alone, the number reads as
    /// everything there is.
    private var headerDetail: String {
        let version = "v\(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.0.0")"
        guard service.folderExists else { return version }
        if service.showsAllFolders {
            return "\(service.memoryCountIsPart ? "At least " : "")\(formattedCount(service.memoryCount)) in \(formattedCount(service.folders.count)) folders · \(version)"
        }
        return "\(formattedCount(service.memoryCount)) in \(currentFolderName) · \(version)"
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image("MenuBarIcon")
                .resizable()
                .renderingMode(.template)
                .foregroundColor(.accentColor)
                .frame(width: 18, height: 18)

            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 5) {
                    Text("Geniuz")
                        .font(.custom("Newsreader16pt-Regular", size: 16).weight(.semibold))
                    // Clay dot ties this to the website wordmark (Geniuz ●).
                    Circle()
                        .fill(Color(red: 0.812, green: 0.333, blue: 0.208))
                        .frame(width: 5, height: 5)
                }
                Text(headerDetail)
                    .font(.custom("HankenGrotesk-Regular", size: 11).weight(.semibold))
                    .foregroundColor(.secondary)
            }

            Spacer()

            statusMark

            Button(action: { service.openSettings() }) {
                Image(systemName: "gearshape")
                    .font(.system(size: 13))
                    .foregroundColor(.secondary)
            }
            .buttonStyle(.plain)
            .help("Settings")
            .contextMenu {
                Button("Settings…") { service.openSettings() }
                Button("About Geniuz") { service.openAbout() }
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 12)
        .padding(.bottom, 10)
    }

    // MARK: - Empty state (no folder yet)

    private var emptyState: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: "circle.fill")
                    .font(.system(size: 6))
                    .foregroundColor(.secondary)
                Text("No memories yet")
                    .foregroundColor(.secondary)
            }
            Text("Start a conversation in Claude Desktop. Say something worth remembering.")
                .font(.caption)
                .foregroundColor(.secondary)
                .padding(.top, 2)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
    }

    // MARK: - Recent memories

    private var recentMemoriesList: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Section label, with a chevron when there's something to expand into.
            Button(action: {
                withAnimation(.easeInOut(duration: 0.15)) {
                    service.recentExpanded.toggle()
                }
            }) {
                HStack(spacing: 4) {
                    Text("RECENT")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundColor(.secondary)
                        .tracking(0.5)
                    Spacer()
                    if service.settings.recentMemoriesCount > 1 {
                        Image(systemName: service.recentExpanded ? "chevron.up" : "chevron.down")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundColor(.secondary)
                    }
                }
            }
            .buttonStyle(.plain)
            .padding(.horizontal, 16)
            .padding(.top, 10)
            .padding(.bottom, 6)

            // Visible items: when collapsed, show 1 (regardless of setting > 0); when
            // expanded, honor the user's recent_memories_count cap.
            let cap = max(0, service.settings.recentMemoriesCount)
            let visible: [GeniuzService.RecentMemory] = service.recentExpanded
                ? Array(service.recentMemories.prefix(cap))
                : Array(service.recentMemories.prefix(min(1, cap)))

            VStack(alignment: .leading, spacing: 0) {
                ForEach(visible, id: \.rowID) { m in
                    memoryRow(m)
                }
            }
            .padding(.bottom, 8)
        }
    }

    /// One recent memory: its gist, then where and when. The row is a button: it opens
    /// that memory in the dashboard. A reply is marked as one, with no line drawn to a
    /// memory that may not be in the list.
    private func memoryRow(_ m: GeniuzService.RecentMemory) -> some View {
        Button(action: { service.openMemory(m) }) {
            HStack(alignment: .top, spacing: 8) {
                Group {
                    if m.isThreadFollowup {
                        Image(systemName: "arrow.turn.down.right")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundColor(.accentColor.opacity(0.75))
                            .padding(.top, 4)
                            .accessibilityLabel("Reply")
                    } else {
                        Circle()
                            .fill(Color.accentColor)
                            .frame(width: 5, height: 5)
                            .padding(.top, 7)
                    }
                }
                .frame(width: 14, alignment: .center)

                VStack(alignment: .leading, spacing: 2) {
                    Text(m.gist)
                        .font(.system(size: 12))
                        .foregroundColor(.primary)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    if let detail = rowDetail(m) {
                        Text(detail)
                            .font(.system(size: 10))
                            .foregroundColor(.secondary)
                            .lineLimit(1)
                    }
                }
                .padding(.top, 1)

                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(
                RoundedRectangle(cornerRadius: 6)
                    .fill(Color.primary.opacity(hoveredRow == m.rowID ? 0.07 : 0))
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 8)
        .onHover { inside in
            if inside { hoveredRow = m.rowID } else if hoveredRow == m.rowID { hoveredRow = nil }
        }
        .help("Open in the dashboard")
    }

    /// "Garden · 11:24 AM" where the list holds more than one folder's memories;
    /// the time alone where it holds one folder's.
    private func rowDetail(_ m: GeniuzService.RecentMemory) -> String? {
        let parts = [m.folderName, m.when].compactMap { $0 }.filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    // MARK: - Connection status (footer row above Quit)

    private var connectionStatus: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: service.mcpInstalled && !service.restartRequired ? "checkmark.circle.fill" : "exclamationmark.circle.fill")
                    .foregroundColor(service.mcpInstalled && !service.restartRequired ? .green : .orange)
                    .font(.system(size: 13))
                Text(connectionText)
                    .font(.system(size: 12))
                    .foregroundColor(.primary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer()
            }

            if !service.mcpInstalled && service.claudeFound && !service.claudeConfigUnreadable {
                Button("Connect to Claude Desktop") {
                    service.configureClaudeConnection()
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .tint(.orange)
            }

            if service.mcpInstalled && service.restartRequired {
                Button("Restart Claude to finish") {
                    service.restartClaude()
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .tint(.orange)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }

    private var connectionText: String {
        if service.mcpInstalled && service.restartRequired { return "Connected. Restart Claude to finish." }
        if service.mcpInstalled { return "Claude Desktop connected" }
        if service.claudeConfigUnreadable { return "Geniuz couldn't make sense of Claude Desktop's settings file, so it left it alone." }
        if !service.claudeFound { return "Geniuz will connect when Claude Desktop is installed." }
        return "Claude Desktop not connected"
    }

    // MARK: - Command row (only when the quiet install at launch wasn't possible)

    /// Shown until `geniuz` works in Terminal. It used to be only in the About window,
    /// behind a right-click on the gear, where nobody found it (Jack, 13 Nov 2026).
    private var commandRow: some View {
        Button(action: { service.installCommand() }) {
            HStack(spacing: 8) {
                Image(systemName: "terminal")
                    .font(.system(size: 12))
                Text(service.cliInstallFailed ? "Couldn't install the geniuz command. Try again" : "Install the geniuz command for Terminal")
                    .font(.system(size: 12))
                Spacer()
            }
            .foregroundColor(.secondary)
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Lets you and your agents type geniuz in Terminal. macOS may ask for your password once.")
    }

    // MARK: - Quit row (Mac convention: last menu-style item)

    private var quitRow: some View {
        Button(action: { NSApplication.shared.terminate(nil) }) {
            HStack(spacing: 8) {
                Image(systemName: "power")
                    .font(.system(size: 12))
                Text("Quit Geniuz")
                    .font(.system(size: 12))
                Spacer()
            }
            .foregroundColor(.secondary)
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    // MARK: - Helpers

    private func formattedCount(_ n: Int) -> String {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        return f.string(from: NSNumber(value: n)) ?? "\(n)"
    }
}

// MARK: - About window
//
// Settings are in the dashboard, the one place for them on every platform; the
// gear in the menu opens it there. This window is what remains here: what this
// copy of Geniuz is, whether it is connected, and where its data is, with the
// actions worth having when the dashboard itself won't open. Right-click the gear
// to open it; it also comes up by itself if the dashboard can't be opened.

struct GeniuzAboutView: View {
    @ObservedObject var service: GeniuzService

    var body: some View {
        Form {
            Section("Geniuz") {
                LabeledContent("Version") {
                    Text(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "?")
                        .font(.system(.caption, design: .monospaced))
                }
                HStack {
                    Button("Check for a New Version") { service.checkForUpdate(userAsked: true) }
                        .disabled(service.checkingForUpdate)
                    if let update = service.availableUpdate {
                        Button("Download \(update.version)") { service.openUpdate() }
                    }
                }
                if let msg = service.updateCheckMessage {
                    Text(msg).font(.caption2).foregroundColor(.secondary)
                }
            }

            Section("Claude Desktop") {
                if !service.claudeFound {
                    Label("Claude Desktop isn't installed on this Mac", systemImage: "circle")
                } else if service.claudeConfigUnreadable {
                    Label("Claude Desktop's settings file is not one Geniuz can add itself to", systemImage: "exclamationmark.circle.fill")
                } else if service.mcpInstalled && service.restartRequired {
                    Label("Restart Claude to finish connecting", systemImage: "exclamationmark.circle.fill")
                } else if service.mcpInstalled {
                    Label("Connected", systemImage: "checkmark.circle.fill")
                } else {
                    Label("Not connected", systemImage: "circle")
                    Text("Use Connect to Claude Desktop in the Geniuz menu.")
                        .font(.caption2)
                        .foregroundColor(.secondary)
                }
            }

            if service.claudeCodePresent {
                Section("Claude Code") {
                    if service.claudeCodeConnected {
                        Label("Connected", systemImage: "checkmark.circle.fill")
                    } else {
                        Button("Connect Claude Code") { service.connectClaudeCode() }
                        Text("Gives every Claude Code session on this computer access to your memories.")
                            .font(.caption2)
                            .foregroundColor(.secondary)
                        if service.claudeCodeFailed {
                            Text("That didn't work. In Terminal, run: claude mcp add --scope user Geniuz -- \"\(service.geniuzBinaryPath)\" mcp serve")
                                .font(.caption2)
                                .foregroundColor(.secondary)
                                .textSelection(.enabled)
                        }
                    }
                }
            }

            Section("Command line") {
                if service.cliOnPath {
                    Label("The geniuz command is ready", systemImage: "checkmark.circle.fill")
                } else {
                    Button("Install the geniuz command") { service.installCommand() }
                    Text(service.cliInstallFailed
                         ? "That didn't work. Connecting your AI doesn't need this command."
                         : "Optional, for using geniuz in Terminal. Connecting your AI doesn't need it.")
                        .font(.caption2)
                        .foregroundColor(.secondary)
                }
            }

            Section("Storage") {
                LabeledContent("Location") {
                    Text(service.dataDir)
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                        .multilineTextAlignment(.trailing)
                }
                Text("The app always uses this location. GENIUZ_HOME in a shell changes where only the command line looks.")
                    .font(.caption2)
                    .foregroundColor(.secondary)
            }

            Section {
                Button("Open Settings in the Dashboard") { service.openSettings() }
                Text("Launch at login, updates, and the rest are set there.")
                    .font(.caption2)
                    .foregroundColor(.secondary)
            }
        }
        .formStyle(.grouped)
        .padding(0)
        .frame(minWidth: 380, minHeight: 320)
    }
}
