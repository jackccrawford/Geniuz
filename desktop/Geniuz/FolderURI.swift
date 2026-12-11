import Foundation

/// How the menu names a folder's database to SQLite, which it opens read-only.
enum FolderURI {
    /// A `file:` URI for `path` with `query` (such as `mode=ro`). In a URI, `#` ends
    /// the name, `?` starts the query and `%` starts an escape, so a folder under
    /// "Client #3" would open as "Client ". Those three are escaped; `%` first.
    static func uri(_ path: String, query: String) -> String {
        let name = path
            .replacingOccurrences(of: "%", with: "%25")
            .replacingOccurrences(of: "?", with: "%3F")
            .replacingOccurrences(of: "#", with: "%23")
        return "file:\(name)?\(query)"
    }
}
