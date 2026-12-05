//! Hard-filter + weighted scoring torrent selection engine with explainable `ScoreFactor` breakdown
//! and cross-site deduplication/ranking.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::domain::{ParsedMedia, PromoType, TorrentItem};
use crate::parser::parse_torrent;

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HardFilters {
    pub exclude_hr: bool,
    pub free_only: bool,
    pub require_chinese_sub: bool,
    pub min_seeders: u32,
    pub min_size_gb: Option<f64>,
    pub max_size_gb: Option<f64>,
    pub blocked_keywords: Vec<String>,
}

impl Default for HardFilters {
    fn default() -> Self {
        Self {
            exclude_hr: true,
            free_only: false,
            require_chinese_sub: false,
            min_seeders: 1,
            min_size_gb: None,
            max_size_gb: None,
            blocked_keywords: vec![
                "CAM".into(),
                "TS".into(),
                "TC".into(),
                "HDTS".into(),
                "DVDSCR".into(),
                "HC".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScoringWeights {
    pub resolution: BTreeMap<String, f64>,
    pub source: BTreeMap<String, f64>,
    pub hdr: BTreeMap<String, f64>,
    pub audio: BTreeMap<String, f64>,
    pub preferred_groups: Vec<String>,
    pub preferred_group_bonus: f64,
    pub promo: BTreeMap<String, f64>,
    pub seeder_weight: f64,
    pub seeder_cap: u32,
    pub site_priority_weight: f64,
}

impl Default for ScoringWeights {
    fn default() -> Self {
        Self {
            resolution: BTreeMap::from([
                ("2160p".into(), 40.0),
                ("1080p".into(), 25.0),
                ("720p".into(), 10.0),
            ]),
            source: BTreeMap::from([
                ("remux".into(), 35.0),
                ("webdl".into(), 25.0),
                ("bluray".into(), 22.0),
                ("webrip".into(), 15.0),
            ]),
            hdr: BTreeMap::from([
                ("dovi".into(), 10.0),
                ("hdr10plus".into(), 8.0),
                ("hdr10".into(), 5.0),
            ]),
            audio: BTreeMap::from([
                ("atmos".into(), 5.0),
                ("dts_hd_ma".into(), 4.0),
                ("truehd".into(), 4.0),
            ]),
            preferred_groups: vec![
                "WiKi".into(),
                "FRDS".into(),
                "CMCT".into(),
                "CHD".into(),
                "HDS".into(),
                "OurBits".into(),
                "OurTV".into(),
                "PTer".into(),
                "MTeam".into(),
                "ADWeb".into(),
                "HHWEB".into(),
            ],
            preferred_group_bonus: 30.0,
            promo: BTreeMap::from([
                ("two_x_free".into(), 25.0),
                ("free".into(), 20.0),
                ("half".into(), 8.0),
                ("two_x".into(), 5.0),
            ]),
            seeder_weight: 0.2,
            seeder_cap: 50,
            site_priority_weight: 2.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct SiteScoringMeta {
    pub allow_hr: bool,
    pub priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScoreFactor {
    pub dimension: String,
    pub label: String,
    pub points: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoredTorrent {
    pub item: TorrentItem,
    pub parsed: ParsedMedia,
    pub passed: bool,
    pub reject_reasons: Vec<String>,
    pub total_score: f64,
    pub breakdown: Vec<ScoreFactor>,
}

/// Evaluate hard filters and compute weighted score breakdown for a single `TorrentItem`.
pub fn score_torrent(
    item: TorrentItem,
    filters: &HardFilters,
    weights: &ScoringWeights,
    site_meta: SiteScoringMeta,
) -> ScoredTorrent {
    let parsed = parse_torrent(&item.title, &item.subtitle);
    score_torrent_with_parsed(item, parsed, filters, weights, site_meta)
}

/// Evaluate hard filters and weighted scoring using a pre-parsed `ParsedMedia`.
pub fn score_torrent_with_parsed(
    item: TorrentItem,
    parsed: ParsedMedia,
    filters: &HardFilters,
    weights: &ScoringWeights,
    site_meta: SiteScoringMeta,
) -> ScoredTorrent {
    let mut reject_reasons = Vec::new();

    // Stage 1: Hard filters
    if filters.exclude_hr && item.has_hr && !site_meta.allow_hr {
        reject_reasons.push("包含 H&R 考核且站点未豁免".to_string());
    }

    if filters.free_only && !matches!(item.promo, PromoType::Free | PromoType::TwoXFree) {
        reject_reasons.push("非免费促销（仅限 Free / 2xFree）".to_string());
    }

    if filters.require_chinese_sub && !parsed.has_chinese_sub {
        reject_reasons.push("未检测到中文字幕或国语标记".to_string());
    }

    if item.seeders < filters.min_seeders {
        reject_reasons.push(format!(
            "做种数不足（{} < {}）",
            item.seeders, filters.min_seeders
        ));
    }

    let size_gb = item.size_bytes as f64 / BYTES_PER_GIB;
    if let Some(min_gb) = filters.min_size_gb
        && size_gb < min_gb
    {
        reject_reasons.push(format!("体积过小（{size_gb:.2} GB < {min_gb:.2} GB）"));
    }
    if let Some(max_gb) = filters.max_size_gb
        && size_gb > max_gb
    {
        reject_reasons.push(format!("体积过大（{size_gb:.2} GB > {max_gb:.2} GB）"));
    }

    for kw in &filters.blocked_keywords {
        let kw_trimmed = kw.trim();
        if kw_trimmed.is_empty() {
            continue;
        }
        if matches_keyword(&item.title, kw_trimmed) || matches_keyword(&item.subtitle, kw_trimmed) {
            reject_reasons.push(format!("命中排除关键字：{kw_trimmed}"));
        }
    }

    let passed = reject_reasons.is_empty();

    // Stage 2: Weighted scoring (computed even for rejected candidates so UI can inspect scores)
    let mut breakdown = Vec::new();

    // 2.1 Resolution
    if let Some(ref res) = parsed.resolution {
        let key = res.to_ascii_lowercase();
        if let Some(&pts) = lookup_ci(&weights.resolution, &key)
            && pts != 0.0
        {
            breakdown.push(ScoreFactor {
                dimension: "resolution".to_string(),
                label: res.clone(),
                points: round2(pts),
            });
        }
    }

    // 2.2 Source
    if let Some(ref src) = parsed.source {
        let compact = src
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let pts_opt = lookup_ci(&weights.source, &compact)
            .or_else(|| lookup_ci(&weights.source, &src.to_ascii_lowercase()));
        if let Some(&pts) = pts_opt
            && pts != 0.0
        {
            breakdown.push(ScoreFactor {
                dimension: "source".to_string(),
                label: src.clone(),
                points: round2(pts),
            });
        }
    }

    // 2.3 HDR (pick best matching HDR dimension)
    if let Some(ref hdr) = parsed.hdr
        && let Some((label, pts)) = score_hdr(hdr, &weights.hdr)
        && pts != 0.0
    {
        breakdown.push(ScoreFactor {
            dimension: "hdr".to_string(),
            label,
            points: round2(pts),
        });
    }

    // 2.4 Audio (pick best matching audio dimension)
    if let Some(ref audio) = parsed.audio
        && let Some((label, pts)) = score_audio(audio, &weights.audio)
        && pts != 0.0
    {
        breakdown.push(ScoreFactor {
            dimension: "audio".to_string(),
            label,
            points: round2(pts),
        });
    }

    // 2.5 Preferred release group
    if let Some(ref group) = parsed.release_group
        && weights.preferred_group_bonus != 0.0
        && matches_preferred_group(group, &weights.preferred_groups)
    {
        breakdown.push(ScoreFactor {
            dimension: "preferred_group".to_string(),
            label: group.clone(),
            points: round2(weights.preferred_group_bonus),
        });
    }

    // 2.6 Promo bonus
    let (promo_key, promo_label) = match item.promo {
        PromoType::TwoXFree => ("two_x_free", "2xFree"),
        PromoType::Free => ("free", "Free"),
        PromoType::Half => ("half", "50%"),
        PromoType::TwoX => ("two_x", "2x"),
        PromoType::None => ("none", "普通"),
    };
    if let Some(&pts) = lookup_ci(&weights.promo, promo_key)
        && pts != 0.0
    {
        breakdown.push(ScoreFactor {
            dimension: "promo".to_string(),
            label: promo_label.to_string(),
            points: round2(pts),
        });
    }

    // 2.7 Seeder health score
    if weights.seeder_weight != 0.0 && item.seeders > 0 {
        let capped = item.seeders.min(weights.seeder_cap);
        let pts = round2(capped as f64 * weights.seeder_weight);
        if pts != 0.0 {
            breakdown.push(ScoreFactor {
                dimension: "seeders".to_string(),
                label: format!("{} 做种", item.seeders),
                points: pts,
            });
        }
    }

    // 2.8 Site priority score
    if weights.site_priority_weight != 0.0 && site_meta.priority != 0 {
        let pts = round2(site_meta.priority as f64 * weights.site_priority_weight);
        if pts != 0.0 {
            breakdown.push(ScoreFactor {
                dimension: "site_priority".to_string(),
                label: format!("站点优先级 {}", site_meta.priority),
                points: pts,
            });
        }
    }

    let total_score = round2(breakdown.iter().map(|f| f.points).sum());

    ScoredTorrent {
        item,
        parsed,
        passed,
        reject_reasons,
        total_score,
        breakdown,
    }
}

/// Score, deduplicate, and rank a multi-site collection of candidate torrents.
///
/// Always deduplicates identical `(site_id, site_torrent_id)` entries.
/// When `dedup_cross_site` is `true`, also collapses identical releases across different sites
/// (matching by `info_hash`, or by normalized title + ~2% size proximity), keeping the
/// highest-ranked candidate.
pub fn select_and_rank(
    items: Vec<TorrentItem>,
    filters: &HardFilters,
    weights: &ScoringWeights,
    site_metas: &HashMap<i64, SiteScoringMeta>,
    dedup_cross_site: bool,
) -> Vec<ScoredTorrent> {
    // Score all candidates first
    let scored: Vec<ScoredTorrent> = items
        .into_iter()
        .map(|item| {
            let meta = site_metas.get(&item.site_id).copied().unwrap_or_default();
            score_torrent(item, filters, weights, meta)
        })
        .collect();

    // Step 1: Exact per-site dedup on `(site_id, site_torrent_id)`
    let mut by_site_torrent: HashMap<(i64, String), ScoredTorrent> = HashMap::new();
    for cand in scored {
        let key = (cand.item.site_id, cand.item.site_torrent_id.clone());
        match by_site_torrent.get(&key) {
            Some(existing) if compare_scored(&cand, existing) != Ordering::Less => {}
            _ => {
                by_site_torrent.insert(key, cand);
            }
        }
    }

    let mut unique: Vec<ScoredTorrent> = by_site_torrent.into_values().collect();
    // Sort before cross-site dedup so the best candidate in every equivalence class comes first
    unique.sort_by(compare_scored);

    if !dedup_cross_site {
        return unique;
    }

    // Step 2: Cross-site dedup preserving the highest-ranked variant per release
    let mut kept: Vec<ScoredTorrent> = Vec::with_capacity(unique.len());
    let mut seen_hashes: HashMap<String, usize> = HashMap::new();
    let mut seen_titles: HashMap<String, Vec<usize>> = HashMap::new();

    for cand in unique {
        let norm_hash = cand
            .item
            .info_hash
            .as_deref()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty());

        if let Some(ref hash) = norm_hash
            && seen_hashes.contains_key(hash)
        {
            continue;
        }

        let norm_title = normalize_dedup_title(&cand.item.title);
        let mut is_dup = false;
        if !norm_title.is_empty()
            && let Some(indices) = seen_titles.get(&norm_title)
        {
            for &idx in indices {
                if sizes_match_closely(kept[idx].item.size_bytes, cand.item.size_bytes) {
                    is_dup = true;
                    break;
                }
            }
        }

        if is_dup {
            continue;
        }

        let new_idx = kept.len();
        if let Some(hash) = norm_hash {
            seen_hashes.insert(hash, new_idx);
        }
        if !norm_title.is_empty() {
            seen_titles.entry(norm_title).or_default().push(new_idx);
        }
        kept.push(cand);
    }

    kept
}

/// Return the top passing candidate from an already-ranked slice.
pub fn pick_best(scored: &[ScoredTorrent]) -> Option<&ScoredTorrent> {
    scored.iter().find(|s| s.passed)
}

/// Ordering comparator where `Less` means `a` ranks BETTER (earlier in output) than `b`.
pub fn compare_scored(a: &ScoredTorrent, b: &ScoredTorrent) -> Ordering {
    b.passed
        .cmp(&a.passed)
        .then_with(|| b.total_score.total_cmp(&a.total_score))
        .then_with(|| b.item.seeders.cmp(&a.item.seeders))
        .then_with(|| b.item.size_bytes.cmp(&a.item.size_bytes))
        .then_with(|| a.item.site_code.cmp(&b.item.site_code))
        .then_with(|| a.item.site_torrent_id.cmp(&b.item.site_torrent_id))
}

// ============================================================================
// Internal helpers
// ============================================================================

fn lookup_ci<'a>(map: &'a BTreeMap<String, f64>, key: &str) -> Option<&'a f64> {
    if let Some(val) = map.get(key) {
        return Some(val);
    }
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

fn score_hdr(hdr: &str, weights: &BTreeMap<String, f64>) -> Option<(String, f64)> {
    let lower = hdr.to_ascii_lowercase();
    let mut best: Option<(String, f64)> = None;

    let mut consider = |label: &str, keys: &[&str]| {
        for &k in keys {
            if let Some(&pts) = lookup_ci(weights, k) {
                match &best {
                    None => best = Some((label.to_string(), pts)),
                    Some((_, prev)) if pts > *prev => best = Some((label.to_string(), pts)),
                    _ => {}
                }
            }
        }
    };

    if lower.contains("dovi") || lower == "dv" {
        consider("DoVi", &["dovi", "dv"]);
    }
    if lower.contains("hdr10+") || lower.contains("hdr10plus") {
        consider("HDR10+", &["hdr10plus", "hdr10+"]);
    }
    if lower.contains("hdr10") || lower == "hdr" {
        consider("HDR10", &["hdr10", "hdr"]);
    }
    if lower.contains("hlg") {
        consider("HLG", &["hlg"]);
    }

    best
}

fn score_audio(audio: &str, weights: &BTreeMap<String, f64>) -> Option<(String, f64)> {
    let lower = audio.to_ascii_lowercase();
    let mut best: Option<(String, f64)> = None;

    let mut consider = |label: &str, keys: &[&str]| {
        for &k in keys {
            if let Some(&pts) = lookup_ci(weights, k) {
                match &best {
                    None => best = Some((label.to_string(), pts)),
                    Some((_, prev)) if pts > *prev => best = Some((label.to_string(), pts)),
                    _ => {}
                }
            }
        }
    };

    if lower.contains("atmos") {
        consider("Atmos", &["atmos"]);
    }
    if lower.contains("dts-hd") || lower.contains("dtshd") {
        consider("DTS-HD MA", &["dts_hd_ma", "dts-hd ma", "dtshdma"]);
    }
    if lower.contains("truehd") {
        consider("TrueHD", &["truehd"]);
    }
    if lower.contains("dts:x") || lower.contains("dtsx") {
        consider("DTS:X", &["dts_x", "dtsx"]);
    }
    if lower.contains("flac") {
        consider("FLAC", &["flac"]);
    }
    if lower.contains("lpcm") {
        consider("LPCM", &["lpcm"]);
    }
    if lower.contains("ddp") {
        consider("DDP", &["ddp"]);
    }
    if lower == "dts" {
        consider("DTS", &["dts"]);
    }

    best
}

fn matches_preferred_group(release_group: &str, preferred: &[String]) -> bool {
    let parts: Vec<&str> = release_group.split('@').collect();
    preferred.iter().any(|pref| {
        let p = pref.trim();
        !p.is_empty()
            && (release_group.eq_ignore_ascii_case(p)
                || parts.iter().any(|part| part.eq_ignore_ascii_case(p)))
    })
}

/// Boundary-aware keyword matching so ASCII tokens like `TS`, `HC`, `CAM`, `TC`
/// do NOT falsely match inside words like `OurBits`, `DTS`, `HDChina`, or `Camera`.
fn matches_keyword(haystack: &str, keyword: &str) -> bool {
    let is_ascii_word = keyword.chars().all(|c| c.is_ascii_alphanumeric());
    if !is_ascii_word {
        return haystack
            .to_lowercase()
            .contains(&keyword.to_lowercase());
    }

    let hay_lower = haystack.to_ascii_lowercase();
    let kw_lower = keyword.to_ascii_lowercase();
    let hay_bytes = hay_lower.as_bytes();
    let kw_len = kw_lower.len();

    let mut search_from = 0;
    while let Some(rel_idx) = hay_lower[search_from..].find(&kw_lower) {
        let start = search_from + rel_idx;
        let end = start + kw_len;

        let left_ok = start == 0 || !hay_bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == hay_bytes.len() || !hay_bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        search_from = start + 1;
    }

    false
}

fn normalize_dedup_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn sizes_match_closely(a: u64, b: u64) -> bool {
    if a == b {
        return true;
    }
    if a == 0 || b == 0 {
        return false;
    }
    let diff = a.abs_diff(b) as f64;
    let max = a.max(b) as f64;
    (diff / max) <= 0.02
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(site_id: i64, site_code: &str, torrent_id: &str, title: &str) -> TorrentItem {
        TorrentItem {
            site_id,
            site_code: site_code.to_string(),
            site_torrent_id: torrent_id.to_string(),
            info_hash: None,
            title: title.to_string(),
            subtitle: String::new(),
            imdb_id: Some("tt15239678".to_string()),
            size_bytes: 20 * 1024 * 1024 * 1024, // 20 GiB
            seeders: 25,
            leechers: 3,
            promo: PromoType::Free,
            has_hr: false,
            download_url: format!("https://{site_code}.example/download/{torrent_id}"),
            details_url: None,
            published_at: None,
        }
    }

    #[test]
    fn deserializes_seeded_migration_json() {
        let filters_json = r#"{"exclude_hr":true,"free_only":false,"require_chinese_sub":false,"min_seeders":1,"min_size_gb":null,"max_size_gb":null,"blocked_keywords":["CAM","TS","TC","HDTS","DVDSCR","HC"]}"#;
        let weights_json = r#"{"resolution":{"2160p":40,"1080p":25,"720p":10},"source":{"remux":35,"webdl":25,"bluray":22,"webrip":15},"hdr":{"dovi":10,"hdr10plus":8,"hdr10":5},"audio":{"atmos":5,"dts_hd_ma":4,"truehd":4},"preferred_groups":["WiKi","FRDS","CMCT","CHD","HDS","OurBits","OurTV","PTer","MTeam","ADWeb","HHWEB"],"preferred_group_bonus":30,"promo":{"two_x_free":25,"free":20,"half":8,"two_x":5},"seeder_weight":0.2,"seeder_cap":50,"site_priority_weight":2.0}"#;

        let filters: HardFilters = serde_json::from_str(filters_json).unwrap();
        let weights: ScoringWeights = serde_json::from_str(weights_json).unwrap();
        assert!(filters.exclude_hr);
        assert_eq!(filters.min_seeders, 1);
        assert_eq!(weights.resolution.get("2160p"), Some(&40.0));
        assert_eq!(weights.preferred_group_bonus, 30.0);
        assert_eq!(weights.seeder_cap, 50);
    }

    #[test]
    fn hard_filters_hr_exemption_and_constraints() {
        let mut filters = HardFilters {
            exclude_hr: true,
            free_only: true,
            require_chinese_sub: true,
            min_seeders: 5,
            min_size_gb: Some(5.0),
            max_size_gb: Some(50.0),
            blocked_keywords: vec!["CAM".into(), "TS".into(), "HC".into()],
        };
        let weights = ScoringWeights::default();

        // HR rejected when site does not allow HR
        let mut hr_item = sample_item(
            1,
            "hdsky",
            "101",
            "Dune.Part.Two.2024.2160p.BluRay.x265-HDS",
        );
        hr_item.has_hr = true;
        hr_item.subtitle = "沙丘2 | 内封简繁中字".to_string();

        let r1 = score_torrent(
            hr_item.clone(),
            &filters,
            &weights,
            SiteScoringMeta {
                allow_hr: false,
                priority: 5,
            },
        );
        assert!(!r1.passed);
        assert!(r1.reject_reasons.iter().any(|r| r.contains("H&R")));

        // HR exempted when site allow_hr == true
        let r2 = score_torrent(
            hr_item,
            &filters,
            &weights,
            SiteScoringMeta {
                allow_hr: true,
                priority: 5,
            },
        );
        assert!(r2.passed, "expected HR exemption: {:?}", r2.reject_reasons);

        // Non-free, low seeders, missing CN sub, oversized all caught
        let mut bad = sample_item(
            1,
            "hdsky",
            "102",
            "Dune.Part.Two.2024.2160p.REMUX-WiKi",
        );
        bad.promo = PromoType::Half;
        bad.seeders = 2;
        bad.size_bytes = 80 * 1024 * 1024 * 1024;
        let r_bad = score_torrent(bad, &filters, &weights, SiteScoringMeta::default());
        assert!(!r_bad.passed);
        assert_eq!(r_bad.reject_reasons.len(), 4);

        // Word-boundary check: "OurBits" and "DTS-HD.MA" must NOT trigger "TS",
        // and "HDChina" must NOT trigger "HC", while standalone "TS" / "HC" MUST trigger.
        filters.free_only = false;
        filters.require_chinese_sub = false;
        let safe_item = sample_item(
            2,
            "ourbits",
            "201",
            "Oppenheimer.2023.1080p.BluRay.DTS-HD.MA.5.1-OurBits",
        );
        let r_safe = score_torrent(safe_item, &filters, &weights, SiteScoringMeta::default());
        assert!(r_safe.passed, "false keyword block: {:?}", r_safe.reject_reasons);

        let cam_item = sample_item(
            2,
            "ourbits",
            "202",
            "Oppenheimer.2023.1080p.HC.TS.x264-BadGroup",
        );
        let r_cam = score_torrent(cam_item, &filters, &weights, SiteScoringMeta::default());
        assert!(!r_cam.passed);
        assert_eq!(r_cam.reject_reasons.len(), 2);
    }

    #[test]
    fn weighted_scoring_breakdown_matches_expected_math() {
        let filters = HardFilters::default();
        let weights = ScoringWeights::default();
        let mut item = sample_item(
            1,
            "hdsky",
            "500",
            "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.HEVC.DoVi.TrueHD.7.1.Atmos-WiKi",
        );
        item.promo = PromoType::TwoXFree;
        item.seeders = 100; // capped at 50 -> 50 * 0.2 = 10.0

        let scored = score_torrent(
            item,
            &filters,
            &weights,
            SiteScoringMeta {
                allow_hr: false,
                priority: 5, // 5 * 2.0 = 10.0
            },
        );
        assert!(scored.passed);
        // 40 (2160p) + 35 (REMUX) + 10 (DoVi) + 5 (Atmos) + 30 (WiKi) + 25 (2xFree) + 10 (seeders) + 10 (priority) = 165.0
        assert!((scored.total_score - 165.0).abs() < 1e-6, "got {} ({:?})", scored.total_score, scored.breakdown);
        assert_eq!(scored.breakdown.len(), 8);
    }

    #[test]
    fn cross_site_dedup_keeps_best_scoring_variant_and_ranks_passed_first() {
        let filters = HardFilters::default();
        let weights = ScoringWeights::default();
        let metas = HashMap::from([
            (1, SiteScoringMeta { allow_hr: false, priority: 2 }),
            (2, SiteScoringMeta { allow_hr: false, priority: 8 }),
        ]);

        // Same release on two sites (same info_hash): site 2 is 2xFree + higher priority -> should win
        let mut a = sample_item(
            1,
            "site_a",
            "10",
            "Dune.Part.Two.2024.2160p.WEB-DL.DDP5.1.Atmos.DV.H.265-ADWeb",
        );
        a.info_hash = Some("ABCDEF123456".to_string());
        a.promo = PromoType::None;

        let mut b = sample_item(
            2,
            "site_b",
            "99",
            "Dune.Part.Two.2024.2160p.WEB-DL.DDP5.1.Atmos.DV.H.265-ADWeb",
        );
        b.info_hash = Some("abcdef123456".to_string());
        b.promo = PromoType::TwoXFree;

        // A rejected high-res item (has HR) must rank AFTER passing lower-res item
        let mut c = sample_item(
            2,
            "site_b",
            "100",
            "Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.DoVi.TrueHD.Atmos-WiKi",
        );
        c.has_hr = true;

        let d = sample_item(
            1,
            "site_a",
            "11",
            "Dune.Part.Two.2024.1080p.BluRay.x264-HDS",
        );

        let ranked = select_and_rank(vec![a, b, c, d], &filters, &weights, &metas, true);
        assert_eq!(ranked.len(), 3); // a & b collapsed into 1
        assert_eq!(ranked[0].item.site_code, "site_b");
        assert_eq!(ranked[0].item.site_torrent_id, "99");
        assert!(ranked[0].passed);
        assert_eq!(ranked[1].item.site_torrent_id, "11");
        assert!(ranked[1].passed);
        assert_eq!(ranked[2].item.site_torrent_id, "100");
        assert!(!ranked[2].passed);

        let best = pick_best(&ranked).unwrap();
        assert_eq!(best.item.site_torrent_id, "99");
    }

    #[test]
    fn cross_site_dedup_without_hash_and_at_group_matching() {
        let filters = HardFilters::default();
        let weights = ScoringWeights::default();
        let metas = HashMap::from([
            (1, SiteScoringMeta { allow_hr: false, priority: 1 }),
            (2, SiteScoringMeta { allow_hr: false, priority: 5 }),
        ]);

        // Same title + within 2% size, no info_hash; group uses `DIY@CHD` (matches preferred "CHD")
        let mut s1 = sample_item(
            1,
            "site1",
            "1",
            "Inception.2010.2160p.UHD.BluRay.REMUX.HEVC-DIY@CHD",
        );
        s1.promo = PromoType::None;
        s1.size_bytes = 50_000_000_000;

        let mut s2 = sample_item(
            2,
            "site2",
            "2",
            "Inception.2010.2160p.UHD.BluRay.REMUX.HEVC-DIY@CHD",
        );
        s2.promo = PromoType::Free;
        s2.size_bytes = 50_500_000_000; // +1%

        let ranked = select_and_rank(vec![s1, s2], &filters, &weights, &metas, true);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].item.site_code, "site2");
        assert!(
            ranked[0]
                .breakdown
                .iter()
                .any(|f| f.dimension == "preferred_group" && (f.points - 30.0).abs() < 1e-6)
        );
    }
}
