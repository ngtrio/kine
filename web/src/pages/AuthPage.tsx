import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Film, KeyRound, ShieldCheck } from "lucide-react";
import { api, ApiError } from "../api/client";

interface AuthPageProps {
  initialized: boolean;
}

export function AuthPage({ initialized }: AuthPageProps) {
  const queryClient = useQueryClient();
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
    <div className="min-h-screen flex items-center justify-center bg-slate-950 px-4">
      <div className="w-full max-w-md rounded-2xl border border-slate-800 bg-slate-900/90 p-8 shadow-2xl">
        <div className="mb-6 flex items-center gap-3">
          <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-indigo-500/15 text-indigo-400 ring-1 ring-indigo-500/30">
            <Film className="h-6 w-6" />
          </div>
          <div>
            <h1 className="text-xl font-semibold tracking-tight text-white">Kine</h1>
            <p className="text-xs text-slate-400">
              {initialized ? "私人 PT 影视自动化控制台" : "首次启动 · 创建管理员账号"}
            </p>
          </div>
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
            <label className="mb-1.5 block text-xs font-medium text-slate-300">
              管理员用户名
            </label>
            <input
              type="text"
              required
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              autoComplete="username"
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3.5 py-2.5 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none focus:ring-1 focus:ring-indigo-500"
            />
          </div>

          <div>
            <label className="mb-1.5 block text-xs font-medium text-slate-300">
              密码{!initialized && "（至少 8 位）"}
            </label>
            <input
              type="password"
              required
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              autoComplete={initialized ? "current-password" : "new-password"}
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3.5 py-2.5 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none focus:ring-1 focus:ring-indigo-500"
            />
          </div>

          {!initialized && (
            <div>
              <label className="mb-1.5 block text-xs font-medium text-slate-300">
                确认密码
              </label>
              <input
                type="password"
                required
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
                autoComplete="new-password"
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3.5 py-2.5 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none focus:ring-1 focus:ring-indigo-500"
              />
            </div>
          )}

          {localError && (
            <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3.5 py-2.5 text-xs text-rose-300">
              {localError}
            </div>
          )}

          <button
            type="submit"
            disabled={authMutation.isPending}
            className="flex w-full items-center justify-center gap-2 rounded-lg bg-indigo-600 px-4 py-2.5 text-sm font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
          >
            {initialized ? (
              <>
                <KeyRound className="h-4 w-4" />
                {authMutation.isPending ? "登录中..." : "登录"}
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
    </div>
  );
}
