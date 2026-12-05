import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Check,
  HardDrive,
  Lock,
  Save,
  Settings2,
  SlidersHorizontal,
} from "lucide-react";
import { api, ApiError, type UpdateSettingsPatch } from "../api/client";
import { DownloadersSection } from "../components/settings/DownloadersSection";
import { ScoringProfilesSection } from "../components/settings/ScoringProfilesSection";

export type SettingsTab = "general" | "downloaders" | "scoring";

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

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">系统设置</h2>
          <p className="text-xs text-slate-400">
            所有密钥与下载器凭据均采用 AES-256-GCM 加密写入 SQLite
          </p>
        </div>

        {/* Settings Sub-Navigation */}
        <div className="inline-flex flex-wrap rounded-xl border border-slate-800 bg-slate-900 p-1">
          <button
            type="button"
            onClick={() => setActiveTab("general")}
            className={`inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              activeTab === "general"
                ? "bg-indigo-600 text-white"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <Settings2 className="h-3.5 w-3.5" />
            基础与媒体库
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("downloaders")}
            className={`inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              activeTab === "downloaders"
                ? "bg-indigo-600 text-white"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <HardDrive className="h-3.5 w-3.5" />
            Transmission 下载器
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("scoring")}
            className={`inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              activeTab === "scoring"
                ? "bg-indigo-600 text-white"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            选种打分档位
          </button>
        </div>
      </div>

      {/* TAB 1: GENERAL SETTINGS */}
      {activeTab === "general" && (
        <>
          {isLoading || !data ? (
            <div className="text-sm text-slate-400">正在加载系统设置...</div>
          ) : (
            <form
              className="max-w-3xl space-y-6"
              onSubmit={(e) => {
                e.preventDefault();
                setFeedback(null);
                saveMutation.mutate();
              }}
            >
              <div className="flex items-center justify-between">
                <span className="text-xs text-slate-400">
                  修改代理地址后双 HTTP 客户端将通过原子热切换立即生效
                </span>
                <button
                  type="submit"
                  disabled={saveMutation.isPending}
                  className="inline-flex items-center gap-2 rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
                >
                  <Save className="h-4 w-4" />
                  {saveMutation.isPending ? "保存中..." : "保存配置"}
                </button>
              </div>

              {feedback && (
                <div
                  className={`flex items-center gap-2 rounded-lg border px-4 py-2.5 text-xs ${
                    feedback.ok
                      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                      : "border-rose-500/30 bg-rose-500/10 text-rose-300"
                  }`}
                >
                  {feedback.ok && <Check className="h-4 w-4" />}
                  {feedback.text}
                </div>
              )}

              {/* 1. Proxy & TMDB */}
              <section className="space-y-4 rounded-xl border border-slate-800 bg-slate-900/70 p-5">
                <h3 className="text-sm font-medium text-white">网络代理与 TMDB</h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 block text-xs text-slate-300">
                      全局 HTTP / SOCKS5 代理地址（留空则清空代理）
                    </label>
                    <input
                      type="text"
                      placeholder="例如 http://127.0.0.1:7890 或 socks5h://127.0.0.1:1080"
                      value={proxyUrl}
                      onChange={(e) => setProxyUrl(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>

                  <div className="flex items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3.5 py-2.5 sm:col-span-2">
                    <div>
                      <div className="text-sm text-slate-200">TMDB 请求走代理</div>
                      <div className="text-xs text-slate-500">
                        各 PT 站点会在站点管理页各自独立配置是否走代理
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={tmdbUseProxy}
                      onChange={(e) => setTmdbUseProxy(e.target.checked)}
                      className="h-4 w-4 accent-indigo-500"
                    />
                  </div>

                  <div className="sm:col-span-2">
                    <label className="mb-1.5 flex items-center justify-between text-xs text-slate-300">
                      <span>TMDB API Key（v3 / Read Access Token）</span>
                      {data.has_tmdb_api_key && (
                        <span className="inline-flex items-center gap-1 text-emerald-400">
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
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                </div>
              </section>

              {/* 2. Emby */}
              <section className="space-y-4 rounded-xl border border-slate-800 bg-slate-900/70 p-5">
                <h3 className="text-sm font-medium text-white">Emby 媒体服务器</h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="mb-1.5 block text-xs text-slate-300">Emby 地址</label>
                    <input
                      type="text"
                      placeholder="http://192.168.1.10:8096"
                      value={embyUrl}
                      onChange={(e) => setEmbyUrl(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                  <div>
                    <label className="mb-1.5 flex items-center justify-between text-xs text-slate-300">
                      <span>Emby API Key</span>
                      {data.has_emby_api_key && (
                        <span className="text-emerald-400">已加密存储</span>
                      )}
                    </label>
                    <input
                      type="password"
                      placeholder={
                        data.has_emby_api_key ? "••••••••（留空不变）" : "输入 Emby API Key"
                      }
                      value={embyApiKey}
                      onChange={(e) => setEmbyApiKey(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                </div>
              </section>

              {/* 3. CookieCloud */}
              <section className="space-y-4 rounded-xl border border-slate-800 bg-slate-900/70 p-5">
                <h3 className="text-sm font-medium text-white">CookieCloud 同步</h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="mb-1.5 block text-xs text-slate-300">运行模式</label>
                    <select
                      value={cookiecloudMode}
                      onChange={(e) => setCookiecloudMode(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 focus:border-indigo-500 focus:outline-none"
                    >
                      <option value="builtin">内置服务端（浏览器插件直推本程序）</option>
                      <option value="external">外部拉取（对接已有 CookieCloud 服务）</option>
                    </select>
                  </div>
                  <div>
                    <label className="mb-1.5 block text-xs text-slate-300">UUID（用户 KEY）</label>
                    <input
                      type="text"
                      value={cookiecloudUuid}
                      onChange={(e) => setCookiecloudUuid(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                  {cookiecloudMode === "external" && (
                    <div className="sm:col-span-2">
                      <label className="mb-1.5 block text-xs text-slate-300">
                        外部 CookieCloud 地址
                      </label>
                      <input
                        type="text"
                        placeholder="https://cookiecloud.example.com"
                        value={cookiecloudExternalUrl}
                        onChange={(e) => setCookiecloudExternalUrl(e.target.value)}
                        className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
                      />
                    </div>
                  )}
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 flex items-center justify-between text-xs text-slate-300">
                      <span>端到端加密密码</span>
                      {data.has_cookiecloud_password && (
                        <span className="text-emerald-400">已加密存储</span>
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
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                </div>
              </section>

              {/* 4. Media Library & Naming Templates */}
              <section className="space-y-4 rounded-xl border border-slate-800 bg-slate-900/70 p-5">
                <h3 className="text-sm font-medium text-white">硬链接目录与命名模板</h3>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="mb-1.5 block text-xs text-slate-300">电影目录（Movies）</label>
                    <input
                      type="text"
                      value={moviesDir}
                      onChange={(e) => setMoviesDir(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                  <div>
                    <label className="mb-1.5 block text-xs text-slate-300">剧集目录（TV）</label>
                    <input
                      type="text"
                      value={tvDir}
                      onChange={(e) => setTvDir(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 block text-xs text-slate-300">电影命名模板</label>
                    <input
                      type="text"
                      value={movieTemplate}
                      onChange={(e) => setMovieTemplate(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                  <div className="sm:col-span-2">
                    <label className="mb-1.5 block text-xs text-slate-300">剧集命名模板</label>
                    <input
                      type="text"
                      value={tvTemplate}
                      onChange={(e) => setTvTemplate(e.target.value)}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
                    />
                  </div>
                </div>
              </section>
            </form>
          )}
        </>
      )}

      {/* TAB 2: TRANSMISSION DOWNLOADERS */}
      {activeTab === "downloaders" && <DownloadersSection />}

      {/* TAB 3: SCORING PROFILES */}
      {activeTab === "scoring" && <ScoringProfilesSection />}
    </div>
  );
}
