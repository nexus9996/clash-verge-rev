use super::clash::{live_patch_fields, live_patch_payload};
use super::effects::{AfterCommit, Effect, EffectPlan, Effects};
use crate::core::notify::{Refresh, announce};
use crate::{
    config::{
        Config, IVerge,
        runtime::IRuntime,
        snapshot::{capture_config_files, restore_files},
    },
    core::auto_backup,
    core::{
        CoreManager, SilentUpdater, autostart, handle, hotkey, lightweight, logger, manager::ConfigUpdateGuard,
        proxy_control, tray,
    },
};
use anyhow::Result;
use clash_verge_draft::{Draft, DraftTransaction};
use clash_verge_logging::{Type, logging, logging_error};
use clash_verge_yaml::Mapping;
use std::sync::Arc;
use tokio::sync::MutexGuard;

pub(super) enum Patch<'a> {
    Verge { patch: &'a IVerge, persist: bool },
    Clash(&'a Mapping),
}

/// The configuration layers a patch can change, and therefore must snapshot.
fn snapshot_scope(patch: &Patch<'_>, effects: &Effects) -> (bool, bool, bool) {
    // A failed live patch falls back to a full reload, so the runtime can change either way.
    let runtime = effects.contains(&Effect::RestartCore)
        || effects.contains(&Effect::ClashConfig)
        || effects.contains(&Effect::LiveClashPatch);
    match patch {
        Patch::Verge { persist, .. } => (false, *persist, runtime),
        Patch::Clash(_) => (true, false, runtime),
    }
}

async fn ensure_restart(manager: &CoreManager) -> Result<()> {
    Config::generate().await?;
    let previous = manager.current_core_readiness_generation();
    let result = manager.restart_core_during_config_update().await;
    if result.is_ok()
        || manager
            .current_core_readiness_generation()
            .is_some_and(|current| Some(current) != previous)
    {
        Config::runtime().await.apply();
    }
    result?;
    Ok(())
}

async fn ensure_effect(
    effect: Effect,
    patch: &IVerge,
    manager: &CoreManager,
    update: &ConfigUpdateGuard<'_>,
) -> Result<()> {
    match effect {
        Effect::RestartCore => {
            ensure_restart(manager).await?;
        }
        // The apply loop intercepts `LiveClashPatch`; reaching here means the whole patch must
        // take the full path, which is also the safe fallback for a partially live patch.
        Effect::ClashConfig | Effect::LiveClashPatch => {
            manager.update_config_in_patch(update).await?;
        }
        Effect::Autostart => autostart::update_launch().await?,
        Effect::Language => {
            if let Some(language) = &patch.language {
                clash_verge_i18n::set_locale(language.as_str());
            }
        }
        Effect::SystemProxy => {
            let _lifecycle = manager.lifecycle_lock.lock().await;
            // Disabling only writes OS state and must remain available when the Core is stopped.
            if Config::verge()
                .await
                .latest_arc()
                .enable_system_proxy
                .unwrap_or_default()
            {
                manager.apply_proxy_after_start().await?;
            } else {
                proxy_control::apply().await?;
                proxy_control::refresh_guard().await?;
            }
        }
        Effect::Hotkey => {
            if let Some(hotkeys) = &patch.hotkeys {
                hotkey::Hotkey::global().update(hotkeys.to_owned()).await?;
            }
        }
        Effect::TrayMenu => tray::Tray::global().update_menu().await?,
        Effect::TrayMenuState => tray::Tray::global().update_menu_state().await?,
        Effect::TrayIcon => {
            if let Some(enabled) = patch.enable_tray_health_icon {
                tray::Tray::global().update_health_task(enabled);
            }
            tray::Tray::global()
                .update_icon(&Config::verge().await.latest_arc())
                .await?;
            #[cfg(target_os = "macos")]
            if let Some(enabled) = patch.enable_tray_speed {
                tray::Tray::global().update_speed_task(enabled);
            }
        }
        Effect::TrayTooltip => tray::Tray::global().update_tooltip().await?,
        Effect::TrayClick => tray::Tray::global().update_click_behavior().await?,
        Effect::Lightweight => {
            if patch.enable_auto_light_weight_mode.unwrap_or(false) {
                lightweight::enable_auto_light_weight_mode().await;
            } else {
                lightweight::disable_auto_light_weight_mode();
            }
        }
        Effect::LogLevel => logger::Logger::global().update_log_level(patch.get_log_level())?,
        Effect::LogFile => {
            logger::update_log_config(
                patch.app_log_max_size.unwrap_or(128),
                patch.app_log_max_count.unwrap_or(8),
            )
            .await?;
        }
    }
    Ok(())
}

/// Applies the live-applicable scalars of a Clash patch through mihomo's `PATCH /configs`.
///
/// mihomo silently ignores unknown fields, so only a patch whose every key is live-applicable is
/// sent; anything else (or a failed PATCH) falls back to the full regenerate-and-reload path.
async fn apply_live_clash_patch(
    patch: Option<&Mapping>,
    manager: &CoreManager,
    update: &ConfigUpdateGuard<'_>,
    runtime: &Draft<IRuntime>,
    applied: &mut bool,
) -> Result<()> {
    let Some(payload) = patch.and_then(live_patch_payload) else {
        logging!(
            warn,
            Type::Core,
            "live configuration patch is not entirely live-applicable; reloading configuration"
        );
        return manager.update_config_in_patch(update).await;
    };
    if let Err(err) = handle::Handle::mihomo().patch_base_config(&payload).await {
        logging!(
            warn,
            Type::Core,
            "live configuration patch failed, reloading configuration: {err}"
        );
        return manager.update_config_in_patch(update).await;
    }

    // The settings UI reads the runtime draft, not the saved Clash draft, so mirror exactly the
    // keys mihomo just accepted or the toggles flip back on the next refresh.
    if let Some(fields) = patch.and_then(live_patch_fields) {
        runtime.edit_draft(|draft| {
            if let Some(config) = draft.config.as_mut() {
                for (key, value) in fields {
                    let _ = config.insert(key, value);
                }
            }
            draft.invalidate_yaml();
        });
    }
    *applied = true;
    Ok(())
}

#[tracing::instrument(
    name = "config_apply",
    skip_all,
    level = "debug",
    fields(effects = effects.before_commit.len())
)]
pub(super) async fn apply(config_write: &MutexGuard<'_, ()>, patch: Patch<'_>, effects: EffectPlan) -> Result<()> {
    let manager = CoreManager::global();
    let update = manager.claim_config_update(config_write)?;
    let clash = Config::clash().await;
    let verge = Config::verge().await;
    let runtime = Config::runtime().await;
    let transaction = match patch {
        Patch::Verge { .. } => DraftTransaction::begin(vec![&verge, &runtime])?,
        Patch::Clash(_) => DraftTransaction::begin(vec![&clash, &runtime])?,
    };
    let original_runtime = runtime.data_arc();
    let (snapshot_clash, snapshot_verge, snapshot_runtime) = snapshot_scope(&patch, &effects.before_commit);
    let mut snapshots = capture_config_files(snapshot_clash, snapshot_verge, snapshot_runtime).await?;
    let empty = IVerge::default();
    let verge_patch = match &patch {
        Patch::Verge { patch, .. } => patch,
        Patch::Clash(_) => &empty,
    };
    // The live path needs the Clash mapping the caller sent, not the merged draft.
    let clash_patch = match &patch {
        Patch::Verge { .. } => None,
        Patch::Clash(patch) => Some(*patch),
    };
    let mut live_patch_applied = false;
    match &patch {
        Patch::Verge { patch, .. } => verge.edit_draft(|draft| draft.patch_config(patch)),
        Patch::Clash(patch) => clash.edit_draft(|draft| draft.patch_config(patch)),
    }
    let result: Result<()> = async {
        for effect in effects.before_commit.iter().copied() {
            // A full menu update in the same patch already refreshes the in-place state items.
            if effect == Effect::TrayMenuState && effects.before_commit.contains(&Effect::TrayMenu) {
                continue;
            }
            let result = if effect == Effect::LiveClashPatch {
                Box::pin(apply_live_clash_patch(
                    clash_patch,
                    manager,
                    &update,
                    &runtime,
                    &mut live_patch_applied,
                ))
                .await
            } else {
                Box::pin(ensure_effect(effect, verge_patch, manager, &update)).await
            };
            if matches!(patch, Patch::Clash(_)) && matches!(effect, Effect::TrayMenu | Effect::TrayIcon) {
                // Tray failures must not reject an applied Clash mode change.
                logging_error!(Type::Tray, result);
            } else {
                result?;
            }
        }
        match patch {
            Patch::Verge { persist: true, .. } => verge.latest_arc().save_file().await?,
            Patch::Verge { persist: false, .. } => {}
            Patch::Clash(_) => clash.latest_arc().save_config().await?,
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        transaction.rollback();
        if !Arc::ptr_eq(&original_runtime, &runtime.data_arc()) {
            announce(Refresh::Clash);
            // The Core already loaded this runtime; restoring its file would only hide that state.
            let runtime_path = crate::utils::dirs::app_home_dir()?.join(crate::constants::files::RUNTIME_CONFIG);
            snapshots.retain(|snapshot| snapshot.path != runtime_path);
        }
        let restore_result = restore_files(&snapshots).await;
        if live_patch_applied {
            // The Core already took the live scalars, but the transaction rolled back; regenerate
            // from the restored configuration so the Core cannot keep serving discarded state.
            // Ownership must be released first: a forced update refuses to run while it is held.
            drop(update);
            // The restored bytes are usually identical to the last applied runtime; invalidate the
            // short-circuit record so this repair cannot be skipped.
            manager.forget_applied_runtime();
            logging_error!(Type::Core, manager.update_config_forced().await);
        }
        return match restore_result {
            Ok(()) => Err(error),
            Err(rollback_error) => Err(proxy_control::rollback_failure(error, rollback_error)),
        };
    }
    transaction.commit();
    match patch {
        Patch::Verge { patch, .. } => {
            if patch.auto_check_update == Some(false) {
                SilentUpdater::global().discard_pending().await;
            }
            if effects.before_commit.contains(&Effect::ClashConfig) {
                announce(Refresh::Clash);
            }
            for effect in effects.after_commit {
                match effect {
                    AfterCommit::BackupSettings => auto_backup::publish_settings(&verge.data_arc()),
                }
            }
            announce(Refresh::Verge);
        }
        Patch::Clash(_) => announce(Refresh::Clash),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effects(items: &[Effect]) -> Effects {
        items.iter().copied().collect()
    }

    #[test]
    fn snapshots_only_the_layers_a_transaction_can_change() {
        let verge = IVerge::default();
        let clash = Mapping::new();

        let scope = |patch: &Patch<'_>, selected: &[Effect]| snapshot_scope(patch, &effects(selected));

        assert_eq!(
            scope(
                &Patch::Verge {
                    patch: &verge,
                    persist: true
                },
                &[]
            ),
            (false, true, false)
        );
        assert_eq!(
            scope(
                &Patch::Verge {
                    patch: &verge,
                    persist: false
                },
                &[Effect::TrayMenu]
            ),
            (false, false, false)
        );
        assert_eq!(
            scope(
                &Patch::Verge {
                    patch: &verge,
                    persist: true
                },
                &[Effect::ClashConfig]
            ),
            (false, true, true)
        );
        assert_eq!(scope(&Patch::Clash(&clash), &[]), (true, false, false));
        assert_eq!(
            scope(&Patch::Clash(&clash), &[Effect::RestartCore]),
            (true, false, true)
        );
        assert_eq!(
            scope(&Patch::Clash(&clash), &[Effect::LiveClashPatch]),
            (true, false, true)
        );
    }

    #[tokio::test]
    async fn config_claim_is_exclusive_and_released_on_drop() -> Result<()> {
        let write_lock = tokio::sync::Mutex::new(());
        let write = write_lock.lock().await;
        let manager = CoreManager::default();
        let first = manager.claim_config_update(&write)?;
        assert!(manager.claim_config_update(&write).is_err());
        drop(first);
        assert!(manager.claim_config_update(&write).is_ok());
        drop(write);
        Ok(())
    }
}
