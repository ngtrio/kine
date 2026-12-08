export type MediaType = "movie" | "tv";
export type PromoType = "none" | "half" | "free" | "two_x_free" | "two_x" | string;

export interface AuthStatus {
  initialized: boolean;
  authenticated: boolean;
  username: string | null;
}

export interface SystemEvent {
  id: number;
  level: "info" | "warn" | "error" | string;
  category: string;
  title: string;
  message: string;
  payload_json: string | null;
  acknowledged: boolean;
  created_at: string;
}

export interface DashboardCounts {
  sites_total: number;
  sites_enabled: number;
  subscriptions_active: number;
  manual_pending: number;
  unacked_alerts: number;
  scoring_profiles: number;
}

export interface DashboardResponse {
  counts: DashboardCounts;
  proxy_configured: boolean;
  recent_events: SystemEvent[];
}

export interface SettingsView {
  proxy_url: string | null;
  tmdb_use_proxy: boolean;
  has_tmdb_api_key: boolean;
  emby_url: string | null;
  has_emby_api_key: boolean;
  movies_dir: string;
  tv_dir: string;
  movie_template: string;
  tv_template: string;
  cookiecloud_mode: "builtin" | "external" | string;
  cookiecloud_external_url: string | null;
  cookiecloud_uuid: string;
  has_cookiecloud_password: boolean;
}

export interface UpdateSettingsPatch {
  proxy_url?: string;
  tmdb_use_proxy?: boolean;
  tmdb_api_key?: string;
  emby_url?: string;
  emby_api_key?: string;
  movies_dir?: string;
  tv_dir?: string;
  movie_template?: string;
  tv_template?: string;
  cookiecloud_mode?: string;
  cookiecloud_external_url?: string;
  cookiecloud_uuid?: string;
  cookiecloud_password?: string;
}

// ---------- M2: Sites & CookieCloud ----------

export interface SiteUserStats {
  uploaded_bytes: number;
  downloaded_bytes: number;
  ratio: number;
  bonus: number;
  seeding_count: number;
  seeding_bytes: number;
  hr_active_count: number;
}

export interface SiteStatsRow extends SiteUserStats {
  id: number;
  site_id: number;
  recorded_at: string;
}

export interface SiteStatsOverview {
  site_id: number;
  site_code: string;
  site_name: string;
  health_status: "healthy" | "ok" | "error" | "unknown" | string;
  latest_stats: SiteStatsRow | null;
}

export interface SiteView {
  id: number;
  code: string;
  name: string;
  engine: "mteam" | "piggo" | "nexusphp" | string;
  template_id: string | null;
  domain: string;
  rss_url: string | null;
  use_proxy: boolean;
  rate_limit_ms: number;
  priority: number;
  allow_hr: boolean;
  enabled: boolean;
  has_cookie: boolean;
  has_api_key: boolean;
  has_passkey: boolean;
  health_status: "healthy" | "ok" | "error" | "unknown" | string;
  last_error: string | null;
  last_checked_at: string | null;
  latest_stats: SiteStatsRow | null;
}

export interface CreateSiteInput {
  code: string;
  name: string;
  engine?: "mteam" | "piggo" | "nexusphp" | string;
  template_id?: string | null;
  domain: string;
  rss_url?: string | null;
  cookie?: string | null;
  api_key?: string | null;
  passkey?: string | null;
  use_proxy?: boolean;
  rate_limit_ms?: number;
  priority?: number;
  allow_hr?: boolean;
  enabled?: boolean;
}

export interface UpdateSitePatch {
  code?: string;
  name?: string;
  engine?: "mteam" | "piggo" | "nexusphp" | string;
  template_id?: string | null;
  domain?: string;
  rss_url?: string | null;
  cookie?: string | null;
  api_key?: string | null;
  passkey?: string | null;
  use_proxy?: boolean;
  rate_limit_ms?: number;
  priority?: number;
  allow_hr?: boolean;
  enabled?: boolean;
}

export interface SiteHealthResult {
  ok: boolean;
  message: string;
  latency_ms: number;
}

export interface SiteTemplateSummary {
  id: string;
  name: string;
  engine: string;
  default_domain: string;
  source: "builtin" | "custom" | string;
}

export interface ScheduledJobView {
  job_key: string;
  name: string;
  description: string;
  enabled: boolean;
  interval_secs: number;
  default_interval_secs: number;
  min_interval_secs: number;
  max_interval_secs: number;
  running: boolean;
  last_status: "idle" | "ok" | "error" | string;
  last_started_at: string | null;
  last_finished_at: string | null;
  last_duration_ms: number | null;
  last_summary: string | null;
  last_error: string | null;
  next_run_at: string | null;
}

export interface UpdateScheduledJobInput {
  enabled?: boolean;
  interval_secs?: number;
}

export interface ReloadTemplatesResult {
  loaded: number;
}

export interface CookieCloudSyncResult {
  matched_sites: string[];
  updated_count: number;
}

// ---------- M3: Discover, Search & Scoring ----------

export interface TmdbSearchResult {
  tmdb_id: number;
  media_type: MediaType | string;
  title: string;
  original_title: string | null;
  year: number | null;
  overview: string;
  poster_path: string | null;
  vote_average: number;
}

export interface TmdbSeasonSummary {
  season_number: number;
  name: string;
  episode_count: number;
  air_date: string | null;
}

export interface TmdbDetail {
  tmdb_id: number;
  imdb_id: string | null;
  media_type: MediaType | string;
  title: string;
  original_title: string | null;
  year: number | null;
  overview: string;
  poster_path: string | null;
  seasons: TmdbSeasonSummary[];
}

export interface TorrentItem {
  site_id: number;
  site_code: string;
  site_torrent_id: string;
  info_hash: string | null;
  title: string;
  subtitle: string;
  imdb_id: string | null;
  size_bytes: number;
  seeders: number;
  leechers: number;
  promo: PromoType;
  has_hr: boolean;
  download_url: string;
  details_url: string | null;
  published_at: string | null;
}

export interface ParsedMedia {
  title: string;
  original_title: string | null;
  year: number | null;
  media_type: MediaType | null;
  season: number | null;
  season_end?: number | null;
  episodes: number[];
  resolution: string | null;
  source: string | null;
  video_codec: string | null;
  hdr: string | null;
  audio: string | null;
  release_group: string | null;
  has_chinese_sub: boolean;
}

export interface ScoreFactor {
  dimension: string;
  label: string;
  points: number;
}

export interface ScoredTorrent {
  item: TorrentItem;
  parsed: ParsedMedia;
  passed: boolean;
  reject_reasons: string[];
  total_score: number;
  breakdown: ScoreFactor[];
}

export interface SiteSearchError {
  site_code: string;
  error: string;
}

export interface SearchTorrentsInput {
  keyword?: string;
  imdb_id?: string | null;
  tmdb_id?: number;
  media_type?: MediaType;
  site_ids?: number[];
  scoring_profile_id?: number;
  use_cache?: boolean;
}

export interface SearchTorrentsResponse {
  results: ScoredTorrent[];
  site_errors: SiteSearchError[];
}

export interface RssTorrentRow {
  id: number;
  site_id: number;
  site_code: string;
  site_torrent_id: string;
  info_hash: string | null;
  title: string;
  subtitle: string;
  imdb_id: string | null;
  tmdb_id: number | null;
  media_type: string | null;
  parsed: ParsedMedia | null;
  size_bytes: number;
  seeders: number;
  leechers: number;
  promo: PromoType;
  has_hr: boolean;
  download_url: string;
  details_url: string | null;
  published_at: string | null;
  fetched_at: string;
}

export interface HardFilters {
  exclude_hr: boolean;
  free_only: boolean;
  require_chinese_sub: boolean;
  min_seeders: number;
  min_size_gb: number | null;
  max_size_gb: number | null;
  blocked_keywords: string[];
}

export interface ScoringWeights {
  resolution: Record<string, number>;
  source: Record<string, number>;
  hdr: Record<string, number>;
  audio: Record<string, number>;
  preferred_groups: string[];
  preferred_group_bonus: number;
  promo: Record<string, number>;
  seeder_weight: number;
  seeder_cap: number;
  site_priority_weight: number;
}

export interface ScoringProfile {
  id: number;
  name: string;
  is_default: boolean;
  hard_filters: HardFilters;
  weights: ScoringWeights;
  updated_at: string;
}

export interface CreateScoringProfileInput {
  name: string;
  is_default?: boolean;
  hard_filters: HardFilters;
  weights: ScoringWeights;
}

export interface UpdateScoringProfilePatch {
  name?: string;
  is_default?: boolean;
  hard_filters?: HardFilters;
  weights?: ScoringWeights;
}

// ---------- M4: Downloaders & Transfers ----------

export interface DownloaderView {
  id: number;
  name: string;
  kind: "transmission" | string;
  rpc_url: string;
  username: string | null;
  has_password: boolean;
  default_download_dir: string;
  managed_label: string;
  is_default: boolean;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface CreateDownloaderInput {
  name: string;
  kind?: string;
  rpc_url: string;
  username?: string | null;
  password?: string | null;
  default_download_dir: string;
  managed_label?: string;
  is_default?: boolean;
  enabled?: boolean;
}

export interface UpdateDownloaderPatch {
  name?: string;
  kind?: string;
  rpc_url?: string;
  username?: string | null;
  password?: string | null;
  default_download_dir?: string;
  managed_label?: string;
  is_default?: boolean;
  enabled?: boolean;
}

export interface DownloaderTestResult {
  ok: boolean;
  version: string | null;
  error: string | null;
}

export type TorrentState =
  | "stopped"
  | "checking"
  | "queued"
  | "downloading"
  | "seeding"
  | "unknown"
  | string;

export interface DownloadTaskLive {
  percent_done: number;
  state: TorrentState;
  rate_download: number;
  rate_upload: number;
  eta_secs: number | null;
  upload_ratio: number;
  is_finished: boolean;
  local_error: string | null;
}

export interface DownloadTask {
  id: number;
  downloader_id: number;
  info_hash: string;
  site_id: number | null;
  site_torrent_id: string | null;
  tmdb_id: number | null;
  media_type: string | null;
  subscription_id: number | null;
  title: string;
  save_path: string;
  total_size_bytes: number;
  source: "app" | "manual_takeover" | string;
  status:
    | "queued"
    | "downloading"
    | "completed"
    | "organized"
    | "manual_pending"
    | "failed"
    | string;
  error_msg: string | null;
  created_at: string;
  completed_at: string | null;
  live?: DownloadTaskLive | null;
}

export interface RetryOrganizeResult {
  task: DownloadTask;
  linked: number;
  manual_pending: number;
  failed: number;
}

export interface PushDownloadInput {
  site_id: number;
  site_torrent_id: string;
  download_url: string;
  title: string;
  tmdb_id?: number | null;
  media_type?: MediaType | string | null;
  subscription_id?: number | null;
  downloader_id?: number | null;
  size_bytes?: number;
  info_hash?: string | null;
}

export interface MediaTransfer {
  id: number;
  download_task_id: number | null;
  source_path: string;
  target_path: string | null;
  tmdb_id: number | null;
  media_type: string | null;
  season: number | null;
  episode: number | null;
  status: "linked" | "manual_pending" | "failed" | string;
  error_msg: string | null;
  created_at: string;
}

export interface ResolveTransferInput {
  tmdb_id: number;
  media_type: MediaType;
  season?: number | null;
  episode?: number | null;
}

// ---------- M5: Subscriptions ----------

export interface SubscriptionEpisode {
  id: number;
  subscription_id: number;
  season: number;
  episode: number;
  air_date: string | null;
  status: "missing" | "downloading" | "organized" | "in_emby" | string;
  download_task_id: number | null;
}

export interface SubscriptionWithEpisodes {
  id: number;
  tmdb_id: number;
  imdb_id: string | null;
  media_type: MediaType | string;
  title: string;
  original_title: string | null;
  year: number | null;
  poster_path: string | null;
  season_number: number | null;
  scoring_profile_id: number | null;
  site_ids: number[];
  status: "active" | "completed" | "paused" | string;
  created_at: string;
  updated_at: string;
  episodes: SubscriptionEpisode[];
}

export interface CreateSubscriptionInput {
  tmdb_id: number;
  media_type: MediaType;
  season_number?: number | null;
  scoring_profile_id?: number | null;
  site_ids?: number[];
  title?: string | null;
  original_title?: string | null;
  year?: number | null;
  poster_path?: string | null;
  imdb_id?: string | null;
}

export interface UpdateSubscriptionPatch {
  status?: "active" | "completed" | "paused";
  scoring_profile_id?: number | null;
  site_ids?: number[];
  season_number?: number | null;
}

export interface SubscriptionSyncResult {
  matched: number;
  pushed: number;
  message: string;
}

// ---------- HTTP Transport ----------

export class ApiError extends Error {
  status: number;
  code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    credentials: "include",
    headers: {
      "Content-Type": "application/json",
      ...(init?.headers ?? {}),
    },
    ...init,
  });

  if (!res.ok) {
    let code = "http_error";
    let message = `请求失败 (${res.status})`;
    try {
      const data = (await res.json()) as { code?: string; error?: string };
      if (data.code) code = data.code;
      if (data.error) message = data.error;
    } catch {
      // ignore non-JSON error body
    }
    throw new ApiError(res.status, code, message);
  }

  if (res.status === 204) {
    return undefined as T;
  }
  const text = await res.text();
  if (!text) {
    return undefined as T;
  }
  return JSON.parse(text) as T;
}

export const api = {
  // Auth & Dashboard & Settings
  authStatus: () => request<AuthStatus>("/api/v1/auth/status"),
  setupAdmin: (username: string, password: string) =>
    request<{ user_id: number; username: string }>("/api/v1/auth/setup", {
      method: "POST",
      body: JSON.stringify({ username, password }),
    }),
  login: (username: string, password: string) =>
    request<{ user_id: number; username: string }>("/api/v1/auth/login", {
      method: "POST",
      body: JSON.stringify({ username, password }),
    }),
  logout: () =>
    request<void>("/api/v1/auth/logout", {
      method: "POST",
    }),
  changePassword: (current_password: string, new_password: string) =>
    request<{ ok: boolean; revoked_sessions: number }>("/api/v1/auth/change-password", {
      method: "POST",
      body: JSON.stringify({ current_password, new_password }),
    }),
  dashboard: () => request<DashboardResponse>("/api/v1/dashboard"),
  ackEvent: (id: number) =>
    request<{ ok: boolean }>(`/api/v1/events/${id}/ack`, {
      method: "POST",
    }),
  getSettings: () => request<SettingsView>("/api/v1/settings"),
  updateSettings: (patch: UpdateSettingsPatch) =>
    request<SettingsView>("/api/v1/settings", {
      method: "PUT",
      body: JSON.stringify(patch),
    }),

  // Sites (M2)
  listSites: () => request<SiteView[]>("/api/v1/sites"),
  createSite: (input: CreateSiteInput) =>
    request<SiteView>("/api/v1/sites", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  updateSite: (id: number, patch: UpdateSitePatch) =>
    request<SiteView>(`/api/v1/sites/${id}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  deleteSite: (id: number) =>
    request<{ ok?: boolean } | void>(`/api/v1/sites/${id}`, {
      method: "DELETE",
    }),
  testSite: (id: number) =>
    request<SiteHealthResult>(`/api/v1/sites/${id}/test`, {
      method: "POST",
    }),
  syncSiteStats: (id: number) =>
    request<SiteUserStats>(`/api/v1/sites/${id}/sync-stats`, {
      method: "POST",
    }),
  listSitesStats: () => request<SiteStatsOverview[]>("/api/v1/sites/stats"),
  listSiteStatsHistory: (id: number, limit = 30) =>
    request<SiteStatsRow[]>(`/api/v1/sites/${id}/stats?limit=${limit}`),
  listSiteTemplates: () => request<SiteTemplateSummary[]>("/api/v1/sites/templates"),
  reloadSiteTemplates: () =>
    request<ReloadTemplatesResult>("/api/v1/sites/reload-templates", {
      method: "POST",
    }),
  syncCookieCloud: () =>
    request<CookieCloudSyncResult>("/api/v1/sites/cookiecloud/sync", {
      method: "POST",
    }),

  // Discover, Search & RSS (M3)
  tmdbSearch: (q: string, mediaType: "all" | "movie" | "tv" = "all") => {
    const params = new URLSearchParams({ q, media_type: mediaType });
    return request<TmdbSearchResult[]>(`/api/v1/tmdb/search?${params.toString()}`);
  },
  tmdbDetail: (mediaType: string, tmdbId: number) =>
    request<TmdbDetail>(`/api/v1/tmdb/detail/${encodeURIComponent(mediaType)}/${tmdbId}`),
  searchTorrents: (input: SearchTorrentsInput) =>
    request<SearchTorrentsResponse>("/api/v1/search/torrents", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  searchRss: (q: string, limit = 50) => {
    const params = new URLSearchParams({ q, limit: String(limit) });
    return request<RssTorrentRow[]>(`/api/v1/rss/search?${params.toString()}`);
  },

  // Scoring Profiles (M3)
  listScoringProfiles: () => request<ScoringProfile[]>("/api/v1/scoring-profiles"),
  createScoringProfile: (input: CreateScoringProfileInput) =>
    request<ScoringProfile>("/api/v1/scoring-profiles", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  updateScoringProfile: (id: number, patch: UpdateScoringProfilePatch) =>
    request<ScoringProfile>(`/api/v1/scoring-profiles/${id}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  deleteScoringProfile: (id: number) =>
    request<{ ok?: boolean } | void>(`/api/v1/scoring-profiles/${id}`, {
      method: "DELETE",
    }),

  // Downloaders & Transfers (M4)
  listDownloaders: () => request<DownloaderView[]>("/api/v1/downloaders"),
  createDownloader: (input: CreateDownloaderInput) =>
    request<DownloaderView>("/api/v1/downloaders", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  updateDownloader: (id: number, patch: UpdateDownloaderPatch) =>
    request<DownloaderView>(`/api/v1/downloaders/${id}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  deleteDownloader: (id: number) =>
    request<{ ok: boolean }>(`/api/v1/downloaders/${id}`, {
      method: "DELETE",
    }),
  testDownloader: (id: number) =>
    request<DownloaderTestResult>(`/api/v1/downloaders/${id}/test`, {
      method: "POST",
    }),
  pushDownload: (input: PushDownloadInput) =>
    request<DownloadTask>("/api/v1/downloads/push", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  listDownloads: () => request<DownloadTask[]>("/api/v1/downloads"),
  syncDownloads: () =>
    request<{ ok: boolean; processed: number }>("/api/v1/downloads/sync", {
      method: "POST",
    }),
  deleteDownload: (
    id: number,
    options?: { delete_torrent?: boolean; delete_data?: boolean },
  ) => {
    const params = new URLSearchParams();
    if (options?.delete_torrent) params.set("delete_torrent", "true");
    if (options?.delete_data) params.set("delete_data", "true");
    const qs = params.toString();
    return request<{ ok: boolean; removed_from_downloader: boolean }>(
      `/api/v1/downloads/${id}${qs ? `?${qs}` : ""}`,
      { method: "DELETE" },
    );
  },
  pauseDownload: (id: number) =>
    request<{ ok: boolean }>(`/api/v1/downloads/${id}/pause`, {
      method: "POST",
    }),
  resumeDownload: (id: number) =>
    request<{ ok: boolean }>(`/api/v1/downloads/${id}/resume`, {
      method: "POST",
    }),
  retryDownloadOrganize: (id: number) =>
    request<RetryOrganizeResult>(`/api/v1/downloads/${id}/retry`, {
      method: "POST",
    }),
  listTransfers: () => request<MediaTransfer[]>("/api/v1/transfers"),
  listPendingTransfers: () => request<MediaTransfer[]>("/api/v1/transfers/pending"),
  resolveTransfer: (id: number, input: ResolveTransferInput) =>
    request<MediaTransfer>(`/api/v1/transfers/${id}/resolve`, {
      method: "POST",
      body: JSON.stringify(input),
    }),

  // Subscriptions (M5)
  listSubscriptions: () => request<SubscriptionWithEpisodes[]>("/api/v1/subscriptions"),
  createSubscription: (input: CreateSubscriptionInput) =>
    request<SubscriptionWithEpisodes>("/api/v1/subscriptions", {
      method: "POST",
      body: JSON.stringify(input),
    }),
  updateSubscription: (id: number, patch: UpdateSubscriptionPatch) =>
    request<SubscriptionWithEpisodes>(`/api/v1/subscriptions/${id}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  deleteSubscription: (id: number) =>
    request<{ ok: boolean }>(`/api/v1/subscriptions/${id}`, {
      method: "DELETE",
    }),
  syncSubscription: (id: number) =>
    request<SubscriptionSyncResult>(`/api/v1/subscriptions/${id}/sync`, {
      method: "POST",
    }),

  // Scheduled Jobs
  listScheduledJobs: () => request<ScheduledJobView[]>("/api/v1/jobs"),
  updateScheduledJob: (key: string, patch: UpdateScheduledJobInput) =>
    request<ScheduledJobView>(`/api/v1/jobs/${encodeURIComponent(key)}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  runScheduledJob: (key: string) =>
    request<ScheduledJobView>(`/api/v1/jobs/${encodeURIComponent(key)}/run`, {
      method: "POST",
    }),
};
