use crate::adapters::{get_adapter, AppId, AppMode};
use crate::config::{catalog_cred_tag_for_main_key, read_switch_state, AppPaths, SwitchState};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

#[derive(Default)]
pub(crate) struct Revisions(HashMap<(PathBuf, AppId), u64>);

pub(crate) fn lock() -> MutexGuard<'static, Revisions> {
    static REVISIONS: OnceLock<Mutex<Revisions>> = OnceLock::new();
    REVISIONS.get_or_init(Default::default).lock().unwrap_or_else(|err| err.into_inner())
}

impl Revisions {
    pub(crate) fn invalidate(&mut self, paths: &AppPaths, app: AppId) -> u64 {
        let generation = self.0.entry((paths.switch_dir(), app)).or_default();
        *generation += 1;
        *generation
    }

    pub(crate) fn invalidate_all(&mut self, paths: &AppPaths) {
        for app in [AppId::Claude, AppId::WorkBuddy, AppId::Codex] {
            self.invalidate(paths, app);
        }
    }
}

pub(crate) struct Refresh<'a> {
    paths: &'a AppPaths,
    app: AppId,
    mode: AppMode,
    credential: Option<String>,
    generation: u64,
    pub(crate) state: SwitchState,
}

impl<'a> Refresh<'a> {
    pub(crate) fn begin(paths: &'a AppPaths, app: AppId, mode: AppMode) -> Result<Self, String> {
        let mut revisions = lock();
        let state = read_switch_state(paths);
        if get_adapter(app).read_mode(paths) != mode || state.is_explicit_official(app) {
            return Err("客户端模式已切换，已取消目录刷新".into());
        }
        Ok(Self {
            paths, app, mode, state,
            credential: catalog_cred_tag_for_main_key(paths),
            generation: revisions.invalidate(paths, app),
        })
    }

    pub(crate) fn commit<T>(&self, write: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let revisions = lock();
        let current = read_switch_state(self.paths);
        if revisions.0.get(&(self.paths.switch_dir(), self.app)) != Some(&self.generation)
            || self.credential != catalog_cred_tag_for_main_key(self.paths)
            || current.is_explicit_official(self.app)
            || get_adapter(self.app).read_mode(self.paths) != self.mode
            || current.normalized_base_url() != self.state.normalized_base_url()
            || current.ui_mode != self.state.ui_mode
            || current.model_filters.for_app(self.app) != self.state.model_filters.for_app(self.app)
            || current.max_context_window != self.state.max_context_window
            || current.series_overrides != self.state.series_overrides
            || current.model_overrides != self.state.model_overrides
        {
            return Err("目录刷新已过期，已保留当前配置".into());
        }
        write()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{save_switch_auth, save_switch_state};

    #[test]
    fn stale_refresh_cannot_commit_after_mode_switch_out_of_order_account_or_settings_change() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("test-key-a"), None, None).unwrap();
        get_adapter(AppId::Claude).apply_mode(&paths, AppMode::Tako).unwrap();

        // 1. Out-of-order completion: R1 starts first, R2 starts & commits first, then R1 must fail.
        let r1 = Refresh::begin(&paths, AppId::Claude, AppMode::Tako).unwrap();
        let r2 = Refresh::begin(&paths, AppId::Claude, AppMode::Tako).unwrap();
        let mut committed = Vec::new();
        r2.commit(|| {
            committed.push("r2");
            Ok(())
        })
        .unwrap();
        let err = r1
            .commit(|| {
                committed.push("r1");
                Ok(())
            })
            .unwrap_err();
        assert!(err.contains("已过期"));
        assert_eq!(committed, vec!["r2"]);

        // 2. Mode switch to Official mid-flight blocks stale commit and leaves Official untouched.
        let r_mode = Refresh::begin(&paths, AppId::Claude, AppMode::Tako).unwrap();
        crate::select_mode(&paths, AppId::Claude, AppMode::Official).unwrap();
        assert!(r_mode.commit(|| Ok(())).is_err());
        assert_eq!(get_adapter(AppId::Claude).read_mode(&paths), AppMode::Official);

        // 3. Account credential change invalidates in-flight refresh.
        crate::select_mode(&paths, AppId::Claude, AppMode::Tako).unwrap();
        let r_acct = Refresh::begin(&paths, AppId::Claude, AppMode::Tako).unwrap();
        save_switch_auth(&paths, Some("test-key-b"), None, None).unwrap();
        assert!(r_acct.commit(|| Ok(())).is_err());

        // 4. Context preference change invalidates in-flight refresh.
        let r_ctx = Refresh::begin(&paths, AppId::Claude, AppMode::Tako).unwrap();
        let mut state = read_switch_state(&paths);
        state.max_context_window = Some(128_000);
        save_switch_state(&paths, &state).unwrap();
        assert!(r_ctx.commit(|| Ok(())).is_err());
    }
}
