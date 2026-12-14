import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { Navigate, useNavigate, useSearchParams } from "react-router-dom";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import {
  getAccessToken,
  getTerminationReason,
  setSession,
} from "../../lib/auth/store";
import { safeNext } from "../../lib/auth/safe-next";
import { describeLoginError } from "./login-errors";
import styles from "./LoginPage.module.css";

export function LoginPage() {
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [error, setError] = useState<string | null>(() =>
    getTerminationReason() === "security"
      ? "Sesi diakhiri karena alasan keamanan."
      : null,
  );
  const [submitting, setSubmitting] = useState(false);
  const [retryAt, setRetryAt] = useState<number | null>(null);
  const usernameRef = useRef<HTMLInputElement>(null);
  const next = safeNext(searchParams.get("next"));

  useEffect(() => {
    usernameRef.current?.focus();
  }, []);

  useEffect(() => {
    if (retryAt === null) {
      return;
    }
    const delay = Math.max(0, retryAt - Date.now());
    const timer = setTimeout(() => setRetryAt(null), delay);
    return () => clearTimeout(timer);
  }, [retryAt]);

  const coolingDown = retryAt !== null;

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
      setPassword("");
      if (caught instanceof ApiError) {
        const seconds = caught.details?.retry_after_secs;
        if (
          caught.code === "RATE_LIMITED" &&
          typeof seconds === "number" &&
          Number.isFinite(seconds) &&
          seconds > 0
        ) {
          setRetryAt(Date.now() + seconds * 1000);
        } else if (caught.code === "ACCOUNT_LOCKED") {
          const lockedUntil = caught.details?.locked_until;
          if (typeof lockedUntil === "string") {
            const timestamp = Date.parse(lockedUntil);
            if (Number.isFinite(timestamp) && timestamp > Date.now()) {
              setRetryAt(timestamp);
            }
          }
        }
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className={styles.page}>
      <div className={styles.frame}>
        <aside className={styles.showcase} aria-label="Ringkasan Platform MO NCX AI">
          <div className={styles.brandRow}>
            <span className={styles.emblem} aria-hidden="true">
              NCX
            </span>
            <span className={styles.brandLabel}>MO NCX · Internal AI</span>
          </div>
          <h2 className={styles.showcaseTitle}>
            Triage SOP &amp; Otomasi Operasi Berbasis Bukti
          </h2>
          <p className={styles.showcaseText}>
            Asisten SOP intranet 100% on-premises untuk segmen EBIS, RETAIL, WIBS, dan GENERAL —
            terhubung dengan Papan Kanban &amp; Visual Workflow DAG.
          </p>
          <ul className={styles.featureList}>
            <li className={styles.featureItem}>
              <span className={styles.featureDot} aria-hidden="true" />
              <span>Hybrid RAG dengan sitasi dokumen &amp; halaman SOP</span>
            </li>
            <li className={styles.featureItem}>
              <span className={styles.featureDot} aria-hidden="true" />
              <span>Advisory-Only &amp; Zero Direct DB / Zero SSH (ADR-002)</span>
            </li>
            <li className={styles.featureItem}>
              <span className={styles.featureDot} aria-hidden="true" />
              <span>Kanban Kolaboratif, Live SSE &amp; Investigasi AI</span>
            </li>
          </ul>
        </aside>

        <main className={styles.card}>
          <div className={styles.cardHeader}>
            <h1>Login Kantor</h1>
            <p className={styles.lead}>Portal Triage SOP - MO NCX</p>
          </div>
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
                autoCapitalize="none"
                spellCheck={false}
                placeholder="Masukkan username kantor"
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                required
              />
            </div>
            <div className={styles.field}>
              <label htmlFor="password">Password</label>
              <div className={styles.passwordWrap}>
                <input
                  id="password"
                  name="password"
                  type={showPassword ? "text" : "password"}
                  autoComplete="current-password"
                  placeholder="Masukkan password"
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  required
                />
                <button
                  type="button"
                  className={styles.togglePw}
                  onClick={() => setShowPassword((prev) => !prev)}
                  aria-pressed={showPassword}
                >
                  {showPassword ? "Sembunyikan" : "Tampilkan"}
                </button>
              </div>
            </div>
            <button
              type="submit"
              className={styles.submit}
              disabled={submitting || coolingDown}
            >
              {submitting ? "Memproses..." : "Masuk"}
            </button>
          </form>
        </main>
      </div>
    </div>
  );
}
