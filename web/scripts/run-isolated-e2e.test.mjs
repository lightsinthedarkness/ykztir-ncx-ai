import assert from "node:assert/strict";
import { spawnSync as realSpawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { EventEmitter } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { stripTypeScriptTypes } from "node:module";
import net from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import test from "node:test";
import { pathToFileURL } from "node:url";
import {
  attachRedactedPipe,
  buildCandidateEnv,
  buildFixtureIds,
  buildPlaywrightEnv,
  buildProbeEnv,
  buildPsqlEnv,
  claimDisposablePgOwnership,
  claimDisposableQdrantOwnership,
  defaultDestroyDisposableStores,
  isLoopbackIp,
  normalizeIp,
  parsePsqlConnection,
  preflightDisposablePg,
  readQdrantCollectionState,
  redactSecrets,
  runIsolatedAndProbe,
  runIsolatedE2e,
  validateIsolatedConfig,
  withoutUrlVars,
} from "./run-isolated-e2e.mjs";

const SYNTHETIC_JWT_SECRET = randomBytes(24).toString("hex");
const SCRIPT_PATH = resolve(import.meta.dirname, "run-isolated-e2e.mjs");
const CHAT_SPEC_PATH = resolve(import.meta.dirname, "../e2e/chat-flows.spec.ts");

const BASE_VALID_ENV = {
  E2E_BASE_URL: "http://127.0.0.1:18080",
  E2E_ALLOW_LOOPBACK: "1",
  E2E_APPROVED_ORIGINS: "http://127.0.0.1:18080",
  E2E_DISPOSABLE_STORES: "1",
  E2E_PROVISION_DISPOSABLE_QDRANT: "1",
  E2E_ISOLATED_DB_URL: "postgres://triage_e2e:pass@127.0.0.1:55432/triage_e2e",
  E2E_APPROVED_DB_HOSTS: "127.0.0.1:55432",
  E2E_ISOLATED_QDRANT_URL: "http://127.0.0.1:16334",
  E2E_APPROVED_QDRANT_HOSTS: "127.0.0.1:16334",
  E2E_JWT_SECRET: SYNTHETIC_JWT_SECRET,
  E2E_BGE_MODEL_PATH: "package.json",
  E2E_BGE_TOKENIZER_DIR: ".",
  E2E_CANDIDATE_BIN: "package.json",
  E2E_DIST_DIR: ".",
  E2E_LIVE_UAT_HOSTS: "uat.internal.example,10.20.30.40,100.76.159.99",
};

function createMockChild({
  pid = 42424,
  exitOnKill = true,
  earlyExit = null,
  spawnError = null,
  withPipes = false,
} = {}) {
  const child = new EventEmitter();
  child.pid = pid;
  child.exitCode = null;
  child.signalCode = null;
  child.kills = [];
  if (withPipes) {
    child.stdout = new PassThrough();
    child.stderr = new PassThrough();
  }
  child.kill = (sig) => {
    child.kills.push(sig);
    if (exitOnKill && child.exitCode === null && child.signalCode === null) {
      setTimeout(() => {
        child.signalCode = sig;
        child.stdout?.end();
        child.stderr?.end();
        child.emit("exit", null, sig);
      }, 15);
    }
    return true;
  };
  if (spawnError !== null) {
    setTimeout(() => {
      child.emit("error", spawnError);
    }, 5);
  } else if (earlyExit !== null) {
    setTimeout(() => {
      child.stdout?.end();
      child.stderr?.end();
      child.exitCode = earlyExit;
      child.emit("exit", earlyExit, null);
    }, 5);
  }
  return child;
}

function extractDollarLiteral(sql, pattern) {
  const match = pattern.exec(sql);
  if (!match) {
    return null;
  }
  return match[2];
}

function makeFakeSpawnSync({
  pwStatus = 0,
  pwStdout = "",
  pwStderr = "",
  activeDb = "triage_e2e",
  initialObjects = null,
  initialTables = [],
  objectsRemaining = "",
  ownerRows = null,
  ownerTableExists = null,
  overrideOwnerRunId = null,
  onDropExecuted,
  capture,
} = {}) {
  let publicObjects =
    initialObjects !== null
      ? [...initialObjects]
      : initialTables.map((t) => `rel(r):${t}`);
  let ownerTableCreated =
    ownerTableExists !== null
      ? ownerTableExists
      : publicObjects.includes("rel(r):_e2e_run_owner") ||
        ownerRows !== null ||
        overrideOwnerRunId !== null;
  let storedOwnerRows =
    ownerRows !== null
      ? [...ownerRows]
      : overrideOwnerRunId !== null
        ? [overrideOwnerRunId]
        : [];
  let dropped = false;
  return (cmd, args, opts) => {
    if (capture) {
      capture.push({ cmd, args, opts });
    }
    if (args?.includes("--hash-password")) {
      return {
        status: 0,
        stdout: "$argon2id$v=19$m=19456,t=2,p=1$synthetic$hashvalue\n",
        stderr: "",
      };
    }
    if (args?.includes("--migrate-only")) {
      return { status: 0, stdout: "migrations applied\n", stderr: "" };
    }
    if (cmd === "psql") {
      assert.ok(args.includes("-XAt"), `expected psql -XAt, got ${JSON.stringify(args)}`);
      assert.ok(args.includes("-h"), `expected psql -h, got ${JSON.stringify(args)}`);
      assert.ok(args.includes("-d"), `expected psql -d, got ${JSON.stringify(args)}`);
      assert.equal(
        args.some((a) => String(a).includes("://")),
        false,
        "psql argv must never contain a DB connection URL",
      );
      const sql = String(opts?.input ?? "");
      if (sql.trim() === "SELECT current_database();") {
        return { status: 0, stdout: `${activeDb}\n`, stderr: "" };
      }
      if (sql.includes("DROP SCHEMA IF EXISTS public CASCADE")) {
        const expectedDb = extractDollarLiteral(
          sql,
          /v_db IS DISTINCT FROM \$([a-z0-9_]*)\$([\s\S]*?)\$\1\$/i,
        );
        const expectedRunId = extractDollarLiteral(
          sql,
          /v_owner IS DISTINCT FROM \$([a-z0-9_]*)\$([\s\S]*?)\$\1\$/i,
        );
        if (expectedDb !== activeDb) {
          return {
            status: 1,
            stdout: "",
            stderr: `ERROR: Disposable PG ownership check failed: expected database ${String(expectedDb)}, got ${activeDb}`,
          };
        }
        if (!ownerTableCreated) {
          return {
            status: 1,
            stdout: "",
            stderr: "ERROR: Disposable PG ownership check failed: public._e2e_run_owner is missing",
          };
        }
        if (storedOwnerRows.length !== 1) {
          return {
            status: 1,
            stdout: "",
            stderr: `ERROR: Disposable PG runId ownership check failed: expected 1 owner row, got ${storedOwnerRows.length}`,
          };
        }
        if (storedOwnerRows[0] !== expectedRunId) {
          return {
            status: 1,
            stdout: "",
            stderr: "ERROR: Disposable PG runId ownership check failed: exact run_id mismatch",
          };
        }
        dropped = true;
        ownerTableCreated = false;
        storedOwnerRows = [];
        publicObjects = [];
        if (onDropExecuted) {
          onDropExecuted();
        }
        return { status: 0, stdout: "", stderr: "" };
      }
      if (sql.includes("CREATE TABLE public._e2e_run_owner")) {
        const expectedDb = extractDollarLiteral(
          sql,
          /v_db IS DISTINCT FROM \$([a-z0-9_]*)\$([\s\S]*?)\$\1\$/i,
        );
        const expectedRunId = extractDollarLiteral(
          sql,
          /VALUES \(\$([a-z0-9_]*)\$([\s\S]*?)\$\1\$\)/i,
        );
        if (expectedDb !== activeDb) {
          return {
            status: 1,
            stdout: "",
            stderr: `ERROR: Disposable PG ownership claim failed: expected database ${String(expectedDb)}, got ${activeDb}`,
          };
        }
        if (publicObjects.length > 0) {
          if (
            publicObjects.length === 1 &&
            publicObjects[0] === "rel(r):_e2e_run_owner" &&
            ownerTableCreated &&
            storedOwnerRows.length === 1 &&
            storedOwnerRows[0] === expectedRunId
          ) {
            return { status: 0, stdout: "", stderr: "" };
          }
          return {
            status: 1,
            stdout: "",
            stderr: `ERROR: Refusing to claim occupied PostgreSQL public schema (${publicObjects.join(", ")})`,
          };
        }
        ownerTableCreated = true;
        storedOwnerRows = expectedRunId !== null ? [expectedRunId] : [];
        publicObjects = ["rel(r):_e2e_run_owner"];
        return { status: 0, stdout: "", stderr: "" };
      }
      if (sql.includes("pg_catalog.pg_class")) {
        if (dropped) {
          return { status: 0, stdout: objectsRemaining ? `${objectsRemaining}\n` : "", stderr: "" };
        }
        return {
          status: 0,
          stdout: publicObjects.length > 0 ? `${publicObjects.join("\n")}\n` : "",
          stderr: "",
        };
      }
      return { status: 0, stdout: "", stderr: "" };
    }
    if (cmd === "pnpm" && args?.[0] === "exec" && args?.[1] === "playwright") {
      return { status: pwStatus, stdout: pwStdout, stderr: pwStderr };
    }
    return { status: 0, stdout: "", stderr: "" };
  };
}

function makeDisposableQdrantFetch({
  initiallyExists = false,
  initialPoints = [],
  initialStatus = "green",
  deleteStatus = 200,
  postDeleteGetStatus = 404,
  overrideSentinelRunId = null,
  allowDuplicateCreate = false,
  overridePointsCount = null,
  overrideScrollPoints = null,
  overrideScrollNextOffset = null,
  scrollCalls = null,
  events,
} = {}) {
  let exists = initiallyExists;
  let deleted = false;
  const points = new Map(initialPoints.map((pt) => [String(pt.id), pt]));
  return async (url, init) => {
    const u = String(url);
    const method = String(init?.method ?? "GET").toUpperCase();
    if (u.endsWith("/points/scroll")) {
      const reqBody = JSON.parse(String(init?.body ?? "{}"));
      if (scrollCalls) {
        scrollCalls.push(reqBody);
      }
      if (events) {
        events.push("qdrant_scroll");
      }
      const sourcePoints = overrideScrollPoints !== null ? overrideScrollPoints : [...points.values()];
      const limit = Number.isInteger(reqBody.limit) && reqBody.limit > 0 ? reqBody.limit : sourcePoints.length;
      const slice = sourcePoints.slice(0, limit).map((pt) => ({
        id: pt.id,
        ...(reqBody.with_payload !== false ? { payload: pt.payload ?? null } : {}),
        ...(reqBody.with_vector === true ? { vector: pt.vector ?? null } : {}),
      }));
      const nextOffset =
        overrideScrollNextOffset !== null
          ? overrideScrollNextOffset
          : sourcePoints.length > limit
            ? String(sourcePoints[limit].id)
            : null;
      return new Response(
        JSON.stringify({
          result: { points: slice, next_page_offset: nextOffset },
        }),
        { status: 200 },
      );
    }
    if (u.includes("/points?wait=true") && method === "PUT") {
      if (events) events.push("qdrant_claim_sentinel");
      const body = JSON.parse(String(init?.body ?? "{}"));
      for (const pt of body.points ?? []) {
        points.set(String(pt.id), pt);
      }
      return new Response(JSON.stringify({ result: { status: "completed" } }), { status: 200 });
    }
    if (u.includes("/points/") && method === "GET") {
      const ptId = decodeURIComponent(u.split("/points/")[1]);
      const pt = points.get(ptId);
      if (!pt && overrideSentinelRunId === null) {
        return new Response("not found", { status: 404 });
      }
      const payload =
        overrideSentinelRunId !== null
          ? { _e2e_owner_run_id: overrideSentinelRunId, _e2e_sentinel: true }
          : (pt?.payload ?? {});
      return new Response(JSON.stringify({ result: { id: ptId, payload } }), { status: 200 });
    }
    if (u.includes("/collections/sop_chunks_v1")) {
      if (method === "PUT") {
        if (events) events.push("qdrant_create");
        if (exists && !allowDuplicateCreate) {
          return new Response(
            JSON.stringify({ status: { error: "Collection sop_chunks_v1 already exists" } }),
            { status: 409 },
          );
        }
        exists = true;
        deleted = false;
        return new Response(JSON.stringify({ result: true }), { status: 200 });
      }
      if (method === "DELETE") {
        if (events) events.push("qdrant_delete");
        deleted = deleteStatus >= 200 && deleteStatus < 300;
        if (deleted) {
          exists = false;
          points.clear();
        }
        return new Response(JSON.stringify({ result: true }), { status: deleteStatus });
      }
      if (deleted) {
        if (events) events.push("qdrant_verify_deleted");
        return new Response(
          postDeleteGetStatus === 404
            ? "not found"
            : JSON.stringify({ result: { status: initialStatus, points_count: points.size } }),
          { status: postDeleteGetStatus },
        );
      }
      if (!exists) {
        if (events) events.push("qdrant_before_missing");
        return new Response("not found", { status: 404 });
      }
      if (events) events.push("qdrant_before");
      return new Response(
        JSON.stringify({
          result: {
            status: initialStatus,
            points_count: overridePointsCount !== null ? overridePointsCount : points.size,
            config: { params: { vectors: { dense: { size: 4, distance: "Cosine" } } } },
          },
        }),
        { status: 200 },
      );
    }
    if (u.endsWith("/readyz")) {
      if (events) events.push("readyz");
      return new Response(JSON.stringify({ status: "ready" }), { status: 200 });
    }
    throw new Error(`Unexpected fetch URL: ${method} ${u}`);
  };
}

function makeCaptureSink() {
  const chunks = [];
  return {
    write: (data) => {
      chunks.push(String(data));
      return true;
    },
    text: () => chunks.join(""),
  };
}

test("f7_isolated_e2e_validator_checks_independent_allowlists_aliases_and_child_env", () => {
  assert.ok(Buffer.byteLength(SYNTHETIC_JWT_SECRET, "utf8") >= 32);

  const valid = validateIsolatedConfig(
    {
      ...BASE_VALID_ENV,
      DATABASE_URL: "postgres://other:pw@192.0.2.10:5432/other_db",
      PGPASSWORD: "leaked-pg-password",
      TRIAGE_QDRANT_API_KEY: "leaked-qdrant-key",
      TRIAGE_GRAPHITI_BASE_URL: "http://10.20.30.40:8001",
      LANGFUSE_PUBLIC_KEY: "leaked-lf",
      OTEL_EXPORTER_OTLP_ENDPOINT: "http://10.20.30.40:4317",
    },
    { existsSync: () => true, lookupAliases: () => [] },
  );

  assert.equal(valid.baseUrl, "http://127.0.0.1:18080");
  assert.equal(valid.bindAddr, "127.0.0.1:18080");
  assert.equal(valid.disposableStores, true);
  assert.equal(valid.dbName, "triage_e2e");
  assert.equal(valid.childEnv.TRIAGE_DATABASE_URL, BASE_VALID_ENV.E2E_ISOLATED_DB_URL);
  assert.equal(valid.childEnv.TRIAGE_QDRANT_URL, BASE_VALID_ENV.E2E_ISOLATED_QDRANT_URL);
  assert.equal(valid.childEnv.TRIAGE_JWT_SECRET, SYNTHETIC_JWT_SECRET);
  assert.equal("DATABASE_URL" in valid.childEnv, false);
  assert.equal("PGPASSWORD" in valid.childEnv, false);
  assert.equal("TRIAGE_QDRANT_API_KEY" in valid.childEnv, false);
  assert.equal("TRIAGE_GRAPHITI_BASE_URL" in valid.childEnv, false);
  assert.equal("LANGFUSE_PUBLIC_KEY" in valid.childEnv, false);
  assert.equal("OTEL_EXPORTER_OTLP_ENDPOINT" in valid.childEnv, false);
  assert.equal(valid.needsTempAssetsRoot, true);

  // Explicit E2E_DISPOSABLE_STORES=1 required (F76-01).
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_DISPOSABLE_STORES: "" },
        { existsSync: () => true },
      ),
    /E2E_DISPOSABLE_STORES=1/i,
  );

  // Empty origin, unapproved loopback, live host, CGNAT, and IPv4-mapped CGNAT rejected.
  assert.throws(
    () => validateIsolatedConfig({ ...BASE_VALID_ENV, E2E_BASE_URL: "" }, { existsSync: () => true }),
    /E2E_BASE_URL/,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_ALLOW_LOOPBACK: "", E2E_APPROVED_ORIGINS: "" },
        { existsSync: () => true },
      ),
    /loopback|approved/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_BASE_URL: "https://uat.internal.example",
          E2E_APPROVED_ORIGINS: "https://uat.internal.example",
          E2E_BIND_ADDR: "127.0.0.1:443",
        },
        { existsSync: () => true, lookupAliases: () => ["203.0.113.10"] },
      ),
    /live|forbidden|uat/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_BASE_URL: "http://100.88.1.2:18080",
          E2E_APPROVED_ORIGINS: "http://100.88.1.2:18080",
        },
        { existsSync: () => true },
      ),
    /tailscale|cgnat/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_BASE_URL: "http://[::ffff:100.88.1.2]:18080",
          E2E_APPROVED_ORIGINS: "http://[::ffff:100.88.1.2]:18080",
        },
        { existsSync: () => true },
      ),
    /tailscale|cgnat/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_LIVE_UAT_URL: "not-a-valid-url" },
        { existsSync: () => true },
      ),
    /E2E_LIVE_UAT_URL/i,
  );

  // Missing allowlists for DB/Qdrant rejected.
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_APPROVED_DB_HOSTS: "" },
        { existsSync: () => true },
      ),
    /E2E_APPROVED_DB_HOSTS/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_APPROVED_QDRANT_HOSTS: "" },
        { existsSync: () => true },
      ),
    /E2E_APPROVED_QDRANT_HOSTS/i,
  );

  // Normalized inherited DB / Qdrant match rejected even with different credentials/slashes.
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          DATABASE_URL: "postgresql://different_user:other_pw@127.0.0.1:55432/triage_e2e?sslmode=disable",
        },
        { existsSync: () => true },
      ),
    /inherited DATABASE_URL/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          TRIAGE_QDRANT_URL: "http://127.0.0.1:16334/",
        },
        { existsSync: () => true },
      ),
    /inherited TRIAGE_QDRANT_URL/i,
  );

  // Non-isolated DB names and names missing disposable/e2e marker rejected.
  for (const badDb of ["", "triage_uat", "triage_prod", "triage_live", "triage_staging", "app_db"]) {
    assert.throws(
      () =>
        validateIsolatedConfig(
          {
            ...BASE_VALID_ENV,
            E2E_ISOLATED_DB_URL: `postgres://u:p@127.0.0.1:55432/${badDb}`,
          },
          { existsSync: () => true },
        ),
      /non-isolated database name/i,
    );
  }

  // Required JWT secret, absolute assets root, and literal IP:port bind address enforced.
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_JWT_SECRET: "too-short" },
        { existsSync: () => true },
      ),
    /E2E_JWT_SECRET/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_ASSETS_ROOT: "relative/assets" },
        { existsSync: () => true },
      ),
    /absolute/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_BASE_URL: "http://localhost:18080",
          E2E_APPROVED_ORIGINS: "http://localhost:18080",
        },
        { existsSync: () => true, lookupAliases: () => ["127.0.0.1"] },
      ),
    /literal IP:port/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_BIND_ADDR: "localhost:18080" },
        { existsSync: () => true },
      ),
    /literal IPv4\/IPv6/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_BIND_ADDR: "0.0.0.0:18080" },
        { existsSync: () => true },
      ),
    /wildcard/i,
  );

  // Resolved IP mismatch between E2E_BASE_URL and E2E_BIND_ADDR rejected.
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_BASE_URL: "http://127.0.0.1:18080",
          E2E_APPROVED_ORIGINS: "http://127.0.0.1:18080",
          E2E_BIND_ADDR: "127.0.0.2:18080",
        },
        { existsSync: () => true },
      ),
    /must match TRIAGE_BIND_ADDR IP/i,
  );

  // Resolved IP match between approved hostname and inherited literal-IP store rejected.
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_ISOLATED_DB_URL: "postgres://u:p@pg.example:55432/triage_e2e",
          E2E_APPROVED_DB_HOSTS: "pg.example:55432",
          TRIAGE_DATABASE_URL: "postgres://other:pw@192.0.2.10:55432/triage_e2e",
        },
        {
          existsSync: () => true,
          lookupAliases: (host) => (host === "pg.example" ? ["192.0.2.10"] : []),
        },
      ),
    /inherited TRIAGE_DATABASE_URL/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_ISOLATED_QDRANT_URL: "http://qdrant.example:16334",
          E2E_APPROVED_QDRANT_HOSTS: "qdrant.example:16334",
          TRIAGE_QDRANT_URL: "http://192.0.2.20:16334",
        },
        {
          existsSync: () => true,
          lookupAliases: (host) => (host === "qdrant.example" ? ["192.0.2.20"] : []),
        },
      ),
    /inherited TRIAGE_QDRANT_URL/i,
  );

  // Missing BGE inputs rejected.
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_BGE_MODEL_PATH: "" },
        { existsSync: () => true },
      ),
    /BGE/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        { ...BASE_VALID_ENV, E2E_BGE_TOKENIZER_DIR: "/missing/tokenizer" },
        { existsSync: (p) => p !== "/missing/tokenizer" },
      ),
    /tokenizer/i,
  );
});

test("f7_isolated_e2e_dns_resolution_is_independent_and_fails_closed_with_zero_spawns", async () => {
  let spawns = 0;
  let fetches = 0;
  const dnsFailEnv = {
    ...BASE_VALID_ENV,
    BASE_URL: BASE_VALID_ENV.E2E_BASE_URL,
    E2E_ISOLATED_DB_URL: "postgres://u:dns_test_pw@db-alias.internal:55432/triage_e2e",
    E2E_APPROVED_DB_HOSTS: "db-alias.internal:55432",
  };
  await assert.rejects(
    () =>
      runIsolatedE2e(dnsFailEnv, {
        existsSync: () => true,
        dnsLookup: async () => {
          throw new Error("ENOTFOUND");
        },
        spawn: () => {
          spawns += 1;
          return createMockChild();
        },
        fetch: async () => {
          fetches += 1;
          return new Response("{}");
        },
      }),
    /DNS lookup failed closed/i,
  );
  assert.equal(spawns, 0);
  assert.equal(fetches, 0);
  assert.equal("E2E_BASE_URL" in dnsFailEnv, false);
  assert.equal("BASE_URL" in dnsFailEnv, false);

  const emptyDnsEnv = {
    ...BASE_VALID_ENV,
    BASE_URL: BASE_VALID_ENV.E2E_BASE_URL,
    E2E_ISOLATED_QDRANT_URL: "http://qdrant-empty.internal:16334",
    E2E_APPROVED_QDRANT_HOSTS: "qdrant-empty.internal:16334",
  };
  await assert.rejects(
    () =>
      runIsolatedE2e(emptyDnsEnv, {
        existsSync: () => true,
        dnsLookup: async () => [],
        spawn: () => {
          spawns += 1;
          return createMockChild();
        },
        fetch: async () => {
          fetches += 1;
          return new Response("{}");
        },
      }),
    /no addresses/i,
  );
  assert.equal(spawns, 0);
  assert.equal(fetches, 0);
  assert.equal("E2E_BASE_URL" in emptyDnsEnv, false);
  assert.equal("BASE_URL" in emptyDnsEnv, false);

  const queriedHosts = [];
  const aliasEnv = {
    ...BASE_VALID_ENV,
    BASE_URL: BASE_VALID_ENV.E2E_BASE_URL,
    E2E_BASE_URL: "http://safe-ui.internal:18080",
    E2E_BIND_ADDR: "127.0.0.1:18080",
    E2E_APPROVED_ORIGINS: "http://safe-ui.internal:18080",
    E2E_ISOLATED_DB_URL: "postgres://u:p@sneaky-db.internal:55432/triage_e2e",
    E2E_APPROVED_DB_HOSTS: "sneaky-db.internal:55432",
    E2E_ISOLATED_QDRANT_URL: "http://safe-qdrant.internal:16334",
    E2E_APPROVED_QDRANT_HOSTS: "safe-qdrant.internal:16334",
  };
  await assert.rejects(
    () =>
      runIsolatedE2e(aliasEnv, {
        existsSync: () => true,
        dnsLookup: async (host) => {
          queriedHosts.push(host);
          if (host === "sneaky-db.internal") {
            return [{ address: "100.76.159.99" }];
          }
          if (host === "safe-ui.internal") {
            return [{ address: "127.0.0.1" }];
          }
          return [{ address: "192.0.2.5" }];
        },
        spawn: () => {
          spawns += 1;
          return createMockChild();
        },
        fetch: async () => {
          fetches += 1;
          return new Response("{}");
        },
      }),
    /E2E_ISOLATED_DB_URL.*alias|live/i,
  );
  assert.deepEqual(queriedHosts, [
    "safe-ui.internal",
    "sneaky-db.internal",
    "safe-qdrant.internal",
  ]);
  assert.equal(spawns, 0);
  assert.equal(fetches, 0);
  assert.equal("E2E_BASE_URL" in aliasEnv, false);
  assert.equal("BASE_URL" in aliasEnv, false);

  const inheritedIpEnv = {
    ...BASE_VALID_ENV,
    BASE_URL: BASE_VALID_ENV.E2E_BASE_URL,
    E2E_ISOLATED_DB_URL: "postgres://u:p@pg.example:55432/triage_e2e",
    E2E_APPROVED_DB_HOSTS: "pg.example:55432",
    TRIAGE_DATABASE_URL: "postgres://other:pw@192.0.2.10:55432/triage_e2e",
  };
  await assert.rejects(
    () =>
      runIsolatedE2e(inheritedIpEnv, {
        existsSync: () => true,
        dnsLookup: async (host) => {
          if (host === "pg.example") {
            return [{ address: "192.0.2.10" }];
          }
          return [{ address: "127.0.0.1" }];
        },
        spawn: () => {
          spawns += 1;
          return createMockChild();
        },
        fetch: async () => {
          fetches += 1;
          return new Response("{}");
        },
      }),
    /inherited TRIAGE_DATABASE_URL/i,
  );
  assert.equal(spawns, 0);
  assert.equal(fetches, 0);
  assert.equal("E2E_BASE_URL" in inheritedIpEnv, false);
  assert.equal("BASE_URL" in inheritedIpEnv, false);
});

test("f7_isolated_e2e_readiness_rejects_mismatched_bind_and_base_address_responder", async () => {
  let responderHits = 0;
  const server = http.createServer((_req, res) => {
    responderHits += 1;
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ status: "ready" }));
  });
  await new Promise((r) => server.listen({ host: "127.0.0.1", port: 0 }, r));
  const addr = server.address();
  const port = typeof addr === "object" && addr ? addr.port : 0;
  try {
    let spawns = 0;
    const env = {
      ...BASE_VALID_ENV,
      E2E_BASE_URL: `http://127.0.0.1:${port}`,
      BASE_URL: `http://127.0.0.1:${port}`,
      E2E_APPROVED_ORIGINS: `http://127.0.0.1:${port}`,
      E2E_BIND_ADDR: `127.0.0.2:${port}`,
    };
    await assert.rejects(
      () =>
        runIsolatedE2e(env, {
          existsSync: () => true,
          spawn: () => {
            spawns += 1;
            return createMockChild();
          },
          spawnSync: makeFakeSpawnSync(),
          readyPollMs: 10,
        }),
      /must match TRIAGE_BIND_ADDR IP/i,
    );
    assert.equal(spawns, 0);
    assert.equal(responderHits, 0);
    assert.equal("E2E_BASE_URL" in env, false);
    assert.equal("BASE_URL" in env, false);
  } finally {
    await new Promise((r) => server.close(r));
  }
});

test("f7_isolated_e2e_readiness_rejects_occupied_port_spawn_error_and_early_exit", async () => {
  const blocker = net.createServer();
  await new Promise((r) => blocker.listen({ host: "127.0.0.1", port: 0 }, r));
  const addr = blocker.address();
  const occupiedPort = typeof addr === "object" && addr ? addr.port : 0;
  try {
    let spawns = 0;
    const env = {
      ...BASE_VALID_ENV,
      E2E_BASE_URL: `http://127.0.0.1:${occupiedPort}`,
      BASE_URL: `http://127.0.0.1:${occupiedPort}`,
      E2E_APPROVED_ORIGINS: `http://127.0.0.1:${occupiedPort}`,
    };
    await assert.rejects(
      () =>
        runIsolatedE2e(env, {
          existsSync: () => true,
          spawn: () => {
            spawns += 1;
            return createMockChild();
          },
          spawnSync: makeFakeSpawnSync(),
          fetch: makeDisposableQdrantFetch(),
        }),
      /already occupied/i,
    );
    assert.equal(spawns, 0);
    assert.equal("E2E_BASE_URL" in env, false);
    assert.equal("BASE_URL" in env, false);
  } finally {
    await new Promise((r) => blocker.close(r));
  }

  const spawnErrCalls = [];
  const spawnErrEnv = { ...BASE_VALID_ENV, BASE_URL: BASE_VALID_ENV.E2E_BASE_URL };
  await assert.rejects(
    () =>
      runIsolatedE2e(spawnErrEnv, {
        existsSync: () => true,
        assertPortAvailable: async () => {},
        spawn: () => createMockChild({ spawnError: new Error("ENOENT") }),
        spawnSync: makeFakeSpawnSync({ capture: spawnErrCalls }),
        fetch: makeDisposableQdrantFetch(),
        readyPollMs: 10,
      }),
    /failed to spawn/i,
  );
  assert.equal(
    spawnErrCalls.some((c) => c.cmd === "psql" && String(c.opts?.input ?? "").includes("INSERT INTO users")),
    false,
  );
  assert.equal("E2E_BASE_URL" in spawnErrEnv, false);
  assert.equal("BASE_URL" in spawnErrEnv, false);

  const earlyExitCalls = [];
  const earlyExitEnv = { ...BASE_VALID_ENV, BASE_URL: BASE_VALID_ENV.E2E_BASE_URL };
  await assert.rejects(
    () =>
      runIsolatedE2e(earlyExitEnv, {
        existsSync: () => true,
        assertPortAvailable: async () => {},
        spawn: () => createMockChild({ earlyExit: 42 }),
        spawnSync: makeFakeSpawnSync({ capture: earlyExitCalls }),
        fetch: makeDisposableQdrantFetch(),
        readyPollMs: 15,
      }),
    /exited/i,
  );
  assert.equal(
    earlyExitCalls.some((c) => c.cmd === "psql" && String(c.opts?.input ?? "").includes("INSERT INTO users")),
    false,
  );
  assert.equal("E2E_BASE_URL" in earlyExitEnv, false);
  assert.equal("BASE_URL" in earlyExitEnv, false);
});

test("f7_isolated_e2e_readiness_rejects_unrelated_listener_owner_with_child_alive", async () => {
  let responderHits = 0;
  const server = http.createServer((_req, res) => {
    responderHits += 1;
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ status: "ready" }));
  });
  await new Promise((r) => server.listen({ host: "127.0.0.1", port: 0 }, r));
  const addr = server.address();
  const port = typeof addr === "object" && addr ? addr.port : 0;
  const calls = [];
  const ownerChecks = [];
  let childRef = null;
  try {
    const env = {
      ...BASE_VALID_ENV,
      E2E_BASE_URL: `http://127.0.0.1:${port}`,
      BASE_URL: `http://127.0.0.1:${port}`,
      E2E_APPROVED_ORIGINS: `http://127.0.0.1:${port}`,
    };
    const qdrantFetch = makeDisposableQdrantFetch();
    await assert.rejects(
      () =>
        runIsolatedE2e(env, {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            childRef = createMockChild({ pid: 42424 });
            return childRef;
          },
          spawnSync: makeFakeSpawnSync({ capture: calls }),
          verifyListenerOwnerFn: async (ip, p, expectedPid) => {
            ownerChecks.push({ ip, p, expectedPid });
            return false;
          },
          fetch: async (url, init) => {
            if (String(url).includes("/collections/")) {
              return qdrantFetch(url, init);
            }
            return fetch(url, init);
          },
          readyPollMs: 10,
        }),
      /Listener ownership verification failed closed/i,
    );
    assert.ok(responderHits >= 1, "unrelated same-address responder should have answered /readyz");
    assert.deepEqual(ownerChecks, [{ ip: "127.0.0.1", p: port, expectedPid: 42424 }]);
    assert.equal(
      calls.some((c) => c.cmd === "psql" && String(c.opts?.input ?? "").includes("INSERT INTO users")),
      false,
      "must fail closed before seeding when listener owner PID mismatches",
    );
    assert.deepEqual(childRef.kills, ["SIGTERM"]);
  } finally {
    await new Promise((r) => server.close(r));
  }
});

test("f7_isolated_e2e_lifecycle_seeds_disposes_and_verifies_both_stores_on_success_and_failure", async () => {
  for (const pwStatus of [0, 2]) {
    const timeline = [];
    let childRef = null;
    let tempRootSeen = null;

    const env = {
      ...BASE_VALID_ENV,
      BASE_URL: BASE_VALID_ENV.E2E_BASE_URL,
      E2E_ISOLATED_QDRANT_URL: "http://127.0.0.1:6334",
      E2E_ISOLATED_QDRANT_HTTP_URL: "http://127.0.0.1:6333",
      E2E_APPROVED_QDRANT_HOSTS: "127.0.0.1:6334,127.0.0.1:6333",
      E2E_SEEDED_PROMPT: "Error ORA-00942 di form EBIS",
    };

    const fakeSpawnSync = makeFakeSpawnSync({ pwStatus });
    const qdrantFetch = makeDisposableQdrantFetch({
      initialPoints: [],
      events: timeline,
    });

    const code = await runIsolatedE2e(env, {
      existsSync: () => true,
      assertPortAvailable: async () => {
        timeline.push("port_check");
      },
      verifyListenerOwnerFn: async () => true,
      spawn: (_bin, _args, opts) => {
        timeline.push("spawn");
        assert.equal("E2E_BASE_URL" in opts.env, false);
        assert.equal("BASE_URL" in opts.env, false);
        tempRootSeen = opts.env.TRIAGE_ASSETS_ROOT;
        childRef = createMockChild({ exitOnKill: true });
        childRef.once("exit", () => timeline.push("child_exited"));
        return childRef;
      },
      spawnSync: (cmd, args, opts) => {
        if (args?.includes("--migrate-only")) {
          timeline.push("migrate");
        } else if (args?.includes("--hash-password")) {
          timeline.push("hash");
        } else if (cmd === "psql") {
          const sql = String(opts?.input ?? "");
          if (sql.trim() === "SELECT current_database();") {
            timeline.push("pg_preflight");
          } else if (sql.includes("INSERT INTO users")) {
            timeline.push("seed");
            assert.match(sql, /'user_kantor'/);
            assert.match(sql, /'admin_sop'/);
            assert.match(sql, /INSERT INTO sop_documents/);
            assert.match(sql, /INSERT INTO sop_assets/);
            assert.match(sql, /local:\/\/e2e\//);
            assert.match(sql, /'image\/png'/);
            assert.match(sql, /'pending_review'/);
            assert.match(sql, /INSERT INTO sop_gaps/);
          } else if (sql.includes("CREATE TABLE public._e2e_run_owner")) {
            timeline.push("pg_claim_owner");
          } else if (sql.includes("DROP SCHEMA IF EXISTS public CASCADE")) {
            timeline.push("pg_drop_schema");
          } else if (sql.includes("pg_catalog.pg_class")) {
            timeline.push("pg_verify_empty");
          }
        } else if (cmd === "pnpm") {
          timeline.push("playwright");
          assert.equal(opts.env.E2E_BASE_URL, BASE_VALID_ENV.E2E_BASE_URL);
          assert.equal("BASE_URL" in opts.env, false);
          assert.ok(opts.env.E2E_USER_USERNAME.length > 0);
          assert.ok(opts.env.E2E_ADMIN_USERNAME.length > 0);
          assert.match(opts.env.E2E_SEEDED_ASSET_ID, /^e2e-asset-1-/);
          assert.match(opts.env.E2E_SEEDED_DOC_ID, /^e2e-doc-/);
          assert.equal(opts.env.E2E_SEEDED_PROMPT, "Error ORA-00942 di form EBIS");
        }
        return fakeSpawnSync(cmd, args, opts);
      },
      fetch: qdrantFetch,
      readyPollMs: 10,
      shutdownTimeoutMs: 1000,
    });

    assert.equal(code, pwStatus);
    assert.deepEqual(childRef.kills, ["SIGTERM"]);
    assert.ok(tempRootSeen !== null);
    assert.equal(existsSync(tempRootSeen), false, "temp run-owned assets root must be removed");
    assert.equal("E2E_BASE_URL" in env, false);
    assert.equal("BASE_URL" in env, false);

    assert.ok(timeline.indexOf("qdrant_before_missing") < timeline.indexOf("pg_preflight"));
    assert.ok(timeline.indexOf("pg_preflight") < timeline.indexOf("qdrant_create"));
    assert.ok(timeline.indexOf("qdrant_create") < timeline.indexOf("qdrant_claim_sentinel"));
    assert.ok(timeline.indexOf("qdrant_claim_sentinel") < timeline.indexOf("pg_claim_owner"));
    assert.ok(timeline.indexOf("pg_claim_owner") < timeline.indexOf("migrate"));
    assert.ok(timeline.indexOf("child_exited") < timeline.indexOf("pg_drop_schema"));
    assert.ok(timeline.indexOf("pg_drop_schema") < timeline.lastIndexOf("pg_verify_empty"));
    assert.ok(timeline.indexOf("child_exited") < timeline.indexOf("qdrant_delete"));
    assert.ok(timeline.indexOf("qdrant_delete") < timeline.indexOf("qdrant_verify_deleted"));
  }
});

test("f76_01_disposable_store_handles_workflow_approval_immutable_audit_and_forced_failure_after_login", async () => {
  // (a) Simulate workflow approval + immutable audit_log row + workflow_approval_decisions actor FK.
  const psqlStatements = [];
  const disposalCalls = [];
  const baseFakeSpawn = makeFakeSpawnSync();
  const fakeSpawnSync = (cmd, args, opts) => {
    if (cmd === "psql") {
      const sql = String(opts?.input ?? "");
      psqlStatements.push(sql);
      if (/DELETE FROM (users|audit_log)/i.test(sql) || /DISABLE TRIGGER/i.test(sql)) {
        return {
          status: 1,
          stdout: "",
          stderr: "ERROR: audit_log is immutable or workflow_approval_decisions FK blocks DELETE FROM users",
        };
      }
      return baseFakeSpawn(cmd, args, opts);
    }
    if (cmd === "pnpm" && args?.[0] === "exec" && args?.[1] === "playwright") {
      psqlStatements.push("-- simulated: audit_log row + workflow_approval_decisions actor FK written");
      return { status: 0, stdout: "", stderr: "" };
    }
    return baseFakeSpawn(cmd, args, opts);
  };

  const okCode = await runIsolatedE2e(
    { ...BASE_VALID_ENV },
    {
      existsSync: () => true,
      assertPortAvailable: async () => {},
      verifyListenerOwnerFn: async () => true,
      spawn: () => createMockChild(),
      spawnSync: fakeSpawnSync,
      fetch: makeDisposableQdrantFetch(),
      destroyDisposableStoresFn: async (ctx) => {
        disposalCalls.push({
          seeded: ctx.seeded,
          pgOwnedByRun: ctx.pgOwnedByRun,
          qdrantOwnedByRun: ctx.qdrantOwnedByRun,
          hasRunError: ctx.runError !== null,
          dbName: ctx.config.dbName,
          hasRunId: typeof ctx.runId === "string" && ctx.runId.length > 0,
        });
        return defaultDestroyDisposableStores({
          config: ctx.config,
          runId: ctx.runId,
          pgOwnedByRun: ctx.pgOwnedByRun,
          qdrantOwnedByRun: ctx.qdrantOwnedByRun,
          spawnSyncFn: ctx.spawnSyncFn,
          fetchFn: ctx.fetchFn,
          env: ctx.env,
        });
      },
      readyPollMs: 10,
    },
  );
  assert.equal(okCode, 0);
  assert.deepEqual(disposalCalls, [
    {
      seeded: true,
      pgOwnedByRun: true,
      qdrantOwnedByRun: true,
      hasRunError: false,
      dbName: "triage_e2e",
      hasRunId: true,
    },
  ]);
  assert.equal(
    psqlStatements.some((s) => /DISABLE TRIGGER/i.test(s)),
    false,
    "must NEVER disable immutable audit triggers",
  );
  assert.equal(
    psqlStatements.some((s) => /DELETE FROM (users|audit_log)/i.test(s)),
    false,
    "must destroy disposable schema instead of deleting FK-referenced users or immutable audit rows",
  );
  assert.equal(
    psqlStatements.some((s) => /DROP SCHEMA IF EXISTS public CASCADE/i.test(s)),
    true,
  );

  // (b) Forced failure after login (simulated exception during Playwright after login wrote audit rows).
  const failDisposalCalls = [];
  let failTempRoot = null;
  const failBaseSpawn = makeFakeSpawnSync();
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          verifyListenerOwnerFn: async () => true,
          spawn: (_bin, _args, opts) => {
            failTempRoot = opts.env.TRIAGE_ASSETS_ROOT;
            return createMockChild();
          },
          spawnSync: (cmd, args, opts) => {
            if (cmd === "pnpm" && args?.[0] === "exec" && args?.[1] === "playwright") {
              throw new Error("forced failure after login wrote immutable audit row");
            }
            return failBaseSpawn(cmd, args, opts);
          },
          fetch: makeDisposableQdrantFetch(),
          destroyDisposableStoresFn: async (ctx) => {
            failDisposalCalls.push({
              seeded: ctx.seeded,
              pgOwnedByRun: ctx.pgOwnedByRun,
              qdrantOwnedByRun: ctx.qdrantOwnedByRun,
              hasRunError: ctx.runError !== null,
            });
            return { pgDisposed: true, qdrantDisposed: true };
          },
          readyPollMs: 10,
        },
      ),
    /forced failure after login wrote immutable audit row/i,
  );
  assert.equal(failDisposalCalls.length, 1);
  assert.deepEqual(failDisposalCalls[0], {
    seeded: true,
    pgOwnedByRun: true,
    qdrantOwnedByRun: true,
    hasRunError: true,
  });
  assert.ok(failTempRoot !== null && !existsSync(failTempRoot));

  // (c) Refuses destructive teardown when disposableStores flag is absent or runId is missing.
  await assert.rejects(
    () =>
      defaultDestroyDisposableStores({
        config: { disposableStores: false, dbName: "triage_e2e" },
        runId: "run-123",
        pgOwnedByRun: true,
        spawnSyncFn: makeFakeSpawnSync(),
        fetchFn: makeDisposableQdrantFetch(),
      }),
    /disposableStores ownership/i,
  );
  await assert.rejects(
    () =>
      defaultDestroyDisposableStores({
        config: {
          disposableStores: true,
          dbName: "triage_e2e",
          dbUrl: BASE_VALID_ENV.E2E_ISOLATED_DB_URL,
          qdrantHttpUrl: "http://127.0.0.1:16334",
          qdrantCollection: "sop_chunks_v1",
        },
        runId: "",
        pgOwnedByRun: true,
        spawnSyncFn: makeFakeSpawnSync(),
        fetchFn: makeDisposableQdrantFetch(),
      }),
    /explicit runId/i,
  );

  // (d) Unproven disposal (pgDisposed=false) fails closed.
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          verifyListenerOwnerFn: async () => true,
          spawn: () => createMockChild(),
          spawnSync: makeFakeSpawnSync(),
          fetch: makeDisposableQdrantFetch(),
          destroyDisposableStoresFn: async () => ({ pgDisposed: false, qdrantDisposed: true }),
          readyPollMs: 10,
        },
      ),
    /teardown was not proven/i,
  );
});

test("f76_01_ownership_refuses_occupied_stores_mismatched_runid_and_tracks_stores_separately", async () => {
  // 1. Existing 1-point Qdrant collection => refused immediately from metadata with ZERO scroll,
  // ZERO DELETE, ZERO PG calls, ZERO migrate, ZERO DROP SCHEMA public.
  const reproActions = [];
  const reproScrolls = [];
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            reproActions.push("spawn");
            return createMockChild();
          },
          spawnSync: (cmd, args, opts) => {
            if (args?.includes("--migrate-only")) {
              reproActions.push("migrate");
              return { status: 1, stdout: "", stderr: "migration boom" };
            }
            if (cmd === "psql") {
              reproActions.push(
                String(opts?.input ?? "").includes("DROP SCHEMA") ? "pg_drop" : "psql_other",
              );
            }
            return makeFakeSpawnSync()(cmd, args, opts);
          },
          fetch: makeDisposableQdrantFetch({
            initiallyExists: true,
            initialPoints: [{ id: 1, payload: { doc_id: "existing" }, vector: [0.1, 0.2] }],
            scrollCalls: reproScrolls,
            events: reproActions,
          }),
        },
      ),
    /occupied Qdrant collection/i,
  );
  assert.equal(reproScrolls.length, 0, "must refuse occupied Qdrant from metadata with zero scroll");
  assert.equal(reproActions.includes("qdrant_scroll"), false);
  assert.equal(reproActions.includes("qdrant_create"), false);
  assert.equal(reproActions.includes("qdrant_delete"), false);
  assert.equal(reproActions.includes("psql_other"), false);
  assert.equal(reproActions.includes("migrate"), false);
  assert.equal(reproActions.includes("pg_drop"), false);
  assert.equal(reproActions.includes("spawn"), false);

  // 1b. Approximate points_count=0 hiding 1 real point caught by limit=2 no-vector scroll.
  const hiddenScrollCalls = [];
  const hiddenActions = [];
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            hiddenActions.push("spawn");
            return createMockChild();
          },
          spawnSync: (cmd, args, opts) => {
            if (cmd === "psql") hiddenActions.push("psql");
            return makeFakeSpawnSync()(cmd, args, opts);
          },
          fetch: makeDisposableQdrantFetch({
            initiallyExists: true,
            overridePointsCount: 0,
            overrideScrollPoints: [{ id: "hidden-1", payload: { doc_id: "hidden" }, vector: [1, 0] }],
            scrollCalls: hiddenScrollCalls,
            events: hiddenActions,
          }),
        },
      ),
    /occupied Qdrant collection.*despite points_count=0/i,
  );
  assert.equal(hiddenScrollCalls.length, 1);
  assert.equal(hiddenScrollCalls[0].limit, 2);
  assert.equal(hiddenScrollCalls[0].with_vector, false);
  assert.equal(hiddenActions.includes("qdrant_create"), false);
  assert.equal(hiddenActions.includes("qdrant_delete"), false);
  assert.equal(hiddenActions.includes("psql"), false);

  // 2. Occupied PG (table) + empty Qdrant => dual read-only preflight refuses with ZERO Qdrant
  // PUT/DELETE and ZERO PG CREATE/DROP/migrate (reversing old Round-2 expectation).
  for (const [label, initialObjects] of [
    ["table", ["rel(r):users", "rel(r):audit_log"]],
    ["sequence-only", ["rel(S):legacy_seq"]],
    ["function-only", ["proc(f):custom_fn"]],
    ["enum-type-only", ["type(e):status_enum"]],
    ["collation-only", ["collation:saved"]],
    ["statistic-ext-only", ["statistic_ext:saved"]],
    ["default-acl-only", ["default_acl:\"r:postgres\""]],
    ["publication-namespace-only", ["publication_namespace:pub_keep"]],
  ]) {
    const actions = [];
    let migrateCalled = false;
    let pgDropAttempted = false;
    await assert.rejects(
      () =>
        runIsolatedE2e(
          { ...BASE_VALID_ENV },
          {
            existsSync: () => true,
            assertPortAvailable: async () => {},
            spawn: () => {
              actions.push("spawn");
              return createMockChild();
            },
            spawnSync: (cmd, args, opts) => {
              if (args?.includes("--migrate-only")) {
                migrateCalled = true;
                actions.push("migrate");
                return { status: 1, stdout: "", stderr: "migration boom" };
              }
              if (cmd === "psql") {
                const sql = String(opts?.input ?? "");
                if (sql.includes("DROP SCHEMA")) {
                  pgDropAttempted = true;
                  actions.push("pg_drop");
                }
                if (sql.includes("CREATE TABLE public._e2e_run_owner")) {
                  actions.push("pg_claim");
                }
              }
              return makeFakeSpawnSync({ initialObjects })(cmd, args, opts);
            },
            fetch: makeDisposableQdrantFetch({
              initiallyExists: label === "table",
              initialPoints: [],
              events: actions,
            }),
          },
        ),
      /occupied PostgreSQL public schema/i,
      `expected occupied PG rejection for ${label}`,
    );
    assert.equal(actions.includes("qdrant_create"), false, `${label}: zero Qdrant PUT`);
    assert.equal(actions.includes("qdrant_claim_sentinel"), false, `${label}: zero sentinel PUT`);
    assert.equal(actions.includes("qdrant_delete"), false, `${label}: zero Qdrant DELETE`);
    assert.equal(actions.includes("pg_claim"), false, `${label}: zero PG claim write`);
    assert.equal(pgDropAttempted, false, `${label}: zero PG DROP SCHEMA`);
    assert.equal(migrateCalled, false, `${label}: zero migration`);
    assert.equal(actions.includes("spawn"), false, `${label}: zero spawn`);
  }

  // 2b. Pre-existing truly empty Qdrant collection + empty PG => refused without PUT/DELETE/DROP.
  const preExistingActions = [];
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            preExistingActions.push("spawn");
            return createMockChild();
          },
          spawnSync: (cmd, args, opts) => {
            if (cmd === "psql" && String(opts?.input ?? "").includes("CREATE TABLE public._e2e_run_owner")) {
              preExistingActions.push("pg_claim");
            }
            if (cmd === "psql" && String(opts?.input ?? "").includes("DROP SCHEMA")) {
              preExistingActions.push("pg_drop");
            }
            return makeFakeSpawnSync()(cmd, args, opts);
          },
          fetch: makeDisposableQdrantFetch({
            initiallyExists: true,
            initialPoints: [],
            events: preExistingActions,
          }),
        },
      ),
    /pre-existing Qdrant collection/i,
  );
  assert.equal(preExistingActions.includes("qdrant_create"), false);
  assert.equal(preExistingActions.includes("qdrant_claim_sentinel"), false);
  assert.equal(preExistingActions.includes("qdrant_delete"), false);
  assert.equal(preExistingActions.includes("pg_claim"), false);
  assert.equal(preExistingActions.includes("pg_drop"), false);

  // 3. Direct PG preflight + ownership claim checks.
  const validConfig = validateIsolatedConfig(
    { ...BASE_VALID_ENV },
    { existsSync: () => true },
  );
  assert.throws(
    () =>
      preflightDisposablePg({
        config: validConfig,
        spawnSyncFn: makeFakeSpawnSync({ initialObjects: ["rel(S):only_seq"] }),
      }),
    /rel\(S\):only_seq/,
  );
  assert.throws(
    () =>
      claimDisposablePgOwnership({
        config: validConfig,
        runId: "run-new-id",
        spawnSyncFn: makeFakeSpawnSync({
          initialTables: ["_e2e_run_owner"],
          overrideOwnerRunId: "run-other-id",
        }),
      }),
    /occupied PostgreSQL public schema/i,
  );

  // 4. Atomic in-DB PostgreSQL teardown guard refuses wrong DB, missing table, mismatched,
  // padded run_id, and extra blank row WITHOUT executing DROP SCHEMA.
  for (const [caseName, spawnOpts] of [
    ["wrong db", { activeDb: "other_e2e", ownerRows: ["run-expected"] }],
    ["missing owner table", { ownerTableExists: false, ownerRows: [] }],
    ["mismatched run_id", { ownerRows: ["run-other"] }],
    ["padded run_id", { ownerRows: ["run-expected  "] }],
    ["extra blank row", { ownerRows: ["run-expected", ""] }],
  ]) {
    let dropExecuted = false;
    let deletedOnMismatch = false;
    await assert.rejects(
      () =>
        defaultDestroyDisposableStores({
          config: validConfig,
          runId: "run-expected",
          pgOwnedByRun: true,
          qdrantOwnedByRun: true,
          spawnSyncFn: makeFakeSpawnSync({
            ...spawnOpts,
            onDropExecuted: () => {
              dropExecuted = true;
            },
          }),
          fetchFn: async (url, init) => {
            if (String(init?.method ?? "GET").toUpperCase() === "DELETE") {
              deletedOnMismatch = true;
            }
            return makeDisposableQdrantFetch({
              initiallyExists: true,
              overrideSentinelRunId: "run-other",
            })(url, init);
          },
        }),
      /PG disposal error/i,
      `expected PG disposal refusal for ${caseName}`,
    );
    assert.equal(dropExecuted, false, `${caseName}: DROP SCHEMA must NOT execute`);
    assert.equal(deletedOnMismatch, false, `${caseName}: Qdrant DELETE must NOT execute`);
  }

  // 5. Partial ownership teardown (pgOwnedByRun=false, qdrantOwnedByRun=true) deletes ONLY Qdrant.
  let pgCalledWhenUnowned = false;
  let qdrantDeletedWhenOwned = false;
  const qFetch = makeDisposableQdrantFetch({ initiallyExists: false });
  await claimDisposableQdrantOwnership({
    config: validConfig,
    runId: "run-q-only",
    initialQdrant: { exists: false, pointsCount: null, vectorConfig: null },
    fetchFn: qFetch,
  });
  const partialRes = await defaultDestroyDisposableStores({
    config: validConfig,
    runId: "run-q-only",
    pgOwnedByRun: false,
    qdrantOwnedByRun: true,
    spawnSyncFn: () => {
      pgCalledWhenUnowned = true;
      return { status: 0, stdout: "", stderr: "" };
    },
    fetchFn: async (url, init) => {
      if (String(init?.method ?? "GET").toUpperCase() === "DELETE") {
        qdrantDeletedWhenOwned = true;
      }
      return qFetch(url, init);
    },
  });
  assert.equal(pgCalledWhenUnowned, false);
  assert.equal(qdrantDeletedWhenOwned, true);
  assert.deepEqual(partialRes, {
    pgDisposed: false,
    qdrantDisposed: true,
    pgTablesRemaining: null,
    qdrantCollectionExists: false,
  });

  // 6. Overlapping/concurrent two-claimant Qdrant reservation on the same mock store:
  // (a) Real Qdrant conflict semantics (409 on duplicate PUT /collections/:name).
  const conflictStore = makeDisposableQdrantFetch({ initiallyExists: false });
  const sharedSnapshot = { exists: false, pointsCount: null, vectorConfig: null };
  const conflictResults = await Promise.allSettled([
    claimDisposableQdrantOwnership({
      config: validConfig,
      runId: "run-claimant-A",
      initialQdrant: sharedSnapshot,
      fetchFn: conflictStore,
    }),
    claimDisposableQdrantOwnership({
      config: validConfig,
      runId: "run-claimant-B",
      initialQdrant: sharedSnapshot,
      fetchFn: conflictStore,
    }),
  ]);
  assert.equal(conflictResults.filter((r) => r.status === "fulfilled").length, 1);
  assert.equal(conflictResults.filter((r) => r.status === "rejected").length, 1);

  // (b) Defense-in-depth against non-atomic mock returning 200 on duplicate PUT:
  // second claimant sees claimant A's sentinel via scroll(limit=2, with_vector=false) and fails closed.
  const nonAtomicScrolls = [];
  const nonAtomicStore = makeDisposableQdrantFetch({
    initiallyExists: false,
    allowDuplicateCreate: true,
    scrollCalls: nonAtomicScrolls,
  });
  const firstClaim = await claimDisposableQdrantOwnership({
    config: validConfig,
    runId: "run-first",
    initialQdrant: sharedSnapshot,
    fetchFn: nonAtomicStore,
  });
  assert.equal(firstClaim.owned, true);
  assert.equal(firstClaim.created, true);
  await assert.rejects(
    () =>
      claimDisposableQdrantOwnership({
        config: validConfig,
        runId: "run-second",
        initialQdrant: sharedSnapshot,
        fetchFn: nonAtomicStore,
      }),
    /already contains points/i,
  );
  assert.ok(nonAtomicScrolls.every((req) => req.limit === 2 && req.with_vector === false));
});

test("f76_02_qdrant_rejects_missing_collection_mismatched_interfaces_and_truncated_scroll", async () => {
  // 1. Mismatched gRPC/REST interfaces rejected in validator and runIsolatedE2e (0 spawns).
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...BASE_VALID_ENV,
          E2E_ISOLATED_QDRANT_URL: "http://127.0.0.1:16334",
          E2E_ISOLATED_QDRANT_HTTP_URL: "http://127.0.0.2:16333",
          E2E_APPROVED_QDRANT_HOSTS: "127.0.0.1:16334,127.0.0.2:16333",
        },
        { existsSync: () => true },
      ),
    /same IP\/host instance/i,
  );

  let mismatchSpawns = 0;
  await assert.rejects(
    () =>
      runIsolatedE2e(
        {
          ...BASE_VALID_ENV,
          E2E_ISOLATED_QDRANT_URL: "http://qdrant-grpc.internal:16334",
          E2E_ISOLATED_QDRANT_HTTP_URL: "http://qdrant-rest.internal:16333",
          E2E_APPROVED_QDRANT_HOSTS: "qdrant-grpc.internal:16334,qdrant-rest.internal:16333",
        },
        {
          existsSync: () => true,
          dnsLookup: async (host) => {
            if (host === "qdrant-grpc.internal") return [{ address: "192.0.2.10" }];
            if (host === "qdrant-rest.internal") return [{ address: "192.0.2.11" }];
            return [{ address: "127.0.0.1" }];
          },
          spawn: () => {
            mismatchSpawns += 1;
            return createMockChild();
          },
        },
      ),
    /same IP\/host instance/i,
  );
  assert.equal(mismatchSpawns, 0);

  // 2. Unreachable and non-JSON Qdrant baseline fail closed (0 spawns).
  let unreachableSpawns = 0;
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            unreachableSpawns += 1;
            return createMockChild();
          },
          spawnSync: makeFakeSpawnSync(),
          fetch: async (url) => {
            if (String(url).includes("/collections/")) throw new Error("ECONNREFUSED");
            return new Response(JSON.stringify({ status: "ready" }), { status: 200 });
          },
        },
      ),
    /baseline\/state unreachable/i,
  );
  assert.equal(unreachableSpawns, 0);

  let nonJsonSpawns = 0;
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            nonJsonSpawns += 1;
            return createMockChild();
          },
          spawnSync: makeFakeSpawnSync(),
          fetch: async (url) => {
            if (String(url).includes("/collections/")) {
              return new Response("not-json-grpc-error", { status: 200 });
            }
            return new Response(JSON.stringify({ status: "ready" }), { status: 200 });
          },
        },
      ),
    /non-JSON/i,
  );
  assert.equal(nonJsonSpawns, 0);

  // 3. Missing collection (404) fails closed when verifying an existing store.
  await assert.rejects(
    () =>
      readQdrantCollectionState(
        "http://127.0.0.1:16333",
        "sop_chunks_v1",
        async () => new Response("not found", { status: 404 }),
      ),
    /missing \(HTTP 404\)/i,
  );
  let missingSpawns = 0;
  let missingMigrates = 0;
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV, E2E_PROVISION_DISPOSABLE_QDRANT: "" },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            missingSpawns += 1;
            return createMockChild();
          },
          spawnSync: (cmd, args, opts) => {
            if (args?.includes("--migrate-only")) missingMigrates += 1;
            return makeFakeSpawnSync()(cmd, args, opts);
          },
          fetch: async (url) => {
            if (String(url).includes("/collections/")) {
              return new Response("not found", { status: 404 });
            }
            return new Response(JSON.stringify({ status: "ready" }), { status: 200 });
          },
        },
      ),
    /missing \(HTTP 404\)/i,
  );
  assert.equal(missingSpawns, 0);
  assert.equal(missingMigrates, 0);

  // Explicit disposable provisioning flag allows initial 404, claims sentinel, and destroys created collection at teardown.
  const provEvents = [];
  const provCode = await runIsolatedE2e(
    { ...BASE_VALID_ENV, E2E_PROVISION_DISPOSABLE_QDRANT: "1" },
    {
      existsSync: () => true,
      assertPortAvailable: async () => {},
      verifyListenerOwnerFn: async () => true,
      spawn: () => createMockChild(),
      spawnSync: makeFakeSpawnSync(),
      fetch: makeDisposableQdrantFetch({ initiallyExists: false, events: provEvents }),
      readyPollMs: 10,
    },
  );
  assert.equal(provCode, 0);
  assert.equal(provEvents.includes("qdrant_create"), true);
  assert.equal(provEvents.includes("qdrant_claim_sentinel"), true);
  assert.equal(provEvents.includes("qdrant_delete"), true);

  // 4. Unfinished next_page_offset at the default 100-page limit fails closed.
  let scrollPages = 0;
  const infiniteScrollFetch = async (url) => {
    const u = String(url);
    if (u.endsWith("/points/scroll")) {
      scrollPages += 1;
      return new Response(
        JSON.stringify({
          result: {
            points: [{ id: `p-${scrollPages}`, payload: { doc: "x" }, vector: [0.1] }],
            next_page_offset: `offset-${scrollPages}`,
          },
        }),
        { status: 200 },
      );
    }
    if (u.includes("/collections/")) {
      return new Response(
        JSON.stringify({ result: { status: "green", points_count: 150000 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ status: "ready" }), { status: 200 });
  };
  await assert.rejects(
    () => readQdrantCollectionState("http://127.0.0.1:16333", "sop_chunks_v1", infiniteScrollFetch),
    /truncated at page limit \(100\)/i,
  );
  assert.equal(scrollPages, 100);

  scrollPages = 0;
  let truncatedSpawns = 0;
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          spawn: () => {
            truncatedSpawns += 1;
            return createMockChild();
          },
          spawnSync: makeFakeSpawnSync(),
          fetch: infiniteScrollFetch,
        },
      ),
    /occupied Qdrant collection/i,
  );
  assert.equal(scrollPages, 0);
  assert.equal(truncatedSpawns, 0);

  // 5. PG disposal failure still executes Qdrant disposal and removes temp assets root.
  const pgFailEvents = [];
  let tempRootOnPgFail = null;
  const pgFailBaseSpawn = makeFakeSpawnSync();
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          verifyListenerOwnerFn: async () => true,
          spawn: (_bin, _args, opts) => {
            tempRootOnPgFail = opts.env.TRIAGE_ASSETS_ROOT;
            return createMockChild();
          },
          spawnSync: (cmd, args, opts) => {
            if (cmd === "psql" && String(opts?.input ?? "").includes("DROP SCHEMA")) {
              return { status: 1, stdout: "", stderr: "simulated pg drop failure" };
            }
            return pgFailBaseSpawn(cmd, args, opts);
          },
          fetch: makeDisposableQdrantFetch({ events: pgFailEvents }),
          readyPollMs: 10,
        },
      ),
    /simulated pg drop failure/i,
  );
  assert.equal(pgFailEvents.includes("qdrant_delete"), true);
  assert.ok(tempRootOnPgFail !== null && !existsSync(tempRootOnPgFail));

  // 6. Qdrant collection still existing after DELETE fails closed.
  await assert.rejects(
    () =>
      runIsolatedE2e(
        { ...BASE_VALID_ENV },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          verifyListenerOwnerFn: async () => true,
          spawn: () => createMockChild(),
          spawnSync: makeFakeSpawnSync(),
          fetch: makeDisposableQdrantFetch({ postDeleteGetStatus: 200 }),
          readyPollMs: 10,
        },
      ),
    /expected HTTP 404/i,
  );
});

test("f76_02_loopback_policy_applies_post_dns_and_rejects_unverified_qdrant_port_pairs", () => {
  const nonLoopbackBase = {
    ...BASE_VALID_ENV,
    E2E_ALLOW_LOOPBACK: "0",
    E2E_BASE_URL: "http://192.0.2.1:18080",
    E2E_APPROVED_ORIGINS: "http://192.0.2.1:18080",
    E2E_BIND_ADDR: "192.0.2.1:18080",
    E2E_ISOLATED_DB_URL: "postgres://u@192.0.2.2:5432/triage_e2e",
    E2E_APPROVED_DB_HOSTS: "192.0.2.2:5432",
    E2E_ISOLATED_QDRANT_URL: "http://192.0.2.3:6334",
    E2E_ISOLATED_QDRANT_HTTP_URL: "http://192.0.2.3:6333",
    E2E_APPROVED_QDRANT_HOSTS: "192.0.2.3:6334,192.0.2.3:6333",
  };

  // Standard 6334/6333 pair and same origin are accepted when non-loopback.
  const stdCfg = validateIsolatedConfig(nonLoopbackBase, { existsSync: () => true });
  assert.equal(stdCfg.qdrantUrl, "http://192.0.2.3:6334");
  assert.equal(stdCfg.qdrantHttpUrl, "http://192.0.2.3:6333");

  const sameOriginCfg = validateIsolatedConfig(
    {
      ...nonLoopbackBase,
      E2E_ISOLATED_QDRANT_URL: "http://192.0.2.3:16334",
      E2E_ISOLATED_QDRANT_HTTP_URL: "http://192.0.2.3:16334",
      E2E_APPROVED_QDRANT_HOSTS: "192.0.2.3:16334",
    },
    { existsSync: () => true },
  );
  assert.equal(sameOriginCfg.qdrantHttpUrl, "http://192.0.2.3:16334");

  // Full RFC IPv6 canonicalization: all 11 loopback forms return true.
  const requiredLoopbackIps = [
    "127.0.0.1",
    "127.255.255.254",
    "::1",
    "0:0:0:0:0:0:0:1",
    "::ffff:127.0.0.1",
    "::ffff:7f00:1",
    "0::ffff:7f00:1",
    "0:0::ffff:127.0.0.1",
    "0:0:0:0:0:ffff:127.0.0.1",
    "0:0:0:0:0:ffff:7f00:1",
    "::0:ffff:7f00:1",
  ];
  for (const addr of requiredLoopbackIps) {
    assert.equal(isLoopbackIp(addr), true, `expected isLoopbackIp(${addr}) === true`);
  }
  assert.equal(normalizeIp("0::ffff:7f00:1"), "127.0.0.1");
  assert.equal(normalizeIp("0:0::ffff:127.0.0.1"), "127.0.0.1");
  assert.equal(normalizeIp("::0:ffff:7f00:1"), "127.0.0.1");
  assert.equal(normalizeIp("0:0:0:0:0:0:0:1"), "::1");
  assert.equal(isLoopbackIp("192.0.2.1"), false);
  assert.equal(isLoopbackIp("2001:db8::1"), false);

  // Mixed-answer DNS regressions across all 5 endpoints with E2E_ALLOW_LOOPBACK=0.
  for (const badIp of ["0::ffff:7f00:1", "0:0::ffff:127.0.0.1", "::0:ffff:7f00:1"]) {
    const mixedIps = ["192.0.2.1", badIp];
    const endpointOverrides = [
      {
        name: "E2E_BASE_URL",
        env: { E2E_BASE_URL: "http://ui.test:18080", E2E_APPROVED_ORIGINS: "http://ui.test:18080" },
      },
      {
        name: "E2E_BIND_ADDR",
        env: { E2E_BIND_ADDR: `[${badIp}]:18080` },
      },
      {
        name: "E2E_ISOLATED_DB_URL",
        env: {
          E2E_ISOLATED_DB_URL: "postgres://u@db.test:5432/triage_e2e",
          E2E_APPROVED_DB_HOSTS: "db.test:5432",
        },
      },
      {
        name: "E2E_ISOLATED_QDRANT_URL",
        env: {
          E2E_ISOLATED_QDRANT_URL: "http://grpc.test:6334",
          E2E_APPROVED_QDRANT_HOSTS: "grpc.test:6334,192.0.2.3:6333",
        },
      },
      {
        name: "E2E_ISOLATED_QDRANT_HTTP_URL",
        env: {
          E2E_ISOLATED_QDRANT_HTTP_URL: "http://rest.test:6333",
          E2E_APPROVED_QDRANT_HOSTS: "192.0.2.3:6334,rest.test:6333",
        },
      },
    ];
    for (const ep of endpointOverrides) {
      assert.throws(
        () =>
          validateIsolatedConfig(
            { ...nonLoopbackBase, ...ep.env },
            { existsSync: () => true, lookupAliases: () => mixedIps },
          ),
        /loopback/i,
        `expected loopback rejection on ${ep.name} for ${JSON.stringify(mixedIps)}`,
      );
    }
  }

  // Loopback-alias hostnames and IPv4-mapped / IPv6 loopback rejected when E2E_ALLOW_LOOPBACK=0.
  for (const resolvedIps of [
    ["127.0.0.1"],
    ["127.0.0.9"],
    ["::1"],
    ["0:0:0:0:0:0:0:1"],
    ["::ffff:127.0.0.1"],
    ["::ffff:7f00:1"],
    ["0::ffff:7f00:1"],
    ["0:0::ffff:127.0.0.1"],
    ["192.0.2.4", "::ffff:127.0.0.1"],
  ]) {
    assert.throws(
      () =>
        validateIsolatedConfig(
          {
            ...nonLoopbackBase,
            E2E_ISOLATED_QDRANT_URL: "http://grpc.test:6334",
            E2E_ISOLATED_QDRANT_HTTP_URL: "http://rest.test:6333",
            E2E_APPROVED_QDRANT_HOSTS: "grpc.test:6334,rest.test:6333",
          },
          { existsSync: () => true, lookupAliases: () => resolvedIps },
        ),
      /loopback/i,
      `expected loopback rejection for ${JSON.stringify(resolvedIps)}`,
    );
  }
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...nonLoopbackBase,
          E2E_ISOLATED_DB_URL: "postgres://u@db-loopback.test:5432/triage_e2e",
          E2E_APPROVED_DB_HOSTS: "db-loopback.test:5432",
        },
        { existsSync: () => true, lookupAliases: () => ["::ffff:127.0.0.1"] },
      ),
    /loopback/i,
  );
  assert.throws(
    () =>
      validateIsolatedConfig(
        {
          ...nonLoopbackBase,
          E2E_BASE_URL: "http://ui-loopback.test:18080",
          E2E_APPROVED_ORIGINS: "http://ui-loopback.test:18080",
          E2E_BIND_ADDR: "192.0.2.1:18080",
        },
        { existsSync: () => true, lookupAliases: () => ["127.0.0.1"] },
      ),
    /loopback/i,
  );

  // Arbitrary unrelated port pair (16334 vs 26333), non-standard pair (16334 vs 16333), and protocol mismatch rejected.
  for (const [grpcUrl, restUrl, allow] of [
    ["http://192.0.2.3:16334", "http://192.0.2.3:26333", "192.0.2.3:16334,192.0.2.3:26333"],
    ["http://192.0.2.3:16334", "http://192.0.2.3:16333", "192.0.2.3:16334,192.0.2.3:16333"],
    ["http://192.0.2.3:6334", "https://192.0.2.3:6333", "192.0.2.3:6334,192.0.2.3:6333"],
  ]) {
    assert.throws(
      () =>
        validateIsolatedConfig(
          {
            ...nonLoopbackBase,
            E2E_ISOLATED_QDRANT_URL: grpcUrl,
            E2E_ISOLATED_QDRANT_HTTP_URL: restUrl,
            E2E_APPROVED_QDRANT_HOSTS: allow,
          },
          { existsSync: () => true },
        ),
      /not a verified same-instance pair/i,
    );
  }
});

test("f76_03_sse_validator_fails_closed_on_error_and_partial_streams", async () => {
  const source = readFileSync(CHAT_SPEC_PATH, "utf8");
  const startMarker = "// BEGIN_SSE_PARSER";
  const endMarker = "// END_SSE_PARSER";
  const startIdx = source.indexOf(startMarker);
  const endIdx = source.indexOf(endMarker);
  assert.ok(startIdx !== -1 && endIdx > startIdx, "SSE parser markers missing in chat-flows.spec.ts");
  const tsBlock = source.slice(startIdx, endIdx);
  const jsCode = stripTypeScriptTypes(tsBlock);
  const mod = await import(`data:text/javascript;base64,${Buffer.from(jsCode, "utf8").toString("base64")}`);
  const { validateCompletedSseTurn } = mod;

  const validStageFrame =
    'event: stage\ndata: {"stage":"ANALYZE","previous_stage":"INTERVIEW","fast_path":false,"turn_index":1}\n\n';
  const validDoneObj = (overrides = {}) =>
    JSON.stringify({
      request_id: "req-e2e-1",
      trace_id: null,
      stage: "CONFIRM",
      verdict_kind: "grounded",
      audit_seq: 10,
      partial: false,
      ...overrides,
    });

  // Exact Astra High failing streams must fail closed.
  const astraFailingStream =
    'event: token\ndata: {}\n\nevent: error\ndata: {}\n\nevent: done\ndata: {"partial":true}\n\n';
  assert.throws(() => validateCompletedSseTurn(astraFailingStream), /error event/i);
  assert.throws(
    () =>
      validateCompletedSseTurn(
        'event: stage\ndata: {}\n\nevent: token\ndata: {"delta":"okay"}\n\nevent: done\ndata: {}\n\n',
      ),
    /done\.partial must be explicitly false/i,
  );

  // Missing partial, partial=true, invalid stage/status/citations/token payloads must fail closed.
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `${validStageFrame}event: token\ndata: {"delta":"missing partial"}\n\nevent: done\ndata: {"request_id":"r1","trace_id":null,"stage":"CONFIRM","verdict_kind":"grounded","audit_seq":1}\n\n`,
      ),
    /done\.partial must be explicitly false/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `${validStageFrame}event: token\ndata: {"delta":"half"}\n\nevent: done\ndata: ${validDoneObj({ partial: true })}\n\n`,
      ),
    /partial=true/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `event: stage\ndata: {}\n\nevent: token\ndata: {"delta":"bad stage"}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /stage\.stage/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `event: stage\ndata: {"stage":"   ","previous_stage":"INTERVIEW","fast_path":false,"turn_index":1}\n\nevent: token\ndata: {"delta":"bad stage"}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /stage\.stage/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `event: status\ndata: {}\n\nevent: token\ndata: {"delta":"bad status"}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /status\.phase/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `event: citations\ndata: {"status":"bogus","hits":[]}\n\nevent: token\ndata: {"delta":"bad cite"}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /citations\.status/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `${validStageFrame}event: token\ndata: {"delta":"no done"}\n\n`,
      ),
    /expected exactly 1 done event/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `${validStageFrame}event: token\ndata: {"delta":"bad"}\n\nevent: done\ndata: not-json\n\n`,
      ),
    /not valid JSON/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `${validStageFrame}event: token\ndata: {"delta":"   "}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /no non-empty token\.delta/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `${validStageFrame}event: token\ndata: {"delta":123}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /token\.delta must be a string/i,
  );
  assert.throws(
    () =>
      validateCompletedSseTurn(
        `event: token\ndata: {"delta":"missing stage"}\n\nevent: done\ndata: ${validDoneObj()}\n\n`,
      ),
    /missing stage\/status\/citations/i,
  );

  // Clean full-schema completed stream with matched citations passes (CRLF + keepalive supported).
  const matchedStream =
    ": keepalive\r\n\r\n" +
    'event: stage\r\ndata: {"stage":"CONFIRM","previous_stage":"ANALYZE","fast_path":false,"turn_index":1}\r\n\r\n' +
    'event: status\r\ndata: {"phase":"verifying_grounding","label":"Memverifikasi terhadap SOP","turn_index":1}\r\n\r\n' +
    'event: citations\r\ndata: {"status":"matched","hits":[{"doc_id":"doc-1","source_filename":"SOP.pdf","segment":"EBIS","doc_version":1,"section_heading":"Langkah 1","content_sha256":"' +
    "a".repeat(64) +
    '","asset_ids":[]}]}\r\n\r\n' +
    'event: token\r\ndata: {"delta":"Langkah sesuai SOP."}\r\n\r\n' +
    `event: done\r\ndata: ${validDoneObj({ grounding_status: "verified" })}\r\n\r\n`;
  const okMatched = validateCompletedSseTurn(matchedStream);
  assert.equal(okMatched.hasMatchedCitations, true);
  assert.equal(okMatched.tokenText, "Langkah sesuai SOP.");
  assert.equal(okMatched.done.partial, false);

  const noMatchStream =
    'event: citations\ndata: {"status":"no_sop_match","hits":[]}\n\n' +
    'event: token\ndata: {"delta":"SOP tidak ditemukan."}\n\n' +
    `event: done\ndata: ${validDoneObj({ stage: "VERDICT", verdict_kind: "no_sop_match" })}\n\n`;
  const okNoMatch = validateCompletedSseTurn(noMatchStream);
  assert.equal(okNoMatch.hasMatchedCitations, false);
});

test("f76_04_launcher_process_isolates_urls_from_sibling_probe_across_all_paths", async () => {
  const probeForbiddenKeys = [
    "E2E_BASE_URL",
    "BASE_URL",
    "PGPASSWORD",
    "TRIAGE_DATABASE_URL",
    "E2E_ISOLATED_DB_URL",
    "TRIAGE_JWT_SECRET",
    "E2E_JWT_SECRET",
    "E2E_ISOLATED_QDRANT_URL",
    "E2E_ISOLATED_QDRANT_HTTP_URL",
    "TRIAGE_QDRANT_API_KEY",
    "QDRANT_API_KEY",
    "QDRANT_HTTP_URL",
    "JWT_SECRET",
  ];
  const sentinels = Object.fromEntries(
    probeForbiddenKeys.map((k) => [k, `sentinel_${k}_${randomBytes(6).toString("hex")}`]),
  );
  const sourceEnv = {
    ...sentinels,
    E2E_PERF_USERS: "u1,u2",
    DATABASE_URL: "postgres://u:live@192.0.2.1/live",
    LANGFUSE_PUBLIC_KEY: "lf_sentinel",
    OTEL_EXPORTER_OTLP_ENDPOINT: "http://192.0.2.2:4317",
    KEEP_ME: "should-be-dropped",
    PATH: process.env.PATH ?? "/usr/bin",
    ...(process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {}),
  };
  const sanitized = withoutUrlVars(sourceEnv);
  assert.equal("E2E_BASE_URL" in sanitized, false);
  assert.equal("BASE_URL" in sanitized, false);
  assert.equal(sanitized.KEEP_ME, "should-be-dropped");
  assert.equal(sourceEnv.E2E_BASE_URL, sentinels.E2E_BASE_URL);

  // Strict minimal OS allowlist drops every non-OS variable unless explicitly overridden.
  const probeEnv = buildProbeEnv(sourceEnv, { EXPLICIT_PROBE_FLAG: "1" });
  for (const forbidden of [
    ...probeForbiddenKeys,
    "E2E_PERF_USERS",
    "DATABASE_URL",
    "LANGFUSE_PUBLIC_KEY",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
    "KEEP_ME",
  ]) {
    assert.equal(forbidden in probeEnv, false, `${forbidden} must be stripped from probe env`);
  }
  assert.equal(probeEnv.PATH, sourceEnv.PATH);
  assert.equal(probeEnv.EXPLICIT_PROBE_FLAG, "1");

  const probeScript =
    `console.log(JSON.stringify(${JSON.stringify(probeForbiddenKeys)}.filter((k) => Object.hasOwn(process.env, k))));`;
  const minimalOsHostEnv = {
    ...(process.env.PATH ? { PATH: process.env.PATH } : {}),
    ...(process.env.Path ? { Path: process.env.Path } : {}),
    ...(process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {}),
    ...(process.env.HOME ? { HOME: process.env.HOME } : {}),
    ...(process.env.TEMP ? { TEMP: process.env.TEMP } : {}),
    ...(process.env.TMP ? { TMP: process.env.TMP } : {}),
  };

  // 1. Validation failure via the REAL launcher CLI process (`--with-probe`).
  const valFailRun = realSpawnSync(
    process.execPath,
    [SCRIPT_PATH, "--with-probe", process.execPath, "-e", probeScript],
    {
      env: {
        ...minimalOsHostEnv,
        ...sentinels,
        E2E_BASE_URL: "http://127.0.0.1:18080",
        BASE_URL: "http://127.0.0.1:18080",
        E2E_ALLOW_LOOPBACK: "0",
        E2E_APPROVED_ORIGINS: "",
      },
      encoding: "utf8",
    },
  );
  assert.equal(valFailRun.status, 1);
  assert.match(String(valFailRun.stderr), /BLOCKED:/);
  assert.deepEqual(JSON.parse(String(valFailRun.stdout).trim()), []);

  // 2 & 3. Real separate OS child processes for Playwright failure (exit 2) and success (exit 0).
  const tmpDir = mkdtempSync(join(tmpdir(), "ncx-e2e-launcher-"));
  const childDriver = join(tmpDir, "isolated-child.mjs");
  const launcherDriver = join(tmpDir, "launcher-driver.mjs");
  const moduleUrl = pathToFileURL(SCRIPT_PATH).href;

  try {
    writeFileSync(
      childDriver,
      [
        `import { EventEmitter } from "node:events";`,
        `import { runIsolatedE2e } from ${JSON.stringify(moduleUrl)};`,
        `const pwStatus = Number(process.env.MOCK_PW_STATUS ?? "0");`,
        `let ownerId = ""; let colExists = false; const points = new Map();`,
        `const code = await runIsolatedE2e(process.env, {`,
        `  existsSync: () => true,`,
        `  assertPortAvailable: async () => {},`,
        `  verifyListenerOwnerFn: async () => true,`,
        `  spawn: () => {`,
        `    const c = new EventEmitter();`,
        `    c.pid = 42424; c.exitCode = null; c.signalCode = null;`,
        `    c.kill = (sig) => { setTimeout(() => { c.signalCode = sig; c.emit("exit", null, sig); }, 5); return true; };`,
        `    return c;`,
        `  },`,
        `  spawnSync: (cmd, args, opts) => {`,
        `    const sql = String(opts?.input ?? "");`,
        `    if (args?.includes("--hash-password")) return { status: 0, stdout: "$argon2id$v=19$m=19456,t=2,p=1$s$h\\n", stderr: "" };`,
        `    if (args?.includes("--migrate-only")) return { status: 0, stdout: "", stderr: "" };`,
        `    if (cmd === "psql" && sql.trim() === "SELECT current_database();") return { status: 0, stdout: "triage_e2e\\n", stderr: "" };`,
        `    if (cmd === "psql" && sql.includes("CREATE TABLE public._e2e_run_owner")) { const m = /VALUES \\(\$([a-z0-9_]*)\$([\\s\\S]*?)\\$\\1\\$\\)/i.exec(sql); ownerId = m ? m[2] : ""; return { status: 0, stdout: "", stderr: "" }; }`,
        `    if (cmd === "psql" && sql.includes("pg_catalog.pg_class")) return { status: 0, stdout: "", stderr: "" };`,
        `    if (cmd === "pnpm") return { status: pwStatus, stdout: "", stderr: "" };`,
        `    return { status: 0, stdout: "", stderr: "" };`,
        `  },`,
        `  destroyDisposableStoresFn: async () => ({ pgDisposed: true, qdrantDisposed: true }),`,
        `  fetch: async (url, init) => {`,
        `    const u = String(url); const method = String(init?.method ?? "GET").toUpperCase();`,
        `    if (u.endsWith("/points/scroll")) return new Response(JSON.stringify({ result: { points: [...points.values()], next_page_offset: null } }), { status: 200 });`,
        `    if (u.includes("/points?wait=true")) { const b = JSON.parse(String(init?.body ?? "{}")); for (const pt of b.points ?? []) points.set(String(pt.id), pt); return new Response(JSON.stringify({ result: {} }), { status: 200 }); }`,
        `    if (u.includes("/points/")) { const id = decodeURIComponent(u.split("/points/")[1]); return new Response(JSON.stringify({ result: points.get(id) ?? null }), { status: points.has(id) ? 200 : 404 }); }`,
        `    if (u.includes("/collections/") && method === "PUT") { colExists = true; return new Response(JSON.stringify({ result: true }), { status: 200 }); }`,
        `    if (u.includes("/collections/")) return colExists ? new Response(JSON.stringify({ result: { status: "green", points_count: points.size } }), { status: 200 }) : new Response("not found", { status: 404 });`,
        `    return new Response(JSON.stringify({ status: "ready" }), { status: 200 });`,
        `  },`,
        `  readyPollMs: 5,`,
        `});`,
        `process.exitCode = code;`,
      ].join("\n"),
    );

    writeFileSync(
      launcherDriver,
      [
        `import { runIsolatedAndProbe } from ${JSON.stringify(moduleUrl)};`,
        `const outcome = runIsolatedAndProbe(`,
        `  process.env,`,
        `  { command: process.execPath, args: ["-e", ${JSON.stringify(probeScript)}] },`,
        `  { isolatedCommand: process.execPath, isolatedArgs: [${JSON.stringify(childDriver)}] },`,
        `);`,
        `process.exitCode = outcome.exitCode;`,
      ].join("\n"),
    );

    for (const expectedStatus of [2, 0]) {
      const run = realSpawnSync(process.execPath, [launcherDriver], {
        env: {
          ...minimalOsHostEnv,
          ...sentinels,
          ...BASE_VALID_ENV,
          BASE_URL: BASE_VALID_ENV.E2E_BASE_URL,
          E2E_ISOLATED_QDRANT_URL: "http://127.0.0.1:6334",
          E2E_ISOLATED_QDRANT_HTTP_URL: "http://127.0.0.1:6333",
          E2E_APPROVED_QDRANT_HOSTS: "127.0.0.1:6334,127.0.0.1:6333",
          MOCK_PW_STATUS: String(expectedStatus),
        },
        encoding: "utf8",
      });
      assert.equal(run.status, expectedStatus, `stderr=${String(run.stderr)}`);
      assert.deepEqual(JSON.parse(String(run.stdout).trim()), []);
    }
  } finally {
    rmSync(tmpDir, { recursive: true, force: true });
  }

  assert.equal(
    runIsolatedAndProbe(
      { ...sentinels, ...BASE_VALID_ENV, BASE_URL: BASE_VALID_ENV.E2E_BASE_URL },
      { command: process.execPath, args: ["-e", "process.exit(0)"] },
      {
        spawnSync: (_cmd, args, opts) => {
          if (args.includes(SCRIPT_PATH)) {
            assert.equal(opts.env.E2E_BASE_URL, BASE_VALID_ENV.E2E_BASE_URL);
            return { status: 0 };
          }
          for (const key of probeForbiddenKeys) {
            assert.equal(key in opts.env, false, `${key} leaked to sibling probe`);
          }
          return { status: 0 };
        },
      },
    ).exitCode,
    0,
  );
});

test("f76_05_credentials_never_leak_into_psql_argv_diagnostics_or_playwright_env", async () => {
  const pgSentinel = `pg_sentinel_${randomBytes(6).toString("hex")}`;
  const jwtSentinel = `jwt_sentinel_${randomBytes(16).toString("hex")}`;
  const qdrantKeySentinel = `qdrant_key_${randomBytes(8).toString("hex")}`;
  const ambientUserPw = `amb_user_pw_${randomBytes(6).toString("hex")}`;
  const ambientAdminPw = `amb_admin_pw_${randomBytes(6).toString("hex")}`;
  const dbUrlWithSentinel = `postgres://e2e_role:${pgSentinel}@127.0.0.1:55432/triage_e2e?sslmode=disable`;

  // parsePsqlConnection & redactSecrets unit checks.
  const conn = parsePsqlConnection(dbUrlWithSentinel);
  assert.equal(conn.host, "127.0.0.1");
  assert.equal(conn.port, "55432");
  assert.equal(conn.user, "e2e_role");
  assert.equal(conn.dbName, "triage_e2e");
  assert.equal(conn.password, pgSentinel);
  assert.equal(conn.sslmode, "disable");

  const redacted = redactSecrets(
    `psql error connecting to ${dbUrlWithSentinel} with PGPASSWORD=${pgSentinel}`,
    [pgSentinel, jwtSentinel],
  );
  assert.equal(redacted.includes(pgSentinel), false);
  assert.equal(redacted.includes(jwtSentinel), false);
  assert.match(redacted, /\[REDACTED\]/);

  // Explicit allowlist helper checks.
  const fixture = buildFixtureIds("11111111-2222-4333-8444-555555555555");
  assert.notEqual(fixture.userPassword, ambientUserPw);
  assert.notEqual(fixture.adminPassword, ambientAdminPw);
  assert.match(fixture.userUsername, /^e2e_user_/);
  assert.match(fixture.adminUsername, /^e2e_admin_/);

  const prevProcessDbUrl = process.env.E2E_ISOLATED_DB_URL;
  process.env.E2E_ISOLATED_DB_URL = dbUrlWithSentinel;
  try {
    const directPsqlEnv = buildPsqlEnv(conn, {
      ...process.env,
      QDRANT_API_KEY: qdrantKeySentinel,
      JWT_SECRET: jwtSentinel,
      DATABASE_URL: dbUrlWithSentinel,
    });
    assert.equal(directPsqlEnv.PGPASSWORD, pgSentinel);
    assert.equal("E2E_ISOLATED_DB_URL" in directPsqlEnv, false);
    assert.equal("TRIAGE_DATABASE_URL" in directPsqlEnv, false);
    assert.equal("DATABASE_URL" in directPsqlEnv, false);
    assert.equal("QDRANT_API_KEY" in directPsqlEnv, false);
    assert.equal("JWT_SECRET" in directPsqlEnv, false);

    const directCandidateEnv = buildCandidateEnv(
      {
        PATH: "/usr/bin",
        QDRANT_API_KEY: qdrantKeySentinel,
        QDRANT_HTTP_URL: "http://127.0.0.1:6333",
        JWT_SECRET: jwtSentinel,
        E2E_PERF_USERS: "u1,u2",
        PGPASSWORD: pgSentinel,
      },
      { TRIAGE_DATABASE_URL: dbUrlWithSentinel },
    );
    assert.equal(directCandidateEnv.TRIAGE_DATABASE_URL, dbUrlWithSentinel);
    for (const forbidden of [
      "QDRANT_API_KEY",
      "QDRANT_HTTP_URL",
      "JWT_SECRET",
      "E2E_PERF_USERS",
      "PGPASSWORD",
    ]) {
      assert.equal(forbidden in directCandidateEnv, false, `${forbidden} leaked into candidate env`);
    }

    const directPwEnv = buildPlaywrightEnv(
      {
        PATH: "/usr/bin",
        QDRANT_API_KEY: qdrantKeySentinel,
        QDRANT_HTTP_URL: "http://127.0.0.1:6333",
        JWT_SECRET: jwtSentinel,
        E2E_ADMIN_PASSWORD: ambientAdminPw,
        E2E_USER_PASSWORD: ambientUserPw,
        E2E_ADMIN_USERNAME: "live_admin",
        E2E_USER_USERNAME: "live_user",
      },
      { baseUrl: BASE_VALID_ENV.E2E_BASE_URL },
      fixture,
    );
    assert.equal(directPwEnv.E2E_USER_PASSWORD, fixture.userPassword);
    assert.equal(directPwEnv.E2E_ADMIN_PASSWORD, fixture.adminPassword);
    assert.notEqual(directPwEnv.E2E_USER_PASSWORD, ambientUserPw);
    assert.notEqual(directPwEnv.E2E_ADMIN_PASSWORD, ambientAdminPw);
    assert.notEqual(directPwEnv.E2E_USER_USERNAME, "live_user");
    assert.notEqual(directPwEnv.E2E_ADMIN_USERNAME, "live_admin");

    const envWithSentinels = {
      ...BASE_VALID_ENV,
      E2E_ISOLATED_DB_URL: dbUrlWithSentinel,
      E2E_JWT_SECRET: jwtSentinel,
      DATABASE_URL: `postgres://other:${pgSentinel}@192.0.2.99:5432/other_db`,
      PGPASSWORD: pgSentinel,
      TRIAGE_JWT_SECRET: jwtSentinel,
      QDRANT_API_KEY: qdrantKeySentinel,
      QDRANT_HTTP_URL: "http://127.0.0.1:6333",
      JWT_SECRET: jwtSentinel,
      E2E_ADMIN_PASSWORD: ambientAdminPw,
      E2E_USER_PASSWORD: ambientUserPw,
      E2E_ADMIN_USERNAME: "ambient_admin",
      E2E_USER_USERNAME: "ambient_user",
      E2E_PERF_USERS: "perf_u1,perf_u2",
    };

    // 1. Success run: inspect psql argv/env, Playwright child env, and piped redacted stdio.
    const psqlCalls = [];
    let playwrightEnvSeen = null;
    const stdoutSink = makeCaptureSink();
    const stderrSink = makeCaptureSink();
    const okBaseSpawn = makeFakeSpawnSync({
      pwStdout: `pw out key=${qdrantKeySentinel}\n`,
      pwStderr: `pw err db=${dbUrlWithSentinel} admin=${ambientAdminPw}\n`,
    });
    const code = await runIsolatedE2e(
      { ...envWithSentinels },
      {
        existsSync: () => true,
        assertPortAvailable: async () => {},
        verifyListenerOwnerFn: async () => true,
        stdout: stdoutSink,
        stderr: stderrSink,
        spawn: () => {
          const mock = createMockChild({ withPipes: true });
          setTimeout(() => {
            mock.stdout.write(`api boot db=${pgSentinel.slice(0, 8)}`);
            mock.stdout.write(`${pgSentinel.slice(8)}\n`);
            mock.stderr.write(`api warn key=${qdrantKeySentinel} jwt=${jwtSentinel}\n`);
          }, 2);
          return mock;
        },
        spawnSync: (cmd, args, opts) => {
          if (cmd === "psql") {
            psqlCalls.push({ args, env: opts?.env });
          }
          if (cmd === "pnpm" && args?.[0] === "exec" && args?.[1] === "playwright") {
            playwrightEnvSeen = opts?.env;
          }
          return okBaseSpawn(cmd, args, opts);
        },
        fetch: makeDisposableQdrantFetch(),
        readyPollMs: 10,
      },
    );
    assert.equal(code, 0);
    assert.ok(psqlCalls.length >= 2);
    for (const call of psqlCalls) {
      assert.deepEqual(call.args.slice(0, 10), [
        "-XAt",
        "-v",
        "ON_ERROR_STOP=1",
        "-h",
        "127.0.0.1",
        "-p",
        "55432",
        "-U",
        "e2e_role",
        "-d",
      ]);
      assert.equal(call.args[10], "triage_e2e");
      assert.equal(call.args.join(" ").includes(pgSentinel), false);
      assert.equal(call.args.join(" ").includes("postgres://"), false);
      assert.equal(call.env.PGPASSWORD, pgSentinel);
      assert.equal(call.env.PGSSLMODE, "disable");
      for (const forbidden of [
        "E2E_ISOLATED_DB_URL",
        "DATABASE_URL",
        "TRIAGE_DATABASE_URL",
        "TRIAGE_JWT_SECRET",
        "QDRANT_API_KEY",
        "JWT_SECRET",
      ]) {
        assert.equal(forbidden in call.env, false, `${forbidden} leaked into psql env`);
      }
    }

    assert.ok(playwrightEnvSeen !== null);
    for (const forbidden of [
      "TRIAGE_DATABASE_URL",
      "DATABASE_URL",
      "PGPASSWORD",
      "TRIAGE_JWT_SECRET",
      "E2E_JWT_SECRET",
      "E2E_ISOLATED_DB_URL",
      "E2E_ISOLATED_QDRANT_URL",
      "QDRANT_API_KEY",
      "QDRANT_HTTP_URL",
      "JWT_SECRET",
      "E2E_PERF_USERS",
      "BASE_URL",
    ]) {
      assert.equal(forbidden in playwrightEnvSeen, false, `${forbidden} leaked into Playwright env`);
    }
    assert.equal(playwrightEnvSeen.E2E_BASE_URL, BASE_VALID_ENV.E2E_BASE_URL);
    assert.notEqual(playwrightEnvSeen.E2E_USER_PASSWORD, ambientUserPw);
    assert.notEqual(playwrightEnvSeen.E2E_ADMIN_PASSWORD, ambientAdminPw);
    assert.notEqual(playwrightEnvSeen.E2E_USER_USERNAME, "ambient_user");
    assert.notEqual(playwrightEnvSeen.E2E_ADMIN_USERNAME, "ambient_admin");
    const serializedPwEnv = JSON.stringify(playwrightEnvSeen);
    assert.equal(serializedPwEnv.includes(pgSentinel), false);
    assert.equal(serializedPwEnv.includes(jwtSentinel), false);
    assert.equal(serializedPwEnv.includes(qdrantKeySentinel), false);

    // Verify piped child stdout/stderr were redacted (including chunk-split secret).
    const allOutput = stdoutSink.text() + "\n" + stderrSink.text();
    for (const s of [pgSentinel, jwtSentinel, qdrantKeySentinel, ambientAdminPw]) {
      assert.equal(allOutput.includes(s), false, `unredacted sentinel leaked to child stdio: ${s}`);
    }
    assert.match(allOutput, /\[REDACTED\]/);

    // 2. Redaction on psql error diagnostics.
    const psqlErrBaseSpawn = makeFakeSpawnSync();
    await assert.rejects(
      () =>
        runIsolatedE2e(
          { ...envWithSentinels },
          {
            existsSync: () => true,
            assertPortAvailable: async () => {},
            verifyListenerOwnerFn: async () => true,
            spawn: () => createMockChild(),
            spawnSync: (cmd, args, opts) => {
              if (cmd === "psql" && String(opts?.input ?? "").includes("INSERT INTO users")) {
                return {
                  status: 2,
                  stdout: "",
                  stderr: `connection failed: ${dbUrlWithSentinel} PGPASSWORD=${pgSentinel}`,
                };
              }
              return psqlErrBaseSpawn(cmd, args, opts);
            },
            fetch: makeDisposableQdrantFetch(),
            readyPollMs: 10,
          },
        ),
      (err) => {
        const msg = err instanceof Error ? err.message : String(err);
        assert.equal(msg.includes(pgSentinel), false, `unredacted pgSentinel in error: ${msg}`);
        assert.equal(msg.includes(jwtSentinel), false, `unredacted jwtSentinel in error: ${msg}`);
        assert.match(msg, /\[REDACTED\]/);
        return true;
      },
    );

    // 3. Redaction on migrate-only error diagnostics.
    const migrateErrBaseSpawn = makeFakeSpawnSync();
    await assert.rejects(
      () =>
        runIsolatedE2e(
          { ...envWithSentinels },
          {
            existsSync: () => true,
            assertPortAvailable: async () => {},
            spawn: () => createMockChild(),
            spawnSync: (cmd, args, opts) => {
              if (args?.includes("--migrate-only")) {
                return {
                  status: 1,
                  stdout: "",
                  stderr: `migrate failed db=${dbUrlWithSentinel} jwt=${jwtSentinel}`,
                };
              }
              return migrateErrBaseSpawn(cmd, args, opts);
            },
            fetch: makeDisposableQdrantFetch(),
            readyPollMs: 10,
          },
        ),
      (err) => {
        const msg = err instanceof Error ? err.message : String(err);
        assert.equal(msg.includes(pgSentinel), false, `unredacted pgSentinel in error: ${msg}`);
        assert.equal(msg.includes(jwtSentinel), false, `unredacted jwtSentinel in error: ${msg}`);
        assert.match(msg, /\[REDACTED\]/);
        return true;
      },
    );

    // 4. Astra High 65,536-char oversized-line boundary attack (with \n and EOF without \n)
    // on BOTH triage-api streaming pipes and Playwright pipes.
    const boundaryJwt = randomBytes(24).toString("hex");
    const jwtFirstHalf = boundaryJwt.slice(0, 24);
    const jwtSecondHalf = boundaryJwt.slice(24);
    for (const trailingNewline of ["\n", ""]) {
      // Direct attachRedactedPipe verification (plus normal follow-up line when \n present).
      const stream = new EventEmitter();
      const sink = makeCaptureSink();
      attachRedactedPipe(stream, sink, () => [boundaryJwt]);
      stream.emit("data", Buffer.from("a".repeat(65_536 - 24) + jwtFirstHalf));
      stream.emit(
        "data",
        Buffer.from(
          trailingNewline
            ? `${jwtSecondHalf}\nnext line jwt=${boundaryJwt}\n`
            : jwtSecondHalf,
        ),
      );
      stream.emit("end");
      const out = sink.text();
      assert.equal(out.includes(boundaryJwt), false, "full boundary JWT leaked");
      assert.equal(out.includes(jwtFirstHalf), false, "first half of boundary JWT leaked");
      assert.equal(out.includes(jwtSecondHalf), false, "second half of boundary JWT leaked");
      assert.match(out, /\[TRUNCATED_OVERSIZED_LINE\]/);
      if (trailingNewline) {
        assert.match(out, /next line jwt=\[REDACTED\]\n/);
      }

      // Integrated runIsolatedE2e verification on BOTH triage-api (stdout+stderr) and Playwright (stdout+stderr).
      const pipeStdout = makeCaptureSink();
      const pipeStderr = makeCaptureSink();
      const boundaryBaseSpawn = makeFakeSpawnSync({
        pwStdout: `pw ${"a".repeat(65_536 - 24)}${jwtFirstHalf}${jwtSecondHalf}${trailingNewline}`,
        pwStderr: `pwerr ${"b".repeat(65_536 - 24)}${jwtFirstHalf}${jwtSecondHalf}${trailingNewline}`,
      });
      const boundaryCode = await runIsolatedE2e(
        { ...envWithSentinels, E2E_JWT_SECRET: boundaryJwt },
        {
          existsSync: () => true,
          assertPortAvailable: async () => {},
          verifyListenerOwnerFn: async () => true,
          stdout: pipeStdout,
          stderr: pipeStderr,
          spawn: () => {
            const mock = createMockChild({ withPipes: true });
            setTimeout(() => {
              mock.stdout.write("a".repeat(65_536 - 24) + jwtFirstHalf);
              mock.stdout.write(jwtSecondHalf + trailingNewline);
              mock.stderr.write("b".repeat(65_536 - 24) + jwtFirstHalf);
              mock.stderr.write(jwtSecondHalf + trailingNewline);
            }, 2);
            return mock;
          },
          spawnSync: boundaryBaseSpawn,
          fetch: makeDisposableQdrantFetch(),
          readyPollMs: 10,
        },
      );
      assert.equal(boundaryCode, 0);
      const joined = `${pipeStdout.text()}\n${pipeStderr.text()}`;
      assert.equal(joined.includes(boundaryJwt), false, "boundary JWT leaked in integrated pipes");
      assert.equal(joined.includes(jwtFirstHalf), false, "first half leaked in integrated pipes");
      assert.equal(joined.includes(jwtSecondHalf), false, "second half leaked in integrated pipes");
      assert.match(joined, /\[TRUNCATED_OVERSIZED_LINE\]/);
      assert.match(joined, /\[REDACTED\]/);
    }
  } finally {
    if (prevProcessDbUrl === undefined) {
      delete process.env.E2E_ISOLATED_DB_URL;
    } else {
      process.env.E2E_ISOLATED_DB_URL = prevProcessDbUrl;
    }
  }
});

test("f76_05_exit_before_end_and_enobufs_never_leak_partial_secrets", async () => {
  // 1. exit-before-end (direct attachRedactedPipe + integrated runIsolatedE2e):
  // Child exits while pipe remains open; first 24 chars arrive before shutdown returns
  // and second 24 chars + newline arrive after shutdown returns. Neither half nor full leaks.
  const secret48 = randomBytes(24).toString("hex");
  const firstHalf = secret48.slice(0, 24);
  const secondHalf = secret48.slice(24);
  {
    const stream = new EventEmitter();
    const sink = makeCaptureSink();
    const finalize = attachRedactedPipe(stream, sink, () => [secret48]);
    stream.emit("data", Buffer.from(`prefix=${firstHalf}`));
    finalize({ discardPartial: true });
    stream.emit("data", Buffer.from(`${secondHalf}\n`));
    stream.emit("end");
    const out = sink.text();
    assert.equal(out.includes(secret48), false, "full 48-char secret leaked after finalize");
    assert.equal(out.includes(firstHalf), false, "first 24-char half leaked after finalize");
    assert.equal(out.includes(secondHalf), false, "second 24-char half leaked after finalize");
  }

  {
    const stdoutSink = makeCaptureSink();
    const stderrSink = makeCaptureSink();
    let emitLateAndClose = () => {};
    const code = await runIsolatedE2e(
      { ...BASE_VALID_ENV, E2E_JWT_SECRET: secret48 },
      {
        existsSync: () => true,
        assertPortAvailable: async () => {},
        verifyListenerOwnerFn: async () => true,
        stdout: stdoutSink,
        stderr: stderrSink,
        readyPollMs: 5,
        streamCloseTimeoutMs: 40,
        spawn: () => {
          const mock = new EventEmitter();
          mock.pid = 42424;
          mock.exitCode = null;
          mock.signalCode = null;
          mock.stdout = new EventEmitter();
          mock.stderr = new EventEmitter();
          mock.kill = (sig) => {
            mock.signalCode = sig;
            mock.emit("exit", 1, sig);
            return true;
          };
          emitLateAndClose = () => {
            for (const ch of [mock.stdout, mock.stderr]) {
              ch.emit("data", Buffer.from(`${secondHalf}\n`));
              ch.emit("end");
            }
          };
          queueMicrotask(() => {
            for (const ch of [mock.stdout, mock.stderr]) {
              ch.emit("data", Buffer.from(firstHalf));
            }
          });
          return mock;
        },
        spawnSync: makeFakeSpawnSync(),
        fetch: makeDisposableQdrantFetch(),
      },
    );
    emitLateAndClose();
    assert.equal(code, 0);
    const joined = `${stdoutSink.text()}\n${stderrSink.text()}`;
    assert.equal(joined.includes(secret48), false, "exit-before-end leaked full secret");
    assert.equal(joined.includes(firstHalf), false, "exit-before-end leaked first 24 chars");
    assert.equal(joined.includes(secondHalf), false, "exit-before-end leaked second 24 chars");
  }

  // 2. ENOBUFS capture truncation on BOTH stdout and stderr via a real local Node child
  // writing 1,048,576 filler bytes + 24 chars of the generated 32-char E2E_USER_PASSWORD.
  for (const streamName of ["stdout", "stderr"]) {
    const stdoutSink = makeCaptureSink();
    const stderrSink = makeCaptureSink();
    let generatedPassword = "";
    let captureErrorCode = null;
    const baseSpawn = makeFakeSpawnSync();
    const code = await runIsolatedE2e(
      { ...BASE_VALID_ENV },
      {
        existsSync: () => true,
        assertPortAvailable: async () => {},
        verifyListenerOwnerFn: async () => true,
        stdout: stdoutSink,
        stderr: stderrSink,
        readyPollMs: 5,
        spawn: () => createMockChild({ withPipes: true }),
        spawnSync: (cmd, args, opts) => {
          if (cmd === "pnpm" && args?.[0] === "exec" && args?.[1] === "playwright") {
            generatedPassword = String(opts?.env?.E2E_USER_PASSWORD ?? "");
            const res = realSpawnSync(
              process.execPath,
              [
                "-e",
                `const v=process.env.E2E_USER_PASSWORD;process.${streamName}.write("x".repeat(1048576)+v.slice(0,24),()=>setTimeout(()=>process.${streamName}.write(v.slice(24)),150));`,
              ],
              { ...opts, env: opts?.env },
            );
            captureErrorCode = res.error?.code ?? null;
            return res;
          }
          return baseSpawn(cmd, args, opts);
        },
        fetch: makeDisposableQdrantFetch(),
      },
    );
    assert.equal(captureErrorCode, "ENOBUFS", `expected ENOBUFS on ${streamName}`);
    assert.equal(code, 1, `expected non-zero status on ${streamName} ENOBUFS`);
    assert.equal(generatedPassword.length, 32, "expected 32-char generated user password");
    const prefix24 = generatedPassword.slice(0, 24);
    const joined = `${stdoutSink.text()}\n${stderrSink.text()}`;
    assert.equal(
      joined.includes(prefix24),
      false,
      `${streamName} ENOBUFS leaked 24-char password prefix`,
    );
    assert.equal(
      stderrSink.text().includes("[PLAYWRIGHT_OUTPUT_DISCARDED: ENOBUFS]"),
      true,
      `${streamName} ENOBUFS missing safe discarded diagnostic`,
    );
  }

  // 3. ENOBUFS capture truncation on BOTH stdout and stderr for all 3 remaining spawnSync helpers
  // (psql via PGPASSWORD, --migrate-only via TRIAGE_JWT_SECRET, --hash-password via stdin),
  // plus ordinary-failure redaction on --hash-password.
  const enobufsPgPassword = randomBytes(16).toString("hex");
  const enobufsJwtSecret = randomBytes(16).toString("hex");
  const enobufsDbUrl = `postgres://e2e_user:${enobufsPgPassword}@127.0.0.1:55432/triage_e2e`;
  const enobufsEnv = {
    ...BASE_VALID_ENV,
    E2E_ISOLATED_DB_URL: enobufsDbUrl,
    E2E_JWT_SECRET: enobufsJwtSecret,
  };
  const helperCases = [
    {
      label: "psql",
      tag: "PSQL",
      match: (cmd, args, opts) =>
        cmd === "psql" && String(opts?.input ?? "").includes("INSERT INTO users"),
      childScript: (streamName) =>
        `const v=process.env.PGPASSWORD;process.${streamName}.write("x".repeat(1048576)+v.slice(0,24),()=>setTimeout(()=>process.${streamName}.write(v.slice(24)),150));`,
      captureSecret: (opts) => String(opts?.env?.PGPASSWORD ?? ""),
      expectedSecret: enobufsPgPassword,
    },
    {
      label: "migrate-only",
      tag: "MIGRATE_ONLY",
      match: (_cmd, args) => Array.isArray(args) && args.includes("--migrate-only"),
      childScript: (streamName) =>
        `const v=process.env.TRIAGE_JWT_SECRET;process.${streamName}.write("x".repeat(1048576)+v.slice(0,24),()=>setTimeout(()=>process.${streamName}.write(v.slice(24)),150));`,
      captureSecret: (opts) => String(opts?.env?.TRIAGE_JWT_SECRET ?? ""),
      expectedSecret: enobufsJwtSecret,
    },
    {
      label: "hash-password",
      tag: "HASH_PASSWORD",
      match: (_cmd, args) => Array.isArray(args) && args.includes("--hash-password"),
      childScript: (streamName) =>
        `const fs=require("node:fs");const v=fs.readFileSync(0,"utf8").trim();process.${streamName}.write("x".repeat(1048576)+v.slice(0,24),()=>setTimeout(()=>process.${streamName}.write(v.slice(24)),150));`,
      captureSecret: (opts) => String(opts?.input ?? "").trim(),
      expectedSecret: null,
    },
  ];
  for (const hc of helperCases) {
    for (const streamName of ["stdout", "stderr"]) {
      const stdoutSink = makeCaptureSink();
      const stderrSink = makeCaptureSink();
      let observedSecret = "";
      let captureErrorCode = null;
      const baseSpawn = makeFakeSpawnSync();
      let caughtMsg = "";
      await assert.rejects(
        () =>
          runIsolatedE2e(
            { ...enobufsEnv },
            {
              existsSync: () => true,
              assertPortAvailable: async () => {},
              verifyListenerOwnerFn: async () => true,
              stdout: stdoutSink,
              stderr: stderrSink,
              readyPollMs: 5,
              spawn: () => createMockChild({ withPipes: true }),
              spawnSync: (cmd, args, opts) => {
                if (hc.match(cmd, args, opts)) {
                  observedSecret = hc.captureSecret(opts);
                  const res = realSpawnSync(
                    process.execPath,
                    ["-e", hc.childScript(streamName)],
                    { ...opts, env: opts?.env },
                  );
                  captureErrorCode = res.error?.code ?? null;
                  return res;
                }
                return baseSpawn(cmd, args, opts);
              },
              fetch: makeDisposableQdrantFetch(),
            },
          ),
        (err) => {
          caughtMsg = err instanceof Error ? err.message : String(err);
          return true;
        },
      );
      assert.equal(captureErrorCode, "ENOBUFS", `${hc.label} expected ENOBUFS on ${streamName}`);
      assert.equal(observedSecret.length, 32, `${hc.label} expected 32-char secret on ${streamName}`);
      if (hc.expectedSecret !== null) {
        assert.equal(observedSecret, hc.expectedSecret, `${hc.label} secret mismatch`);
      }
      const prefix24 = observedSecret.slice(0, 24);
      const joined = `${caughtMsg}\n${stdoutSink.text()}\n${stderrSink.text()}`;
      assert.equal(
        joined.includes(prefix24),
        false,
        `${hc.label} ${streamName} ENOBUFS leaked 24-char secret prefix`,
      );
      assert.equal(
        joined.includes(observedSecret),
        false,
        `${hc.label} ${streamName} ENOBUFS leaked full secret`,
      );
      assert.equal(
        caughtMsg.includes(`[${hc.tag}_OUTPUT_DISCARDED: ENOBUFS]`),
        true,
        `${hc.label} ${streamName} ENOBUFS missing safe discarded diagnostic: ${caughtMsg}`,
      );
    }
  }

  // Ordinary non-ENOBUFS failure on --hash-password still redacts password from stderr/stdout.
  {
    const baseSpawn = makeFakeSpawnSync();
    let generatedPw = "";
    await assert.rejects(
      () =>
        runIsolatedE2e(
          { ...enobufsEnv },
          {
            existsSync: () => true,
            assertPortAvailable: async () => {},
            verifyListenerOwnerFn: async () => true,
            readyPollMs: 5,
            spawn: () => createMockChild({ withPipes: true }),
            spawnSync: (cmd, args, opts) => {
              if (Array.isArray(args) && args.includes("--hash-password")) {
                generatedPw = String(opts?.input ?? "").trim();
                return { status: 1, stdout: "", stderr: `hash failed for pw=${generatedPw}` };
              }
              return baseSpawn(cmd, args, opts);
            },
            fetch: makeDisposableQdrantFetch(),
          },
        ),
      (err) => {
        const msg = err instanceof Error ? err.message : String(err);
        assert.equal(generatedPw.length, 32);
        assert.equal(msg.includes(generatedPw), false, `unredacted password in error: ${msg}`);
        assert.match(msg, /\[REDACTED\]/);
        return true;
      },
    );
  }
});
