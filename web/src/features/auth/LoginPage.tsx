import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { Navigate, useNavigate, useSearchParams } from "react-router-dom";
import { api } from "../../lib/api/client";
import { getAccessToken, setSession } from "../../lib/auth/store";
import { safeNext } from "../../lib/auth/safe-next";
import { describeLoginError } from "./login-errors";
import styles from "./LoginPage.module.css";

export function LoginPage() {
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const usernameRef = useRef<HTMLInputElement>(null);
  const next = safeNext(searchParams.get("next"));

  useEffect(() => {
    usernameRef.current?.focus();
  }, []);

  if (getAccessToken() !== null) {
    return <Navigate to={next} replace />;
  }

  const onSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (submitting) {
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const tokens = await api.login(username.trim(), password);
      setSession(tokens);
      navigate(next, { replace: true });
    } catch (caught) {
      setError(describeLoginError(caught));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className={styles.page}>
      <main className={styles.card}>
        <h1>Login Kantor</h1>
        <p className={styles.lead}>Portal Triage SOP - MO NCX</p>
        <p className={styles.notice}>
          Sesi disimpan hanya di memori browser. Memuat ulang halaman berarti login ulang.
        </p>
        {error === null ? null : (
          <p role="alert" className={styles.error}>
            {error}
          </p>
        )}
        <form onSubmit={(event) => void onSubmit(event)}>
          <div className={styles.field}>
            <label htmlFor="username">Username</label>
            <input
              id="username"
              name="username"
              ref={usernameRef}
              autoComplete="username"
              value={username}
              onChange={(event) => setUsername(event.target.value)}
              required
            />
          </div>
          <div className={styles.field}>
            <label htmlFor="password">Password</label>
            <input
              id="password"
              name="password"
              type="password"
              autoComplete="current-password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              required
            />
          </div>
          <button type="submit" className={styles.submit} disabled={submitting}>
            {submitting ? "Memproses..." : "Masuk"}
          </button>
        </form>
      </main>
    </div>
  );
}
