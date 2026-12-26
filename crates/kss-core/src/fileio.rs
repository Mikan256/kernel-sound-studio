//! 失敗時に書き込み先を破壊しないファイル書き出し。

use std::path::Path;

use crate::error::{CoreError, Result};

/// 同一ディレクトリの一時ファイルへ書いてから `rename` する原子的書き込み。
/// 途中で失敗しても既存ファイルは一切変更されない（データ消失の防止）。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let err = |source: std::io::Error| CoreError::WriteIo {
        path: path.to_path_buf(),
        source,
    };
    let tmp_name = format!(
        ".{}.tmp-{}",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "kss".into()),
        std::process::id()
    );
    let tmp_path = path
        .parent()
        .map(|p| p.join(&tmp_name))
        .unwrap_or_else(|| std::path::PathBuf::from(&tmp_name));

    use std::io::Write as _;
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(source) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err(source));
    }
    // Windows では既存ファイルへの rename が失敗するため、まず内容を退避する。
    // 退避にも失敗した場合は元のファイルを壊さないよう中止する。
    let backup = {
        let name = format!(
            ".{}.bak-{}",
            tmp_name.trim_start_matches('.'),
            std::process::id()
        );
        tmp_path
            .parent()
            .map(|p| p.join(&name))
            .unwrap_or_else(|| std::path::PathBuf::from(&name))
    };
    let had_existing = path.exists();
    if had_existing && std::fs::rename(path, &backup).is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "atomic_write: cannot replace existing file",
        )));
    }
    match std::fs::rename(&tmp_path, path) {
        Ok(()) => {
            if had_existing {
                let _ = std::fs::remove_file(&backup);
            }
            Ok(())
        }
        Err(source) => {
            let _ = std::fs::remove_file(&tmp_path);
            if had_existing {
                let _ = std::fs::rename(&backup, path);
            }
            Err(err(source))
        }
    }
}
