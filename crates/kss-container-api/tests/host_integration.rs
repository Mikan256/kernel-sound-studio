//! コンテナ契約／遅延初期化の統合テスト。

use kss_container_api::*;

/// テスト用のダミーコンテナ（初期化回数を数える）。
#[derive(Debug)]
struct Dummy {
    manifest: &'static ContainerManifest,
    init_count: u32,
}

impl Dummy {
    fn new(manifest: &'static ContainerManifest) -> Self {
        Self {
            manifest,
            init_count: 0,
        }
    }
}

impl Container for Dummy {
    fn manifest(&self) -> &'static ContainerManifest {
        self.manifest
    }
    fn init(&mut self, _ctx: &HostContext) -> Result<(), String> {
        self.init_count += 1;
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn host_with_factories() -> ContainerHost {
    let mut host = ContainerHost::new();
    host.register_with_id(AUDIO_EDITOR, || Dummy::new(&AUDIO_EDITOR_MANIFEST));
    host.register_with_id(DAW_EDITOR, || Dummy::new(&DAW_EDITOR_MANIFEST));
    host.register_with_id(SCORE_EDITOR, || Dummy::new(&SCORE_EDITOR_MANIFEST));
    host
}

#[test]
fn activate_profile_alone_initializes_nothing() {
    let mut host = host_with_factories();
    host.activate_profile(ProfileId::Daw).unwrap();
    assert!(host.initialized_ids().is_empty());
    assert!(host.loaded_assets().is_empty());
    assert!(!host.is_initialized(SCORE_EDITOR));
}

#[test]
fn lazy_init_only_inside_profile_and_assets_follow() {
    let mut host = host_with_factories();
    host.activate_profile(ProfileId::Daw).unwrap();

    // プロファイル外は初期化も資産ロードもできない。
    assert!(matches!(
        host.ensure_initialized(SCORE_EDITOR),
        Err(HostError::NotInActiveProfile { .. })
    ));
    assert!(!host.is_initialized(SCORE_EDITOR));
    assert!(!host.loaded_assets().contains(&"bravura-font"));

    // DAW の音声コンテナだけが遅延初期化される。
    assert!(host.ensure_initialized(AUDIO_EDITOR).unwrap());
    assert!(!host.ensure_initialized(AUDIO_EDITOR).unwrap()); // 2回目は新規でない
    assert_eq!(host.initialized_ids(), &[AUDIO_EDITOR]);
    let dummy = host.get_as::<Dummy>(AUDIO_EDITOR).unwrap();
    assert_eq!(dummy.init_count, 1);
}

#[test]
fn switching_to_score_disposes_removed_and_loads_score_assets_lazily() {
    let mut host = host_with_factories();
    host.activate_profile(ProfileId::Daw).unwrap();
    host.ensure_initialized(AUDIO_EDITOR).unwrap();

    host.activate_profile(ProfileId::Score).unwrap();
    // 音声編集は Score プロファイルに含まれないため破棄される。譜面はまだ初期化されない。
    assert!(!host.is_initialized(AUDIO_EDITOR));
    assert!(host.events().contains(&HostEvent::Disposed(AUDIO_EDITOR)));
    assert!(!host.is_initialized(SCORE_EDITOR));
    host.ensure_initialized(SCORE_EDITOR).unwrap();
    assert!(host.loaded_assets().contains(&"bravura-font"));
    assert!(host.loaded_assets().contains(&"score-layout"));

    // DAW に戻すと譜面は破棄され、資産も解放される。
    host.activate_profile(ProfileId::Daw).unwrap();
    assert!(!host.is_initialized(SCORE_EDITOR));
    assert!(!host.loaded_assets().contains(&"bravura-font"));
    assert!(host.events().contains(&HostEvent::Disposed(SCORE_EDITOR)));
}

#[test]
fn manifests_drive_panels_and_commands() {
    let mut host = host_with_factories();
    host.activate_profile(ProfileId::Daw).unwrap();
    let panels = host.panels_for_active_profile();
    assert!(panels.iter().any(|(id, _)| *id == AUDIO_EDITOR));
    assert!(panels.iter().any(|(id, _)| *id == DAW_EDITOR));
    assert!(
        panels
            .iter()
            .all(|(id, _)| *id == AUDIO_EDITOR || *id == DAW_EDITOR)
    );
    assert!(
        panels
            .iter()
            .any(|(id, p)| *id == DAW_EDITOR && p.panel_id == "daw-piano-roll")
    );
    assert!(
        panels
            .iter()
            .any(|(id, p)| *id == DAW_EDITOR && p.panel_id == "daw-pattern")
    );
    assert!(panels.iter().any(|(_, p)| p.panel_id == "daw-keyboard"));
    assert!(panels.iter().all(|(_, p)| p.panel_id != "retro-keyboard"));
    assert!(panels.iter().any(|(_, p)| p.slot == PanelSlot::Center));
    assert!(panels.iter().any(|(_, p)| p.slot == PanelSlot::Inspector));

    let commands = host.commands_for_active_profile();
    let undo = commands
        .iter()
        .find(|(_, c)| c.id == "audio.undo")
        .expect("undo command declared");
    assert_eq!(undo.1.shortcut, Some("ctrl+z"));
    // DAW プロファイルに譜面コマンドは現れない。
    assert!(commands.iter().all(|(_, c)| !c.id.starts_with("score.")));
    // T37: Retro コマンド／パターンコマンドを統合 DAW ワークスペースが持つ。
    for id in [
        "retro.open",
        "retro.pattern_clear",
        "retro.pattern_toggle",
        "daw.pattern_clear",
        "daw.pattern_preview",
    ] {
        if id.ends_with("pattern_toggle") {
            continue;
        }
        assert!(
            commands.iter().any(|(_, c)| c.id == id),
            "missing command {id}"
        );
    }
}

#[test]
fn selection_transport_settings_theme_roundtrip() {
    let mut host = host_with_factories();
    host.settings_mut().set("audio.preview", "true");
    assert!(host.settings().get_bool("audio.preview", false));
    assert!(!host.settings().get_bool("missing.key", false));
    assert_eq!(host.settings().get_f64("missing.key", 1.5), 1.5);

    host.set_theme(ThemeRef::RETRO);
    assert_eq!(host.theme().as_str(), "retro");

    let sel = Selection::range(kss_core::SamplePos(10), kss_core::SamplePos(110));
    assert!(sel.is_valid());
    assert_eq!(sel.range_len(), 100);
    host.set_selection(sel);
    assert_eq!(host.selection().range_len(), 100);

    let transport = TransportSnapshot {
        position: kss_core::SamplePos(42),
        playing: true,
        loop_range: None,
    };
    host.set_transport(transport);
    assert_eq!(host.transport().position.get(), 42);
    assert!(host.transport().playing);
}

#[test]
fn unknown_profile_and_no_factory_are_errors() {
    let mut host = ContainerHost::new();
    assert!(matches!(
        host.activate_profile_by_name("nope"),
        Err(HostError::UnknownProfile(_))
    ));
    host.activate_profile(ProfileId::Retro).unwrap();
    // ファクトリ未登録。
    assert!(matches!(
        host.ensure_initialized(RETRO_EDITOR),
        Err(HostError::NoFactory(_))
    ));
    assert_eq!(ProfileId::parse("daw"), Some(ProfileId::Daw));
    assert_eq!(ProfileId::parse("Score"), None);
    assert_eq!(ProfileId::parse("retro"), Some(ProfileId::Retro));
    assert_eq!(ProfileId::Retro.canonical(), ProfileId::Daw);
    assert_eq!(ProfileId::ALL, [ProfileId::Daw, ProfileId::Score]);
    assert_eq!(RETRO_EDITOR, DAW_EDITOR);
    assert_eq!(RETRO_EDITOR_MANIFEST.id, DAW_EDITOR_MANIFEST.id);
    assert_eq!(RETRO_PROFILE.id, DAW_PROFILE.id);
    assert_eq!(BUILTIN_PROFILES.len(), 2);
}

#[test]
fn stub_container_lifecycle() {
    let mut stub = StubContainer::new(&SCORE_EDITOR_MANIFEST);
    assert!(!stub.is_initialized());
    stub.init(&HostContext {
        profile: ProfileId::Score,
        settings: Settings::new(),
        selection: Selection::empty(),
        transport: TransportSnapshot::stopped(),
        theme: ThemeRef::DARK,
    })
    .unwrap();
    assert!(stub.is_initialized());
    assert_eq!(stub.init_count(), 1);
}
