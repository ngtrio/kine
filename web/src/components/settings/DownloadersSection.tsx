import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Check,
  Edit3,
  HardDrive,
  Lock,
  Plus,
  Star,
  Trash2,
  Wifi,
} from "lucide-react";
import {
  api,
  type CreateDownloaderInput,
  type DownloaderView,
  type UpdateDownloaderPatch,
} from "../../api/client";
import { Badge } from "../Badge";
import { Modal } from "../Modal";
import { extractErrorMessage } from "../../lib/format";

interface DownloaderFormState {
  name: string;
  rpc_url: string;
  username: string;
  password: string;
  clear_password: boolean;
  default_download_dir: string;
  managed_label: string;
  watch_dir_prefix: string;
  is_default: boolean;
  enabled: boolean;
}

const DEFAULT_FORM: DownloaderFormState = {
  name: "Transmission 主实例",
  rpc_url: "http://127.0.0.1:9091/transmission/rpc",
  username: "",
  password: "",
  clear_password: false,
  default_download_dir: "/data/downloads",
  managed_label: "kine",
  watch_dir_prefix: "/data/downloads",
  is_default: true,
  enabled: true,
};

export function DownloadersSection() {
  const queryClient = useQueryClient();
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<DownloaderView | null>(null);
  const [form, setForm] = useState<DownloaderFormState>(DEFAULT_FORM);
  const [formError, setFormError] = useState<string | null>(null);
  const [testingId, setTestingId] = useState<number | null>(null);
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);

  const { data: downloaders = [], isLoading, error } = useQuery({
    queryKey: ["downloaders"],
    queryFn: api.listDownloaders,
  });

  const testMutation = useMutation({
    mutationFn: async (dl: DownloaderView) => {
      setTestingId(dl.id);
      const res = await api.testDownloader(dl.id);
      return { dl, res };
    },
    onSuccess: ({ dl, res }) => {
      setBanner({
        ok: res.ok,
        text: res.ok
          ? `${dl.name} 连接正常（Transmission ${res.version ?? "RPC Ready"}）`
          : `${dl.name} 连接失败：${res.error ?? "无法连接 RPC"}`,
      });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "连接测试失败") }),
    onSettled: () => setTestingId(null),
  });

  const saveMutation = useMutation({
    mutationFn: async () => {
      const name = form.name.trim();
      const rpcUrl = form.rpc_url.trim();
      const downloadDir = form.default_download_dir.trim();
      if (!name || !rpcUrl || !downloadDir) {
        throw new Error("请填写实例名称、RPC 地址与默认下载目录");
      }

      if (!editing) {
        const input: CreateDownloaderInput = {
          name,
          kind: "transmission",
          rpc_url: rpcUrl,
          username: form.username.trim() || null,
          default_download_dir: downloadDir,
          managed_label: form.managed_label.trim() || "kine",
          watch_dir_prefix: form.watch_dir_prefix.trim() || null,
          is_default: form.is_default,
          enabled: form.enabled,
        };
        if (form.password.trim()) input.password = form.password.trim();
        return api.createDownloader(input);
      }

      const patch: UpdateDownloaderPatch = {
        name,
        kind: "transmission",
        rpc_url: rpcUrl,
        username: form.username.trim(),
        default_download_dir: downloadDir,
        managed_label: form.managed_label.trim() || "kine",
        watch_dir_prefix: form.watch_dir_prefix.trim(),
        is_default: form.is_default,
        enabled: form.enabled,
      };
      if (form.clear_password) {
        patch.password = "";
      } else if (form.password.trim()) {
        patch.password = form.password.trim();
      }
      return api.updateDownloader(editing.id, patch);
    },
    onSuccess: async (saved) => {
      setModalOpen(false);
      setEditing(null);
      setFormError(null);
      setBanner({
        ok: true,
        text: editing ? `已更新下载器「${saved.name}」` : `已添加下载器「${saved.name}」`,
      });
      await queryClient.invalidateQueries({ queryKey: ["downloaders"] });
    },
    onError: (err) => setFormError(extractErrorMessage(err, "保存下载器失败")),
  });

  const deleteMutation = useMutation({
    mutationFn: (id: number) => api.deleteDownloader(id),
    onSuccess: async () => {
      setBanner({ ok: true, text: "已删除下载器实例" });
      await queryClient.invalidateQueries({ queryKey: ["downloaders"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "删除失败") }),
  });

  const openCreate = () => {
    setEditing(null);
    setForm({
      ...DEFAULT_FORM,
      is_default: downloaders.length === 0,
    });
    setFormError(null);
    setModalOpen(true);
  };

  const openEdit = (dl: DownloaderView) => {
    setEditing(dl);
    setForm({
      name: dl.name,
      rpc_url: dl.rpc_url,
      username: dl.username ?? "",
      password: "",
      clear_password: false,
      default_download_dir: dl.default_download_dir,
      managed_label: dl.managed_label || "kine",
      watch_dir_prefix: dl.watch_dir_prefix ?? "",
      is_default: dl.is_default,
      enabled: dl.enabled,
    });
    setFormError(null);
    setModalOpen(true);
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h3 className="font-editorial text-lg text-kine-ink">Transmission 下载器多实例管理</h3>
          <p className="text-xs text-kine-muted">
            支持多台 NAS / Transmission JSON-RPC 实例；含接管标签（默认{" "}
            <code className="font-tech text-kine-accent-text">kine</code>）与监控目录前缀
          </p>
        </div>
        <button type="button" onClick={openCreate} className="kine-btn-primary py-2">
          <Plus className="h-4 w-4" />
          添加 Transmission 实例
        </button>
      </div>

      {banner && (
        <div
          className={`flex items-center justify-between rounded border px-4 py-2.5 text-xs ${
            banner.ok
              ? "border-kine-sage/35 bg-kine-sage/10 text-kine-sage-text"
              : "border-kine-crimson/40 bg-kine-crimson/12 text-kine-crimson-text"
          }`}
        >
          <span className="inline-flex items-center gap-1.5">
            {banner.ok && <Check className="h-3.5 w-3.5" />}
            {banner.text}
          </span>
          <button
            type="button"
            onClick={() => setBanner(null)}
            className="font-tech text-[10px] text-kine-secondary hover:text-kine-ink"
          >
            关闭
          </button>
        </div>
      )}

      {isLoading ? (
        <div className="py-8 font-tech text-xs text-kine-muted">LOADING DOWNLOADERS...</div>
      ) : error ? (
        <div className="rounded border border-kine-crimson/40 bg-kine-crimson/12 p-4 text-xs text-kine-crimson-text">
          加载下载器失败：{extractErrorMessage(error)}
        </div>
      ) : downloaders.length === 0 ? (
        <div className="border border-kine-line/10 bg-kine-surface px-6 py-14 text-center">
          <HardDrive className="mx-auto h-8 w-8 text-kine-accent/60" />
          <p className="mt-3 font-editorial text-base text-kine-ink">尚未配置 Transmission 下载器</p>
          <p className="mt-1 text-xs text-kine-muted">
            添加一个实例后即可一键推送种子下载，并自动接管手动添加的已完成任务
          </p>
          <button type="button" onClick={openCreate} className="kine-btn-primary mt-4 inline-flex py-2">
            <Plus className="h-3.5 w-3.5" /> 添加下载器
          </button>
        </div>
      ) : (
        <div className="grid gap-4 lg:grid-cols-2">
          {downloaders.map((dl) => {
            const isTesting = testingId === dl.id;
            return (
              <div
                key={dl.id}
                className="flex flex-col justify-between space-y-4 rounded border border-kine-line/12 bg-kine-surface p-4"
              >
                <div className="space-y-3">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div>
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-editorial text-base text-kine-ink">{dl.name}</span>
                        {dl.is_default && (
                          <Badge className="bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35">
                            <Star className="h-2.5 w-2.5" /> 默认实例
                          </Badge>
                        )}
                        <Badge
                          className={
                            dl.enabled
                              ? "bg-kine-sage/14 text-kine-sage-text ring-kine-sage/35"
                              : "bg-kine-surface-2 text-kine-muted ring-kine-line/12"
                          }
                        >
                          {dl.enabled ? "已启用" : "已禁用"}
                        </Badge>
                      </div>
                      <div className="mt-1 font-tech text-xs text-kine-muted">{dl.rpc_url}</div>
                    </div>

                    <div className="flex items-center gap-1.5">
                      <button
                        type="button"
                        disabled={isTesting}
                        onClick={() => {
                          setBanner(null);
                          testMutation.mutate(dl);
                        }}
                        className="kine-btn-ghost px-2.5 py-1 text-[11px]"
                      >
                        <Wifi className={`h-3 w-3 ${isTesting ? "animate-pulse" : ""}`} />
                        {isTesting ? "测试中" : "测试"}
                      </button>
                      <button
                        type="button"
                        onClick={() => openEdit(dl)}
                        title="编辑"
                        className="rounded border border-kine-line/14 p-1.5 text-kine-secondary transition hover:border-kine-accent hover:text-kine-accent-text"
                      >
                        <Edit3 className="h-3.5 w-3.5" />
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          if (window.confirm(`确定删除下载器「${dl.name}」？`)) {
                            deleteMutation.mutate(dl.id);
                          }
                        }}
                        title="删除"
                        className="rounded border border-kine-line/14 p-1.5 text-kine-muted transition hover:border-kine-crimson hover:text-kine-crimson-text"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>

                  <div className="grid gap-2.5 rounded border border-kine-line/8 bg-kine-bg p-3 text-xs sm:grid-cols-2">
                    <div>
                      <span className="font-tech text-[10px] uppercase text-kine-faint">
                        默认下载目录
                      </span>
                      <div
                        className="mt-0.5 truncate font-tech text-kine-body"
                        title={dl.default_download_dir}
                      >
                        {dl.default_download_dir}
                      </div>
                    </div>
                    <div>
                      <span className="font-tech text-[10px] uppercase text-kine-faint">
                        接管标签
                      </span>
                      <div className="mt-0.5 font-tech text-kine-accent">{dl.managed_label}</div>
                    </div>
                    <div>
                      <span className="font-tech text-[10px] uppercase text-kine-faint">
                        监控目录前缀
                      </span>
                      <div
                        className="mt-0.5 truncate font-tech text-kine-secondary"
                        title={dl.watch_dir_prefix ?? ""}
                      >
                        {dl.watch_dir_prefix || "（未设置，仅按标签接管）"}
                      </div>
                    </div>
                    <div>
                      <span className="font-tech text-[10px] uppercase text-kine-faint">
                        RPC 认证
                      </span>
                      <div className="mt-0.5 flex items-center gap-1.5 text-kine-secondary">
                        <span>{dl.username || "无用户名"}</span>
                        {dl.has_password && (
                          <Badge className="bg-kine-sage/10 text-kine-sage-text ring-kine-sage/28">
                            <Lock className="h-2.5 w-2.5" /> 已加密
                          </Badge>
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Create / Edit Modal */}
      <Modal
        open={modalOpen}
        onClose={() => setModalOpen(false)}
        title={editing ? `编辑下载器 · ${editing.name}` : "添加 Transmission 实例"}
        subtitle="请确保 Transmission 下载目录与 Emby 媒体库挂载在同一文件系统根下以启用零占用硬链接"
        maxWidthClass="max-w-xl"
        footer={
          <>
            <button
              type="button"
              onClick={() => setModalOpen(false)}
              className="kine-btn-ghost px-4 py-2"
            >
              取消
            </button>
            <button
              type="button"
              disabled={saveMutation.isPending}
              onClick={() => {
                setFormError(null);
                saveMutation.mutate();
              }}
              className="kine-btn-primary px-4 py-2"
            >
              {saveMutation.isPending ? "保存中..." : editing ? "保存修改" : "创建实例"}
            </button>
          </>
        }
      >
        <div className="space-y-3.5">
          {formError && (
            <div className="rounded border border-kine-crimson/40 bg-kine-crimson/12 px-3 py-2 text-xs text-kine-crimson-text">
              {formError}
            </div>
          )}

          <div>
            <label className="mb-1 block text-xs text-kine-secondary">实例名称</label>
            <input
              type="text"
              value={form.name}
              onChange={(e) => setForm({ ...form, name: e.target.value })}
              className="kine-input"
            />
          </div>

          <div>
            <label className="mb-1 block text-xs text-kine-secondary">Transmission RPC 地址</label>
            <input
              type="text"
              placeholder="http://192.168.1.10:9091/transmission/rpc"
              value={form.rpc_url}
              onChange={(e) => setForm({ ...form, rpc_url: e.target.value })}
              className="kine-input font-tech text-xs"
            />
          </div>

          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1 block text-xs text-kine-secondary">RPC 用户名（可选）</label>
              <input
                type="text"
                value={form.username}
                onChange={(e) => setForm({ ...form, username: e.target.value })}
                className="kine-input"
              />
            </div>
            <div>
              <label className="mb-1 flex items-center justify-between text-xs text-kine-secondary">
                <span>RPC 密码</span>
                {editing?.has_password && (
                  <label className="inline-flex cursor-pointer items-center gap-1 text-[11px] text-kine-sage">
                    已存储
                    <input
                      type="checkbox"
                      checked={form.clear_password}
                      onChange={(e) => setForm({ ...form, clear_password: e.target.checked })}
                      className="ml-1 accent-kine-crimson"
                    />
                    <span className="text-kine-crimson-text">清空</span>
                  </label>
                )}
              </label>
              <input
                type="password"
                disabled={form.clear_password}
                placeholder={editing?.has_password ? "••••••••（留空不变）" : "输入 RPC 密码"}
                value={form.password}
                onChange={(e) => setForm({ ...form, password: e.target.value })}
                className="kine-input"
              />
            </div>
          </div>

          <div>
            <label className="mb-1 block text-xs text-kine-secondary">默认下载目录（容器内路径）</label>
            <input
              type="text"
              placeholder="/data/downloads"
              value={form.default_download_dir}
              onChange={(e) => setForm({ ...form, default_download_dir: e.target.value })}
              className="kine-input font-tech text-xs"
            />
          </div>

          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1 block text-xs text-kine-secondary">接管标签（默认 kine）</label>
              <input
                type="text"
                placeholder="kine"
                value={form.managed_label}
                onChange={(e) => setForm({ ...form, managed_label: e.target.value })}
                className="kine-input font-tech text-xs"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-kine-secondary">
                监控目录前缀（watch_dir_prefix，可选）
              </label>
              <input
                type="text"
                placeholder="/data/downloads/pt"
                value={form.watch_dir_prefix}
                onChange={(e) => setForm({ ...form, watch_dir_prefix: e.target.value })}
                className="kine-input font-tech text-xs"
              />
            </div>
          </div>

          <div className="grid gap-3 sm:grid-cols-2">
            <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3 py-2.5">
              <span className="text-xs text-kine-body">设为默认推送实例</span>
              <input
                type="checkbox"
                checked={form.is_default}
                onChange={(e) => setForm({ ...form, is_default: e.target.checked })}
                className="kine-check"
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3 py-2.5">
              <span className="text-xs text-kine-body">启用该下载器</span>
              <input
                type="checkbox"
                checked={form.enabled}
                onChange={(e) => setForm({ ...form, enabled: e.target.checked })}
                className="kine-check"
              />
            </label>
          </div>
        </div>
      </Modal>
    </div>
  );
}
