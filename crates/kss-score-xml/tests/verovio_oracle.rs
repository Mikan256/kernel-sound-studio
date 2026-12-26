//! Verovio オラクルテスト: 外部エングレーバ往復（外部依存はテストのみ）。
//!
//! - `KSS_VEROVIO_DIR` に展開された Verovio toolkit（Python `verovio` パッケージ、
//!   6.5.0）がある場合、両フィクスチャをその toolkit で検証（パース → レンダリング、
//!   MEI 構造）し、失敗すれば落とす。
//! - `KSS_MUSESCORE_CMD` が設定されていれば MuseScore で解析も行う（双方向介護）。
//! - 取得不可の場合は明示スキップ（panic しない）。

use std::path::{Path, PathBuf};
use std::process::Command;

use kss_core::{MicroBpm, SampleRate};
use kss_score_model::Score;
use kss_score_xml::{ImportReport, import_str, to_musicxml};

fn sr() -> SampleRate {
    SampleRate::new(48_000).unwrap()
}
fn bpm(v: f64) -> MicroBpm {
    MicroBpm::from_bpm_f64(v).unwrap()
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn oracle_available() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("KSS_VEROVIO_DIR") {
        let path = PathBuf::from(dir);
        if path.join("verovio").join("__init__.py").exists() {
            return Some(path);
        }
        if path.join("__init__.py").exists() && path.file_name().is_some_and(|n| n == "verovio") {
            return Some(path.parent().unwrap().to_path_buf());
        }
        eprintln!(
            "ORACLE_SKIP: KSS_VEROVIO_DIR={} does not contain verovio toolkit; skipping",
            path.display()
        );
        return None;
    }
    None
}

fn musescore_command() -> Option<String> {
    std::env::var("KSS_MUSESCORE_CMD")
        .ok()
        .filter(|s| !s.is_empty())
}

/// 検証器に渡す前に、Verovio が読む文字列として MusicXML を組み立てる。
fn export_and_reimport(score: &Score) -> String {
    let xml = to_musicxml(score);
    let (again, _report): (Score, ImportReport) = import_str(&xml, sr(), bpm(120.0)).unwrap();
    assert_eq!(again.title(), score.title());
    assert_eq!(again.part_count(), score.part_count());
    assert_eq!(again.part_groups(), score.part_groups());
    xml
}

/// Python Verovio toolkit にフォールバックする MuseScore 互換の往復を 1 度行う。
fn run_verovio_on_xml(pkg_root: &Path, xml: &str, label: &str) {
    let mut script = String::from("import sys\n");
    script.push_str(&format!("pkg = {pkg_root:?}\n"));
    script.push_str("sys.path.insert(0, str(pkg))\n");
    script.push_str("import verovio\n");
    script.push_str(&format!("xml = {xml:?}\n"));
    script.push_str(&format!("label = {label:?}\n"));
    script.push_str(concat!(
        "tk = verovio.toolkit()\n",
        "ok = tk.loadData(xml)\n",
        "if not ok:\n",
        "    print(f'ORACLE_FAILED[{label}]: loadData failed')\n",
        "    sys.exit(2)\n",
        "pages = tk.getPageCount()\n",
        "if pages < 1:\n",
        "    print(f'ORACLE_FAILED[{label}]: pages={pages}')\n",
        "    sys.exit(3)\n",
        "svg = tk.renderToSVG(1)\n",
        "if len(svg) < 500:\n",
        "    print(f'ORACLE_FAILED[{label}]: svg too small')\n",
        "    sys.exit(4)\n",
        "mei = tk.getMEI()\n",
        "if '<measure' not in mei and '<mei' not in mei:\n",
        "    print(f'ORACLE_FAILED[{label}]: no MEI')\n",
        "    sys.exit(5)\n",
        "print(f'ORACLE_OK[{label}]: pages={pages} svg={len(svg)} mei={len(mei)}')\n",
    ));
    let python = std::env::var("KSS_VEROVIO_PYTHON").unwrap_or_else(|_| "python3".to_string());
    let output = Command::new(&python)
        .arg("-c")
        .arg(script)
        .output()
        .expect("python3 should be callable when KSS_VEROVIO_DIR is set");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "Verovio oracle failed ({label}): status={:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    assert!(stdout.contains("ORACLE_OK"), "unexpected output: {stdout}");
}

fn run_musescore_on_xml(xml: &str, label: &str) {
    let Some(cmd) = musescore_command() else {
        eprintln!("MUSESCORE_SKIP[{label}]: KSS_MUSESCORE_CMD not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("kss-verovio-{label}"));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("score.musicxml");
    let output_file = dir.join("score.mxl");
    std::fs::write(&input, xml).unwrap();
    let status = Command::new(&cmd)
        .args(["-o", output_file.to_str().unwrap(), input.to_str().unwrap()])
        .output();
    match status {
        Ok(out) if out.status.success() && output_file.exists() => {
            eprintln!("MUSESCORE_OK[{label}]: wrote {}", output_file.display());
        }
        Ok(out) => {
            panic!(
                "MuseScore oracle failed ({label}): status={:?}\nstdout:\n{}\nstderr:\n{}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Err(e) => panic!("MuseScore oracle spawn failed ({label}): {e}"),
    }
}

#[test]
fn verovio_oracle_roundtrip_multipart_and_part_group() {
    for (label, fixture) in [
        ("subset", "musescore_subset.musicxml"),
        ("multipart", "musescore_multipart.musicxml"),
        ("part_groups", "musescore_part_groups.musicxml"),
    ] {
        let original = std::fs::read_to_string(fixture_path(fixture)).unwrap();
        let (score, report) = import_str(&original, sr(), bpm(120.0)).unwrap();
        assert!(report.unsupported_elements.is_empty(), "{report:?}");
        assert!(score.part_count() >= 1);
        let xml = export_and_reimport(&score);
        if let Some(pkg) = oracle_available() {
            let root = pkg.clone();
            run_verovio_on_xml(&root, &xml, label);
        } else {
            eprintln!("ORACLE_SKIPPED[{label}]: KSS_VEROVIO_DIR not set; Verovio oracle skipped");
        }
        run_musescore_on_xml(&xml, label);
    }
}
