//! Finding and launching apps by bundle id through NSWorkspace.

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSError, NSString};

/// How long to wait for NSWorkspace to report that a launch started.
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

/// Launches each app without bringing it to the front and returns its pid. All launches are
/// started before any is waited for, so slow apps start in parallel.
pub fn launch_all(bundle_ids: &[String]) -> Vec<Result<i32, String>> {
    let workspace = NSWorkspace::sharedWorkspace();
    let pending: Vec<Result<mpsc::Receiver<Result<i32, String>>, String>> = bundle_ids
        .iter()
        .map(|bundle_id| {
            let url = workspace
                .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
                .ok_or_else(|| "it is not installed".to_string())?;
            let config = NSWorkspaceOpenConfiguration::configuration();
            config.setActivates(false);
            config.setAddsToRecentItems(false);
            let (tx, rx) = mpsc::channel();
            // NSWorkspace calls this on one of its own queues, once.
            let handler =
                RcBlock::new(move |app: *mut NSRunningApplication, error: *mut NSError| {
                    let result = match (unsafe { app.as_ref() }, unsafe { error.as_ref() }) {
                        (Some(app), _) => Ok(app.processIdentifier()),
                        (None, Some(error)) => Err(error.localizedDescription().to_string()),
                        (None, None) => Err("the launch failed without a reason".to_string()),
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
    pending
        .into_iter()
        .map(|rx| {
            rx?.recv_timeout(LAUNCH_TIMEOUT)
                .map_err(|_| "it did not start in time".to_string())?
        })
        .collect()
}
