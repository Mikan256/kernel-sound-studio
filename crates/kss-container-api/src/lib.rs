//! Kernel Sound Studio コンテナ契約（ヘッドレス、GPUI 非依存）。
//!
//! コンパイル時組込コンテナとシェルの間の境界を定義する（ADR-0002）。
//! - パネル寄与・コマンド／ショートカット宣言: [`manifest`]
//! - テーマ参照・共有選択／トランスポート・設定: [`contract`]
//! - ライフサイクル／遅延初期化ホスト: [`host`]
//!
//! このクレートは `gpui` / `gpui-component` に依存せず、
//! GPUI の型は境界の外へ漏れない（`cargo tree -p kss-container-api`
//! に gpui 系が現れないことで検証する）。

pub mod contract;
pub mod host;
pub mod manifest;

pub use contract::{Selection, Settings, ThemeRef, TransportSnapshot};
pub use host::{
    Container, ContainerFactory, ContainerHost, HostContext, HostError, HostEvent, StubContainer,
};
pub use manifest::{
    AUDIO_EDITOR, AUDIO_EDITOR_MANIFEST, BUILTIN_MANIFESTS, BUILTIN_PROFILES, CommandContribution,
    ContainerId, ContainerManifest, DAW_CONTAINER, DAW_EDITOR, DAW_EDITOR_MANIFEST, DAW_PROFILE,
    PanelContribution, PanelSlot, ProfileId, ProfileManifest, RETRO_EDITOR, RETRO_EDITOR_MANIFEST,
    RETRO_PROFILE, SCORE_EDITOR, SCORE_EDITOR_MANIFEST, SCORE_PROFILE,
};
