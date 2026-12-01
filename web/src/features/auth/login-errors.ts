import { ApiError } from "../../lib/api/types";

function formatTimestamp(raw: unknown): string | null {
  if (typeof raw !== "string" || raw.length === 0) {
    return null;
  }
  const date = new Date(raw);
  return Number.isNaN(date.getTime()) ? raw : date.toLocaleString("id-ID");
}

/** Maps every login failure onto one honest Indonesian sentence (spec §3.2). */
export function describeLoginError(error: unknown): string {
  if (!(error instanceof ApiError)) {
    return "Tidak dapat menghubungi server. Periksa koneksi lalu coba lagi.";
  }
  switch (error.code) {
    case "INVALID_CREDENTIALS":
      return "Username atau password salah.";
    case "ACCOUNT_LOCKED": {
      const until = formatTimestamp(error.details?.locked_until);
      return until === null
        ? "Akun terkunci sementara setelah percobaan login berulang."
        : "Akun terkunci sementara. Coba lagi setelah " + until + ".";
    }
    case "RATE_LIMITED": {
      const seconds = error.details?.retry_after_secs;
      return typeof seconds === "number"
        ? "Terlalu banyak percobaan. Coba lagi dalam " + String(seconds) + " detik."
        : "Terlalu banyak percobaan login. Coba lagi nanti.";
    }
    default: {
      const suffix =
        error.requestId === undefined ? "" : " (ID permintaan: " + error.requestId + ")";
      return "Login gagal [" + error.code + "]. Coba lagi" + suffix + ".";
    }
  }
}
