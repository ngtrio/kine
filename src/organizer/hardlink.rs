use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};
use crate::organizer::template::sanitize_filename_component;

const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "avi", "mov", "wmv", "ts", "m2ts", "m4v", "flv", "rmvb", "webm",
];

const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "sup", "idx", "sub"];

const IGNORED_DIRS: &[&str] = &["sample", "samples", "extras", "featurettes", "bdmv", "certificate"];
const SAMPLE_MAX_BYTES: u64 = 150 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct SubtitleLink {
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    pub already_linked: bool,
}

#[derive(Debug, Clone)]
pub struct HardlinkOutcome {
    pub target_path: PathBuf,
    pub already_linked: bool,
    pub subtitles: Vec<SubtitleLink>,
}

/// Check if a path has a supported video extension.
pub fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
        .unwrap_or(false)
}

/// Check if a path has a supported companion subtitle extension.
pub fn is_subtitle_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| SUBTITLE_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
        .unwrap_or(false)
}

/// Recursively scan a torrent path (single video file or directory) for video files,
/// filtering out sample clips and extras directories.
pub fn scan_video_files(root: &Path) -> AppResult<Vec<PathBuf>> {
    if !root.exists() {
        return Err(AppError::NotFound(format!(
            "source path does not exist: {}",
            root.display()
        )));
    }

    if root.is_file() {
        if is_video_file(root) {
            return Ok(vec![root.to_path_buf()]);
        }
        return Ok(Vec::new());
    }

    let mut results = Vec::new();
    collect_videos_recursive(root, &mut results)?;
    results.sort();
    Ok(results)
}

fn collect_videos_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> AppResult<()> {
    let entries = fs::read_dir(dir).map_err(|e| {
        AppError::Internal(anyhow::anyhow!(
            "failed to read directory {}: {e}",
            dir.display()
        ))
    })?;

    for entry in entries {
        let entry = entry.map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to inspect entry in {}: {e}",
                dir.display()
            ))
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| {
            AppError::Internal(anyhow::anyhow!(
                "failed to read file type for {}: {e}",
                path.display()
            ))
        })?;

        if file_type.is_dir() {
            let dir_name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if IGNORED_DIRS.iter().any(|ignored| *ignored == dir_name) {
                continue;
            }
            collect_videos_recursive(&path, out)?;
        } else if file_type.is_file() && is_video_file(&path) && !is_sample_video(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn is_sample_video(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let looks_like_sample = stem == "sample"
        || stem.ends_with(".sample")
        || stem.ends_with("-sample")
        || stem.ends_with("_sample")
        || stem.starts_with("sample.")
        || stem.starts_with("sample-")
        || stem.starts_with("sample_");

    if !looks_like_sample {
        return false;
    }

    fs::metadata(path)
        .map(|m| m.len() < SAMPLE_MAX_BYTES)
        .unwrap_or(true)
}

/// Pre-check that `source` and `target_dir` (or its nearest existing ancestor) live on the
/// exact same Unix filesystem (`st_dev`), failing loudly instead of silently copying.
pub fn ensure_same_filesystem(source: &Path, target_dir: &Path) -> AppResult<()> {
    let src_meta = fs::metadata(source).map_err(|e| {
        AppError::BadRequest(format!(
            "cannot stat source media file '{}': {e}",
            source.display()
        ))
    })?;

    let existing_ancestor = find_existing_ancestor(target_dir).ok_or_else(|| {
        AppError::BadRequest(format!(
            "cannot resolve existing ancestor directory for target '{}'",
            target_dir.display()
        ))
    })?;

    let dst_meta = fs::metadata(&existing_ancestor).map_err(|e| {
        AppError::BadRequest(format!(
            "cannot stat target directory '{}': {e}",
            existing_ancestor.display()
        ))
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if src_meta.dev() != dst_meta.dev() {
            return Err(AppError::BadRequest(format!(
                "cross-device hardlink blocked: source '{}' (dev={}) and target '{}' (dev={}) are on different filesystems. Mount downloads and media under one shared Docker volume root (e.g. /data) so hardlinks work without copying.",
                source.display(),
                src_meta.dev(),
                target_dir.display(),
                dst_meta.dev()
            )));
        }
    }

    #[cfg(not(unix))]
    {
        let _ = (&src_meta, &dst_meta);
    }

    Ok(())
}

fn find_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut current = Some(path);
    while let Some(p) = current {
        if p.exists() {
            return Some(p.to_path_buf());
        }
        current = p.parent();
    }
    None
}

/// Check if two existing paths point to the exact same file (same `dev` + `ino` on Unix).
fn is_same_inode(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ma.dev() == mb.dev() && ma.ino() == mb.ino()
    }
    #[cfg(not(unix))]
    {
        ma.len() == mb.len() && a == b
    }
}

/// Atomically hardlink a video file to `desired_target` (appending `version_tag` or a short hash
/// suffix on multi-version collisions so existing files are never overwritten), and hardlink
/// matching companion subtitles alongside it.
pub fn hardlink_media_file(
    source: &Path,
    desired_target: &Path,
    version_tag: Option<&str>,
) -> AppResult<HardlinkOutcome> {
    if !source.is_file() {
        return Err(AppError::BadRequest(format!(
            "source media path is not a file: {}",
            source.display()
        )));
    }

    let target_parent = desired_target.parent().ok_or_else(|| {
        AppError::BadRequest(format!(
            "target path has no parent directory: {}",
            desired_target.display()
        ))
    })?;

    // Strict same-device pre-check BEFORE creating directories
    ensure_same_filesystem(source, target_parent)?;

    fs::create_dir_all(target_parent).map_err(|e| {
        AppError::Internal(anyhow::anyhow!(
            "failed to create target directory '{}': {e}",
            target_parent.display()
        ))
    })?;

    // Re-check after directory creation in case of nested bind mounts
    ensure_same_filesystem(source, target_parent)?;

    let (final_target, already_linked) =
        link_with_collision_suffix(source, desired_target, version_tag)?;

    let subtitles = hardlink_companion_subtitles(source, &final_target)?;

    Ok(HardlinkOutcome {
        target_path: final_target,
        already_linked,
        subtitles,
    })
}

fn link_with_collision_suffix(
    source: &Path,
    desired_target: &Path,
    version_tag: Option<&str>,
) -> AppResult<(PathBuf, bool)> {
    let mut candidates = Vec::with_capacity(6);
    candidates.push(desired_target.to_path_buf());

    let clean_tag = version_tag
        .map(sanitize_filename_component)
        .filter(|s| !s.is_empty() && s != "Unknown");

    if let Some(ref tag) = clean_tag {
        candidates.push(append_stem_suffix(desired_target, &format!("-{tag}")));
    }

    let short_hash = short_source_hash(source);
    candidates.push(append_stem_suffix(desired_target, &format!("-{short_hash}")));

    for idx in 2..=10 {
        candidates.push(append_stem_suffix(desired_target, &format!("-v{idx}")));
    }

    for candidate in candidates {
        if candidate.exists() {
            if is_same_inode(source, &candidate) {
                return Ok((candidate, true));
            }
            continue;
        }

        match fs::hard_link(source, &candidate) {
            Ok(()) => return Ok((candidate, false)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                if is_same_inode(source, &candidate) {
                    return Ok((candidate, true));
                }
                continue;
            }
            Err(err) if is_cross_device_error(&err) => {
                return Err(AppError::BadRequest(format!(
                    "cross-device hardlink failed (EXDEV) linking '{}' -> '{}'. Ensure downloads and media share one host filesystem and Docker mount root (e.g. /data).",
                    source.display(),
                    candidate.display()
                )));
            }
            Err(err) => {
                return Err(AppError::Internal(anyhow::anyhow!(
                    "failed to hardlink '{}' -> '{}': {err}",
                    source.display(),
                    candidate.display()
                )));
            }
        }
    }

    Err(AppError::Conflict(format!(
        "exhausted multi-version suffixes for target '{}'",
        desired_target.display()
    )))
}

fn append_stem_suffix(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let ext = path.extension().and_then(|e| e.to_str());
    let file_name = match ext {
        Some(e) if !e.is_empty() => format!("{stem}{suffix}.{e}"),
        _ => format!("{stem}{suffix}"),
    };
    path.with_file_name(file_name)
}

fn short_source_hash(source: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source.to_string_lossy().as_bytes());
    if let Ok(meta) = fs::metadata(source) {
        hasher.update(meta.len().to_le_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            hasher.update(meta.ino().to_le_bytes());
        }
    }
    let digest = hex::encode(hasher.finalize());
    digest[..6].to_string()
}

fn is_cross_device_error(err: &std::io::Error) -> bool {
    if err.kind() == ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(18) // EXDEV on Linux/Unix
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Find and hardlink companion subtitles matching `source_video`'s stem (including language
/// suffixes like `.chs`, `.cht`, `.zh`, `.zh-Hans`, `.eng`, `.default`, `.forced`) next to
/// `target_video`.
pub fn hardlink_companion_subtitles(
    source_video: &Path,
    target_video: &Path,
) -> AppResult<Vec<SubtitleLink>> {
    let Some(source_dir) = source_video.parent() else {
        return Ok(Vec::new());
    };
    let Some(target_dir) = target_video.parent() else {
        return Ok(Vec::new());
    };
    let Some(source_stem) = source_video.file_stem().and_then(|s| s.to_str()) else {
        return Ok(Vec::new());
    };
    let Some(target_stem) = target_video.file_stem().and_then(|s| s.to_str()) else {
        return Ok(Vec::new());
    };

    let mut search_dirs = vec![source_dir.to_path_buf()];
    for sub_dir_name in ["Subs", "subs", "Subtitles", "subtitles"] {
        let candidate = source_dir.join(sub_dir_name);
        if candidate.is_dir() {
            search_dirs.push(candidate);
        }
    }

    let source_stem_lower = source_stem.to_ascii_lowercase();
    let mut linked = Vec::new();

    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };

        for entry in entries.flatten() {
            let sub_path = entry.path();
            if !sub_path.is_file() || !is_subtitle_file(&sub_path) {
                continue;
            }
            let Some(sub_stem) = sub_path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(sub_ext) = sub_path.extension().and_then(|e| e.to_str()) else {
                continue;
            };

            let Some(lang_suffix) = extract_companion_suffix(sub_stem, &source_stem_lower) else {
                continue;
            };

            let target_sub_name = format!(
                "{target_stem}{lang_suffix}.{}",
                sub_ext.to_ascii_lowercase()
            );
            let target_sub_path = target_dir.join(target_sub_name);

            if target_sub_path.exists() {
                if is_same_inode(&sub_path, &target_sub_path) {
                    linked.push(SubtitleLink {
                        source_path: sub_path,
                        target_path: target_sub_path,
                        already_linked: true,
                    });
                }
                continue;
            }

            if let Err(err) = fs::hard_link(&sub_path, &target_sub_path) {
                tracing::warn!(
                    source = %sub_path.display(),
                    target = %target_sub_path.display(),
                    error = %err,
                    "Failed to hardlink companion subtitle"
                );
                continue;
            }

            linked.push(SubtitleLink {
                source_path: sub_path,
                target_path: target_sub_path,
                already_linked: false,
            });
        }
    }

    linked.sort_by(|a, b| a.target_path.cmp(&b.target_path));
    Ok(linked)
}

/// If `sub_stem` matches `video_stem_lower` exactly or starts with it followed by `.`, `_`, or `-`,
/// return the preserved suffix (e.g. `".chs"`, `".zh-Hans"`, `".eng"`, or `""`).
fn extract_companion_suffix(sub_stem: &str, video_stem_lower: &str) -> Option<String> {
    let sub_lower = sub_stem.to_ascii_lowercase();
    if sub_lower == video_stem_lower {
        return Some(String::new());
    }

    if !sub_lower.starts_with(video_stem_lower) {
        return None;
    }

    let rest = &sub_stem[video_stem_lower.len()..];
    let first = rest.chars().next()?;
    if matches!(first, '.' | '_' | '-') {
        // Normalize separator to leading dot for clean Emby/Plex subtitle language tags
        let cleaned = rest.trim_start_matches(['.', '_', '-']);
        if cleaned.is_empty() {
            Some(String::new())
        } else {
            Some(format!(".{}", sanitize_filename_component(cleaned)))
        }
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardlink_creates_same_inode_handles_collision_and_follows_subtitles() {
        let dir = tempfile::tempdir().unwrap();
        let dl_dir = dir.path().join("downloads").join("Inception.2010");
        let media_dir = dir.path().join("media").join("Movies");
        fs::create_dir_all(&dl_dir).unwrap();
        fs::create_dir_all(&media_dir).unwrap();

        let src_v1 = dl_dir.join("Inception.2010.2160p.REMUX-WiKi.mkv");
        let src_sub_chs = dl_dir.join("Inception.2010.2160p.REMUX-WiKi.chs.ass");
        let src_sub_eng = dl_dir.join("Inception.2010.2160p.REMUX-WiKi.eng.srt");
        let unrelated_sub = dl_dir.join("OtherMovie.chs.srt");
        let sample_file = dl_dir.join("Inception.2010-sample.mkv");

        fs::write(&src_v1, b"video-bytes-v1").unwrap();
        fs::write(&src_sub_chs, b"chs-sub").unwrap();
        fs::write(&src_sub_eng, b"eng-sub").unwrap();
        fs::write(&unrelated_sub, b"unrelated").unwrap();
        fs::write(&sample_file, b"tiny-sample").unwrap();

        // Video scanner ignores sample clip
        let videos = scan_video_files(&dl_dir).unwrap();
        assert_eq!(videos, vec![src_v1.clone()]);

        let target = media_dir
            .join("Inception (2010) [tmdbid=27205]")
            .join("Inception (2010) - 2160p.mkv");

        let outcome = hardlink_media_file(&src_v1, &target, Some("WiKi")).unwrap();
        assert_eq!(outcome.target_path, target);
        assert!(!outcome.already_linked);
        assert!(is_same_inode(&src_v1, &target));
        assert_eq!(outcome.subtitles.len(), 2);
        assert!(
            target
                .with_file_name("Inception (2010) - 2160p.chs.ass")
                .exists()
        );
        assert!(
            target
                .with_file_name("Inception (2010) - 2160p.eng.srt")
                .exists()
        );
        assert!(
            !target
                .with_file_name("OtherMovie.chs.srt")
                .exists()
        );

        // Idempotent re-run on same source detects existing inode
        let again = hardlink_media_file(&src_v1, &target, Some("WiKi")).unwrap();
        assert!(again.already_linked);
        assert_eq!(again.target_path, target);

        // Second distinct release targeting same path gets -FRDS version suffix without clobbering
        let src_v2 = dl_dir.join("Inception.2010.2160p.BluRay-FRDS.mkv");
        fs::write(&src_v2, b"video-bytes-v2").unwrap();
        let outcome_v2 = hardlink_media_file(&src_v2, &target, Some("FRDS")).unwrap();
        assert_eq!(
            outcome_v2.target_path,
            media_dir
                .join("Inception (2010) [tmdbid=27205]")
                .join("Inception (2010) - 2160p-FRDS.mkv")
        );
        assert!(is_same_inode(&src_v2, &outcome_v2.target_path));
        assert!(is_same_inode(&src_v1, &target));
    }

    #[test]
    fn companion_suffix_matching() {
        assert_eq!(
            extract_companion_suffix("Show.S01E01", "show.s01e01"),
            Some(String::new())
        );
        assert_eq!(
            extract_companion_suffix("Show.S01E01.chs", "show.s01e01"),
            Some(".chs".to_string())
        );
        assert_eq!(
            extract_companion_suffix("Show.S01E01.zh-Hans", "show.s01e01"),
            Some(".zh-Hans".to_string())
        );
        // Must NOT match episode 10 when scanning episode 1
        assert_eq!(
            extract_companion_suffix("Show.S01E010.chs", "show.s01e01"),
            None
        );
    }

    #[test]
    fn follows_subtitles_in_subs_subdir_and_rejects_missing_source() {
        let dir = tempfile::tempdir().unwrap();
        let dl_dir = dir.path().join("downloads").join("Show.S01");
        let subs_dir = dl_dir.join("Subs");
        let tv_dir = dir.path().join("media").join("TV");
        fs::create_dir_all(&subs_dir).unwrap();
        fs::create_dir_all(&tv_dir).unwrap();

        let ep = dl_dir.join("Show.S01E01.1080p.mkv");
        let sub = subs_dir.join("Show.S01E01.1080p.zh-Hans.srt");
        fs::write(&ep, b"ep1-bytes").unwrap();
        fs::write(&sub, b"zh-sub-bytes").unwrap();

        let target = tv_dir
            .join("Show (2024) [tmdbid=1]")
            .join("Season 01")
            .join("Show - S01E01 - 1080p.mkv");

        let outcome = hardlink_media_file(&ep, &target, None).unwrap();
        assert_eq!(outcome.subtitles.len(), 1);
        assert!(
            target
                .with_file_name("Show - S01E01 - 1080p.zh-Hans.srt")
                .exists()
        );

        let missing = dl_dir.join("DoesNotExist.mkv");
        assert!(hardlink_media_file(&missing, &target, None).is_err());
    }
}
