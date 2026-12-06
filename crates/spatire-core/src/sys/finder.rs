//! Finder windows through Apple Events. Finder's accessibility tree does not expose the folder a
//! window shows (AXDocument has no value, measured on macOS 27.2.1), so the folder and bounds
//! come from Finder's scripting interface. Needs the Automation permission for Finder.

use std::sync::{Mutex, PoisonError};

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

// Measured on macOS 27.2.1: properties read through `repeat with w in (every Finder window)` fail
// with -1731 "Unknown object type", so windows are addressed by index. The answer is a list of
// lists rather than text, so no character in a folder or window name can break it apart.
const LIST_SCRIPT: &str = r#"
set out to {}
tell application "Finder"
    repeat with i from 1 to (count of Finder windows)
        set w to Finder window i
        set p to ""
        try
            set p to POSIX path of (target of w as alias)
        end try
        set end of out to {id of w, name of w, p, bounds of w, collapsed of w}
    end repeat
end tell
return out
"#;

/// Measured: scripts run from two threads at once come back with empty lists.
static SCRIPTING: Mutex<()> = Mutex::new(());

fn execute(source: &str) -> Result<Retained<NSAppleEventDescriptor>, String> {
    // Guards no data, so a panic while it was held leaves nothing inconsistent behind.
    let _one_at_a_time = SCRIPTING.lock().unwrap_or_else(PoisonError::into_inner);
    let script = NSAppleScript::initWithSource(NSAppleScript::alloc(), &NSString::from_str(source))
        .ok_or("NSAppleScript rejected the source")?;
    let mut error: Option<Retained<NSDictionary<NSString, AnyObject>>> = None;
    // Called through msg_send because the binding declares a non-null result, but the method
    // returns nil when the script fails (for example when Automation access is denied).
    let result: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*script, executeAndReturnError: &mut error] };
    result.ok_or_else(|| error.map_or_else(|| "script failed".to_owned(), |e| describe_error(&e)))
}

pub fn run(source: &str) -> Result<Option<String>, String> {
    Ok(execute(source)?.stringValue().map(|s| s.to_string()))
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
    let list = execute(LIST_SCRIPT)?;
    // AppleScript lists are 1-based.
    Ok((1..=list.numberOfItems())
        .filter_map(|i| list.descriptorAtIndex(i))
        .filter_map(|item| parse_window(&item))
        .collect())
}

/// One `{id, name, path, bounds, collapsed}` entry of LIST_SCRIPT's answer.
fn parse_window(item: &NSAppleEventDescriptor) -> Option<FinderWindow> {
    if item.numberOfItems() != 5 {
        return None;
    }
    let field = |i: isize| item.descriptorAtIndex(i);
    let text = |i: isize| field(i)?.stringValue().map(|s| s.to_string());
    let bounds = field(4)?;
    let bounds: [f64; 4] = (1..=4)
        .map(|i| {
            bounds
                .descriptorAtIndex(i)
                .map(|n| f64::from(n.int32Value()))
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let path = text(3)?;
    Some(FinderWindow {
        finder_id: i64::from(field(1)?.int32Value()),
        name: text(2)?,
        path: (!path.is_empty()).then_some(path),
        bounds,
        collapsed: field(5)?.booleanValue() != 0,
    })
}

/// An AppleScript string literal; AppleScript reads \t, \n and \r inside one as those characters.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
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

    fn parse_all(source: &str) -> Vec<Option<FinderWindow>> {
        let list = execute(source).unwrap();
        (1..=list.numberOfItems())
            .map(|i| parse_window(&list.descriptorAtIndex(i).unwrap()))
            .collect()
    }

    #[test]
    fn parses_listed_windows_whatever_their_names_hold() {
        let windows = parse_all(
            r#"return {{42, "Pic" & tab & "tures", "/a" & linefeed & "b/", {547, 425, 1467, 861}, false}, {7, "Recents", "", {0, 0, 100, 100}, true}}"#,
        );
        let w = windows[0].as_ref().unwrap();
        assert_eq!(w.finder_id, 42);
        assert_eq!(w.name, "Pic\ttures");
        assert_eq!(w.path.as_deref(), Some("/a\nb/"));
        assert_eq!(w.bounds, [547.0, 425.0, 1467.0, 861.0]);
        assert!(!w.collapsed);
        let w = windows[1].as_ref().unwrap();
        assert_eq!(w.path, None);
        assert!(w.collapsed);
    }

    #[test]
    fn a_quoted_path_reads_back_unchanged() {
        let path = "/a \"b\" \\c\td\ne\rf/";
        let back = run(&format!("return {}", quote(path))).unwrap();
        assert_eq!(back.as_deref(), Some(path));
    }
}
