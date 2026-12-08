use super::{CmdResult, read_profile_file};
use crate::{
    cmd::StringifyErr as _,
    cmd::coded_error,
    cmd::validate::{ValidationNoticeTarget, handle_validation_notice},
    config::{Config, IProfiles, profile_storage, profiles::PROFILE_WRITE_LOCK, read_profile_item_file},
    core::auto_backup::{self, AutoBackupTrigger},
    core::{
        CoreManager, handle,
        validate::{CoreConfigValidator, ValidationErrorKind, ValidationOutcome},
    },
    enhance::seq::{groups_editor_override, groups_editor_subscription, parse_groups_override},
    ipc::YamlValue,
    utils::help,
};
use clash_verge_logging::{Type, logging};
use tokio::fs;
use tristr::alias::String;

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum GroupsEditorSource {
    Subscription(std::string::String),
    Override(std::string::String),
}

/// Reads a profile file in the shape the groups editor consumes.
#[tauri::command]
#[specta::specta]
pub async fn resolve_groups_editor(source: GroupsEditorSource) -> CmdResult<Option<YamlValue>> {
    match source {
        GroupsEditorSource::Subscription(index) => {
            let content = read_profile_file(index).await?;
            let subscription = groups_editor_subscription(&content).stringify_err()?;
            Ok(Some(YamlValue(clash_verge_yaml::Value::Mapping(subscription))))
        }
        GroupsEditorSource::Override(content) => {
            let Ok(overrides) = groups_editor_override(&content) else {
                return Ok(None);
            };
            clash_verge_yaml::to_value(overrides)
                .map(YamlValue)
                .map(Some)
                .stringify_err()
        }
    }
}

/// 保存profiles的配置
#[tauri::command]
#[specta::specta]
pub async fn save_profile_file(
    index: std::string::String,
    file_data: Option<std::string::String>,
    expected_content: Option<std::string::String>,
) -> CmdResult<ValidationOutcome> {
    let index: String = index.into();
    let file_data = file_data.map(String::from);
    let file_data = match file_data {
        Some(d) => d,
        None => return Ok(ValidationOutcome::Valid),
    };

    let backup_trigger = match index.as_str() {
        "Merge" => Some(AutoBackupTrigger::GlobalMerge),
        "Script" => Some(AutoBackupTrigger::GlobalScript),
        _ => None,
    };

    let _profile_write = PROFILE_WRITE_LOCK.lock().await;
    let profile_guard = profile_storage::write().await.stringify_err()?;

    // 在异步操作前获取必要元数据并释放锁
    let (rel_path, is_merge_file, is_script_file, is_groups_file, affects_runtime) = {
        let profiles = Config::profiles().await;
        let profiles_guard = profiles.latest_arc();
        let item = profiles_guard.get_item(&index).stringify_err()?;
        let is_merge = item.itype.as_ref().is_some_and(|t| t == "merge");
        let path = item.file.clone().ok_or("file field is null")?;
        let is_script = item.itype.as_ref().is_some_and(|t| t == "script") || path.ends_with(".js");
        let is_groups = item.itype.as_deref() == Some("groups");
        let affects_runtime = profile_affects_runtime(&profiles_guard, &index);
        (path, is_merge, is_script, is_groups, affects_runtime)
    };

    let file_path = crate::config::profiles::profile_file_path(rel_path.as_str()).stringify_err()?;
    let file_path_str = file_path.to_string_lossy().to_string();

    // 读取原始内容（在释放profiles_guard后进行）
    let original_existed = fs::try_exists(&file_path).await.map_err(|err| {
        String::from(format!(
            "failed to check profile file \"{}\": {err}",
            file_path.display()
        ))
    })?;
    let original_content = if original_existed {
        read_profile_item_file(Some(rel_path.as_str())).await.stringify_err()?
    } else {
        String::new()
    };

    if expected_content
        .as_deref()
        .is_some_and(|expected| expected != original_content.as_str())
    {
        return Err(coded_error(
            "PROFILE_GROUPS_CHANGED",
            "The Groups override changed since it was opened.",
        ));
    }

    if is_groups_file && let Err(error) = parse_groups_override(&file_data) {
        let outcome = ValidationOutcome::invalid(ValidationErrorKind::YamlMapping, error.to_string());
        handle_validation_notice(&outcome, ValidationNoticeTarget::Runtime, "Groups override");
        return Ok(outcome);
    }

    // 保存新的配置文件（原子替换，避免中断留下半截文件）
    help::save_yaml_str(&file_path, &file_data, None)
        .await
        .stringify_err()?;
    drop(profile_guard);

    let original = OriginalProfileFile {
        content: &original_content,
        existed: original_existed,
        written: &file_data,
    };

    let changes_applied = handle_saved_profile_file(
        &file_path_str,
        &file_path,
        &original,
        is_merge_file,
        is_script_file,
        affects_runtime,
    )
    .await?;

    if changes_applied.is_valid()
        && let Some(trigger) = backup_trigger
    {
        auto_backup::trigger_backup(trigger);
    }

    Ok(changes_applied)
}

struct OriginalProfileFile<'a> {
    content: &'a str,
    existed: bool,
    written: &'a str,
}

async fn restore_original(file_path: &std::path::Path, original: &OriginalProfileFile<'_>) -> CmdResult<()> {
    let _guard = profile_storage::write().await.stringify_err()?;
    if fs::read(file_path).await.stringify_err()? != original.written.as_bytes() {
        return Err("profile file changed during validation".into());
    }
    if original.existed {
        help::save_yaml_str(file_path, original.content, None)
            .await
            .stringify_err()
    } else {
        fs::remove_file(file_path).await.stringify_err()
    }
}

fn profile_affects_runtime(profiles: &IProfiles, index: &str) -> bool {
    let Some(current_uid) = profiles.current.as_ref() else {
        return false;
    };
    if current_uid == index {
        return true;
    }

    let Ok(item) = profiles.get_item(current_uid) else {
        return false;
    };
    [
        item.current_merge().map_or("Merge", String::as_str),
        item.current_script().map_or("Script", String::as_str),
        item.current_rules().map_or("Rules", String::as_str),
        item.current_proxies().map_or("Proxies", String::as_str),
        item.current_groups().map_or("Groups", String::as_str),
    ]
    .contains(&index)
}

/// Whether a saved file still needs its own core validation before the runtime apply.
///
/// Files that feed the running runtime are validated again through the generated runtime
/// configuration, so the slow standalone core run would only duplicate that check.
const fn needs_standalone_validation(affects_runtime: bool, is_merge_file: bool, is_script_file: bool) -> bool {
    !affects_runtime || is_merge_file || is_script_file
}

async fn handle_saved_profile_file(
    file_path_str: &str,
    file_path: &std::path::Path,
    original: &OriginalProfileFile<'_>,
    is_merge_file: bool,
    is_script_file: bool,
    affects_runtime: bool,
) -> CmdResult<ValidationOutcome> {
    let (target, file_type) = if is_script_file {
        (ValidationNoticeTarget::Script, "脚本文件")
    } else if is_merge_file {
        (ValidationNoticeTarget::Merge, "合并配置文件")
    } else {
        (ValidationNoticeTarget::Runtime, "YAML配置文件")
    };

    // A file that feeds the running runtime is validated again when the runtime configuration is
    // generated and applied; the slow standalone core run would only duplicate that check. Merge
    // and script files keep their cheap targeted validation.
    if needs_standalone_validation(affects_runtime, is_merge_file, is_script_file) {
        match CoreConfigValidator::validate_config_file_outcome(file_path_str, Some(is_merge_file)).await {
            Ok(outcome) if outcome.is_valid() => {}
            Ok(outcome) => {
                logging!(warn, Type::Config, "[cmd配置save] 文件验证失败: {}", outcome);
                restore_original(file_path, original).await?;
                handle_validation_notice(&outcome, target, file_type);
                return Ok(outcome);
            }
            Err(e) => {
                logging!(error, Type::Config, "[cmd配置save] 验证过程发生错误: {e:#}");
                restore_original(file_path, original).await?;
                return Err(e.to_string().into());
            }
        }
    } else {
        logging!(
            debug,
            Type::Config,
            "[cmd配置save] 文件随运行时配置统一校验，跳过独立内核检查"
        );
    }

    if !affects_runtime {
        return Ok(ValidationOutcome::Valid);
    }

    logging!(
        info,
        Type::Config,
        "[cmd配置save] 保存项影响当前运行时配置，开始统一应用"
    );
    match CoreManager::global().update_config_forced().await {
        Ok(outcome) if outcome.is_valid() => {
            handle::Handle::refresh_clash();
            Ok(ValidationOutcome::Valid)
        }
        Ok(outcome) => {
            logging!(warn, Type::Config, "[cmd配置save] 运行时配置应用失败: {}", outcome);
            restore_original(file_path, original).await?;
            handle_validation_notice(&outcome, ValidationNoticeTarget::Runtime, "运行时配置");
            Ok(outcome)
        }
        Err(err) => {
            logging!(error, Type::Config, "[cmd配置save] 运行时配置应用错误: {err:#}");
            restore_original(file_path, original).await?;
            Err(err.to_string().into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::needs_standalone_validation;

    #[test]
    fn runtime_feeding_yaml_files_skip_the_standalone_core_run() {
        // The active profile and its chain files are validated again when the runtime is applied.
        assert!(!needs_standalone_validation(true, false, false));
        // Merge and script files keep their cheap targeted validation.
        assert!(needs_standalone_validation(true, true, false));
        assert!(needs_standalone_validation(true, false, true));
        // Files that do not affect the runtime have no second validation to fall back to.
        assert!(needs_standalone_validation(false, false, false));
    }
}
