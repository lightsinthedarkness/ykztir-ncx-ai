/**
 * Placeholder shell for Task 1. Routes, auth and the triage workspace arrive in Task 3+;
 * this file only proves the toolchain, tokens and CSP-safe markup work together.
 */
export default function App() {
  return (
    <div className="app-shell">
      <a className="skip-link" href="#main">
        Lewati ke konten
      </a>
      <header className="app-header">
        <span className="app-brand">MO NCX · Portal Triage</span>
      </header>
      <main id="main" className="app-main">
        <h1>Portal Triage SOP</h1>
        <p className="app-lead">
          Antarmuka intranet untuk triage SOP non-DB. Semua jawaban bersifat advisory.
        </p>
      </main>
      <footer className="app-footer">
        Advisory only — tidak ada eksekusi ke Oracle atau Siebel.
      </footer>
    </div>
  );
}
