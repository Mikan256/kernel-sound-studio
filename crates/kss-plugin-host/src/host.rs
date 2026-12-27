//! プラグインホスト本体（プロセス隔離・状態保存／復元・クラッシュ復旧・レイテンシ報告）。

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{PluginError, Result};
use crate::types::{
    HostConfig, LatencyReport, PluginBusLayout, PluginDescriptor, PluginEvent, PluginFormat,
    PluginId, PluginParameterInfo, PluginProgramsInfo, Vst3Policy,
};
use crate::worker::{RpcError, WorkerHandle, WorkerMode};

/// 候補から優先プラグインを選ぶ（CLAP を VST3 より優先、同一形式は ID 昇順）。
pub fn select_preferred_plugin(candidates: &[PluginDescriptor]) -> Option<&PluginDescriptor> {
    candidates.iter().min_by(|a, b| {
        (a.format.priority(), a.id.as_str()).cmp(&(b.format.priority(), b.id.as_str()))
    })
}

/// 同梱ワーカー実行ファイルの候補パスを探す。
///
/// 環境変数 `KSS_PLUGIN_WORKER` を最優先し、次にカレント実行ファイルの
/// 隣接ディレクトリ（`kss-plugin-worker` / `.exe`）を探す。
pub fn resolve_worker_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KSS_PLUGIN_WORKER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) {
        "kss-plugin-worker.exe"
    } else {
        "kss-plugin-worker"
    };
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    for _ in 0..3 {
        let candidate = dir?.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = dir?.parent();
    }
    None
}

/// VST3 ワーカー実行ファイルを探す。
///
/// 探索順: 環境変数 `KSS_VST3_WORKER` → 実行ファイル隣接／祖先の
/// `kss-vst3-worker`（`.exe`）→ カレントの `native/vst3-worker/kss-vst3-worker`
/// → `plugins/kss-vst3-worker`。環境変数が設定されているがファイルでない場合は
/// 設定ミスを表面化するため `None` を返す（ロード時に案内付きエラーになる）。
pub fn resolve_vst3_worker_executable() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("KSS_VST3_WORKER") {
        let path = PathBuf::from(raw);
        return path.is_file().then_some(path);
    }
    let name = if cfg!(windows) {
        "kss-vst3-worker.exe"
    } else {
        "kss-vst3-worker"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let mut dir = Some(parent);
        for _ in 0..3 {
            let Some(d) = dir else { break };
            let candidate = d.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
            let plugins = d.join("plugins").join(name);
            if plugins.is_file() {
                return Some(plugins);
            }
            dir = d.parent();
        }
    }
    let cwd = PathBuf::from(".");
    [
        cwd.join("kss-vst3-worker"),
        cwd.join("native").join("vst3-worker").join(name),
        cwd.join("plugins").join(name),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

/// VST3 ディスクリプタの id がバンドル／モジュールパスとして扱うべきか。
///
/// `mock.vst3.gain` のような非パスの参照モック ID は `false` となり、従来の
/// `kss-plugin-worker`／in-process モック経路を使い続ける。
fn is_vst3_bundle_id(id: &str) -> bool {
    let path = Path::new(id);
    path.is_absolute()
        || id.contains('/')
        || id.contains('\\')
        || id.ends_with(".vst3")
        || id.ends_with(".so")
        || id.ends_with(".dll")
        || id.ends_with(".dylib")
}

struct Slot {
    descriptor: PluginDescriptor,
    worker: Option<WorkerHandle>,
    latency_samples: u32,
    last_state: Vec<u8>,
    crashed: bool,
    recovery_count: u32,
}

/// プラグインホスト。
pub struct PluginHost {
    mode: WorkerMode,
    /// VST3 形式専用の隔離ワーカー（`kss-vst3-worker`）。未検出なら `None`。
    vst3_worker: Option<PathBuf>,
    config: HostConfig,
    next_id: u64,
    slots: BTreeMap<PluginId, Slot>,
}

impl fmt::Debug for PluginHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginHost")
            .field("mode", &self.mode)
            .field("vst3_worker", &self.vst3_worker)
            .field("config", &self.config)
            .field("instances", &self.slots.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginHost {
    /// 利用可能なら同梱ワーカー実行ファイルでプロセス隔離し、無ければ参照モックを使う。
    ///
    /// VST3 ワーカー（`KSS_VST3_WORKER`／隣接配置）は独立に探索し、CLAP／モック用の
    /// `kss-plugin-worker` と共存させる。
    pub fn new() -> Self {
        Self::with_config(HostConfig::default())
    }

    /// 指定設定でワーカーを自動解決してホストを作る。
    pub fn with_config(config: HostConfig) -> Self {
        let mode = match resolve_worker_executable() {
            Some(path) => WorkerMode::Process(path),
            None => WorkerMode::InProcess,
        };
        Self::from_parts(mode, resolve_vst3_worker_executable(), config)
    }

    /// プロセス隔離なしの参照モックホスト（CI・単体テスト向け）。
    ///
    /// VST3 ワーカーも使わないため、実 VST3 バンドルのロードは明示エラーになる。
    pub fn in_process() -> Self {
        Self::from_parts(WorkerMode::InProcess, None, HostConfig::default())
    }

    /// 設定付きの参照モックホスト。
    pub fn in_process_with_config(config: HostConfig) -> Self {
        Self::from_parts(WorkerMode::InProcess, None, config)
    }

    /// 指定ワーカー実行ファイルでプロセス隔離ホストを作る（VST3 ワーカーは自動解決）。
    pub fn with_worker_executable(path: impl Into<PathBuf>) -> Self {
        Self::with_worker_and_config(path, HostConfig::default())
    }

    /// 指定ワーカー実行ファイル＋設定でプロセス隔離ホストを作る（VST3 ワーカーは自動解決）。
    pub fn with_worker_and_config(path: impl Into<PathBuf>, config: HostConfig) -> Self {
        Self::from_parts(
            WorkerMode::Process(path.into()),
            resolve_vst3_worker_executable(),
            config,
        )
    }

    /// CLAP／モックは in-process、VST3 は指定ワーカーで隔離するホストを作る。
    pub fn with_vst3_worker_executable(vst3_worker: impl Into<PathBuf>) -> Self {
        Self::with_vst3_worker_and_config(vst3_worker, HostConfig::default())
    }

    /// 設定付き: CLAP／モックは in-process、VST3 は指定ワーカーで隔離する。
    pub fn with_vst3_worker_and_config(
        vst3_worker: impl Into<PathBuf>,
        config: HostConfig,
    ) -> Self {
        Self::from_parts(WorkerMode::InProcess, Some(vst3_worker.into()), config)
    }

    /// CLAP／モック用ワーカーと VST3 用ワーカーを明示して作る。
    pub fn with_workers_and_config(
        worker: impl Into<PathBuf>,
        vst3_worker: impl Into<PathBuf>,
        config: HostConfig,
    ) -> Self {
        Self::from_parts(
            WorkerMode::Process(worker.into()),
            Some(vst3_worker.into()),
            config,
        )
    }

    fn from_parts(mode: WorkerMode, vst3_worker: Option<PathBuf>, config: HostConfig) -> Self {
        Self {
            mode,
            vst3_worker,
            config,
            next_id: 1,
            slots: BTreeMap::new(),
        }
    }

    /// ワーカー実行モード（CLAP／モック用）。
    pub fn worker_mode(&self) -> &WorkerMode {
        &self.mode
    }

    /// 解決済みの VST3 ワーカー実行ファイル（未検出なら `None`）。
    pub fn vst3_worker_executable(&self) -> Option<&Path> {
        self.vst3_worker.as_deref()
    }

    /// プロセス隔離で動作しているか（CLAP／モックまたは VST3 ワーカー）。
    pub fn is_process_isolated(&self) -> bool {
        self.mode.is_process_isolated() || self.vst3_worker.is_some()
    }

    /// ホスト設定。
    pub fn config(&self) -> &HostConfig {
        &self.config
    }

    /// インスタンスをロードする。
    pub fn load(&mut self, descriptor: &PluginDescriptor) -> Result<PluginId> {
        self.load_with_state(descriptor, None)
    }

    /// 形式に応じた隔離ワーカー実行モードを決める。
    ///
    /// - `Vst3Policy::Disabled` は VST3 を拒否。
    /// - VST3 かつパス形式 ID（バンドル／モジュール）は VST3 ワーカーを使う。
    ///   プラグイン不在は `PluginUnavailable`、ワーカー不在は `WorkerLaunch`。
    /// - 非パス ID の参照モック（`mock.vst3.gain` 等）や CLAP は既存モード。
    fn resolve_worker_mode_for(&self, descriptor: &PluginDescriptor) -> Result<WorkerMode> {
        if descriptor.format == PluginFormat::Vst3 && !self.config.vst3_policy.allows() {
            return Err(PluginError::UnsupportedFormat {
                format: PluginFormat::Vst3,
                reason: self.config.vst3_policy.reason().to_string(),
            });
        }
        if descriptor.format == PluginFormat::Vst3 && is_vst3_bundle_id(&descriptor.id) {
            let plugin_path = PathBuf::from(&descriptor.id);
            if !plugin_path.exists() {
                return Err(PluginError::PluginUnavailable {
                    path: plugin_path,
                    message: "VST3 bundle or module not found".into(),
                });
            }
            let Some(worker) = &self.vst3_worker else {
                return Err(PluginError::WorkerLaunch {
                    path: PathBuf::from(if cfg!(windows) {
                        "kss-vst3-worker.exe"
                    } else {
                        "kss-vst3-worker"
                    }),
                    message: "VST3 worker not found; build native/vst3-worker/build.sh \
                         or set KSS_VST3_WORKER=/path/to/kss-vst3-worker"
                        .into(),
                });
            };
            return Ok(WorkerMode::Process(worker.clone()));
        }
        Ok(self.mode.clone())
    }

    /// 保存状態を与えてインスタンスをロードする（状態復元）。
    pub fn load_with_state(
        &mut self,
        descriptor: &PluginDescriptor,
        initial_state: Option<&[u8]>,
    ) -> Result<PluginId> {
        let mode = self.resolve_worker_mode_for(descriptor)?;
        let id = PluginId(self.next_id);
        self.next_id += 1;
        let (mut worker, latency_samples) = WorkerHandle::load(&mode, descriptor, initial_state)
            .map_err(|e| match e {
                PluginError::WorkerCrashed { detail, .. } => {
                    PluginError::WorkerCrashed { plugin: id, detail }
                }
                other => other,
            })?;
        let canonical_state = worker.save_state().map_err(|e| e.into_plugin_error(id))?;
        self.slots.insert(
            id,
            Slot {
                descriptor: descriptor.clone(),
                worker: Some(worker),
                latency_samples,
                last_state: canonical_state,
                crashed: false,
                recovery_count: 0,
            },
        );
        Ok(id)
    }

    /// ロード済みインスタンス ID。
    pub fn ids(&self) -> Vec<PluginId> {
        self.slots.keys().copied().collect()
    }

    /// ディスクリプタ参照。
    pub fn descriptor(&self, id: PluginId) -> Option<&PluginDescriptor> {
        self.slots.get(&id).map(|s| &s.descriptor)
    }

    /// 報告レイテンシ（サンプル）。
    pub fn latency_samples(&self, id: PluginId) -> Result<u32> {
        self.slots
            .get(&id)
            .map(|s| s.latency_samples)
            .ok_or(PluginError::UnknownPlugin(id))
    }

    /// レイテンシ報告。
    pub fn latency_report(&self, id: PluginId) -> Result<LatencyReport> {
        Ok(LatencyReport {
            plugin: id,
            latency_samples: self.latency_samples(id)?,
        })
    }

    /// クラッシュ状態か。
    pub fn is_crashed(&mut self, id: PluginId) -> bool {
        self.slots.get(&id).is_some_and(|s| s.crashed)
    }

    /// これまでのクラッシュ復旧回数。
    pub fn recovery_count(&self, id: PluginId) -> Option<u32> {
        self.slots.get(&id).map(|s| s.recovery_count)
    }

    /// 最後に保存した状態バイト列。
    pub fn last_saved_state(&self, id: PluginId) -> Option<&[u8]> {
        self.slots.get(&id).map(|s| s.last_state.as_slice())
    }

    fn mark_crashed(&mut self, id: PluginId, detail: String) -> PluginError {
        if let Some(slot) = self.slots.get_mut(&id) {
            slot.worker = None;
            slot.crashed = true;
        }
        PluginError::WorkerCrashed { plugin: id, detail }
    }

    fn ensure_alive(&mut self, id: PluginId) -> Result<()> {
        let slot = self.slots.get(&id).ok_or(PluginError::UnknownPlugin(id))?;
        if !slot.crashed {
            return Ok(());
        }
        if self.config.auto_recover {
            self.recover_plugin(id)?;
            Ok(())
        } else {
            Err(PluginError::WorkerCrashed {
                plugin: id,
                detail: "worker is crashed (auto_recover disabled)".into(),
            })
        }
    }

    /// クラッシュしたワーカーを直前の保存状態から再起動する。
    ///
    /// 実際に復旧したら `Ok(true)`、クラッシュしていなければ `Ok(false)`。
    pub fn recover_plugin(&mut self, id: PluginId) -> Result<bool> {
        let (descriptor, last_state) = {
            let slot = self.slots.get(&id).ok_or(PluginError::UnknownPlugin(id))?;
            if !slot.crashed {
                return Ok(false);
            }
            (slot.descriptor.clone(), slot.last_state.clone())
        };
        let mode = self.resolve_worker_mode_for(&descriptor)?;
        let (worker, latency) =
            WorkerHandle::load(&mode, &descriptor, Some(&last_state)).map_err(|e| match e {
                PluginError::WorkerCrashed { detail, .. } => {
                    PluginError::WorkerCrashed { plugin: id, detail }
                }
                other => other,
            })?;
        let slot = self
            .slots
            .get_mut(&id)
            .ok_or(PluginError::UnknownPlugin(id))?;
        slot.worker = Some(worker);
        slot.latency_samples = latency;
        slot.crashed = false;
        slot.recovery_count = slot.recovery_count.saturating_add(1);
        Ok(true)
    }

    /// 意図的にワーカーをクラッシュさせる（隔離・復旧の検証用）。
    ///
    /// 対象ワーカーは即座に死亡し、ホストは `crashed` 状態になる。
    /// 次の処理または [`Self::recover_plugin`] で保存状態から復旧する。
    pub fn simulate_crash(&mut self, id: PluginId) -> Result<()> {
        let slot = self
            .slots
            .get_mut(&id)
            .ok_or(PluginError::UnknownPlugin(id))?;
        if slot.crashed {
            return Ok(());
        }
        let Some(worker) = slot.worker.as_mut() else {
            slot.crashed = true;
            return Ok(());
        };
        match worker.simulate_crash() {
            Ok(()) => {
                slot.worker = None;
                slot.crashed = true;
                Ok(())
            }
            Err(e) => Err(PluginError::WorkerProtocol(format!(
                "failed to crash worker: {e:?}"
            ))),
        }
    }

    /// 音声＋イベントを処理する（インプレース）。
    ///
    /// 処理中にワーカーが落ちた場合、`auto_recover` が有効なら保存状態から
    /// 自動復旧して同じ入力を 1 回だけ再試行する。
    pub fn process_block(
        &mut self,
        id: PluginId,
        samples: &mut [f32],
        channels: u16,
        sample_rate: u32,
        events: &[PluginEvent],
    ) -> Result<()> {
        let input = samples.to_vec();
        let mut retried = false;
        loop {
            self.ensure_alive(id)?;
            let slot = self
                .slots
                .get_mut(&id)
                .ok_or(PluginError::UnknownPlugin(id))?;
            let Some(worker) = slot.worker.as_mut() else {
                slot.crashed = true;
                continue;
            };
            match worker.process(samples, channels, sample_rate, events) {
                Ok(()) => return Ok(()),
                Err(RpcError::Closed(detail)) => {
                    slot.worker = None;
                    slot.crashed = true;
                    samples.copy_from_slice(&input);
                    if self.config.auto_recover && !retried {
                        retried = true;
                        continue;
                    }
                    return Err(PluginError::WorkerCrashed { plugin: id, detail });
                }
                Err(RpcError::Protocol(message)) => {
                    return Err(PluginError::WorkerProtocol(message));
                }
            }
        }
    }

    /// 状態を保存し、ホストの復旧用スナップショットも更新する。
    pub fn save_state(&mut self, id: PluginId) -> Result<Vec<u8>> {
        self.ensure_alive(id)?;
        let result = {
            let slot = self
                .slots
                .get_mut(&id)
                .ok_or(PluginError::UnknownPlugin(id))?;
            if let Some(worker) = slot.worker.as_mut() {
                Some(worker.save_state())
            } else {
                slot.crashed = true;
                None
            }
        };
        let Some(result) = result else {
            return Err(PluginError::WorkerCrashed {
                plugin: id,
                detail: "worker missing".into(),
            });
        };
        match result {
            Ok(state) => {
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.last_state = state.clone();
                }
                Ok(state)
            }
            Err(RpcError::Closed(detail)) => Err(self.mark_crashed(id, detail)),
            Err(RpcError::Protocol(message)) => Err(PluginError::WorkerProtocol(message)),
        }
    }

    /// 状態を復元する。
    pub fn load_state(&mut self, id: PluginId, state: &[u8]) -> Result<()> {
        self.ensure_alive(id)?;
        let result = {
            let slot = self
                .slots
                .get_mut(&id)
                .ok_or(PluginError::UnknownPlugin(id))?;
            if let Some(worker) = slot.worker.as_mut() {
                Some(worker.load_state(state))
            } else {
                slot.crashed = true;
                None
            }
        };
        let Some(result) = result else {
            return Err(PluginError::WorkerCrashed {
                plugin: id,
                detail: "worker missing".into(),
            });
        };
        match result {
            Ok(()) => {
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.last_state = state.to_vec();
                }
                Ok(())
            }
            Err(RpcError::Closed(detail)) => Err(self.mark_crashed(id, detail)),
            Err(RpcError::Protocol(message)) => Err(PluginError::State(message)),
        }
    }

    /// パラメータを設定する（保存は次の [`Self::save_state`] で永続化）。
    pub fn set_parameter(&mut self, id: PluginId, key: &str, value: f64) -> Result<()> {
        self.ensure_alive(id)?;
        let result = {
            let slot = self
                .slots
                .get_mut(&id)
                .ok_or(PluginError::UnknownPlugin(id))?;
            if let Some(worker) = slot.worker.as_mut() {
                Some(worker.set_parameter(key, value))
            } else {
                slot.crashed = true;
                None
            }
        };
        let Some(result) = result else {
            return Err(PluginError::WorkerCrashed {
                plugin: id,
                detail: "worker missing".into(),
            });
        };
        match result {
            Ok(()) => {
                // パラメータ反映後の状態をキャッシュへ同期する（プロジェクト保存時に
                // 共有参照からでも直近の状態を書き出せるようにするため）。
                let _ = self.save_state(id);
                Ok(())
            }
            Err(RpcError::Closed(detail)) => Err(self.mark_crashed(id, detail)),
            Err(RpcError::Protocol(message)) => Err(PluginError::InvalidInput(message)),
        }
    }

    fn worker_introspect<T>(
        &mut self,
        id: PluginId,
        call: impl FnOnce(&mut WorkerHandle) -> std::result::Result<T, RpcError>,
    ) -> Result<T> {
        self.worker_call(id, call, map_introspection_error)
    }

    fn worker_editor<T>(
        &mut self,
        id: PluginId,
        call: impl FnOnce(&mut WorkerHandle) -> std::result::Result<T, RpcError>,
    ) -> Result<T> {
        self.worker_call(id, call, map_editor_error)
    }

    fn worker_call<T>(
        &mut self,
        id: PluginId,
        call: impl FnOnce(&mut WorkerHandle) -> std::result::Result<T, RpcError>,
        map_protocol_error: fn(String) -> PluginError,
    ) -> Result<T> {
        self.ensure_alive(id)?;
        let result = {
            let slot = self
                .slots
                .get_mut(&id)
                .ok_or(PluginError::UnknownPlugin(id))?;
            if let Some(worker) = slot.worker.as_mut() {
                Some(call(worker))
            } else {
                slot.crashed = true;
                None
            }
        };
        let Some(result) = result else {
            return Err(PluginError::WorkerCrashed {
                plugin: id,
                detail: "worker missing".into(),
            });
        };
        match result {
            Ok(value) => Ok(value),
            Err(RpcError::Closed(detail)) => Err(self.mark_crashed(id, detail)),
            Err(RpcError::Protocol(message)) => Err(map_protocol_error(message)),
        }
    }

    /// プラグインのパラメータ一覧を取得する（VST3 ワーカー）。
    ///
    /// 各要素には id/title/short_title/units/step_count/default/current/flags を
    /// 含む。worker が未対応（参照モック等）の場合は `InvalidInput` を返す。
    pub fn list_parameters(&mut self, id: PluginId) -> Result<Vec<PluginParameterInfo>> {
        self.worker_introspect(id, |worker| worker.list_parameters())
    }

    /// 指定パラメータの現在値の表示文字列を取得する（VST3 `getParamStringByValue`）。
    pub fn parameter_string(&mut self, id: PluginId, param_id: u32) -> Result<String> {
        self.worker_introspect(id, |worker| worker.get_parameter_string(param_id))
    }

    /// ユニット／プログラムリスト一覧を取得する（未対応プラグインは空）。
    pub fn list_programs(&mut self, id: PluginId) -> Result<PluginProgramsInfo> {
        self.worker_introspect(id, |worker| worker.list_programs())
    }

    /// プログラムリストの指定プログラムを選択する。
    ///
    /// VST3 の program change パラメータ経由で選択する。未対応プラグインや
    /// 範囲外インデックスは `InvalidInput` を返す。成功後は保存状態キャッシュを
    /// 更新する。
    pub fn select_program(&mut self, id: PluginId, list_id: i32, program_index: i32) -> Result<()> {
        self.worker_introspect(id, |worker| worker.select_program(list_id, program_index))?;
        let _ = self.save_state(id);
        Ok(())
    }

    /// VST3 の bypass パラメータを設定する。
    ///
    /// バイパスパラメータを持たないプラグインでは `InvalidInput` を返す。
    /// 成功後は保存状態キャッシュを更新する。
    pub fn set_bypass(&mut self, id: PluginId, bypass: bool) -> Result<()> {
        self.worker_introspect(id, |worker| worker.set_bypass(bypass))?;
        let _ = self.save_state(id);
        Ok(())
    }

    /// オーディオバス／スピーカー構成を取得する。
    ///
    /// 複数出力バスの場合、ワーカーは全出力バスを処理してモノ／ステレオへ
    /// 合算して返す（ノートは出力バス 0 に送る）。
    pub fn list_buses(&mut self, id: PluginId) -> Result<PluginBusLayout> {
        self.worker_introspect(id, |worker| worker.list_buses())
    }

    /// プラグインのエディタ（`IEditController::createView(kEditor)`）を開く。
    ///
    /// VST3 ワーカーが X11 ウィンドウを作成し、`DISPLAY` 上に表示する。
    /// 戻り値は X11 のトップレベルウィンドウ ID（`xwininfo -id` 等で確認可能）。
    /// `DISPLAY` 未設定・X11 未対応プラグイン・既に開いている場合などは
    /// [`PluginError::EditorUnavailable`] を返す。参照モック等の非 VST3
    /// ワーカーも `EditorUnavailable` になる。
    pub fn open_editor(&mut self, id: PluginId) -> Result<u64> {
        self.worker_editor(id, |worker| worker.open_editor())
    }

    /// 開いているエディタを閉じる。
    ///
    /// `IPlugView::removed`／`release` の後に X11 ウィンドウを破棄するが、
    /// プラグイン本体と音声処理は生存し続ける。エディタが開いていない場合は
    /// [`PluginError::EditorUnavailable`] を返す。
    pub fn close_editor(&mut self, id: PluginId) -> Result<()> {
        self.worker_editor(id, |worker| worker.close_editor())
    }

    /// VST3 方針の表示用ヘルパ。
    pub fn vst3_policy(&self) -> &Vst3Policy {
        &self.config.vst3_policy
    }
}

fn map_introspection_error(message: String) -> PluginError {
    if let Some(detail) = message.strip_prefix("worker error: ") {
        PluginError::InvalidInput(detail.to_string())
    } else {
        PluginError::WorkerProtocol(message)
    }
}

fn map_editor_error(message: String) -> PluginError {
    if let Some(detail) = message.strip_prefix("worker error: ") {
        PluginError::EditorUnavailable(detail.to_string())
    } else {
        PluginError::WorkerProtocol(message)
    }
}

/// ワーカー実行ファイルパスが存在するか確認するヘルパ（テスト・CLI 用）。
pub fn worker_executable_exists(path: &Path) -> bool {
    path.is_file()
}
