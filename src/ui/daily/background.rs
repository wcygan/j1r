//! Only the installed app and its default database can manage the optional
//! helper. Registration is never part of startup, saving, or an agent turn.
use anyhow::Result;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Status {
    #[default]
    Unavailable,
    NoRecord,
    Off,
    Enabled,
    Approval,
}

#[cfg(any(target_os = "macos", test))]
impl Status {
    /// The first status lookup can return NotFound before macOS has a
    /// registration record. A user can still request registration in a
    /// validated bundle. Only the framework's final status confirms success.
    fn requested(self, enable: Option<bool>) -> Option<bool> {
        match (self, enable) {
            (Self::NoRecord | Self::Off, Some(true)) => Some(true),
            (Self::Enabled | Self::Approval, Some(false)) => Some(false),
            _ => None,
        }
    }

    fn confirms(self, enabled: bool) -> bool {
        matches!(
            (enabled, self),
            (true, Self::Enabled | Self::Approval) | (false, Self::Off | Self::NoRecord)
        )
    }
}

#[cfg(target_os = "macos")]
pub(super) fn service(path: &Path, change: Option<bool>) -> Result<Status> {
    use objc2_foundation::NSString;
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    const PLIST: &str = "local.j1r.JobIndex.daily.plist";
    if !objc2::available!(macos = 13.0) || j1r::store::default_path()?.as_path() != path {
        return Ok(Status::Unavailable);
    }
    let exe = std::env::current_exe()?;
    if !exe.ends_with("Contents/MacOS/j1r")
        || !exe
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("Library/LaunchAgents")
            .join(PLIST)
            .is_file()
    {
        return Ok(Status::Unavailable);
    }
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: the framework is available and the plist is a fixed,
        // bundle-relative name in this signed app. No model-controlled inputs.
        let agent = unsafe { SMAppService::agentServiceWithPlistName(&NSString::from_str(PLIST)) };
        let status = || match unsafe { agent.status() } {
            SMAppServiceStatus::Enabled => Status::Enabled,
            SMAppServiceStatus::RequiresApproval => Status::Approval,
            SMAppServiceStatus::NotRegistered => Status::Off,
            SMAppServiceStatus::NotFound => Status::NoRecord,
            _ => Status::Unavailable,
        };
        let before = status();
        let Some(enable) = before.requested(change) else {
            return Ok(before);
        };
        let result = if enable {
            unsafe { agent.registerAndReturnError() }
        } else {
            unsafe { agent.unregisterAndReturnError() }
        };
        let after = status();
        if !after.confirms(enable) {
            let detail = result
                .err()
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "Check Login Items in System Settings.".into());
            anyhow::bail!("macOS couldn’t confirm background access. {detail}");
        }
        Ok(after)
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn service(_path: &Path, _change: Option<bool>) -> Result<Status> {
    Ok(Status::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::Status::*;

    #[test]
    fn only_an_explicit_request_changes_registration() {
        for state in [Unavailable, NoRecord, Off, Enabled, Approval] {
            assert!(state.requested(None).is_none());
            assert_eq!(
                state.requested(Some(true)),
                matches!(state, NoRecord | Off).then_some(true)
            );
            assert_eq!(
                state.requested(Some(false)),
                matches!(state, Enabled | Approval).then_some(false)
            );
            assert_eq!(state.confirms(true), matches!(state, Enabled | Approval));
            assert_eq!(state.confirms(false), matches!(state, Off | NoRecord));
        }
    }
}
