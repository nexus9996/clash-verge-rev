use crate::cmd::CmdResult;

#[cfg(windows)]
mod platform {
    use crate::cmd::CmdResult;
    use crate::cmd::StringifyErr as _;
    use crate::core::win_uwp;

    pub fn invoke_uwp_tool() -> CmdResult {
        win_uwp::invoke_uwptools().stringify_err()
    }
}

#[cfg(not(windows))]
mod platform {
    use super::CmdResult;

    #[allow(
        clippy::unnecessary_wraps,
        reason = "non-Windows stub keeps the same CmdResult signature as the Windows tool"
    )]
    pub const fn invoke_uwp_tool() -> CmdResult {
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn invoke_uwp_tool() -> CmdResult {
    platform::invoke_uwp_tool()
}
