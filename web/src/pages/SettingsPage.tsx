import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Check,
  Clock,
  HardDrive,
  KeyRound,
  Lock,
  Save,
  Settings2,
  SlidersHorizontal,
} from "lucide-react";
import { api, ApiError, type UpdateSettingsPatch } from "../api/client";
import { DownloadersSection } from "../components/settings/DownloadersSection";
import { ScheduledJobsSection } from "../components/settings/ScheduledJobsSection";
import { ScoringProfilesSection } from "../components/settings/ScoringProfilesSection";

export type SettingsTab = "general" | "downloaders" | "scoring" | "jobs";

interface SettingsPageProps {
  initialTab?: SettingsTab;
}

export function SettingsPage({ initialTab = "general" }: SettingsPageProps) {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  const { data, isLoading } = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
  });

  const [proxyUrl, setProxyUrl] = useState("");
  const [tmdbUseProxy, setTmdbUseProxy] = useState(true);
  const [tmdbApiKey, setTmdbApiKey] = useState("");
  const [embyUrl, setEmbyUrl] = useState("");
  const [embyApiKey, setEmbyApiKey] = useState("");
  const [moviesDir, setMoviesDir] = useState("");
  const [tvDir, setTvDir] = useState("");
  const [movieTemplate, setMovieTemplate] = useState("");
  const [tvTemplate, setTvTemplate] = useState("");
  const [cookiecloudMode, setCookiecloudMode] = useState("builtin");
  const [cookiecloudExternalUrl, setCookiecloudExternalUrl] = useState("");
  const [cookiecloudUuid, setCookiecloudUuid] = useState("");
  const [cookiecloudPassword, setCookiecloudPassword] = useState("");
  const [feedback, setFeedback] = useState<{ ok: boolean; text: string } | null>(null);
  const [currentPassword, setCurrentPassword] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [passwordFeedback, setPasswordFeedback] = useState<{ ok: boolean; text: string } | null>(
    null,
  );

  useEffect(() => {
    if (!data) return;
    setProxyUrl(data.proxy_url ?? "");
    setTmdbUseProxy(data.tmdb_use_proxy);
    setEmbyUrl(data.emby_url ?? "");
    setMoviesDir(data.movies_dir);
    setTvDir(data.tv_dir);
    setMovieTemplate(data.movie_template);
    setTvTemplate(data.tv_template);
    setCookiecloudMode(data.cookiecloud_mode);
    setCookiecloudExternalUrl(data.cookiecloud_external_url ?? "");
    setCookiecloudUuid(data.cookiecloud_uuid);
  }, [data]);

  const saveMutation = useMutation({
    mutationFn: () => {
      const patch: UpdateSettingsPatch = {
        proxy_url: proxyUrl,
        tmdb_use_proxy: tmdbUseProxy,
        emby_url: embyUrl,
        movies_dir: moviesDir,
        tv_dir: tvDir,
        movie_template: movieTemplate,
        tv_template: tvTemplate,
        cookiecloud_mode: cookiecloudMode,
        cookiecloud_external_url: cookiecloudExternalUrl,
        cookiecloud_uuid: cookiecloudUuid,
      };
      if (tmdbApiKey.trim()) patch.tmdb_api_key = tmdbApiKey.trim();
      if (embyApiKey.trim()) patch.emby_api_key = embyApiKey.trim();
      if (cookiecloudPassword.trim()) patch.cookiecloud_password = cookiecloudPassword.trim();
      return api.updateSettings(patch);
    },
    onSuccess: async () => {
      setTmdbApiKey("");
      setEmbyApiKey("");
      setCookiecloudPassword("");
      setFeedback({ ok: true, text: "设置已加密保存，代理池已实时生效" });
      await queryClient.invalidateQueries({ queryKey: ["settings"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err: unknown) => {
      const msg =
        err instanceof ApiError
          ? err.message
          : err instanceof Error
            ? err.message
            : "保存失败";
      setFeedback({ ok: false, text: msg });
    },
  });

  const changePasswordMutation = useMutation({
    mutationFn: async () => {
      if (!currentPassword) {
        throw new Error("请输入当前密码");
      }
      if (newPassword.length < 8) {
        throw new Error("新密码长度不能少于 8 位");
      }
      if (newPassword !== confirmPassword) {
        throw new Error("两次输入的新密码不一致");
      }
      return api.changePassword(currentPassword, newPassword);
    },
    onSuccess: (res) => {
      setCurrentPassword("");
      setNewPassword("");
      setConfirmPassword("");
      setPasswordFeedback({
        ok: true,
        text:
          res.revoked_sessions > 0
            ? `密码已修改，并已注销其他 ${res.revoked_sessions} 个设备会话`
            : "管理员密码已更新",
      });
    },
    onError: (err: unknown) => {
      const msg =
        err instanceof ApiError
          ? err.message
          : err instanceof Error
            ? err.message
            : "修改密码失败";
      setPasswordFeedback({ ok: false, text: msg });
    },
  });

  return (
    <div className="divide-y divide-kine-line/10">
      {/* Header & Sub-Nav */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-surface px-5 py-4">
        <div>
          <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
            06 // SYSTEM CONFIGURATION
          </div>
          <h2 className="mt-0.5 font-editorial text-xl text-kine-ink">系统设置</h2>
        </div>

        <div className="inline-flex flex-wrap rounded border border-kine-line/14 bg-kine-bg p-0.5">
          <button
            type="button"
            onClick={() => setActiveTab("general")}
            className={`inline-flex items-center gap-1.5 rounded-[3px] px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "general"
                ? "bg-kine-accent text-kine-on-accent"
                : "text-kine-muted hover:text-kine-body"
            }`}
          >
            <Settings2 className="h-3.5 w-3.5" />
            基础与媒体库
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("downloaders")}
            className={`inline-flex items-center gap-1.5 rounded-[3px] px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "downloaders"
                ? "bg-kine-accent text-kine-on-accent"
                : "text-kine-muted hover:text-kine-body"
            }`}
          >
            <HardDrive className="h-3.5 w-3.5" />
            Transmission 下载器
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("scoring")}
            className={`inline-flex items-center gap-1.5 rounded-[3px] px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "scoring"
                ? "bg-kine-accent text-kine-on-accent"
                : "text-kine-muted hover:text-kine-body"
            }`}
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            选种打分档位
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("jobs")}
            className={`inline-flex items-center gap-1.5 rounded-[3px] px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "jobs"
                ? "bg-kine-accent text-kine-on-accent"
                : "text-kine-muted hover:text-kine-body"
            }`}
          >
            <Clock className="h-3.5 w-3.5" />
            定时任务
          </button>
        </div>
      </div>

      {/* TAB 1: GENERAL SETTINGS */}
      {activeTab === "general" && (
        <div className="p-5">
          {isLoading || !data ? (
            <div className="py-10 font-tech text-xs text-kine-muted">
              LOADING CONFIGURATION...
            </div>
          ) : (
            <div className="max-w-3xl space-y-5">
            <form
              className="space-y-5"
              onSubmit={(e) => {
                e.preventDefault();
                setFeedback(null);
                saveMutation.mutate();
              }}
            >
              <div className="flex flex-wrap items-center justify-between gap-3">
                <span className="text-xs text-kine-muted">
                  所有密钥均以 AES-256-GCM 写入 SQLite；修改代理后双 HTTP 客户端立即热切换
                </span>
                <button
                  type="submit"
                  disabled={saveMutation.isPending}
                  className="kine-btn-primary px-4 py-2"
                >
                  <Save className="h-3.5 w-3.5" />
                  {saveMutation.isPending ? "保存中..." : "保存配置"}
                </button>
              </div>

              {feedback && (
                <div
                  className={`flex items-center gap-2 rounded border px-4 py-2.5 text-xs ${
                    feedback.ok
                      ? "border-kine-sage/35 bg-kine-sage/10 text-kine-sage-text"
                      : "border-kine-crimson/40 bg-kine-crimson/12 text-kine-crimson-text"
                  }`}
                >
                  {feedback.ok && <Check className="h-4 w-4" />}
                  {feedback.text}
                </div>
              )}

              {/* 1. Proxy & TMDB */}
              <section className="space-y-4 rounded border border-kine-line/10 bg-kine-surface p-5">
                <h3 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-accent">
                  01 // 网络代理与 TMDB
                </h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 block text-xs text-kine-secondary">
                      全局 HTTP / SOCKS5 代理地址（留空则清空代理）
                    </label>
                    <input
                      type="text"
                      placeholder="例如 http://127.0.0.1:7890 或 socks5h://127.0.0.1:1080"
                      value={proxyUrl}
                      onChange={(e) => setProxyUrl(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>

                  <div className="flex items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3.5 py-2.5 sm:col-span-2">
                    <div>
                      <div className="text-xs font-medium text-kine-body">TMDB 请求走代理</div>
                      <div className="text-[11px] text-kine-muted">
                        各 PT 站点会在站点管理页各自独立配置是否走代理
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={tmdbUseProxy}
                      onChange={(e) => setTmdbUseProxy(e.target.checked)}
                      className="kine-check"
                    />
                  </div>

                  <div className="sm:col-span-2">
                    <label className="mb-1.5 flex items-center justify-between text-xs text-kine-secondary">
                      <span>TMDB API Key（v3 / Read Access Token）</span>
                      {data.has_tmdb_api_key && (
                        <span className="inline-flex items-center gap-1 text-kine-sage">
                          <Lock className="h-3 w-3" /> 已加密存储（留空保持不变）
                        </span>
                      )}
                    </label>
                    <input
                      type="password"
                      placeholder={
                        data.has_tmdb_api_key ? "••••••••（输入新值覆盖）" : "输入 TMDB API Key"
                      }
                      value={tmdbApiKey}
                      onChange={(e) => setTmdbApiKey(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                </div>
              </section>

              {/* 2. Emby */}
              <section className="space-y-4 rounded border border-kine-line/10 bg-kine-surface p-5">
                <h3 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-accent">
                  02 // Emby 媒体服务器
                </h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="mb-1.5 block text-xs text-kine-secondary">Emby 地址</label>
                    <input
                      type="text"
                      placeholder="http://192.168.1.10:8096"
                      value={embyUrl}
                      onChange={(e) => setEmbyUrl(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                  <div>
                    <label className="mb-1.5 flex items-center justify-between text-xs text-kine-secondary">
                      <span>Emby API Key</span>
                      {data.has_emby_api_key && (
                        <span className="text-kine-sage">已加密存储</span>
                      )}
                    </label>
                    <input
                      type="password"
                      placeholder={
                        data.has_emby_api_key ? "••••••••（留空不变）" : "输入 Emby API Key"
                      }
                      value={embyApiKey}
                      onChange={(e) => setEmbyApiKey(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                </div>
              </section>

              {/* 3. CookieCloud */}
              <section className="space-y-4 rounded border border-kine-line/10 bg-kine-surface p-5">
                <h3 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-accent">
                  03 // CookieCloud 同步
                </h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="mb-1.5 block text-xs text-kine-secondary">运行模式</label>
                    <select
                      value={cookiecloudMode}
                      onChange={(e) => setCookiecloudMode(e.target.value)}
                      className="kine-select w-full py-2 text-sm"
                    >
                      <option value="builtin">内置服务端（浏览器插件直推本程序）</option>
                      <option value="external">外部拉取（对接已有 CookieCloud 服务）</option>
                    </select>
                  </div>
                  <div>
                    <label className="mb-1.5 block text-xs text-kine-secondary">UUID（用户 KEY）</label>
                    <input
                      type="text"
                      value={cookiecloudUuid}
                      onChange={(e) => setCookiecloudUuid(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                  {cookiecloudMode === "external" && (
                    <div className="sm:col-span-2">
                      <label className="mb-1.5 block text-xs text-kine-secondary">
                        外部 CookieCloud 地址
                      </label>
                      <input
                        type="text"
                        placeholder="https://cookiecloud.example.com"
                        value={cookiecloudExternalUrl}
                        onChange={(e) => setCookiecloudExternalUrl(e.target.value)}
                        className="kine-input font-tech text-xs"
                      />
                    </div>
                  )}
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 flex items-center justify-between text-xs text-kine-secondary">
                      <span>端到端加密密码</span>
                      {data.has_cookiecloud_password && (
                        <span className="text-kine-sage">已加密存储</span>
                      )}
                    </label>
                    <input
                      type="password"
                      placeholder={
                        data.has_cookiecloud_password
                          ? "••••••••（留空不变）"
                          : "与浏览器插件一致的加密密码"
                      }
                      value={cookiecloudPassword}
                      onChange={(e) => setCookiecloudPassword(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                </div>
              </section>

              {/* 4. Media Library & Naming Templates */}
              <section className="space-y-4 rounded border border-kine-line/10 bg-kine-surface p-5">
                <h3 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-accent">
                  04 // 硬链接目录与命名模板
                </h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="mb-1.5 block text-xs text-kine-secondary">电影目录（Movies）</label>
                    <input
                      type="text"
                      value={moviesDir}
                      onChange={(e) => setMoviesDir(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                  <div>
                    <label className="mb-1.5 block text-xs text-kine-secondary">剧集目录（TV）</label>
                    <input
                      type="text"
                      value={tvDir}
                      onChange={(e) => setTvDir(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 block text-xs text-kine-secondary">电影命名模板</label>
                    <input
                      type="text"
                      value={movieTemplate}
                      onChange={(e) => setMovieTemplate(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 block text-xs text-kine-secondary">剧集命名模板</label>
                    <input
                      type="text"
                      value={tvTemplate}
                      onChange={(e) => setTvTemplate(e.target.value)}
                      className="kine-input font-tech text-xs"
                    />
                  </div>
                </div>
              </section>
            </form>

            {/* 5. Admin Password Security */}
            <form
              className="space-y-4 rounded border border-kine-line/10 bg-kine-surface p-5"
              onSubmit={(e) => {
                e.preventDefault();
                setPasswordFeedback(null);
                changePasswordMutation.mutate();
              }}
            >
              <div className="flex flex-wrap items-center justify-between gap-3">
                <h3 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-accent">
                  05 // 管理员账号安全
                </h3>
                <button
                  type="submit"
                  disabled={changePasswordMutation.isPending}
                  className="kine-btn-ghost px-3.5 py-1.5 text-xs"
                >
                  <KeyRound className="h-3.5 w-3.5" />
                  {changePasswordMutation.isPending ? "修改中..." : "更新密码"}
                </button>
              </div>

              {passwordFeedback && (
                <div
                  className={`flex items-center gap-2 rounded border px-4 py-2.5 text-xs ${
                    passwordFeedback.ok
                      ? "border-kine-sage/35 bg-kine-sage/10 text-kine-sage-text"
                      : "border-kine-crimson/40 bg-kine-crimson/12 text-kine-crimson-text"
                  }`}
                >
                  {passwordFeedback.ok && <Check className="h-4 w-4" />}
                  {passwordFeedback.text}
                </div>
              )}

              <div className="grid gap-4 sm:grid-cols-3">
                <div>
                  <label className="mb-1.5 block text-xs text-kine-secondary">当前密码</label>
                  <input
                    type="password"
                    autoComplete="current-password"
                    value={currentPassword}
                    onChange={(e) => setCurrentPassword(e.target.value)}
                    placeholder="输入当前登录密码"
                    className="kine-input font-tech text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1.5 block text-xs text-kine-secondary">
                    新密码（至少 8 位）
                  </label>
                  <input
                    type="password"
                    autoComplete="new-password"
                    value={newPassword}
                    onChange={(e) => setNewPassword(e.target.value)}
                    placeholder="输入新密码"
                    className="kine-input font-tech text-xs"
                  />
                </div>
                <div>
                  <label className="mb-1.5 block text-xs text-kine-secondary">确认新密码</label>
                  <input
                    type="password"
                    autoComplete="new-password"
                    value={confirmPassword}
                    onChange={(e) => setConfirmPassword(e.target.value)}
                    placeholder="再次输入新密码"
                    className="kine-input font-tech text-xs"
                  />
                </div>
              </div>
              <p className="text-[11px] text-kine-muted">
                修改密码后会保持当前浏览器登录状态，并自动注销其他设备上的历史会话。
              </p>
            </form>
            </div>
          )}
        </div>
      )}

      {/* TAB 2: TRANSMISSION DOWNLOADERS */}
      {activeTab === "downloaders" && (
        <div className="p-5">
          <DownloadersSection />
        </div>
      )}

      {/* TAB 3: SCORING PROFILES */}
      {activeTab === "scoring" && (
        <div className="p-5">
          <ScoringProfilesSection />
        </div>
      )}

      {/* TAB 4: SCHEDULED JOBS */}
      {activeTab === "jobs" && (
        <div className="p-5">
          <ScheduledJobsSection />
        </div>
      )}
    </div>
  );
}
