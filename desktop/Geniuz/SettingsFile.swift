import Foundation

/// Changes to settings.json that the app makes on its own, rather than from a choice
/// made in Settings. Kept apart so it can be run against plain data.
enum SettingsFile {
    /// The file with `launch_at_login` set to `on` and every other field as it was, or
    /// nil when there is nothing to write: the file already says `on`, or it can't be
    /// read as settings (saving over it would lose what's in it).
    ///
    /// Compared with the file, not with the settings in memory: at launch those are
    /// still the defaults, and writing them would undo the person's other choices.
    static func settingLaunchAtLogin(_ on: Bool, in existing: Data) -> Data? {
        guard var old = (try? JSONSerialization.jsonObject(with: existing)) as? [String: Any] else { return nil }
        // A missing or unreadable value reads as the default, on, as GeniuzSettings does.
        guard (old["launch_at_login"] as? Bool ?? true) != on else { return nil }
        old["launch_at_login"] = on
        return try? JSONSerialization.data(withJSONObject: old, options: [.prettyPrinted, .sortedKeys])
    }
}
