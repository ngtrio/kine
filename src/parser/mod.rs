//! Pure-Rust movie & TV torrent/filename parser with zero DB or HTTP dependencies.
//!
//! Designed for domestic PT naming conventions (HDS, WiKi, FRDS, CMCT, CHD, OurBits,
//! OurTV, PTer, MTeam, ADWeb, HHWEB, etc.) as well as international scene/P2P releases.

use std::sync::OnceLock;

use regex::Regex;

use crate::domain::{MediaType, ParsedMedia};

/// Parse a single torrent title or media filename into structured metadata.
pub fn parse_title(raw: &str) -> ParsedMedia {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParsedMedia::default();
    }

    // 1. Strip known media/subtitle file extension (e.g. `.mkv`, `.mp4`, `.ts`)
    let without_ext = strip_media_extension(trimmed);

    // 2. Capture leading bracketed group if present (e.g. `[HDS] Spirited Away (2001)...`)
    let (leading_group, working) = extract_leading_bracket_group(without_ext);

    // 3. Extract release group from trailing `-Group` (or `-Group@Site`), recording cutoff
    let (trailing_group, group_cutoff) = extract_trailing_group(working);
    let release_group = trailing_group.or(leading_group);

    let mut cutoff = group_cutoff.unwrap_or(working.len());

    // 4. Extract season & episodes (English S01E01 / S01E01-E06 / S01 / Season 1 / 1x02,
    //    and Chinese 第X季第X集 / 第X-Y集 / 全X集)
    let se = extract_season_episodes(working);
    if let Some(pos) = se.first_pos {
        cutoff = cutoff.min(pos);
    }

    // 5. Extract technical features & track earliest tech position for clean title boundary
    let (resolution, res_pos) = extract_resolution(working);
    if let Some(pos) = res_pos {
        cutoff = cutoff.min(pos);
    }

    let (source, src_pos) = extract_source(working);
    if let Some(pos) = src_pos {
        cutoff = cutoff.min(pos);
    }

    let (video_codec, codec_pos) = extract_video_codec(working);
    if let Some(pos) = codec_pos {
        cutoff = cutoff.min(pos);
    }

    let (hdr, hdr_pos) = extract_hdr(working);
    if let Some(pos) = hdr_pos {
        cutoff = cutoff.min(pos);
    }

    let (audio, audio_pos) = extract_audio(working);
    if let Some(pos) = audio_pos {
        cutoff = cutoff.min(pos);
    }

    if let Some(pos) = find_first_aux_marker(working) {
        cutoff = cutoff.min(pos);
    }

    // 6. Extract release year. Prefer the last valid year before tech tags (so titles like
    //    "Blade Runner 2049 2017" keep 2049 in the title), and fall back to a year after
    //    season/episode markers (e.g. "三体.Three-Body.S01E01-E30.2023.2160p").
    let year_search_end = group_cutoff.unwrap_or(working.len());
    let (year, year_pos) = extract_year(working, cutoff, year_search_end);
    if let Some(pos) = year_pos {
        cutoff = cutoff.min(pos);
    }

    // 7. Extract and split clean title (supporting dual CN/EN titles)
    let raw_title_slice = &working[..cutoff.min(working.len())];
    let (title, original_title) = extract_clean_titles(raw_title_slice);

    // 8. Determine media_type
    let media_type = if se.is_tv {
        Some(MediaType::Tv)
    } else if !title.is_empty()
        && (year.is_some()
            || resolution.is_some()
            || source.is_some()
            || video_codec.is_some()
            || release_group.is_some())
    {
        Some(MediaType::Movie)
    } else {
        None
    };

    // 9. Detect Chinese subtitle / audio cues
    let has_chinese_sub = detect_chinese_sub(trimmed);

    ParsedMedia {
        title,
        original_title,
        year,
        media_type,
        season: se.season,
        season_end: se.season_end,
        episodes: se.episodes,
        resolution,
        source,
        video_codec,
        hdr,
        audio,
        release_group,
        has_chinese_sub,
    }
}

/// Parse a PT torrent using both main `title` and Chinese `subtitle`.
///
/// Combines technical metadata from the main title with Chinese title extraction,
/// Chinese subtitle detection, and fallback season/episode/year cues from the subtitle.
pub fn parse_torrent(title: &str, subtitle: &str) -> ParsedMedia {
    let mut parsed = parse_title(title);
    let sub_trimmed = subtitle.trim();
    if sub_trimmed.is_empty() {
        return parsed;
    }

    // Combine Chinese subtitle detection across both title and subtitle
    if !parsed.has_chinese_sub && detect_chinese_sub(sub_trimmed) {
        parsed.has_chinese_sub = true;
    }

    // Backfill season / episodes from subtitle if missing in main title
    let sub_se = extract_season_episodes(sub_trimmed);
    if sub_se.is_tv {
        parsed.media_type = Some(MediaType::Tv);
        if parsed.season.is_none() && sub_se.season.is_some() {
            parsed.season = sub_se.season;
            parsed.season_end = sub_se.season_end;
        } else if parsed.season_end.is_none()
            && sub_se.season.is_some()
            && sub_se.season == parsed.season
            && sub_se.season_end.is_some()
        {
            parsed.season_end = sub_se.season_end;
        }
        if parsed.episodes.is_empty() && !sub_se.episodes.is_empty() {
            parsed.episodes = sub_se.episodes;
        }
    }

    // Backfill year from subtitle if missing in main title
    if parsed.year.is_none() {
        let (sub_year, _) = extract_year(sub_trimmed, sub_trimmed.len(), sub_trimmed.len());
        parsed.year = sub_year;
    }

    // Backfill technical tags if main title was sparse (e.g. pure Chinese title)
    if parsed.resolution.is_none() {
        parsed.resolution = extract_resolution(sub_trimmed).0;
    }
    if parsed.source.is_none() {
        parsed.source = extract_source(sub_trimmed).0;
    }
    if parsed.hdr.is_none() {
        parsed.hdr = extract_hdr(sub_trimmed).0;
    }
    if parsed.audio.is_none() {
        parsed.audio = extract_audio(sub_trimmed).0;
    }

    // Extract Chinese display title from subtitle when main title has no CJK characters
    if !contains_cjk(&parsed.title)
        && let Some(cn_title) = extract_cn_title_from_subtitle(sub_trimmed)
        && !parsed.title.is_empty()
    {
        let en_title = std::mem::replace(&mut parsed.title, cn_title);
        if parsed.original_title.is_none() {
            parsed.original_title = Some(en_title);
        }
    }

    parsed
}

/// Returns true if the parsed media looks like a complete season pack (TV with a season
/// number or complete-season keyword, and no individual episode numbers).
pub fn is_season_pack(raw_title: &str, parsed: &ParsedMedia) -> bool {
    if parsed.media_type != Some(MediaType::Tv) {
        return false;
    }
    if !parsed.episodes.is_empty() {
        return false;
    }
    if parsed.season.is_some() {
        return true;
    }
    re_complete_pack().is_match(raw_title)
}

/// Extract an unambiguous single season number from a directory name
/// (e.g. `Season 02`, `S02`, `第2季`). Returns `None` for multi-season folders like `S01-S03`.
pub fn extract_season_from_folder(dir_name: &str) -> Option<u32> {
    let trimmed = dir_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let se = extract_season_episodes(trimmed);
    let start = se.season?;
    if se.season_end.is_some_and(|end| end > start) {
        return None;
    }
    Some(start)
}

/// Compute normalized title similarity in `[0.0, 1.0]` for TMDB candidate matching.
pub fn title_similarity(a: &str, b: &str) -> f64 {
    let norm_a = normalize_for_similarity(a);
    let norm_b = normalize_for_similarity(b);
    if norm_a.is_empty() || norm_b.is_empty() {
        return 0.0;
    }
    if norm_a == norm_b {
        return 1.0;
    }

    let chars_a: Vec<char> = norm_a.chars().collect();
    let chars_b: Vec<char> = norm_b.chars().collect();
    let max_len = chars_a.len().max(chars_b.len()) as f64;
    let dist = levenshtein(&chars_a, &chars_b) as f64;
    let lev_sim = (1.0 - dist / max_len).clamp(0.0, 1.0);

    // Containment bonus for exact prefix/substring match (e.g. "沙丘2" vs "沙丘2：第二部")
    let contain_sim = if norm_a.contains(&norm_b) || norm_b.contains(&norm_a) {
        let min_len = chars_a.len().min(chars_b.len()) as f64;
        (min_len / max_len).clamp(0.0, 1.0)
    } else {
        0.0
    };

    lev_sim.max(contain_sim)
}

// ============================================================================
// Internal extraction helpers
// ============================================================================

struct SeasonEpisodeMatch {
    is_tv: bool,
    season: Option<u32>,
    season_end: Option<u32>,
    episodes: Vec<u32>,
    first_pos: Option<usize>,
}

fn strip_media_extension(s: &str) -> &str {
    static EXT_RE: OnceLock<Regex> = OnceLock::new();
    let re = EXT_RE.get_or_init(|| {
        Regex::new(r"(?i)\.(?:mkv|mp4|ts|m2ts|avi|mov|wmv|flv|webm|rmvb|iso|srt|ass|ssa|sup)$")
            .unwrap()
    });
    if let Some(m) = re.find(s) {
        &s[..m.start()]
    } else {
        s
    }
}

fn extract_leading_bracket_group(s: &str) -> (Option<String>, &str) {
    static LEADING_RE: OnceLock<Regex> = OnceLock::new();
    let re = LEADING_RE.get_or_init(|| Regex::new(r"^[\[【]([^\]】]{2,24})[\]】]\s*").unwrap());
    if let Some(caps) = re.captures(s) {
        let full = caps.get(0).unwrap();
        let inner = caps.get(1).unwrap().as_str().trim();
        let rest = &s[full.end()..];
        // Don't strip if nothing meaningful follows
        if rest.trim().is_empty() {
            return (None, s);
        }
        // Only treat inner as a release group if it's ASCII group-like and not a year/res/tag
        if is_valid_group_token(inner) && !re_year_only().is_match(inner) {
            return (Some(inner.to_string()), rest);
        }
        // Strip non-group leading noise tags like `[4K]` or `[中字]` from title boundary?
        // Actually keep `s` when inner is tech tag so resolution/sub extractors still see it,
        // and clean brackets in title extraction instead.
    }
    (None, s)
}

fn extract_trailing_group(s: &str) -> (Option<String>, Option<usize>) {
    // Strip trailing bracketed tag like `[Public]` or `(1)` only for matching group suffix
    let trimmed = s.trim_end();
    static TRAILING_RE: OnceLock<Regex> = OnceLock::new();
    let re = TRAILING_RE.get_or_init(|| {
        Regex::new(r"-([A-Za-z][A-Za-z0-9_]{1,20}(?:@[A-Za-z0-9_]{2,20})?)(?:\s*[\[【][^\]】]+[\]】])?$")
            .unwrap()
    });

    let Some(caps) = re.captures(trimmed) else {
        return (None, None);
    };
    let full = caps.get(0).unwrap();
    let candidate = caps.get(1).unwrap().as_str();
    let prefix = &trimmed[..full.start()];

    // Must not steal hyphenated title words when there are no tech/year/season markers before `-`
    if !is_valid_group_token(candidate) {
        return (None, None);
    }

    // Check that something before `-Group` looks like tech tags, a year, season/ep, or delimiter
    let has_metadata_before = extract_resolution(prefix).0.is_some()
        || extract_source(prefix).0.is_some()
        || extract_video_codec(prefix).0.is_some()
        || extract_audio(prefix).0.is_some()
        || extract_hdr(prefix).0.is_some()
        || extract_season_episodes(prefix).is_tv
        || re_any_year().is_match(prefix)
        || is_known_pt_group(candidate);

    if !has_metadata_before {
        return (None, None);
    }

    (Some(candidate.to_string()), Some(full.start()))
}

fn is_valid_group_token(tok: &str) -> bool {
    let base = tok.split('@').next().unwrap_or(tok);
    if base.len() < 2 || base.len() > 24 {
        return false;
    }
    if !base.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    let upper = base.to_ascii_uppercase();
    // Reject episode tokens like E06, EP12, S02
    if re_ep_or_season_token().is_match(&upper) {
        return false;
    }
    !matches!(
        upper.as_str(),
        "DL" | "HD"
            | "MA"
            | "RAY"
            | "BLURAY"
            | "RIP"
            | "WEB"
            | "WEBRIP"
            | "WEBDL"
            | "HDR"
            | "HDR10"
            | "DV"
            | "DOVI"
            | "HLG"
            | "ATMOS"
            | "AC3"
            | "AAC"
            | "DTS"
            | "DDP"
            | "FLAC"
            | "LPCM"
            | "TRUEHD"
            | "HEVC"
            | "AVC"
            | "AV1"
            | "X264"
            | "X265"
            | "H264"
            | "H265"
            | "10BIT"
            | "8BIT"
            | "REMUX"
            | "PROPER"
            | "REPACK"
            | "INTERNAL"
            | "COMPLETE"
            | "UNCUT"
            | "EXTENDED"
            | "UNRATED"
            | "IMAX"
            | "2160P"
            | "1080P"
            | "1080I"
            | "720P"
            | "576P"
            | "480P"
            | "4K"
            | "UHD"
            | "CHD_NOOP"
            | "CHS"
            | "CHT"
            | "SUB"
            | "SUBS"
            | "ENG"
            | "JPN"
            | "KOR"
            | "AUDIO"
            | "2AUDIO"
            | "3AUDIO"
            | "60FPS"
            | "HQ"
    )
}

fn is_known_pt_group(tok: &str) -> bool {
    let parts = tok.split('@');
    for part in parts {
        let lower = part.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "wiki"
                | "frds"
                | "cmct"
                | "cmctv"
                | "chd"
                | "chdbits"
                | "chdweb"
                | "chdpad"
                | "hds"
                | "hdsky"
                | "hdsweb"
                | "hdspad"
                | "hdhome"
                | "hdh"
                | "hdhweb"
                | "ourbits"
                | "ourtv"
                | "ourpad"
                | "pter"
                | "pterweb"
                | "ptertv"
                | "mteam"
                | "adweb"
                | "audies"
                | "hhweb"
                | "hdc"
                | "hdchina"
                | "ttg"
                | "ngb"
                | "doa"
                | "arin"
                | "exren"
                | "pigohd"
                | "pigoweb"
                | "pigonf"
                | "pigoad"
                | "ntb"
                | "flux"
                | "framestor"
                | "ctrlhd"
                | "don"
                | "ebe"
                | "beast"
                | "hdtv"
                | "ubits"
                | "zmweb"
                | "dream"
                | "pterdiy"
        ) {
            return true;
        }
    }
    false
}

fn extract_season_episodes(s: &str) -> SeasonEpisodeMatch {
    let mut is_tv = false;
    let mut season: Option<u32> = None;
    let mut season_end: Option<u32> = None;
    let mut episodes: Vec<u32> = Vec::new();
    let mut first_pos: Option<usize> = None;

    let mut record_pos = |pos: usize| {
        first_pos = Some(match first_pos {
            Some(prev) => prev.min(pos),
            None => pos,
        });
    };

    // Pattern 1: S01E01-E06 / S01E01-06 / S01E01~E06 / S01E01E02E03 / S01E01
    static SE_FULL_RE: OnceLock<Regex> = OnceLock::new();
    let re_se = SE_FULL_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._\-\[\(【])S(\d{1,2})\s*E(\d{1,4})(?:(?:\s*[-~–—]\s*E?(\d{1,4}))|((?:E\d{1,4})+))?(?:$|[\s._\-\]\)】])").unwrap()
    });
    if let Some(caps) = re_se.captures(s) {
        is_tv = true;
        let full = caps.get(0).unwrap();
        let s_match = caps.get(1).unwrap();
        // Start cutoff at the 'S' character itself (skip leading delimiter)
        let s_byte = s_match.start().saturating_sub(1);
        record_pos(s_byte.max(full.start()));

        if let Ok(sn) = s_match.as_str().parse::<u32>() {
            season = Some(sn);
        }
        if let Ok(ep_start) = caps.get(2).unwrap().as_str().parse::<u32>() {
            if let Some(end_m) = caps.get(3) {
                if let Ok(ep_end) = end_m.as_str().parse::<u32>() {
                    if ep_end >= ep_start && ep_end.saturating_sub(ep_start) <= 200 {
                        for ep in ep_start..=ep_end {
                            episodes.push(ep);
                        }
                    } else {
                        episodes.push(ep_start);
                    }
                }
            } else if let Some(multi_m) = caps.get(4) {
                episodes.push(ep_start);
                for part in multi_m.as_str().split(['E', 'e']).filter(|p| !p.is_empty()) {
                    if let Ok(ep) = part.parse::<u32>() {
                        episodes.push(ep);
                    }
                }
            } else {
                episodes.push(ep_start);
            }
        }
        return SeasonEpisodeMatch {
            is_tv,
            season,
            season_end: None,
            episodes,
            first_pos,
        };
    }

    // Pattern 2: 1x02 or 01x02-05
    static NXN_RE: OnceLock<Regex> = OnceLock::new();
    let re_nxn = NXN_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._\-\[\(])(\d{1,2})x(\d{2,3})(?:-(\d{2,3}))?(?:$|[\s._\-\]\)])")
            .unwrap()
    });
    if let Some(caps) = re_nxn.captures(s) {
        let sn = caps.get(1).unwrap().as_str().parse::<u32>().ok();
        let ep1 = caps.get(2).unwrap().as_str().parse::<u32>().ok();
        if let (Some(sn), Some(ep1)) = (sn, ep1)
            && sn <= 50
        {
            is_tv = true;
            season = Some(sn);
            record_pos(caps.get(1).unwrap().start());
            if let Some(ep2) = caps.get(3).and_then(|m| m.as_str().parse::<u32>().ok())
                && ep2 >= ep1
                && ep2 - ep1 <= 100
            {
                episodes.extend(ep1..=ep2);
            } else {
                episodes.push(ep1);
            }
            return SeasonEpisodeMatch {
                is_tv,
                season,
                season_end: None,
                episodes,
                first_pos,
            };
        }
    }

    // Pattern 3: Chinese 第X季 or 第X-Y季 / 第X季-第Y季 (with optional 第Y集 / 第Y-Z集)
    static CN_SEASON_RE: OnceLock<Regex> = OnceLock::new();
    let re_cn_s = CN_SEASON_RE.get_or_init(|| {
        Regex::new(
            r"第([0-9一二三四五六七八九十零两]{1,4})(?:季?\s*[-~–—至到]\s*第?([0-9一二三四五六七八九十零两]{1,4}))?季",
        )
        .unwrap()
    });
    if let Some(caps) = re_cn_s.captures(s) {
        let full = caps.get(0).unwrap();
        if let Some(sn) = parse_cn_or_arabic_num(caps.get(1).unwrap().as_str()) {
            is_tv = true;
            season = Some(sn);
            if let Some(end_sn) = caps
                .get(2)
                .and_then(|m| parse_cn_or_arabic_num(m.as_str()))
                && end_sn > sn
                && end_sn - sn <= 30
            {
                season_end = Some(end_sn);
            }
            record_pos(full.start());
        }
    }

    static CN_EP_RANGE_RE: OnceLock<Regex> = OnceLock::new();
    let re_cn_ep = CN_EP_RANGE_RE.get_or_init(|| {
        Regex::new(r"第([0-9一二三四五六七八九十零两]{1,4})(?:\s*[-~–—至到]\s*第?([0-9一二三四五六七八九十零两]{1,4}))?[集话話]").unwrap()
    });
    if let Some(caps) = re_cn_ep.captures(s) {
        let full = caps.get(0).unwrap();
        if let Some(ep1) = parse_cn_or_arabic_num(caps.get(1).unwrap().as_str()) {
            is_tv = true;
            record_pos(full.start());
            if let Some(ep2) = caps
                .get(2)
                .and_then(|m| parse_cn_or_arabic_num(m.as_str()))
                && ep2 >= ep1
                && ep2 - ep1 <= 200
            {
                episodes.extend(ep1..=ep2);
            } else {
                episodes.push(ep1);
            }
        }
    }

    // Pattern 4: Chinese complete pack (`全24集`, `全一季`, `全季`)
    static CN_COMPLETE_RE: OnceLock<Regex> = OnceLock::new();
    let re_cn_comp = CN_COMPLETE_RE
        .get_or_init(|| Regex::new(r"全(?:[0-9一二三四五六七八九十零两]{1,4}[集话話季]|季)").unwrap());
    if let Some(m) = re_cn_comp.find(s) {
        is_tv = true;
        record_pos(m.start());
    }

    // Pattern 5: Standalone season pack `S01`, `S01-S03`, `Complete S01`, `Season 1`, `Season 02`
    if season.is_none() {
        static SEASON_ONLY_RE: OnceLock<Regex> = OnceLock::new();
        let re_so = SEASON_ONLY_RE.get_or_init(|| {
            Regex::new(r"(?i)(?:^|[\s._\-\[\(【])(?:Complete[\s._]+)?S(\d{1,2})(?:\s*[-~–—]\s*S?(\d{1,2}))?(?:$|[\s._\-\]\)】])").unwrap()
        });
        if let Some(caps) = re_so.captures(s) {
            if let Ok(sn) = caps.get(1).unwrap().as_str().parse::<u32>() {
                is_tv = true;
                season = Some(sn);
                if let Some(end_sn) = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok())
                    && end_sn > sn
                    && end_sn - sn <= 30
                {
                    season_end = Some(end_sn);
                }
                let full = caps.get(0).unwrap();
                let start = if full.as_str().starts_with([' ', '.', '_', '-', '[', '(', '【']) {
                    let first_char_len = full.as_str().chars().next().map_or(0, char::len_utf8);
                    full.start() + first_char_len
                } else {
                    full.start()
                };
                record_pos(start);
            }
        } else {
            static SEASON_WORD_RE: OnceLock<Regex> = OnceLock::new();
            let re_sw = SEASON_WORD_RE.get_or_init(|| {
                Regex::new(r"(?i)(?:^|[\s._\-\[\(【])Seasons?[\s._]*(\d{1,2})(?:\s*[-~–—]\s*(?:Season[\s._]*)?(\d{1,2}))?(?:$|[\s._\-\]\)】])")
                    .unwrap()
            });
            if let Some(caps) = re_sw.captures(s)
                && let Ok(sn) = caps.get(1).unwrap().as_str().parse::<u32>()
            {
                is_tv = true;
                season = Some(sn);
                if let Some(end_sn) = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok())
                    && end_sn > sn
                    && end_sn - sn <= 30
                {
                    season_end = Some(end_sn);
                }
                let full = caps.get(0).unwrap();
                let first_char_len = full.as_str().chars().next().map_or(0, char::len_utf8);
                let start = if full.as_str().starts_with([' ', '.', '_', '-', '[', '(', '【']) {
                    full.start() + first_char_len
                } else {
                    full.start()
                };
                record_pos(start);
            }
        }
    }

    // Pattern 6: Standalone EP01 / EP01-EP12 / E01-E06 (without Sxx)
    if episodes.is_empty() {
        static EP_ONLY_RE: OnceLock<Regex> = OnceLock::new();
        let re_ep = EP_ONLY_RE.get_or_init(|| {
            Regex::new(
                r"(?i)(?:^|[\s._\-\[\(【])E[Pp]?(\d{1,4})(?:\s*[-~–—]\s*E?[Pp]?(\d{1,4}))?(?:$|[\s._\-\]\)】])",
            )
            .unwrap()
        });
        if let Some(caps) = re_ep.captures(s)
            && let Ok(ep1) = caps.get(1).unwrap().as_str().parse::<u32>()
        {
            is_tv = true;
            let full = caps.get(0).unwrap();
            let first_char_len = full.as_str().chars().next().map_or(0, char::len_utf8);
            let start = if full.as_str().starts_with([' ', '.', '_', '-', '[', '(', '【']) {
                full.start() + first_char_len
            } else {
                full.start()
            };
            record_pos(start);
            if let Some(ep2) = caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok())
                && ep2 >= ep1
                && ep2 - ep1 <= 200
            {
                episodes.extend(ep1..=ep2);
            } else {
                episodes.push(ep1);
            }
        }
    }

    SeasonEpisodeMatch {
        is_tv,
        season,
        season_end,
        episodes,
        first_pos,
    }
}

fn parse_cn_or_arabic_num(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse::<u32>() {
        return Some(n);
    }
    let digit = |c: char| -> Option<u32> {
        match c {
            '零' | '〇' => Some(0),
            '一' => Some(1),
            '二' | '两' | '兩' => Some(2),
            '三' => Some(3),
            '四' => Some(4),
            '五' => Some(5),
            '六' => Some(6),
            '七' => Some(7),
            '八' => Some(8),
            '九' => Some(9),
            _ => None,
        }
    };
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return None;
    }
    if chars.len() == 1 {
        if chars[0] == '十' {
            return Some(10);
        }
        return digit(chars[0]);
    }
    // Handle patterns up to 99: 十一..十九, 二十, 二十一..九十九
    if let Some(ten_pos) = chars.iter().position(|&c| c == '十') {
        let tens = if ten_pos == 0 {
            1
        } else if ten_pos == 1 {
            digit(chars[0])?
        } else {
            return None;
        };
        let ones = if ten_pos + 1 == chars.len() {
            0
        } else if ten_pos + 2 == chars.len() {
            digit(chars[ten_pos + 1])?
        } else {
            return None;
        };
        return Some(tens * 10 + ones);
    }
    None
}

fn is_ascii_token_boundary(s: &str, start: usize, end: usize) -> bool {
    let left_ok = s[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_alphanumeric());
    let right_ok = s[end..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_ascii_alphanumeric());
    left_ok && right_ok
}

fn extract_resolution(s: &str) -> (Option<String>, Option<usize>) {
    static RES_RE: OnceLock<Regex> = OnceLock::new();
    let re = RES_RE.get_or_init(|| {
        Regex::new(r"(?i)(2160p|1080p|1080i|720p|576p|480p|4K|UHD)").unwrap()
    });
    let mut best: Option<(String, usize)> = None;
    let mut earliest: Option<usize> = None;

    for m in re.find_iter(s) {
        if !is_ascii_token_boundary(s, m.start(), m.end()) {
            continue;
        }
        earliest = Some(earliest.map_or(m.start(), |p| p.min(m.start())));
        let norm = match m.as_str().to_ascii_lowercase().as_str() {
            "2160p" | "4k" | "uhd" => "2160p",
            "1080p" => "1080p",
            "1080i" => "1080i",
            "720p" => "720p",
            "576p" => "576p",
            "480p" => "480p",
            _ => continue,
        };
        let rank = match m.as_str().to_ascii_lowercase().as_str() {
            "2160p" | "1080p" | "1080i" | "720p" | "576p" | "480p" => 2,
            _ => 1,
        };
        match &best {
            None => best = Some((norm.to_string(), rank)),
            Some((_, prev_rank)) if rank > *prev_rank => best = Some((norm.to_string(), rank)),
            _ => {}
        }
    }

    (best.map(|(v, _)| v), earliest)
}

fn extract_source(s: &str) -> (Option<String>, Option<usize>) {
    static SRC_RE: OnceLock<Regex> = OnceLock::new();
    let re = SRC_RE.get_or_init(|| {
        Regex::new(r"(?i)(REMUX|WEB[\s._-]?DL|WEB[\s._-]?Rip|Blu[\s._-]?Ray|BDRip|BRRip|HDTV|DVDRip|DVD)").unwrap()
    });
    let mut best: Option<(String, usize)> = None;
    let mut earliest: Option<usize> = None;

    for m in re.find_iter(s) {
        if !is_ascii_token_boundary(s, m.start(), m.end()) {
            continue;
        }
        earliest = Some(earliest.map_or(m.start(), |p| p.min(m.start())));
        let compact: String = m
            .as_str()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let (norm, priority) = match compact.as_str() {
            "remux" => ("REMUX", 5),
            "webdl" => ("WEB-DL", 4),
            "webrip" => ("WEBRip", 3),
            "bluray" => ("BluRay", 3),
            "bdrip" | "brrip" => ("BDRip", 2),
            "hdtv" => ("HDTV", 2),
            "dvdrip" | "dvd" => ("DVDRip", 1),
            _ => continue,
        };
        match &best {
            None => best = Some((norm.to_string(), priority)),
            Some((_, prev_p)) if priority > *prev_p => best = Some((norm.to_string(), priority)),
            _ => {}
        }
    }

    (best.map(|(v, _)| v), earliest)
}

fn extract_video_codec(s: &str) -> (Option<String>, Option<usize>) {
    static CODEC_RE: OnceLock<Regex> = OnceLock::new();
    let re = CODEC_RE.get_or_init(|| {
        Regex::new(r"(?i)(x265|x264|H\.?265|HEVC|H\.?264|AVC|AV1|VP9|VC-?1|MPEG-?2)").unwrap()
    });
    for m in re.find_iter(s) {
        if !is_ascii_token_boundary(s, m.start(), m.end()) {
            continue;
        }
        let lower = m.as_str().to_ascii_lowercase();
        let norm = match lower.as_str() {
            "x265" => "x265",
            "x264" => "x264",
            "hevc" | "h265" | "h.265" => "HEVC",
            "avc" | "h264" | "h.264" => "AVC",
            "av1" => "AV1",
            "vp9" => "VP9",
            "vc1" | "vc-1" => "VC-1",
            "mpeg2" | "mpeg-2" => "MPEG-2",
            _ => continue,
        };
        return (Some(norm.to_string()), Some(m.start()));
    }
    (None, None)
}

fn extract_hdr(s: &str) -> (Option<String>, Option<usize>) {
    static HDR_RE: OnceLock<Regex> = OnceLock::new();
    let re = HDR_RE.get_or_init(|| {
        Regex::new(r"(?i)(DoVi|Dolby[\s._]?Vision|DV|HDR10\+|HDR10Plus|HDR10|HDR|HLG|SDR|杜比视界)").unwrap()
    });
    let mut has_dovi = false;
    let mut has_hdr10plus = false;
    let mut has_hdr10 = false;
    let mut has_hdr = false;
    let mut has_hlg = false;
    let mut earliest: Option<usize> = None;

    for m in re.find_iter(s) {
        let matched = m.as_str();
        if matched.is_ascii() && !is_ascii_token_boundary(s, m.start(), m.end()) {
            continue;
        }
        earliest = Some(earliest.map_or(m.start(), |p| p.min(m.start())));
        let lower = matched.to_ascii_lowercase();
        match lower.as_str() {
            "dovi" | "dv" | "dolby vision" | "dolby.vision" | "dolby_vision" | "杜比视界" => {
                has_dovi = true;
            }
            "hdr10+" | "hdr10plus" => has_hdr10plus = true,
            "hdr10" => has_hdr10 = true,
            "hdr" => has_hdr = true,
            "hlg" => has_hlg = true,
            _ => {}
        }
    }

    let label = if has_dovi && has_hdr10plus {
        Some("DoVi HDR10+".to_string())
    } else if has_dovi && (has_hdr10 || has_hdr) {
        Some("DoVi HDR10".to_string())
    } else if has_dovi {
        Some("DoVi".to_string())
    } else if has_hdr10plus {
        Some("HDR10+".to_string())
    } else if has_hdr10 {
        Some("HDR10".to_string())
    } else if has_hlg {
        Some("HLG".to_string())
    } else if has_hdr {
        Some("HDR".to_string())
    } else {
        None
    };

    (label, earliest)
}

fn extract_audio(s: &str) -> (Option<String>, Option<usize>) {
    static AUDIO_RE: OnceLock<Regex> = OnceLock::new();
    let re = AUDIO_RE.get_or_init(|| {
        Regex::new(r"(?i)(TrueHD|Atmos|DTS[\s._-]?HD[\s._-]?MA|DTS[\s._-]?X|DTS|DDP(?:\s*\d\.\d)?|DD\+(?:\s*\d\.\d)?|E-?AC-?3|AC-?3|DD(?:\s*\d\.\d)|FLAC|LPCM|PCM|AAC(?:\s*\d\.\d)?|Opus|杜比全景声)").unwrap()
    });
    let mut has_atmos = false;
    let mut has_truehd = false;
    let mut has_dts_hd_ma = false;
    let mut has_dts_x = false;
    let mut has_ddp = false;
    let mut has_dts = false;
    let mut has_ac3 = false;
    let mut has_flac = false;
    let mut has_lpcm = false;
    let mut has_aac = false;
    let mut has_opus = false;
    let mut earliest: Option<usize> = None;

    for m in re.find_iter(s) {
        let matched = m.as_str();
        if matched.is_ascii() && !is_ascii_token_boundary(s, m.start(), m.end()) {
            continue;
        }
        earliest = Some(earliest.map_or(m.start(), |p| p.min(m.start())));
        let compact: String = matched
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '+' || !c.is_ascii())
            .collect::<String>()
            .to_ascii_lowercase();
        if compact == "atmos" || compact == "杜比全景声" {
            has_atmos = true;
        } else if compact == "truehd" {
            has_truehd = true;
        } else if compact == "dtshdma" {
            has_dts_hd_ma = true;
        } else if compact == "dtsx" {
            has_dts_x = true;
        } else if compact.starts_with("ddp") || compact.starts_with("dd+") || compact == "eac3" {
            has_ddp = true;
        } else if compact == "dts" {
            has_dts = true;
        } else if compact == "ac3" || compact.starts_with("dd") {
            has_ac3 = true;
        } else if compact == "flac" {
            has_flac = true;
        } else if compact == "lpcm" || compact == "pcm" {
            has_lpcm = true;
        } else if compact.starts_with("aac") {
            has_aac = true;
        } else if compact == "opus" {
            has_opus = true;
        }
    }

    let label = if has_truehd && has_atmos {
        Some("TrueHD Atmos".to_string())
    } else if has_ddp && has_atmos {
        Some("DDP Atmos".to_string())
    } else if has_atmos {
        Some("Atmos".to_string())
    } else if has_dts_hd_ma {
        Some("DTS-HD MA".to_string())
    } else if has_dts_x {
        Some("DTS:X".to_string())
    } else if has_truehd {
        Some("TrueHD".to_string())
    } else if has_lpcm {
        Some("LPCM".to_string())
    } else if has_flac {
        Some("FLAC".to_string())
    } else if has_ddp {
        Some("DDP".to_string())
    } else if has_dts {
        Some("DTS".to_string())
    } else if has_ac3 {
        Some("AC3".to_string())
    } else if has_aac {
        Some("AAC".to_string())
    } else if has_opus {
        Some("Opus".to_string())
    } else {
        None
    };

    (label, earliest)
}

fn find_first_aux_marker(s: &str) -> Option<usize> {
    static AUX_RE: OnceLock<Regex> = OnceLock::new();
    let re = AUX_RE.get_or_init(|| {
        Regex::new(r"(?i)(IMAX|PROPER|REPACK|EXTENDED|UNRATED|DIRECTORS[\s._]?CUT|THEATRICAL|COMPLETE|MNHD|HQ|10bit|8bit|60fps|120fps|2Audio|3Audio|NF|DSNP|AMZN|HMAX|ATVP|MAX|HULU|PCOK|Bilibili|iQIYI|Youku|WeTV|国语|粤语|中字|简繁)").unwrap()
    });
    for m in re.find_iter(s) {
        let matched = m.as_str();
        if matched.is_ascii() && !is_ascii_token_boundary(s, m.start(), m.end()) {
            continue;
        }
        return Some(m.start());
    }
    None
}

fn extract_year(s: &str, tech_cutoff: usize, search_end: usize) -> (Option<u16>, Option<usize>) {
    let mut end = search_end.min(s.len());
    while end < s.len() && !s.is_char_boundary(end) {
        end += 1;
    }
    let slice = &s[..end];

    let mut before_tech: Vec<(u16, usize, bool)> = Vec::new();
    let mut after_tech: Vec<(u16, usize)> = Vec::new();

    for m in re_year_token().find_iter(slice) {
        if !is_ascii_token_boundary(slice, m.start(), m.end()) {
            continue;
        }
        let start = m.start();
        let after = &slice[m.end()..];
        if after.starts_with(['x', 'X', 'p', 'P', 'i', 'I']) {
            continue;
        }
        let before = &slice[..start];
        if before.ends_with(['x', 'X']) {
            continue;
        }
        if let Ok(y) = m.as_str().parse::<u16>()
            && (1900..=2099).contains(&y)
        {
            let in_parens = before.ends_with('(') || before.ends_with('（');
            let cutoff_pos = if in_parens {
                before
                    .char_indices()
                    .next_back()
                    .map_or(start, |(idx, _)| idx)
            } else {
                start
            };
            if start <= tech_cutoff {
                before_tech.push((y, cutoff_pos, in_parens));
            } else {
                after_tech.push((y, cutoff_pos));
            }
        }
    }

    // Prefer the last valid year before tech tags that leaves a non-empty title before it
    for &(y, pos, in_parens) in before_tech.iter().rev() {
        let prefix = slice[..pos].trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '.' | '_' | '-' | '[' | '(' | '【' | '（')
        });
        if !prefix.is_empty() || in_parens {
            return (Some(y), Some(pos));
        }
    }

    // Fall back to a year appearing after season/episode markers (e.g. "S01E01-E30.2023.2160p")
    if let Some(&(y, _)) = after_tech.first() {
        return (Some(y), None);
    }

    (None, None)
}

fn extract_clean_titles(raw_prefix: &str) -> (String, Option<String>) {
    // Strip leading noise brackets like `[4K]` or `[国语]`
    static LEAD_NOISE_RE: OnceLock<Regex> = OnceLock::new();
    let re_lead = LEAD_NOISE_RE.get_or_init(|| Regex::new(r"^(?:[\[【][^\]】]+[\]】]\s*)+").unwrap());
    let cleaned = re_lead.replace(raw_prefix, "");

    // Replace dots and underscores with spaces while keeping intra-word hyphens (e.g. Three-Body)
    let mut spaced = String::with_capacity(cleaned.len());
    for ch in cleaned.chars() {
        if ch == '.' || ch == '_' {
            spaced.push(' ');
        } else {
            spaced.push(ch);
        }
    }

    // Remove trailing open brackets, separators, and collapse whitespace
    let trimmed = spaced
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '-' | '/' | '|' | ':' | '(' | '[' | '【' | '（' | ')' | ']' | '】' | '）'
                )
        })
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    if trimmed.is_empty() {
        return (String::new(), None);
    }

    split_dual_cn_en_title(&trimmed)
}

fn split_dual_cn_en_title(title: &str) -> (String, Option<String>) {
    if !contains_cjk(title) {
        return (title.to_string(), None);
    }

    // Split into whitespace-separated tokens to cleanly find CN <-> EN boundary
    let tokens: Vec<&str> = title.split_whitespace().collect();
    if tokens.len() < 2 {
        return (title.to_string(), None);
    }

    // Case A: Leading CJK tokens followed by pure-Latin/numeric English title tokens
    let mut split_idx = None;
    let first_has_cjk = contains_cjk(tokens[0]);

    if first_has_cjk {
        for (i, tok) in tokens.iter().enumerate().skip(1) {
            if !contains_cjk(tok) && tok.chars().any(|c| c.is_ascii_alphabetic()) {
                // Ensure the rest of the tokens have no CJK and form a real English title (>= 3 letters)
                let rest = &tokens[i..];
                let rest_has_cjk = rest.iter().any(|t| contains_cjk(t));
                let latin_letters: usize = rest
                    .iter()
                    .flat_map(|t| t.chars())
                    .filter(|c| c.is_ascii_alphabetic())
                    .count();
                if !rest_has_cjk && latin_letters >= 3 {
                    split_idx = Some((i, true));
                    break;
                }
            }
        }
    } else {
        // Case B: Leading English tokens followed by CJK tokens
        for (i, tok) in tokens.iter().enumerate().skip(1) {
            if contains_cjk(tok) {
                let left = &tokens[..i];
                let latin_letters: usize = left
                    .iter()
                    .flat_map(|t| t.chars())
                    .filter(|c| c.is_ascii_alphabetic())
                    .count();
                if latin_letters >= 3 {
                    split_idx = Some((i, false));
                    break;
                }
            }
        }
    }

    if let Some((idx, cn_first)) = split_idx {
        let left = tokens[..idx].join(" ");
        let right = tokens[idx..].join(" ");
        let clean = |s: String| {
            s.trim_matches(|c: char| matches!(c, '/' | '|' | '-' | '·'))
                .trim()
                .to_string()
        };
        let (cn, en) = if cn_first {
            (clean(left), clean(right))
        } else {
            (clean(right), clean(left))
        };
        if !cn.is_empty() && !en.is_empty() {
            return (cn, Some(en));
        }
    }

    (title.to_string(), None)
}

fn extract_cn_title_from_subtitle(subtitle: &str) -> Option<String> {
    // Strip leading decorative brackets like `[高分]`, `【4K】`
    static SUB_LEAD_RE: OnceLock<Regex> = OnceLock::new();
    let re_lead = SUB_LEAD_RE.get_or_init(|| {
        Regex::new(r"^(?:[\[【][^\]】]{1,20}[\]】]\s*|★+\s*|(?:片名|剧名|译名)[:：]\s*)+").unwrap()
    });
    let stripped = re_lead.replace(subtitle.trim(), "");

    // Take the first segment before common PT subtitle delimiters (`|`, `/`, `[`, `【`)
    let first_seg = stripped
        .split(['|', '/', '[', '【', '｜'])
        .next()
        .unwrap_or("")
        .trim();

    if first_seg.is_empty() || !contains_cjk(first_seg) {
        return None;
    }

    // Truncate at season/episode or metadata keywords inside the first segment
    let mut end = first_seg.len();
    if let Some(pos) = extract_season_episodes(first_seg).first_pos
        && pos > 0
    {
        end = end.min(pos);
    }
    if let Some(pos) = extract_resolution(first_seg).1
        && pos > 0
    {
        end = end.min(pos);
    }
    if let Some(pos) = extract_year(first_seg, first_seg.len(), first_seg.len()).1
        && pos > 0
    {
        end = end.min(pos);
    }

    let candidate = first_seg[..end]
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '-' | '/' | '|' | ':' | '：' | '·' | ',' | '，')
        })
        .trim();

    if candidate.is_empty() || !contains_cjk(candidate) || candidate.chars().count() > 40 {
        return None;
    }

    // Reject if the candidate is purely metadata/subtitle descriptors rather than a title
    if is_subtitle_metadata_only(candidate) {
        return None;
    }

    Some(candidate.to_string())
}

fn is_subtitle_metadata_only(s: &str) -> bool {
    const META_PHRASES: &[&str] = &[
        "中字",
        "中文字幕",
        "简繁",
        "简体",
        "繁体",
        "简中",
        "繁中",
        "简英",
        "繁英",
        "双语字幕",
        "特效字幕",
        "官译",
        "内封",
        "内嵌",
        "外挂",
        "硬字幕",
        "国语",
        "粤语",
        "国粤",
        "国英",
        "双语",
        "多音轨",
        "原盘",
        "压制",
        "杜比",
        "全景声",
        "视界",
        "无水印",
        "高码",
        "官方",
        "完整版",
        "未删减",
        "导演剪辑",
        "更新至",
        "全集",
        "连载",
    ];
    let mut remainder = s.to_string();
    for phrase in META_PHRASES {
        remainder = remainder.replace(phrase, "");
    }
    // Strip digits, ASCII tech tokens, and punctuation; if almost no CJK remains, it was metadata
    let remaining_cjk = remainder.chars().filter(|&c| is_cjk(c)).count();
    remaining_cjk == 0
}

fn detect_chinese_sub(s: &str) -> bool {
    static CN_SUB_RE: OnceLock<Regex> = OnceLock::new();
    let re = CN_SUB_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:中字|中文字幕|简繁|简体|繁体|简中|繁中|简英|繁英|双语字幕|特效字幕|中英双字|中英字幕|内封中|内嵌中|外挂中|官译|国语|国粤|粤语|普通话|台配|国配|中配|(?:^|[\s._\-\[\(【/+&])(?:CHS|CHT|ZH|ZHO|CHI|CHINESE|MANDARIN|CANTONESE|CSUB|CNSUB|SUBCN)(?:$|[\s._\-\]\)】/+&]))",
        )
        .unwrap()
    });
    re.is_match(s)
}

fn contains_cjk(s: &str) -> bool {
    s.chars().any(is_cjk)
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn normalize_for_similarity(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn re_year_only() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:19|20)\d{2}$").unwrap())
}

fn re_any_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[\s._\-\[\(（])(?:19|20)\d{2}(?:$|[\s._\-\]\)）])").unwrap())
}

fn re_year_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:19|20)\d{2}").unwrap())
}

fn re_ep_or_season_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:E|EP|S)\d{1,4}$").unwrap())
}

fn re_complete_pack() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:complete|全[0-9一二三四五六七八九十零两]{1,4}[集话話季]|全季)").unwrap()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wiki_uhd_remux_movie() {
        let p = parse_title(
            "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.HEVC.DoVi.TrueHD.7.1.Atmos-WiKi",
        );
        assert_eq!(p.title, "Dune Part Two");
        assert_eq!(p.original_title, None);
        assert_eq!(p.year, Some(2024));
        assert_eq!(p.media_type, Some(MediaType::Movie));
        assert_eq!(p.resolution.as_deref(), Some("2160p"));
        assert_eq!(p.source.as_deref(), Some("REMUX"));
        assert_eq!(p.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(p.hdr.as_deref(), Some("DoVi"));
        assert_eq!(p.audio.as_deref(), Some("TrueHD Atmos"));
        assert_eq!(p.release_group.as_deref(), Some("WiKi"));
        assert!(!p.has_chinese_sub);
    }

    #[test]
    fn parses_hds_bluray_encode() {
        let p = parse_title("Oppenheimer.2023.1080p.BluRay.x264.DTS-HD.MA.5.1-HDS");
        assert_eq!(p.title, "Oppenheimer");
        assert_eq!(p.year, Some(2023));
        assert_eq!(p.media_type, Some(MediaType::Movie));
        assert_eq!(p.resolution.as_deref(), Some("1080p"));
        assert_eq!(p.source.as_deref(), Some("BluRay"));
        assert_eq!(p.video_codec.as_deref(), Some("x264"));
        assert_eq!(p.audio.as_deref(), Some("DTS-HD MA"));
        assert_eq!(p.release_group.as_deref(), Some("HDS"));
    }

    #[test]
    fn preserves_year_inside_movie_title() {
        let p = parse_title(
            "Blade.Runner.2049.2017.2160p.UHD.BluRay.x265.10bit.HDR10+.DTS-HD.MA.TrueHD.7.1.Atmos-CHD",
        );
        assert_eq!(p.title, "Blade Runner 2049");
        assert_eq!(p.year, Some(2017));
        assert_eq!(p.resolution.as_deref(), Some("2160p"));
        assert_eq!(p.source.as_deref(), Some("BluRay"));
        assert_eq!(p.video_codec.as_deref(), Some("x265"));
        assert_eq!(p.hdr.as_deref(), Some("HDR10+"));
        assert_eq!(p.audio.as_deref(), Some("TrueHD Atmos"));
        assert_eq!(p.release_group.as_deref(), Some("CHD"));

        let p2 = parse_title("1917.2019.1080p.BluRay.x264-FRDS");
        assert_eq!(p2.title, "1917");
        assert_eq!(p2.year, Some(2019));
        assert_eq!(p2.release_group.as_deref(), Some("FRDS"));
    }

    #[test]
    fn parses_frds_cmct_ourbits_pter_mteam_adweb() {
        let frds = parse_title("Interstellar.2014.IMAX.1080p.BluRay.x265.10bit.MNHD-FRDS");
        assert_eq!(frds.title, "Interstellar");
        assert_eq!(frds.year, Some(2014));
        assert_eq!(frds.release_group.as_deref(), Some("FRDS"));

        let cmct = parse_title(
            "The.Dark.Knight.2008.BluRay.1080p.x265.10bit.2Audio.TrueHD.5.1-CMCT",
        );
        assert_eq!(cmct.title, "The Dark Knight");
        assert_eq!(cmct.audio.as_deref(), Some("TrueHD"));
        assert_eq!(cmct.release_group.as_deref(), Some("CMCT"));

        let ourbits = parse_title(
            "Everything.Everywhere.All.at.Once.2022.2160p.WEB-DL.DDP5.1.Atmos.DV.H.265-OurBits",
        );
        assert_eq!(ourbits.title, "Everything Everywhere All at Once");
        assert_eq!(ourbits.source.as_deref(), Some("WEB-DL"));
        assert_eq!(ourbits.hdr.as_deref(), Some("DoVi"));
        assert_eq!(ourbits.audio.as_deref(), Some("DDP Atmos"));
        assert_eq!(ourbits.release_group.as_deref(), Some("OurBits"));

        let pter = parse_title(
            "Inception.2010.UHD.BluRay.2160p.TrueHD.Atmos.7.1.HEVC.REMUX-PTer",
        );
        assert_eq!(pter.title, "Inception");
        assert_eq!(pter.source.as_deref(), Some("REMUX"));
        assert_eq!(pter.release_group.as_deref(), Some("PTer"));

        let mteam = parse_title(
            "Parasite.2019.1080p.BluRay.REMUX.AVC.DTS-HD.MA.5.1-MTeam",
        );
        assert_eq!(mteam.title, "Parasite");
        assert_eq!(mteam.video_codec.as_deref(), Some("AVC"));
        assert_eq!(mteam.release_group.as_deref(), Some("MTeam"));

        let adweb = parse_title(
            "Godzilla.Minus.One.2023.2160p.NF.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265-ADWeb.mkv",
        );
        assert_eq!(adweb.title, "Godzilla Minus One");
        assert_eq!(adweb.hdr.as_deref(), Some("DoVi HDR10"));
        assert_eq!(adweb.release_group.as_deref(), Some("ADWeb"));
    }

    #[test]
    fn parses_tv_single_range_multi_and_season_packs() {
        let single = parse_title(
            "Shogun.2024.S01E01.2160p.DSNP.WEB-DL.DDP5.1.Atmos.DV.H.265-OurTV",
        );
        assert_eq!(single.title, "Shogun");
        assert_eq!(single.year, Some(2024));
        assert_eq!(single.media_type, Some(MediaType::Tv));
        assert_eq!(single.season, Some(1));
        assert_eq!(single.episodes, vec![1]);
        assert_eq!(single.release_group.as_deref(), Some("OurTV"));

        let range = parse_title(
            "The.Last.of.Us.S01E01-E06.1080p.HMAX.WEB-DL.DDP5.1.Atmos.H.264-ADWeb",
        );
        assert_eq!(range.title, "The Last of Us");
        assert_eq!(range.media_type, Some(MediaType::Tv));
        assert_eq!(range.season, Some(1));
        assert_eq!(range.episodes, vec![1, 2, 3, 4, 5, 6]);

        let multi = parse_title("Severance.S02E01E02.1080p.ATVP.WEB-DL.DDP5.1.H.264-NTb");
        assert_eq!(multi.title, "Severance");
        assert_eq!(multi.season, Some(2));
        assert_eq!(multi.episodes, vec![1, 2]);

        let pack = parse_title(
            "Succession.S04.Complete.2160p.MAX.WEB-DL.DDP5.1.Atmos.DV.H.265-PTerWEB",
        );
        assert_eq!(pack.title, "Succession");
        assert_eq!(pack.media_type, Some(MediaType::Tv));
        assert_eq!(pack.season, Some(4));
        assert!(pack.episodes.is_empty());
        assert!(is_season_pack(
            "Succession.S04.Complete.2160p.MAX.WEB-DL.DDP5.1.Atmos.DV.H.265-PTerWEB",
            &pack
        ));

        let season_word = parse_title("House.of.the.Dragon.Season.2.1080p.WEB-DL-CMCTV");
        assert_eq!(season_word.title, "House of the Dragon");
        assert_eq!(season_word.media_type, Some(MediaType::Tv));
        assert_eq!(season_word.season, Some(2));
        assert!(season_word.episodes.is_empty());
    }

    #[test]
    fn parses_chinese_season_episodes_and_dual_titles() {
        let cn_tv = parse_title("庆余年 第二季 第05集 4K WEB-DL H265 国语中字-HHWEB");
        assert_eq!(cn_tv.title, "庆余年");
        assert_eq!(cn_tv.media_type, Some(MediaType::Tv));
        assert_eq!(cn_tv.season, Some(2));
        assert_eq!(cn_tv.episodes, vec![5]);
        assert_eq!(cn_tv.resolution.as_deref(), Some("2160p"));
        assert_eq!(cn_tv.source.as_deref(), Some("WEB-DL"));
        assert_eq!(cn_tv.video_codec.as_deref(), Some("HEVC"));
        assert!(cn_tv.has_chinese_sub);
        assert_eq!(cn_tv.release_group.as_deref(), Some("HHWEB"));

        let cn_range = parse_title("漫长的季节 第1季第1-12集 2023 1080p WEB-DL H264-MTeam");
        assert_eq!(cn_range.title, "漫长的季节");
        assert_eq!(cn_range.season, Some(1));
        assert_eq!(cn_range.episodes, (1..=12).collect::<Vec<_>>());
        assert_eq!(cn_range.year, Some(2023));
        assert_eq!(cn_range.release_group.as_deref(), Some("MTeam"));

        let dual_movie = parse_title(
            "流浪地球2.The.Wandering.Earth.II.2023.2160p.WEB-DL.HEVC.60fps.DDP5.1.Atmos-CHDWEB",
        );
        assert_eq!(dual_movie.title, "流浪地球2");
        assert_eq!(
            dual_movie.original_title.as_deref(),
            Some("The Wandering Earth II")
        );
        assert_eq!(dual_movie.year, Some(2023));
        assert_eq!(dual_movie.release_group.as_deref(), Some("CHDWEB"));

        let dual_tv = parse_title(
            "三体.Three-Body.S01E01-E30.2023.2160p.WEB-DL.H265.AAC-OurTV",
        );
        assert_eq!(dual_tv.title, "三体");
        assert_eq!(dual_tv.original_title.as_deref(), Some("Three-Body"));
        assert_eq!(dual_tv.season, Some(1));
        assert_eq!(dual_tv.episodes, (1..=30).collect::<Vec<_>>());
        assert_eq!(dual_tv.release_group.as_deref(), Some("OurTV"));
    }

    #[test]
    fn parses_torrent_with_chinese_subtitle() {
        let p = parse_torrent(
            "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.HEVC.DoVi.TrueHD.7.1.Atmos-WiKi",
            "沙丘2 / 沙丘：第二部 | 2024 科幻大片 | 内封官方简繁中字/特效字幕",
        );
        assert_eq!(p.title, "沙丘2");
        assert_eq!(p.original_title.as_deref(), Some("Dune Part Two"));
        assert!(p.has_chinese_sub);
        assert_eq!(p.year, Some(2024));
        assert_eq!(p.release_group.as_deref(), Some("WiKi"));

        // Tech-only Chinese subtitle must NOT overwrite clean English title
        let p_tech = parse_torrent(
            "Oppenheimer.2023.2160p.BluRay.x265.10bit.HDR-FRDS",
            "内封官方简繁双语字幕 | 杜比全景声 | 国英双语",
        );
        assert_eq!(p_tech.title, "Oppenheimer");
        assert_eq!(p_tech.original_title, None);
        assert!(p_tech.has_chinese_sub);
    }

    #[test]
    fn does_not_misparse_web_dl_or_dts_hd_as_group() {
        let p = parse_title("Dune.2021.1080p.WEB-DL");
        assert_eq!(p.release_group, None);
        assert_eq!(p.source.as_deref(), Some("WEB-DL"));

        let bracket = parse_title("[HDS] Spirited Away (2001) [1080p BluRay x264 FLAC].mkv");
        assert_eq!(bracket.title, "Spirited Away");
        assert_eq!(bracket.year, Some(2001));
        assert_eq!(bracket.release_group.as_deref(), Some("HDS"));
        assert_eq!(bracket.audio.as_deref(), Some("FLAC"));
    }

    #[test]
    fn parses_additional_pt_edge_cases() {
        // S01 complete pack without explicit "Complete" keyword
        let s_pack = parse_title(
            "Game.of.Thrones.S01.2160p.UHD.BluRay.x265.10bit.HDR.TrueHD.7.1.Atmos-HDS",
        );
        assert_eq!(s_pack.title, "Game of Thrones");
        assert_eq!(s_pack.media_type, Some(MediaType::Tv));
        assert_eq!(s_pack.season, Some(1));
        assert!(s_pack.episodes.is_empty());
        assert!(is_season_pack(
            "Game.of.Thrones.S01.2160p.UHD.BluRay.x265.10bit.HDR.TrueHD.7.1.Atmos-HDS",
            &s_pack
        ));

        // S01E01-06 without second 'E'
        let range_short = parse_title("The.Bear.S03E01-06.1080p.HULU.WEB-DL.H264-OurTV");
        assert_eq!(range_short.season, Some(3));
        assert_eq!(range_short.episodes, vec![1, 2, 3, 4, 5, 6]);

        // 1x02 & EP01-EP12 & 全24集
        let nxn = parse_title("Friends.1x02.1080p.BluRay.x264-WiKi");
        assert_eq!(nxn.season, Some(1));
        assert_eq!(nxn.episodes, vec![2]);

        let cn_pack = parse_title("狂飙.The.Knockout.2023.全39集.2160p.WEB-DL.H265.AAC-ADWeb");
        assert_eq!(cn_pack.title, "狂飙");
        assert_eq!(cn_pack.original_title.as_deref(), Some("The Knockout"));
        assert_eq!(cn_pack.media_type, Some(MediaType::Tv));
        assert!(cn_pack.episodes.is_empty());
        assert_eq!(cn_pack.year, Some(2023));

        // EN-first dual title + Group@Site + CHS&CHT tag
        let en_cn = parse_title(
            "The.Wandering.Earth.II.流浪地球2.2023.2160p.BluRay.REMUX.CHS&CHT-DIY@CHD",
        );
        assert_eq!(en_cn.title, "流浪地球2");
        assert_eq!(
            en_cn.original_title.as_deref(),
            Some("The Wandering Earth II")
        );
        assert!(en_cn.has_chinese_sub);
        assert_eq!(en_cn.release_group.as_deref(), Some("DIY@CHD"));

        // Subtitle supplies missing episode info
        let sub_ep = parse_torrent(
            "Blossoms.Shanghai.2023.2160p.WEB-DL.H265-OurTV",
            "繁花 第1季第08集 | 国语中字",
        );
        assert_eq!(sub_ep.title, "繁花");
        assert_eq!(sub_ep.original_title.as_deref(), Some("Blossoms Shanghai"));
        assert_eq!(sub_ep.season, Some(1));
        assert_eq!(sub_ep.episodes, vec![8]);
        assert!(sub_ep.has_chinese_sub);
    }

    #[test]
    fn parses_multi_season_ranges_and_folder_seasons() {
        let s_range = parse_title("Severance.S01-S02.2160p.ATVP.WEB-DL.DDP5.1.Atmos.DV.H.265-OurTV");
        assert_eq!(s_range.media_type, Some(MediaType::Tv));
        assert_eq!(s_range.season, Some(1));
        assert_eq!(s_range.season_end, Some(2));
        assert_eq!(s_range.season_range(), Some((1, 2)));
        assert!(s_range.is_multi_season());
        assert!(is_season_pack(
            "Severance.S01-S02.2160p.ATVP.WEB-DL.DDP5.1.Atmos.DV.H.265-OurTV",
            &s_range
        ));

        let word_range = parse_title("Breaking.Bad.Seasons.1-5.1080p.BluRay.x265-FRDS");
        assert_eq!(word_range.season, Some(1));
        assert_eq!(word_range.season_end, Some(5));

        let cn_range = parse_torrent(
            "Severance.Complete.2160p.WEB-DL-CMCTV",
            "人生切割术 第1-2季合集 | 杜比视界中字",
        );
        assert_eq!(cn_range.season, Some(1));
        assert_eq!(cn_range.season_end, Some(2));

        assert_eq!(extract_season_from_folder("Season 02"), Some(2));
        assert_eq!(extract_season_from_folder("S03"), Some(3));
        assert_eq!(extract_season_from_folder("第2季"), Some(2));
        assert_eq!(extract_season_from_folder("Severance.S01-S02.2160p"), None);
    }

    #[test]
    fn computes_title_similarity() {
        assert!((title_similarity("Dune: Part Two", "Dune Part Two") - 1.0).abs() < 1e-6);
        assert!((title_similarity("沙丘2", "沙丘2") - 1.0).abs() < 1e-6);
        assert!(title_similarity("Dune Part Two", "Oppenheimer") < 0.3);
    }
}
