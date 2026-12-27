//! ヘッドレス・プラグインホスト（CLAP 優先、プロセス隔離、状態保存／復元、PDC）。
//!
//! - **プロセス隔離**: 1 インスタンス = 1 子プロセス（[`WorkerMode::Process`]）。
//!   プラグインの abort/segfault はホストを巻き込まず、切断として検出できる。
//! - **CLAP 優先**: [`PluginFormat::Clap`] を [`PluginFormat::Vst3`] より優先して
//!   選択する。実プラグイン配布物が無い CI では、同じワーカー境界で動く
//!   決定的な参照モック（[`mock`]）で検証する。
//! - **VST3（T36 / ADR-0011）**: `PluginFormat::Vst3` のパス形式 ID は外部 C++
//!   ワーカー `kss-vst3-worker`（`KSS_VST3_WORKER` または隣接配置）で隔離ロード
//!   する。現行 VST3 SDK は MIT ライセンスであり（[ADR-0011](../../docs/decisions/0011-vst3-sdk-worker-license.md)）、
//!   既定で有効（[`Vst3Policy::Enabled`]）。[`Vst3Policy::Disabled`] で明示的に
//!   拒否できる。CLAP／モック用 `kss-plugin-worker` と形式別に共存する。
//! - **状態保存／復元**: ワーカー経由でバイト列を保存・復元し、クラッシュ時は
//!   最後に保存した状態から自動／明示復旧する。
//! - **レイテンシ／PDC**: プラグインの報告レイテンシを保持し、並列パスの
//!   遅延を揃える [`PdcCompensator`] を提供する。
//!
//! `unsafe_code = "forbid"` のため CLAP/VST3 の C ABI を直接呼ばず、ローダーは
//! 外部ワーカー実行ファイル（プロトコル話者）に委ねる設計である。

pub mod error;
pub mod host;
pub mod mock;
pub mod pdc;
mod protocol;
pub mod types;
mod worker;

pub use error::{PluginError, Result};
pub use host::{
    PluginHost, resolve_vst3_worker_executable, resolve_worker_executable, select_preferred_plugin,
    worker_executable_exists,
};
pub use mock::{
    MOCK_STATE_MAGIC, MOCK_STATE_VERSION, MockPlugin, builtin_descriptor, builtin_descriptors,
};
pub use pdc::{DelayLine, PdcCompensator, total_latency_samples};
pub use types::{
    HostConfig, LatencyReport, PluginBusInfo, PluginBusLayout, PluginDescriptor, PluginEvent,
    PluginEventKind, PluginFormat, PluginId, PluginParameterInfo, PluginProgram, PluginProgramList,
    PluginProgramsInfo, PluginUnitInfo, Vst3Policy,
};
pub use worker::{WorkerMode, run_worker_stdio};
