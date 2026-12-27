//! コンテナのライフサイクル／遅延初期化ホスト。
//!
//! - プロファイルはマニフェスト駆動で切り替える。
//! - コンテナはプロファイルが有効化されただけでは初期化されず、
//!   必要になった時点で初めて（[`ContainerHost::ensure_initialized`]）
//!   ファクトリから作られて初期化される（遅延初期化）。
//! - プロファイルに含まれないコンテナは初期化できない。
//!   プロファイルから外れたコンテナは破棄され、その資産も解放される。
//! - ファクトリ／インスタンスはトレイトオブジェクトであり、
//!   GPUI の型は契約側に現れない。

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::contract::{Selection, Settings, ThemeRef, TransportSnapshot};
use crate::manifest::{
    BUILTIN_MANIFESTS, CommandContribution, ContainerId, ContainerManifest, PanelContribution,
    ProfileId,
};

/// ホストエラー（文字列化された初期化失敗を含む）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// 同一マニフェストが無いコンテナ。
    UnknownContainer(ContainerId),
    /// 未知のプロファイル。
    UnknownProfile(String),
    /// プロファイル未有効化の状態で初期化しようとした。
    NoActiveProfile,
    /// アクティブなプロファイルに含まれないコンテナ。
    NotInActiveProfile {
        /// 対象コンテナ。
        container: ContainerId,
        /// アクティブなプロファイル。
        profile: ProfileId,
    },
    /// ファクトリ未登録のコンテナ。
    NoFactory(ContainerId),
    /// コンテナ初期化に失敗した。
    InitFailed {
        /// 対象コンテナ。
        container: ContainerId,
        /// 失敗理由。
        message: String,
    },
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::UnknownContainer(id) => write!(f, "unknown container: {id}"),
            HostError::UnknownProfile(id) => write!(f, "unknown profile: {id}"),
            HostError::NoActiveProfile => write!(f, "no active profile"),
            HostError::NotInActiveProfile { container, profile } => write!(
                f,
                "container {container} is not in active profile {}",
                profile.as_str()
            ),
            HostError::NoFactory(id) => write!(f, "no factory registered for container: {id}"),
            HostError::InitFailed { container, message } => {
                write!(f, "container {container} failed to initialize: {message}")
            }
        }
    }
}

impl std::error::Error for HostError {}

/// 結果型。
pub type Result<T> = std::result::Result<T, HostError>;

/// 初期化時にコンテナへ渡す不変コンテキスト（契約値のスナップショット）。
#[derive(Debug, Clone, PartialEq)]
pub struct HostContext {
    /// アクティブなプロファイル。
    pub profile: ProfileId,
    /// 設定（スナップショット）。
    pub settings: Settings,
    /// 共有選択。
    pub selection: Selection,
    /// トランスポート。
    pub transport: TransportSnapshot,
    /// テーマ参照。
    pub theme: ThemeRef,
}

/// コンテナのライフサイクル契約。GPUI 型を含まない。
pub trait Container: Any {
    /// 自分のマニフェスト。
    fn manifest(&self) -> &'static ContainerManifest;

    /// 初期化（遅延初期化の本体）。失敗したらホストは登録しない。
    fn init(&mut self, ctx: &HostContext) -> std::result::Result<(), String>;

    /// プロファイル有効化／再有効化の通知（既定: 無処理）。
    fn on_activate(&mut self, _ctx: &HostContext) {}

    /// プロファイルから外れる／破棄直前の通知（既定: 無処理）。
    fn on_deactivate(&mut self) {}

    /// 破棄（既定: 無処理）。
    fn dispose(&mut self) {}

    /// 型消去のための `Any` 参照。
    fn as_any(&self) -> &dyn Any;
    /// 型消去のための `Any` 可変参照。
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// マニフェストだけを持つスタブコンテナ（後続タスクで実装される
/// コンテナの遅延初期化・資産ロード確認用）。
#[derive(Debug)]
pub struct StubContainer {
    manifest: &'static ContainerManifest,
    initialized: bool,
    init_count: u32,
}

impl StubContainer {
    /// 指定マニフェストのスタブを作る。
    pub fn new(manifest: &'static ContainerManifest) -> Self {
        Self {
            manifest,
            initialized: false,
            init_count: 0,
        }
    }

    /// 初期化済みか。
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// 初期化された回数。
    pub fn init_count(&self) -> u32 {
        self.init_count
    }
}

impl Container for StubContainer {
    fn manifest(&self) -> &'static ContainerManifest {
        self.manifest
    }

    fn init(&mut self, _ctx: &HostContext) -> std::result::Result<(), String> {
        self.initialized = true;
        self.init_count += 1;
        Ok(())
    }

    fn on_deactivate(&mut self) {
        self.initialized = false;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// ホストが記録するライフサイクルイベント。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    /// プロファイルが有効化された。
    ProfileActivated(ProfileId),
    /// コンテナが初期化された。
    Initialized(ContainerId),
    /// コンテナが破棄された。
    Disposed(ContainerId),
}

/// ファクトリ型（コンテナインスタンスを生成する）。
pub type ContainerFactory = Box<dyn FnMut() -> Box<dyn Container>>;

/// コンテナホスト。
pub struct ContainerHost {
    manifests: BTreeMap<ContainerId, &'static ContainerManifest>,
    factories: BTreeMap<ContainerId, ContainerFactory>,
    instances: BTreeMap<ContainerId, Box<dyn Container>>,
    init_order: Vec<ContainerId>,
    active_profile: Option<ProfileId>,
    selection: Selection,
    transport: TransportSnapshot,
    settings: Settings,
    theme: ThemeRef,
    events: Vec<HostEvent>,
}

impl fmt::Debug for ContainerHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerHost")
            .field("manifests", &self.manifests.keys().collect::<Vec<_>>())
            .field("initialized", &self.init_order)
            .field("active_profile", &self.active_profile)
            .field("events", &self.events)
            .finish_non_exhaustive()
    }
}

impl Default for ContainerHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ContainerHost {
    /// 組込みマニフェストを登録したホストを作る（何も初期化しない）。
    pub fn new() -> Self {
        let mut host = Self {
            manifests: BTreeMap::new(),
            factories: BTreeMap::new(),
            instances: BTreeMap::new(),
            init_order: Vec::new(),
            active_profile: None,
            selection: Selection::empty(),
            transport: TransportSnapshot::stopped(),
            settings: Settings::new(),
            theme: ThemeRef::DARK,
            events: Vec::new(),
        };
        for manifest in BUILTIN_MANIFESTS {
            host.register_manifest(manifest);
        }
        host
    }

    /// マニフェストを登録する（同 ID は置換）。
    pub fn register_manifest(&mut self, manifest: &'static ContainerManifest) {
        self.manifests.insert(manifest.id, manifest);
    }

    /// マニフェストを引く。
    pub fn manifest(&self, id: ContainerId) -> Option<&'static ContainerManifest> {
        self.manifests.get(&id).copied()
    }

    /// ID を明示して具体型 `C` を作るファクトリを登録する（正規の登録手段）。
    pub fn register_with_id<C: Container + 'static>(
        &mut self,
        id: ContainerId,
        mut make: impl FnMut() -> C + 'static,
    ) {
        self.factories
            .insert(id, Box::new(move || Box::new(make()) as Box<dyn Container>));
    }

    /// ファクトリを直接登録する（トレイトオブジェクトを作る側用）。
    pub fn register_factory(&mut self, id: ContainerId, factory: ContainerFactory) {
        self.factories.insert(id, factory);
    }

    /// 現在のホストコンテキスト。
    pub fn context(&self) -> HostContext {
        HostContext {
            profile: self.active_profile.unwrap_or(ProfileId::Daw),
            settings: self.settings.clone(),
            selection: self.selection,
            transport: self.transport,
            theme: self.theme,
        }
    }

    /// アクティブなプロファイル。
    pub fn active_profile(&self) -> Option<ProfileId> {
        self.active_profile
    }

    /// プロファイルを有効化する（マニフェスト駆動・遅延初期化）。
    ///
    /// 以前のプロファイルにだけ含まれていたコンテナは破棄し、
    /// 新しいプロファイルのコンテナは「初期化可能」にしただけでは
    /// 初期化しない（[`Self::ensure_initialized`] で初めて初期化する）。
    pub fn activate_profile(&mut self, profile: ProfileId) -> Result<()> {
        let profile = profile.canonical();
        let manifest = profile.manifest();
        let keep: BTreeSet<ContainerId> = manifest.containers.iter().copied().collect();

        let mut to_dispose: Vec<ContainerId> = Vec::new();
        for id in &self.init_order {
            if !keep.contains(id) {
                to_dispose.push(*id);
            }
        }
        for id in to_dispose {
            self.dispose_inner(id);
        }

        self.active_profile = Some(profile);
        self.events.push(HostEvent::ProfileActivated(profile));

        // 残った（両プロファイルに含まれる）コンテナへ再有効化を通知する。
        let ctx = self.context();
        let remaining: Vec<ContainerId> = self.init_order.clone();
        for id in remaining {
            if let Some(inst) = self.instances.get_mut(&id) {
                inst.on_activate(&ctx);
            }
        }
        Ok(())
    }

    /// 文字列キーからプロファイルを有効化する。
    pub fn activate_profile_by_name(&mut self, name: &str) -> Result<ProfileId> {
        let profile =
            ProfileId::parse(name).ok_or_else(|| HostError::UnknownProfile(name.to_string()))?;
        self.activate_profile(profile)?;
        Ok(profile.canonical())
    }

    /// コンテナを遅延初期化する。初期化済みなら即座に戻り `Ok(false)`。
    /// 新たに初期化したら `Ok(true)`。
    pub fn ensure_initialized(&mut self, id: ContainerId) -> Result<bool> {
        if self.instances.contains_key(&id) {
            return Ok(false);
        }
        let profile = self.active_profile.ok_or(HostError::NoActiveProfile)?;
        if !profile.manifest().contains(id) {
            return Err(HostError::NotInActiveProfile {
                container: id,
                profile,
            });
        }
        if !self.manifests.contains_key(&id) {
            return Err(HostError::UnknownContainer(id));
        }
        let Some(factory) = self.factories.get_mut(&id) else {
            return Err(HostError::NoFactory(id));
        };
        let mut instance = factory();
        let ctx = self.context();
        instance
            .init(&ctx)
            .map_err(|message| HostError::InitFailed {
                container: id,
                message,
            })?;
        self.instances.insert(id, instance);
        self.init_order.push(id);
        self.events.push(HostEvent::Initialized(id));
        Ok(true)
    }

    /// アクティブなプロファイルの全コンテナを初期化する（シェル起動時用ヘルパ）。
    /// プロファイル外のコンテナには触れない。
    pub fn ensure_profile_containers(&mut self) -> Result<Vec<ContainerId>> {
        let Some(profile) = self.active_profile else {
            return Err(HostError::NoActiveProfile);
        };
        let mut newly = Vec::new();
        for id in profile.manifest().containers {
            if self.ensure_initialized(*id)? {
                newly.push(*id);
            }
        }
        Ok(newly)
    }

    /// コンテナを明示的に破棄する（初期化済みでなければ無処理）。
    pub fn dispose(&mut self, id: ContainerId) {
        if self.instances.contains_key(&id) {
            self.dispose_inner(id);
        }
    }

    fn dispose_inner(&mut self, id: ContainerId) {
        if let Some(mut inst) = self.instances.remove(&id) {
            inst.on_deactivate();
            inst.dispose();
            self.init_order.retain(|x| *x != id);
            self.events.push(HostEvent::Disposed(id));
        }
    }

    /// 初期化済みか。
    pub fn is_initialized(&self, id: ContainerId) -> bool {
        self.instances.contains_key(&id)
    }

    /// 初期化済みコンテナ（初期化順）。
    pub fn initialized_ids(&self) -> &[ContainerId] {
        &self.init_order
    }

    /// ロード済み資産（初期化済みコンテナのマニフェスト資産の和集合、ID 順）。
    pub fn loaded_assets(&self) -> Vec<&'static str> {
        let mut assets: Vec<&'static str> = Vec::new();
        for id in &self.init_order {
            if let Some(manifest) = self.manifests.get(id) {
                for asset in manifest.required_assets {
                    if !assets.contains(asset) {
                        assets.push(asset);
                    }
                }
            }
        }
        assets
    }

    /// アクティブなプロファイルが寄与するパネル一覧（マニフェスト順）。
    pub fn panels_for_active_profile(&self) -> Vec<(ContainerId, PanelContribution)> {
        let Some(profile) = self.active_profile else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in profile.manifest().containers {
            if let Some(manifest) = self.manifests.get(id) {
                for panel in manifest.panels {
                    out.push((*id, *panel));
                }
            }
        }
        out
    }

    /// アクティブなプロファイルが寄与するコマンド／ショートカット一覧。
    pub fn commands_for_active_profile(&self) -> Vec<(ContainerId, CommandContribution)> {
        let Some(profile) = self.active_profile else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in profile.manifest().containers {
            if let Some(manifest) = self.manifests.get(id) {
                for command in manifest.commands {
                    out.push((*id, *command));
                }
            }
        }
        out
    }

    /// 具体型のコンテナをダウンキャストして取得する。
    pub fn get_as<C: Container + 'static>(&mut self, id: ContainerId) -> Option<&mut C> {
        self.instances
            .get_mut(&id)
            .and_then(|inst| inst.as_any_mut().downcast_mut::<C>())
    }

    /// 具体型のコンテナをダウンキャストして借りる（不変版）。
    pub fn get_ref_as<C: Container + 'static>(&self, id: ContainerId) -> Option<&C> {
        self.instances
            .get(&id)
            .and_then(|inst| inst.as_any().downcast_ref::<C>())
    }

    /// トレイトオブジェクトとして取得する。
    pub fn get(&mut self, id: ContainerId) -> Option<&mut dyn Container> {
        self.instances
            .get_mut(&id)
            .map(|b| b.as_mut() as &mut dyn Container)
    }

    /// ライフサイクルイベント履歴。
    pub fn events(&self) -> &[HostEvent] {
        &self.events
    }

    /// 共有選択を設定する。
    pub fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
    }

    /// 共有選択を取得する。
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// トランスポートを設定する。
    pub fn set_transport(&mut self, transport: TransportSnapshot) {
        self.transport = transport;
    }

    /// トランスポートを取得する。
    pub fn transport(&self) -> TransportSnapshot {
        self.transport
    }

    /// 設定ストアへの可変参照。
    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// 設定ストア。
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// テーマ参照を設定する。
    pub fn set_theme(&mut self, theme: ThemeRef) {
        self.theme = theme;
    }

    /// テーマ参照。
    pub fn theme(&self) -> ThemeRef {
        self.theme
    }
}
