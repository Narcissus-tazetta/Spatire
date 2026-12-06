//! Finding and launching apps by bundle id through NSWorkspace.

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSError, NSString};

use crate::report::LaunchFailure;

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
    pending
        .into_iter()
        .map(|rx| {
            rx?.recv_timeout(LAUNCH_TIMEOUT)
                .map_err(|_| LaunchFailure::DidNotStart)?
        })
        .collect()
}
