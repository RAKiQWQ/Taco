use crate::{compose_root, paths::Paths};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};
use taco_core::EventId;

const BUNDLE_MAGIC: &[u8; 9] = b"TACOZST1\n";
const STREAM_BUF_BYTES: usize = 64 * 1024;
const MAX_BUNDLE_FILES: u32 = 1_000_000;
const MAX_REL_PATH_BYTES: u32 = 4096;
const EXPORTED_DIRS: [&str; 5] = ["profiles", "skills", "plugins", "workspace", ".data"];
const MANAGED_HOME_ITEMS: [&str; 8] = [
    "config.toml",
    "AGENTS.md",
    "profiles",
    "skills",
    "plugins",
    "sdk",
    "manual",
    "workspace",
];

struct TempDirGuard {
    path: PathBuf,
    armed: bool,
}

impl TempDirGuard {
    fn create(parent: &Path, prefix: &str) -> Result<Self> {
        fs::create_dir_all(parent)?;
        let path = parent.join(format!("{prefix}-{}", EventId::new()));
        fs::create_dir(&path).with_context(|| format!("create {}", path.display()))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        Ok(Self { path, armed: true })
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
pub(crate) fn export_home(paths: &Paths, archive: &Path) -> Result<()> {
    ensure!(
        paths.data().exists(),
        "{} is not initialized; run `taco init` first",
        paths.home.display()
    );
    let abs_archive = std::path::absolute(archive)?;
    let archive_parent = abs_archive
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(archive_parent)?;
    let tmp_archive = archive_parent.join(format!(".taco-export-{}.tmp", EventId::new()));
    let snapshots = TempDirGuard::create(archive_parent, ".taco-db-snap")?;

    let mut entries = collect_home_entries(paths, &[&abs_archive, &tmp_archive, &snapshots.path])?;
    for (idx, (rel, full)) in entries.iter_mut().enumerate() {
        if is_sqlite_db(rel) {
            let snap = snapshots.path.join(format!("db-{idx}.sqlite"));
            taco_host::snapshot_database(full, &snap)
                .with_context(|| format!("snapshot SQLite database {}", full.display()))?;
            *full = snap;
        }
    }

    let compressed_bytes = match write_streaming_archive(&tmp_archive, &entries) {
        Ok(size) => size,
        Err(err) => {
            let _ = fs::remove_file(&tmp_archive);
            return Err(err);
        }
    };
    fs::rename(&tmp_archive, &abs_archive)
        .with_context(|| format!("move archive to {}", abs_archive.display()))?;
    println!(
        "Exported {} files ({} KiB compressed) from {} to {}",
        entries.len(),
        compressed_bytes / 1024,
        paths.home.display(),
        archive.display()
    );
    Ok(())
}

fn write_streaming_archive(tmp_archive: &Path, entries: &[(String, PathBuf)]) -> Result<u64> {
    let out_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp_archive)
        .with_context(|| format!("create {}", tmp_archive.display()))?;
    fs::set_permissions(tmp_archive, fs::Permissions::from_mode(0o600))?;
    let writer = BufWriter::with_capacity(STREAM_BUF_BYTES, out_file);
    let mut encoder =
        zstd::stream::write::Encoder::new(writer, 3).context("initialize zstd encoder")?;

    encoder.write_all(BUNDLE_MAGIC)?;
    let count = u32::try_from(entries.len()).context("too many files in Taco home")?;
    encoder.write_all(&count.to_le_bytes())?;

    for (rel, full) in entries {
        let mut src = File::open(full).with_context(|| format!("open {}", full.display()))?;
        let blen = src.metadata()?.len();
        let path_bytes = rel.as_bytes();
        let plen = u32::try_from(path_bytes.len())?;
        encoder.write_all(&plen.to_le_bytes())?;
        encoder.write_all(path_bytes)?;
        encoder.write_all(&blen.to_le_bytes())?;
        let copied = io::copy(&mut (&mut src).take(blen), &mut encoder)
            .with_context(|| format!("stream {}", full.display()))?;
        ensure!(
            copied == blen,
            "{} changed size while exporting ({copied} != {blen})",
            full.display()
        );
    }

    let mut writer = encoder.finish().context("finalize zstd archive")?;
    writer.flush()?;
    let out_file = writer
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?;
    out_file.sync_all()?;
    Ok(out_file.metadata()?.len())
}

#[expect(
    clippy::print_stdout,
    reason = "printing the result is this command's interface"
)]
pub(crate) async fn import_home(paths: &Paths, archive: &Path) -> Result<()> {
    if let Ok(lock) = fs::OpenOptions::new().write(true).open(paths.lock())
        && lock.try_lock().is_err()
    {
        bail!(
            "stop `taco serve` before importing into {}",
            paths.home.display()
        );
    }
    let abs_home = std::path::absolute(&paths.home)?;
    let parent = abs_home
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .context("Taco home must have a parent directory")?;
    let mut stage = TempDirGuard::create(parent, ".taco-import-stage")?;
    let archive_path = archive.to_owned();
    let stage_path = stage.path.clone();
    let count = tokio::task::spawn_blocking(move || unpack_and_verify(&archive_path, &stage_path))
        .await
        .context("join archive unpack")??;

    compose_root::sdk()?.write(&stage.path).await?;
    commit_staged_home(&abs_home, &mut stage)?;
    println!(
        "Imported {count} files from {} into {}",
        archive.display(),
        paths.home.display()
    );
    Ok(())
}

fn unpack_and_verify(archive: &Path, stage: &Path) -> Result<u32> {
    let file = File::open(archive).with_context(|| format!("open {}", archive.display()))?;
    let reader = BufReader::with_capacity(STREAM_BUF_BYTES, file);
    let mut decoder =
        zstd::stream::read::Decoder::new(reader).context("initialize zstd decoder")?;

    let mut magic = [0_u8; 9];
    decoder
        .read_exact(&mut magic)
        .context("truncated migration bundle header")?;
    ensure!(&magic == BUNDLE_MAGIC, "not a Taco migration bundle (.zst)");

    let count = read_u32(&mut decoder)?;
    ensure!(
        count <= MAX_BUNDLE_FILES,
        "migration bundle file count {count} exceeds limit"
    );
    for dir in ["workspace", ".data", "profiles", "skills"] {
        fs::create_dir_all(stage.join(dir))?;
    }
    fs::set_permissions(stage.join(".data"), fs::Permissions::from_mode(0o700))?;

    let mut sqlite_dbs = Vec::new();
    for _ in 0..count {
        let plen = read_u32(&mut decoder)?;
        ensure!(
            plen <= MAX_REL_PATH_BYTES,
            "path length {plen} in bundle exceeds limit"
        );
        let mut pbuf = vec![0_u8; usize::try_from(plen)?];
        decoder.read_exact(&mut pbuf)?;
        let rel = String::from_utf8(pbuf).context("non-UTF-8 path in bundle")?;
        validate_rel_path(&rel)?;
        let blen = read_u64(&mut decoder)?;
        let dest = stage.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = BufWriter::with_capacity(STREAM_BUF_BYTES, File::create(&dest)?);
        let copied = io::copy(&mut decoder.by_ref().take(blen), &mut out)
            .with_context(|| format!("extract {rel}"))?;
        ensure!(
            copied == blen,
            "truncated archive entry `{rel}` ({copied} < {blen})"
        );
        out.flush()?;
        if rel.starts_with(".data/") || rel == "config.toml" {
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o600))?;
        }
        if is_sqlite_db(&rel) {
            sqlite_dbs.push(dest);
        }
    }
    let mut trailing = [0_u8; 1];
    ensure!(
        decoder.read(&mut trailing)? == 0,
        "unexpected trailing bytes after migration bundle"
    );
    for db in &sqlite_dbs {
        taco_host::verify_database(db)
            .with_context(|| format!("corrupt SQLite database in archive: {}", db.display()))?;
    }
    Ok(count)
}

fn commit_staged_home(abs_home: &Path, stage: &mut TempDirGuard) -> Result<()> {
    if !abs_home.exists() {
        fs::rename(&stage.path, abs_home)
            .with_context(|| format!("activate {}", abs_home.display()))?;
        stage.disarm();
        return Ok(());
    }
    let parent = abs_home
        .parent()
        .context("Taco home must have a parent directory")?;
    let backup = TempDirGuard::create(parent, ".taco-import-prev")?;
    let backup_data = backup.path.join(".data");
    fs::create_dir_all(&backup_data)?;

    let swap_result = (|| -> Result<()> {
        for name in MANAGED_HOME_ITEMS {
            let existing = abs_home.join(name);
            if existing.exists() {
                fs::rename(&existing, backup.path.join(name))?;
            }
        }
        let live_data = abs_home.join(".data");
        fs::create_dir_all(&live_data)?;
        fs::set_permissions(&live_data, fs::Permissions::from_mode(0o700))?;
        for entry in fs::read_dir(&live_data)? {
            let entry = entry?;
            if entry.file_name() != "taco.lock" {
                fs::rename(entry.path(), backup_data.join(entry.file_name()))?;
            }
        }
        for name in MANAGED_HOME_ITEMS {
            let staged = stage.path.join(name);
            if staged.exists() {
                fs::rename(&staged, abs_home.join(name))?;
            }
        }
        for entry in fs::read_dir(stage.path.join(".data"))? {
            let entry = entry?;
            if entry.file_name() != "taco.lock" {
                fs::rename(entry.path(), live_data.join(entry.file_name()))?;
            }
        }
        Ok(())
    })();

    if let Err(err) = swap_result {
        restore_from_backup(abs_home, &backup.path);
        return Err(err);
    }
    Ok(())
}

fn restore_from_backup(abs_home: &Path, backup_root: &Path) {
    for name in MANAGED_HOME_ITEMS {
        let backed = backup_root.join(name);
        if backed.exists() {
            let target = abs_home.join(name);
            let _ = if target.is_dir() {
                fs::remove_dir_all(&target)
            } else {
                fs::remove_file(&target)
            };
            let _ = fs::rename(backed, target);
        }
    }
    let live_data = abs_home.join(".data");
    if let Ok(entries) = fs::read_dir(backup_root.join(".data")) {
        for entry in entries.flatten() {
            let target = live_data.join(entry.file_name());
            let _ = if target.is_dir() {
                fs::remove_dir_all(&target)
            } else {
                fs::remove_file(&target)
            };
            let _ = fs::rename(entry.path(), target);
        }
    }
}

fn collect_home_entries(paths: &Paths, excluded_abs: &[&Path]) -> Result<Vec<(String, PathBuf)>> {
    let abs_home = std::path::absolute(&paths.home)?;
    let mut files = Vec::new();
    for item in ["config.toml", "AGENTS.md"] {
        let p = abs_home.join(item);
        if p.is_file() && !excluded_abs.contains(&p.as_path()) {
            files.push((item.to_owned(), p));
        }
    }
    for dir in EXPORTED_DIRS {
        let root = abs_home.join(dir);
        if root.is_dir() {
            collect_export_files(&abs_home, &root, excluded_abs, &mut files)?;
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn collect_export_files(
    home: &Path,
    dir: &Path,
    excluded_abs: &[&Path],
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if excluded_abs
            .iter()
            .any(|ex| path == *ex || path.starts_with(ex))
        {
            continue;
        }
        let rel = path
            .strip_prefix(home)?
            .to_str()
            .context("non-UTF-8 file path in Taco home")?
            .replace('\\', "/");
        if is_excluded_rel(&rel) {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_dir() {
            collect_export_files(home, &path, excluded_abs, out)?;
        } else if ft.is_file() {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn is_excluded_rel(rel: &str) -> bool {
    if matches!(
        rel,
        ".data/taco.sock"
            | ".data/taco.lock"
            | ".data/wasm-cache"
            | ".data/memory-index"
            | ".data/target"
    ) {
        return true;
    }
    if rel.starts_with(".data/")
        && (rel.ends_with(".db-wal") || rel.ends_with(".db-shm") || rel.ends_with(".db-journal"))
    {
        return true;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    parts.len() == 3 && parts[0] == "plugins" && parts[2] == "target"
}

fn is_sqlite_db(rel: &str) -> bool {
    rel.starts_with(".data/")
        && Path::new(rel)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
}

fn validate_rel_path(rel: &str) -> Result<()> {
    ensure!(!rel.is_empty(), "empty path in bundle rejected");
    ensure!(
        !matches!(rel, ".data/taco.lock" | ".data/taco.sock"),
        "transient runtime file `{rel}` rejected"
    );
    let p = Path::new(rel);
    ensure!(!p.is_absolute(), "absolute path `{rel}` rejected");
    for comp in p.components() {
        ensure!(
            matches!(comp, Component::Normal(_)),
            "unsafe relative path `{rel}` rejected"
        );
    }
    Ok(())
}

fn read_u32(reader: &mut impl Read) -> Result<u32> {
    let mut b = [0_u8; 4];
    reader.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64(reader: &mut impl Read) -> Result<u64> {
    let mut b = [0_u8; 8];
    reader.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
