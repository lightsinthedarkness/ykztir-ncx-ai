import test from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import { runPerfProfile } from "../load/p2_13_perf_profile.mjs";

async function profile({ shared, reject, twice, failure, expiry, code, rotate = true } = {}) {
  const calls = [];
  const server = createServer(async (req, res) => {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    const action = req.url.split("/").at(-1).split("?")[0];
    const body = raw ? JSON.parse(raw) : {};
    calls.push({ action, body, auth: req.headers.authorization, method: req.method });
    function reply(status, data) {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(data));
    }
    if (action === "login") {
      const id = body.username;
      return reply(200, { access_token: id, refresh_token: id + "-r", ...(id === "one" && expiry) });
    }
    if (action === "refresh") {
      if (failure) return reply(failure, {});
      return reply(200, { access_token: "fresh", ...(rotate && { refresh_token: "next" }) });
    }
    if (shared && action === "sessions" && req.headers.authorization === "Bearer one" &&
        calls.filter(c => c.action === "sessions").length > 3) {
      return reply(401, {});
    }
    if (action === reject && calls.filter(c => c.action === action).length <= (twice ? 2 : 1)) {
      return reply(401, {});
    }
    if (action === "sessions") return reply(201, { session_id: "stub" });
    if (action === "messages") {
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      if (code) res.write('event: error\ndata: ' + JSON.stringify({ code, message: "stub" }) + '\n\n');
      return res.end('event: done\ndata: ' + JSON.stringify({ partial: !!code }) + '\n\n');
    }
    reply(200, {});
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const { E2E_BASE_URL, E2E_PERF_USERS } = process.env;
  try {
    process.env.E2E_BASE_URL = "http://127.0.0.1:" + server.address().port;
    process.env.E2E_PERF_USERS = "one:stub,two:stub";
    const report = await runPerfProfile();
    for (const cell of report.matrix) {
      assert.equal(Object.values(cell.outcomes).reduce((a, b) => a + b), cell.requests_attempted);
    }
    return { report, first: report.matrix[0], calls: action => calls.filter(c => c.action === action) };
  } finally {
    for (const [key, value] of Object.entries({ E2E_BASE_URL, E2E_PERF_USERS })) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    await new Promise(resolve => server.close(resolve));
  }
}

for (const reject of ["sessions", "messages", "close", "logout"]) {
  test(reject + " retries a 401 once with rotated credentials", async () => {
    const { first, calls } = await profile({ reject });
    assert.equal(first.outcomes.ok_200_complete, 1);
    assert.deepEqual(calls("refresh"), [
      { action: "refresh", method: "POST", body: { refresh_token: "one-r" }, auth: undefined }
    ]);
    assert.equal(calls(reject)[1].auth, "Bearer fresh");
    assert.equal(calls("logout").at(-2).body.refresh_token, "next");
    assert.equal(calls("logout").at(-1).auth, "Bearer two");
  });
}

for (const failure of [400, 401]) {
  test("refresh rejection " + failure + " ends the attempt", async () => {
    const { first, calls } = await profile({ reject: "sessions", failure });
    assert.equal(first.outcomes.refresh_failed, 1);
    assert.equal(calls("refresh").length, 1);
  });
}

test("a second unauthorized message ends the retry", async () => {
  const { first, calls } = await profile({ reject: "messages", twice: true });
  assert.equal(first.outcomes.http_401, 1);
  assert.equal(calls("refresh").length, 1);
});

for (const [code, outcome] of [["TURN_TIMEOUT", "timeout_504_or_turn_timeout"], ["MODEL_UNAVAILABLE", "sse_error_or_partial"]]) {
  test("records " + code + " alongside the outcome", async () => {
    const { first } = await profile({ code });
    assert.equal(first.outcomes[outcome], 1);
    assert.equal(first.requests[0].error_code, code);
  });
}

for (const expiry of [{ expires_in: 1 }, { expires_at: 1700000000 }, { expires_at: "2020-01-01T00:00:00Z" }]) {
  test("proactive refresh retains omitted refresh token " + JSON.stringify(expiry), async () => {
    const { calls } = await profile({ expiry, rotate: false });
    assert.equal(calls("sessions")[0].auth, "Bearer fresh");
    assert.equal(calls("refresh").length, 1);
    assert.equal(calls("logout")[0].body.refresh_token, "one-r");
  });
}

test("concurrent slots for one user share a single refresh at C=4", async () => {
  const { report, calls } = await profile({ shared: true });
  assert.equal(calls("refresh").length, 1);
  assert.equal(report.matrix[2].outcomes.ok_200_complete, 4);
});

test("cleanup authorization errors preserve the completed turn", async () => {
  const { first } = await profile({ reject: "close", twice: true });
  assert.equal(first.outcomes.ok_200_complete, 1);
  assert.equal(first.requests[0].close_error, "http_401");
  const { report } = await profile({ reject: "logout", failure: 400 });
  assert.ok(report.server_config.warnings.includes("logout: refresh_failed"));
});
