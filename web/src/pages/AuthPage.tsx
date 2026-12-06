import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { KeyRound, Moon, ShieldCheck, Sun } from "lucide-react";
import { api, ApiError } from "../api/client";
import { useTheme } from "../lib/theme";

interface AuthPageProps {
  initialized: boolean;
}

export function AuthPage({ initialized }: AuthPageProps) {
  const queryClient = useQueryClient();
  const { theme, toggleTheme } = useTheme();
  const [username, setUsername] = useState("admin");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const authMutation = useMutation({
    mutationFn: async () => {
      if (!initialized) {
        if (password.length < 8) {
          throw new Error("管理员密码至少需要 8 位字符");
        }
        if (password !== confirmPassword) {
          throw new Error("两次输入的密码不一致");
        }
        return api.setupAdmin(username.trim(), password);
      }
      return api.login(username.trim(), password);
    },
    onSuccess: async () => {
      setLocalError(null);
      await queryClient.invalidateQueries({ queryKey: ["auth-status"] });
    },
    onError: (err: unknown) => {
      if (err instanceof ApiError) {
        setLocalError(err.status === 401 ? "用户名或密码错误" : err.message);
      } else if (err instanceof Error) {
        setLocalError(err.message);
      } else {
        setLocalError("操作失败，请重试");
      }
    },
  });

  return (
    <div className="kine-grain relative flex min-h-screen items-center justify-center bg-kine-bg px-4 text-kine-body">
      {/* Subtle warm ceiling wash */}
      <div
        className="pointer-events-none fixed inset-x-0 top-0 h-80 opacity-80"
        style={{
          background:
            "radial-gradient(ellipse 60% 100% at 50% -25%, var(--kine-spotlight), transparent 75%)",
        }}
      />

      {/* Top-right theme switcher */}
      <button
        type="button"
        onClick={toggleTheme}
        title={theme === "dark" ? "切换浅色纸墨主题" : "切换深色暗房主题"}
        className="kine-btn-ghost fixed right-4 top-4 z-20 px-3 py-1.5"
      >
        {theme === "dark" ? <Sun className="h-3.5 w-3.5 text-kine-accent" /> : <Moon className="h-3.5 w-3.5 text-kine-accent" />}
        <span>{theme === "dark" ? "纸墨浅色" : "暗房深色"}</span>
      </button>

      <div className="relative z-10 w-full max-w-md overflow-hidden rounded border border-kine-line/16 bg-kine-surface shadow-2xl">
        {/* Top Architectural Bar */}
        <div className="flex items-center justify-between border-b border-kine-line/12 bg-kine-dock px-6 py-3 font-tech text-[10px] uppercase tracking-[0.22em] text-kine-muted">
          <span className="inline-flex items-center gap-2 text-kine-accent-text">
            <span className="h-2 w-2 rounded-[1px] bg-kine-accent" />
            KINE // V1.0
          </span>
          <span>RUST PT ENGINE</span>
        </div>

        <div className="p-7 sm:p-8">
          <div className="mb-7 space-y-1.5">
            <h1 className="font-editorial text-3xl font-medium tracking-[0.08em] text-kine-ink">
              KINE
            </h1>
            <p className="text-xs leading-relaxed text-kine-secondary">
              {initialized
                ? "私人放映台与 PT 选种自动化控制台 · 请验证管理员凭据"
                : "首次启动引导 · 创建本地管理员账号并初始化加密凭据库"}
            </p>
          </div>

          <form
            className="space-y-4"
            onSubmit={(e) => {
              e.preventDefault();
              setLocalError(null);
              authMutation.mutate();
            }}
          >
            <div>
              <label className="mb-1.5 block font-tech text-[11px] uppercase tracking-wider text-kine-secondary">
                管理员用户名
              </label>
              <input
                type="text"
                required
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
                className="kine-input py-2.5"
              />
            </div>

            <div>
              <label className="mb-1.5 block font-tech text-[11px] uppercase tracking-wider text-kine-secondary">
                密码{!initialized && "（至少 8 位）"}
              </label>
              <input
                type="password"
                required
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete={initialized ? "current-password" : "new-password"}
                className="kine-input py-2.5"
              />
            </div>

            {!initialized && (
              <div>
                <label className="mb-1.5 block font-tech text-[11px] uppercase tracking-wider text-kine-secondary">
                  确认密码
                </label>
                <input
                  type="password"
                  required
                  value={confirmPassword}
                  onChange={(e) => setConfirmPassword(e.target.value)}
                  autoComplete="new-password"
                  className="kine-input py-2.5"
                />
              </div>
            )}

            {localError && (
              <div className="rounded border border-kine-crimson/40 bg-kine-banner-err px-3.5 py-2.5 text-xs text-kine-crimson-text">
                {localError}
              </div>
            )}

            <button
              type="submit"
              disabled={authMutation.isPending}
              className="kine-btn-primary mt-2 w-full py-2.5 text-sm"
            >
              {initialized ? (
                <>
                  <KeyRound className="h-4 w-4" />
                  {authMutation.isPending ? "验证中..." : "进入放映控制台"}
                </>
              ) : (
                <>
                  <ShieldCheck className="h-4 w-4" />
                  {authMutation.isPending ? "初始化中..." : "创建管理员并进入"}
                </>
              )}
            </button>
          </form>
        </div>

        <div className="flex items-center justify-between border-t border-kine-line/10 bg-kine-dock px-6 py-2.5 font-tech text-[10px] text-kine-muted">
          <span>ARGON2ID · AES-256-GCM</span>
          <span>LOCAL SESSION</span>
        </div>
      </div>
    </div>
  );
}
