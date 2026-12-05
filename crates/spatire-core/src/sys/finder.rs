//! Finder windows through Apple Events. Finder's accessibility tree does not expose the folder a
//! window shows (AXDocument has no value, measured on macOS 27.2.1), so the folder and bounds
//! come from Finder's scripting interface. Needs the Automation permission for Finder.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleScript, NSDictionary, NSString};

#[derive(Debug, Clone, PartialEq)]
pub struct FinderWindow {
    /// The window's CGWindowID (Finder reports the window server's number as its `id`; measured
    /// on macOS 27.2.1), which is how capture joins a folder to a window.
    pub finder_id: i64,
    pub name: String,
    /// POSIX path of the window's folder; None for places without one (Computer, Trash, …).
    pub path: Option<String>,
    /// left, top, right, bottom in global points (top-left origin), as Finder reports them.
    pub bounds: [f64; 4],
    pub collapsed: bool,
}

// Measured on macOS 27.2.1: inside the tell block `tab` resolves to Finder's tab class, and
// properties read through `repeat with w in (every Finder window)` fail with -1731 "Unknown
// object type"; windows are therefore addressed by index and separators bound outside.
const LIST_SCRIPT: &str = r#"
set sep to character id 9
set eol to character id 10
set out to ""
tell application "Finder"
    repeat with i from 1 to (count of Finder windows)
        set w to Finder window i
        set wid to id of w
        set wname to name of w
        set p to ""
        try
            set p to POSIX path of (target of w as alias)
        end try
        set b to bounds of w
        set c to collapsed of w
        set out to out & (wid as text) & sep & wname & sep & p & sep & ((item 1 of b) as text) & "," & ((item 2 of b) as text) & "," & ((item 3 of b) as text) & "," & ((item 4 of b) as text) & sep & (c as text) & eol
    end repeat
end tell
return out
"#;

pub fn run(source: &str) -> Result<Option<String>, String> {
    let script = NSAppleScript::initWithSource(NSAppleScript::alloc(), &NSString::from_str(source))
        .ok_or("NSAppleScript rejected the source")?;
    let mut error: Option<Retained<NSDictionary<NSString, AnyObject>>> = None;
    // Called through msg_send because the binding declares a non-null result, but the method
    // returns nil when the script fails (for example when Automation access is denied).
    let result: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*script, executeAndReturnError: &mut error] };
    match result {
        Some(result) => Ok(result.stringValue().map(|s| s.to_string())),
        None => Err(error.map_or_else(|| "script failed".to_owned(), |e| describe_error(&e))),
    }
}

/// "-1743: Not authorized to send Apple events to Finder." from NSAppleScript's error info.
fn describe_error(info: &NSDictionary<NSString, AnyObject>) -> String {
    let field = |key: &str| {
        info.objectForKey(&NSString::from_str(key))
            .map(|v| {
                let text: Retained<NSString> = unsafe { msg_send![&*v, description] };
                text.to_string()
            })
            .unwrap_or_default()
    };
    format!(
        "{}: {}",
        field("NSAppleScriptErrorNumber"),
        field("NSAppleScriptErrorMessage")
    )
}

pub fn windows() -> Result<Vec<FinderWindow>, String> {
    let output = run(LIST_SCRIPT)?.unwrap_or_default();
    Ok(output
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(parse_line)
        .collect())
}

fn parse_line(line: &str) -> Option<FinderWindow> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [id, name, path, bounds, collapsed] = fields.as_slice() else {
        return None;
    };
    let numbers: Vec<f64> = bounds
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    Some(FinderWindow {
        finder_id: id.parse().ok()?,
        name: (*name).to_owned(),
        path: (!path.is_empty()).then(|| (*path).to_owned()),
        bounds: numbers.try_into().ok()?,
        collapsed: *collapsed == "true",
    })
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Opens a new Finder window on `path` and returns its CGWindowID. The window appears on the
/// desktop on screen (measured on macOS 27.2.1, also when Finder's other windows are elsewhere),
/// and Finder comes to the front.
pub fn open_window(path: &str) -> Result<u32, String> {
    let source = format!(
        r#"tell application "Finder" to return id of (make new Finder window to (POSIX file {} as alias))"#,
        quote(path)
    );
    let id = run(&source)?.ok_or("Finder returned no window")?;
    id.trim()
        .parse()
        .map_err(|_| format!("Finder returned {id:?} instead of a window id"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_listed_window() {
        let w = parse_line("42\tPictures\t/Users/me/Pictures/\t547,425,1467,861\tfalse").unwrap();
        assert_eq!(w.finder_id, 42);
        assert_eq!(w.path.as_deref(), Some("/Users/me/Pictures/"));
        assert_eq!(w.bounds, [547.0, 425.0, 1467.0, 861.0]);
        assert!(!w.collapsed);
    }

    #[test]
    fn a_window_without_a_folder_has_no_path() {
        let w = parse_line("7\tRecents\t\t0,0,100,100\ttrue").unwrap();
        assert_eq!(w.path, None);
        assert!(w.collapsed);
    }
}
