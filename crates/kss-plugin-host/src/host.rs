//! プラグインホスト本体（プロセス隔離・状態保存／復元・クラッシュ復旧・レイテンシ報告）。

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{PluginError, Result};
use crate::types::{
    HostConfig, LatencyReport, PluginDescriptor, PluginEvent, PluginFormat, PluginId, Vst3Policy,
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
    config: HostConfig,
    next_id: u64,
    slots: BTreeMap<PluginId, Slot>,
}

impl fmt::Debug for PluginHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginHost")
            .field("mode", &self.mode)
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
    pub fn new() -> Self {
        match resolve_worker_executable() {
            Some(path) => Self::with_worker_executable(path),
            None => Self::in_process(),
        }
    }

    /// プロセス隔離なしの参照モックホスト（CI・単体テスト向け）。
    pub fn in_process() -> Self {
        Self::from_mode(WorkerMode::InProcess, HostConfig::default())
    }

    /// 設定付きの参照モックホスト。
    pub fn in_process_with_config(config: HostConfig) -> Self {
        Self::from_mode(WorkerMode::InProcess, config)
    }

    /// 指定ワーカー実行ファイルでプロセス隔離ホストを作る。
    pub fn with_worker_executable(path: impl Into<PathBuf>) -> Self {
        Self::with_worker_and_config(path, HostConfig::default())
    }

    /// 指定ワーカー実行ファイル＋設定でプロセス隔離ホストを作る。
    pub fn with_worker_and_config(path: impl Into<PathBuf>, config: HostConfig) -> Self {
        Self::from_mode(WorkerMode::Process(path.into()), config)
    }

    fn from_mode(mode: WorkerMode, config: HostConfig) -> Self {
        Self {
            mode,
            config,
            next_id: 1,
            slots: BTreeMap::new(),
        }
    }

    /// ワーカー実行モード。
    pub fn worker_mode(&self) -> &WorkerMode {
        &self.mode
    }

    /// プロセス隔離で動作しているか。
    pub fn is_process_isolated(&self) -> bool {
        self.mode.is_process_isolated()
    }

    /// ホスト設定。
    pub fn config(&self) -> &HostConfig {
        &self.config
    }

    /// インスタンスをロードする。
    pub fn load(&mut self, descriptor: &PluginDescriptor) -> Result<PluginId> {
        self.load_with_state(descriptor, None)
    }

    /// 保存状態を与えてインスタンスをロードする（状態復元）。
    pub fn load_with_state(
        &mut self,
        descriptor: &PluginDescriptor,
        initial_state: Option<&[u8]>,
    ) -> Result<PluginId> {
        if descriptor.format == PluginFormat::Vst3 && !self.config.vst3_policy.allows() {
            return Err(PluginError::UnsupportedFormat {
                format: PluginFormat::Vst3,
                reason: self.config.vst3_policy.reason().to_string(),
            });
        }
        let id = PluginId(self.next_id);
        self.next_id += 1;
        let (mut worker, latency_samples) =
            WorkerHandle::load(&self.mode, descriptor, initial_state).map_err(|e| match e {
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
        let (worker, latency) = WorkerHandle::load(&self.mode, &descriptor, Some(&last_state))
            .map_err(|e| match e {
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

    /// VST3 方針の表示用ヘルパ。
    pub fn vst3_policy(&self) -> &Vst3Policy {
        &self.config.vst3_policy
    }
}

/// ワーカー実行ファイルパスが存在するか確認するヘルパ（テスト・CLI 用）。
pub fn worker_executable_exists(path: &Path) -> bool {
    path.is_file()
}
