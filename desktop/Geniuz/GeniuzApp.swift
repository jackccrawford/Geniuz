import SwiftUI
import AppKit
import CoreText

@main
struct GeniuzApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate

    init() {
        Self.registerCustomFonts()
    }

    /// Register the bundled brand fonts so SwiftUI's Font.custom can find them.
    /// Newsreader carries the wordmark; Hanken Grotesk carries supporting text.
    /// Both ship as variable fonts in Geniuz/Fonts/.
    private static func registerCustomFonts() {
        let filenames = ["Newsreader-VariableFont", "HankenGrotesk-VariableFont"]
        for name in filenames {
            guard let url = Bundle.main.url(forResource: name, withExtension: "ttf") else { continue }
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
    }

    // Menu-bar-only app: no Scenes. The status item is created in
    // AppDelegate.applicationDidFinishLaunching. Returning an empty
    // `Settings` scene would add an empty "Preferences..." menu item;
    // returning no scenes at all gives us the clean menu-bar-only UX.
    var body: some Scene {
        Settings {
            EmptyView()
        }
        .commands {
            // Remove default "Preferences..." from the app menu; we have
            // no settings surface yet. Re-adding when real settings exist.
            CommandGroup(replacing: .appSettings) {}
            // Remove Help menu entirely; "Help isn't available for Geniuz"
            // is worse than no Help menu. Re-add when a Help Book exists.
            CommandGroup(replacing: .help) {}
        }
    }
}

class AppDelegate: NSObject, NSApplicationDelegate {
    var statusItem: NSStatusItem!
    var popover: NSPopover!
    var service: GeniuzService!
    var globalEventMonitor: Any?

    /// Whether this copy went on to run as Geniuz: its service, its menu bar item.
    private(set) static var startedGeniuz = false

    /// True in a copy of the app that tests started: the one Xcode runs the unit tests
    /// inside, which Xcode marks, and one a UI test launches, which says so itself
    /// (GENIUZ_STARTED_BY_TESTS). Such a copy must not act as Geniuz: started as usual
    /// it reads and writes the person's own data directory, and, not being a login
    /// item itself, it wrote "launch at login: off" into their settings, which the
    /// installed app then obeyed (seen on 19 Dec 2026). The tests need none of it.
    static var startedByTests: Bool { startedByTests(ProcessInfo.processInfo.environment) }

    /// The same, of an environment handed in: any one of the four names says so.
    static func startedByTests(_ env: [String: String]) -> Bool {
        ["XCTestConfigurationFilePath", "XCTestBundlePath", "XCTestSessionIdentifier", "GENIUZ_STARTED_BY_TESTS"]
            .contains { env[$0] != nil }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Menubar-only: no dock icon. The dashboard is launched as a
        // separate process by menu action — it appears in the dock while
        // open, leaving the menubar item as the always-on Geniuz presence.
        NSApp.setActivationPolicy(.accessory)

        // Before everything else here: what follows asks, moves, reads and writes.
        if AppDelegate.startedByTests { return }

        if ApplicationsMover.isNeeded {
            ApplicationsMover.offer()
            return
        }
        // Finder's "Keep Both" left an older Geniuz.app beside this one: offer to be the
        // one copy, since the geniuz command and Claude's connection point at that path.
        if let older = ApplicationsMover.olderCopyVersion, !ApplicationsMover.offerToReplaceOlderCopy(older) {
            return
        }

        AppDelegate.startedGeniuz = true
        service = GeniuzService()

        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = statusItem.button {
            button.image = NSImage(named: "MenuBarIcon")
            button.image?.size = NSSize(width: 18, height: 18)
            button.image?.isTemplate = true
            button.action = #selector(togglePopover)
            button.target = self
            button.toolTip = service.tooltipText()
        }

        popover = NSPopover()
        popover.contentSize = NSSize(width: 280, height: 320)
        popover.behavior = .transient
        popover.contentViewController = NSHostingController(rootView: GeniuzMenu(service: service))

        // Refresh the tooltip whenever the service publishes new state so
        // hover always reflects the latest count + most-recent gist.
        service.onStateChange = { [weak self] in
            self?.statusItem.button?.toolTip = self?.service.tooltipText()
        }
        // A click in the menu that opens the dashboard closes the menu: the dashboard is
        // where the person is looking next.
        service.closeMenu = { [weak self] in
            guard let self = self, self.popover.isShown else { return }
            self.popover.performClose(nil)
        }

        // NSPopover.transient is supposed to close when the user interacts
        // outside the popover, but it has a long-standing gap with system
        // status bar items: clicking another app's menu bar icon, or the
        // dock, does not register as "outside" and the popover stays open.
        // The global event monitor fires for mouse-down events in any
        // *other* application, catching exactly what .transient misses.
        // Clicks on Geniuz's own status item still go through togglePopover.
        globalEventMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            guard let self = self, self.popover.isShown else { return }
            self.popover.performClose(nil)
        }

        service.welcomeOnFirstLaunch()
    }

    @objc func togglePopover() {
        guard let button = statusItem.button else { return }
        if popover.isShown {
            popover.performClose(nil)
        } else {
            // What the menu shows should be what is there now, so the folders are asked for again.
            service.refresh(relist: true)
            popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        }
    }
}
