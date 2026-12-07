//! Finding and launching apps by bundle id through NSWorkspace.

use std::sync::mpsc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSError, NSString};

use crate::report::LaunchFailure;

/// How long to wait for NSWorkspace to report that the launches started, for all apps together.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(15);

pub fn is_running(bundle_id: &str) -> bool {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle_id))
        .iter()
        .any(|app| !app.isTerminated())
}

pub fn is_installed(bundle_id: &str) -> bool {
    NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
        .is_some()
}

pub fn finished_launching(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|app| app.isFinishedLaunching())
}

/// Whether the process is still starting up; false once it has finished launching or has quit.
pub fn still_launching(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|app| !app.isTerminated() && !app.isFinishedLaunching())
}

/// Read from a fresh lookup: an NSRunningApplication only updates isHidden when the run loop runs
/// (measured on macOS 27.2), and the CLI never runs one.
pub fn is_hidden(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|app| app.isHidden())
}

/// Hides or shows the app without bringing it to the front and waits until it has; false when it
/// did not within `timeout`.
pub fn set_hidden(pid: i32, hidden: bool, timeout: Duration) -> bool {
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return false;
    };
    // Measured on macOS 27.2: hide and unhide answer NO even when they take effect, so the
    // answer says nothing and the state is watched instead.
    let _ = if hidden { app.hide() } else { app.unhide() };
    let started = Instant::now();
    while started.elapsed() < timeout {
        if is_hidden(pid) == hidden {
            return true;
        }
        sleep(Duration::from_millis(50));
    }
    false
}

/// Whether the app is built on Electron, judged by the framework in its bundle.
pub fn is_electron(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .and_then(|app| app.bundleURL())
        .and_then(|url| url.path())
        .is_some_and(|path| {
            std::path::Path::new(&path.to_string())
                .join("Contents/Frameworks/Electron Framework.framework")
                .is_dir()
        })
}

/// Launches each app without bringing it to the front and returns its pid. All launches are
/// started before any is waited for, so slow apps start in parallel.
pub fn launch_all(bundle_ids: &[String]) -> Vec<Result<i32, LaunchFailure>> {
    let workspace = NSWorkspace::sharedWorkspace();
    let pending: Vec<Result<mpsc::Receiver<Result<i32, LaunchFailure>>, LaunchFailure>> =
        bundle_ids
            .iter()
            .map(|bundle_id| {
                let url = workspace
                    .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
                    .ok_or(LaunchFailure::NotInstalled)?;
                let config = NSWorkspaceOpenConfiguration::configuration();
                config.setActivates(false);
                config.setAddsToRecentItems(false);
                let (tx, rx) = mpsc::channel();
                // NSWorkspace calls this on one of its own queues, once.
                let handler =
                    RcBlock::new(move |app: *mut NSRunningApplication, error: *mut NSError| {
                        let result = match (unsafe { app.as_ref() }, unsafe { error.as_ref() }) {
                            (Some(app), _) => Ok(app.processIdentifier()),
                            (None, Some(error)) => Err(LaunchFailure::Failed {
                                detail: error.localizedDescription().to_string(),
                            }),
                            (None, None) => Err(LaunchFailure::Failed {
                                detail: "the launch failed without a reason".into(),
                            }),
                        };
                        // The receiver is gone only after its wait timed out; nobody needs the answer.
                        let _ = tx.send(result);
                    });
                workspace.openApplicationAtURL_configuration_completionHandler(
                    &url,
                    &config,
                    Some(&handler),
                );
                Ok(rx)
            })
            .collect();
    // One deadline for all: the launches run side by side, so waiting for each in turn must not
    // add up their timeouts.
    let deadline = Instant::now() + LAUNCH_TIMEOUT;
    pending
        .into_iter()
        .map(|rx| {
            rx?.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| LaunchFailure::DidNotStart)?
        })
        .collect()
}
