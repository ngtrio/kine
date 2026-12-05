use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

/// Values available when rendering movie / TV naming templates.
#[derive(Debug, Clone, Default)]
pub struct TemplateContext {
    pub title: String,
    pub year: Option<u16>,
    pub tmdb_id: i64,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub resolution: Option<String>,
    pub group: Option<String>,
    pub ext: String,
}

/// Sanitize a single filename or directory component for cross-platform NAS safety.
/// Strips path separators, illegal filesystem characters, control chars, and path traversal tokens.
pub fn sanitize_filename_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '/' | '\\' | '*' | '?' | '"' | '<' | '>' | '|' => out.push(' '),
            ':' => out.push_str(" - "),
            _ => out.push(ch),
        }
    }

    // Collapse repeated spaces and trim whitespace/dots at edges
    let collapsed: String = out
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == ' ' || c == '.');

    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "Unknown".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Render a movie target path under `movies_dir` using `template`.
pub fn render_movie_path(
    movies_dir: &Path,
    template: &str,
    ctx: &TemplateContext,
) -> AppResult<PathBuf> {
    let cleaned = strip_root_prefix_placeholder(template, "{movies_dir}");
    let rel = render_relative_path(&cleaned, ctx)?;
    Ok(movies_dir.join(rel))
}

/// Render a TV episode target path under `tv_dir` using `template`.
pub fn render_tv_path(
    tv_dir: &Path,
    template: &str,
    ctx: &TemplateContext,
) -> AppResult<PathBuf> {
    let cleaned = strip_root_prefix_placeholder(template, "{tv_dir}");
    let rel = render_relative_path(&cleaned, ctx)?;
    Ok(tv_dir.join(rel))
}

/// Render a relative `PathBuf` from a placeholder template containing `/` path separators.
/// Supported placeholders: `{title}`, `{year}`, `{tmdb_id}`, `{season}`, `{season:02}` (or `:0N`),
/// `{episode}`, `{episode:02}` (or `:0N`), `{resolution}`, `{group}`, `{ext}`.
pub fn render_relative_path(template: &str, ctx: &TemplateContext) -> AppResult<PathBuf> {
    let normalized = template.trim().replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::BadRequest(
            "naming template cannot be empty".to_string(),
        ));
    }

    let safe_title = sanitize_filename_component(&ctx.title);
    let safe_res = ctx
        .resolution
        .as_deref()
        .map(sanitize_filename_component)
        .filter(|s| s != "Unknown");
    let safe_group = ctx
        .group
        .as_deref()
        .map(sanitize_filename_component)
        .filter(|s| s != "Unknown");
    let safe_ext = ctx
        .ext
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();

    let mut path = PathBuf::new();
    let segments: Vec<&str> = trimmed
        .split('/')
        .filter(|seg| !seg.is_empty())
        .collect();

    if segments.is_empty() {
        return Err(AppError::BadRequest(
            "naming template produced no path segments".to_string(),
        ));
    }

    let last_idx = segments.len() - 1;
    for (idx, seg) in segments.iter().enumerate() {
        let substituted = substitute_placeholders(
            seg,
            &safe_title,
            ctx.year,
            ctx.tmdb_id,
            ctx.season,
            ctx.episode,
            safe_res.as_deref(),
            safe_group.as_deref(),
            &safe_ext,
        )?;

        let cleaned_seg = cleanup_segment(&substituted, idx == last_idx, &safe_ext);
        let sanitized = sanitize_filename_component(&cleaned_seg);
        if sanitized == "." || sanitized == ".." {
            return Err(AppError::BadRequest(
                "naming template produced unsafe path traversal segment".to_string(),
            ));
        }
        path.push(sanitized);
    }

    Ok(path)
}

fn strip_root_prefix_placeholder(template: &str, placeholder: &str) -> String {
    let trimmed = template.trim();
    if let Some(rest) = trimmed.strip_prefix(placeholder) {
        rest.trim_start_matches(['/', '\\']).to_string()
    } else {
        trimmed.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn substitute_placeholders(
    segment: &str,
    title: &str,
    year: Option<u16>,
    tmdb_id: i64,
    season: Option<u32>,
    episode: Option<u32>,
    resolution: Option<&str>,
    group: Option<&str>,
    ext: &str,
) -> AppResult<String> {
    let mut out = String::with_capacity(segment.len() + 32);
    let chars: Vec<char> = segment.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '{'
            && let Some(close_rel) = chars[i + 1..].iter().position(|&c| c == '}')
        {
            let close_idx = i + 1 + close_rel;
            let token: String = chars[i + 1..close_idx].iter().collect();
            let replacement = resolve_token(
                token.trim(),
                title,
                year,
                tmdb_id,
                season,
                episode,
                resolution,
                group,
                ext,
            );
            match replacement {
                Some(val) => out.push_str(&val),
                None => {
                    // Preserve unknown tokens literally (sanitized later) instead of crashing
                    out.push('{');
                    out.push_str(&token);
                    out.push('}');
                }
            }
            i = close_idx + 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn resolve_token(
    token: &str,
    title: &str,
    year: Option<u16>,
    tmdb_id: i64,
    season: Option<u32>,
    episode: Option<u32>,
    resolution: Option<&str>,
    group: Option<&str>,
    ext: &str,
) -> Option<String> {
    if let Some((name, fmt)) = token.split_once(':') {
        let width = fmt
            .strip_prefix('0')
            .and_then(|w| w.parse::<usize>().ok())
            .or_else(|| fmt.parse::<usize>().ok())?;
        return match name {
            "season" => Some(
                season
                    .map(|s| format!("{s:0width$}"))
                    .unwrap_or_default(),
            ),
            "episode" => Some(
                episode
                    .map(|e| format!("{e:0width$}"))
                    .unwrap_or_default(),
            ),
            _ => None,
        };
    }

    match token {
        "title" => Some(title.to_string()),
        "year" => Some(year.map(|y| y.to_string()).unwrap_or_default()),
        "tmdb_id" => Some(tmdb_id.to_string()),
        "season" => Some(season.map(|s| s.to_string()).unwrap_or_default()),
        "episode" => Some(episode.map(|e| e.to_string()).unwrap_or_default()),
        "resolution" => Some(resolution.unwrap_or_default().to_string()),
        "group" => Some(group.unwrap_or_default().to_string()),
        "ext" => Some(ext.to_string()),
        _ => None,
    }
}

/// Remove empty brackets/parens and dangling separators left behind when optional tokens
/// like `{year}`, `{resolution}`, or `{group}` are empty.
fn cleanup_segment(segment: &str, is_filename: bool, ext: &str) -> String {
    let (stem_part, ext_suffix) = if is_filename && !ext.is_empty() {
        let dotted = format!(".{ext}");
        if let Some(stripped) = segment.strip_suffix(&dotted) {
            (stripped, Some(dotted))
        } else {
            (segment, None)
        }
    } else {
        (segment, None)
    };

    let mut s = stem_part
        .replace("()", "")
        .replace("[]", "")
        .replace("( )", "")
        .replace("[ ]", "");

    // Collapse repeated spaces first
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");

    // Collapse duplicate/dangling " - " separators
    loop {
        let next = s
            .replace(" - - ", " - ")
            .replace(" -  - ", " - ")
            .replace("  ", " ");
        if next == s {
            break;
        }
        s = next;
    }

    let trimmed = s.trim_matches(|c: char| c == ' ' || c == '-' || c == '_');
    let base = if trimmed.is_empty() { "Unknown" } else { trimmed };

    match ext_suffix {
        Some(suffix) => format!("{base}{suffix}"),
        None => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{DEFAULT_MOVIE_TEMPLATE, DEFAULT_TV_TEMPLATE};

    #[test]
    fn renders_default_movie_and_tv_templates() {
        let movie_ctx = TemplateContext {
            title: "Inception".to_string(),
            year: Some(2010),
            tmdb_id: 27205,
            season: None,
            episode: None,
            resolution: Some("2160p".to_string()),
            group: Some("WiKi".to_string()),
            ext: "mkv".to_string(),
        };

        let movie_path =
            render_movie_path(Path::new("/data/media/Movies"), DEFAULT_MOVIE_TEMPLATE, &movie_ctx)
                .unwrap();
        assert_eq!(
            movie_path,
            PathBuf::from(
                "/data/media/Movies/Inception (2010) [tmdbid=27205]/Inception (2010) - 2160p.mkv"
            )
        );

        let tv_ctx = TemplateContext {
            title: "Breaking Bad".to_string(),
            year: Some(2008),
            tmdb_id: 1396,
            season: Some(1),
            episode: Some(3),
            resolution: Some("1080p".to_string()),
            group: Some("FRDS".to_string()),
            ext: ".MKV".to_string(),
        };

        let tv_path =
            render_tv_path(Path::new("/data/media/TV"), DEFAULT_TV_TEMPLATE, &tv_ctx).unwrap();
        assert_eq!(
            tv_path,
            PathBuf::from(
                "/data/media/TV/Breaking Bad (2008) [tmdbid=1396]/Season 01/Breaking Bad - S01E03 - 1080p.mkv"
            )
        );
    }

    #[test]
    fn sanitizes_illegal_chars_and_cleans_missing_optionals() {
        let ctx = TemplateContext {
            title: "Spider-Man: No Way Home / Special?".to_string(),
            year: None,
            tmdb_id: 634649,
            season: None,
            episode: None,
            resolution: None,
            group: None,
            ext: "mkv".to_string(),
        };

        let path = render_movie_path(
            Path::new("/data/media/Movies"),
            "{movies_dir}/{title} ({year}) [tmdbid={tmdb_id}]/{title} ({year}) - {resolution}.{ext}",
            &ctx,
        )
        .unwrap();

        assert_eq!(
            path,
            PathBuf::from(
                "/data/media/Movies/Spider-Man - No Way Home Special [tmdbid=634649]/Spider-Man - No Way Home Special.mkv"
            )
        );
    }

    #[test]
    fn supports_group_and_custom_padding() {
        let ctx = TemplateContext {
            title: "三体".to_string(),
            year: Some(2023),
            tmdb_id: 218075,
            season: Some(1),
            episode: Some(7),
            resolution: Some("2160p".to_string()),
            group: Some("OurTV".to_string()),
            ext: "mp4".to_string(),
        };

        let path = render_tv_path(
            Path::new("/data/media/TV"),
            "{title} [tmdbid={tmdb_id}]/S{season:02}/{title}.S{season:02}E{episode:03}.{resolution}-{group}.{ext}",
            &ctx,
        )
        .unwrap();

        assert_eq!(
            path,
            PathBuf::from("/data/media/TV/三体 [tmdbid=218075]/S01/三体.S01E007.2160p-OurTV.mp4")
        );
    }
}
