import test, { before } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const template = readFileSync(join(import.meta.dirname, "ykztir-triage.conf.example"), "utf8");
const sessionsPath = "/api/v1/sessions";
const loginPath = "/api/v1/auth/login";
const proxyTarget = "http://ykztir_triage_api";
const escapes = { "\\": "\\", '"': '"', "'": "'", n: "\n", r: "\r", t: "\t" };

// Comments and quoted strings start only at token boundaries. Inside a word, # and quotes are literal.
// Consume braced variables as part of the word before treating braces as block delimiters.
function* tokenize(source) {
  const token = /\s+|#[^\r\n]*|[;{}]|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|(?!['"])(?:\\[\s\S]|\$\{\w+\}|[^\s;{}\\])+/y;
  while (token.lastIndex < source.length) {
    const start = token.lastIndex;
    const match = token.exec(source);
    assert.ok(match, "Unterminated quote or escape at " + start);
    const raw = match[0];
    if (/^[\s#]/.test(raw)) continue;
    const quoted = raw.startsWith('"') || raw.startsWith("'");
    const value = quoted ? raw.slice(1, -1) : raw;
    yield {
      start,
      end: token.lastIndex,
      delimiter: /^[;{}]$/.test(raw),
      value: value.replace(/\\([\s\S])/g, (rawEscape, key) => escapes[key] ?? rawEscape),
    };
  }
}

function parse(source) {
  const root = { children: [] };
  const stack = [root];
  let words = [];
  let directiveStart;
  for (const { start, end, delimiter, value } of tokenize(source)) {
    if (!delimiter) {
      if (!words.length) directiveStart = start;
      words.push(value);
      continue;
    }
    if (value === "}") {
      assert.ok(!words.length && stack.length > 1, "Unexpected } or missing semicolon");
      stack.pop().end = end;
      continue;
    }
    assert.ok(words.length, "Empty directive");
    const [name, ...args] = words;
    const node = { name, args, start: directiveStart, end };
    stack.at(-1).children.push(node);
    if (value === "{") {
      node.children = [];
      stack.push(node);
    }
    words = [];
  }
  assert.equal(stack.length, 1, "Unclosed block");
  assert.equal(words.length, 0, "Missing semicolon");
  return root;
}

function direct(scope, name) {
  return scope.children.filter((node) => node.name === name);
}

function unique(nodes, label) {
  assert.equal(nodes.length, 1, "Expected exactly one " + label);
  return nodes[0];
}

function directive(scope, name, ...args) {
  const node = unique(direct(scope, name), name);
  assert.ok(!node.children, name + " must be a directive");
  assert.deepEqual(node.args, args, name);
  return node;
}

function location(server, ...path) {
  const matches = direct(server, "location").filter(({ args }) =>
    args.length === path.length && path.every((part, index) => args[index] === part),
  );
  const route = unique(matches, "location " + path.join(" "));
  assert.ok(route.children, "Invalid location " + path.join(" "));
  directive(route, "proxy_pass", proxyTarget);
  return route;
}

function validateTlsScope(scope, nested = false) {
  for (const node of scope.children) {
    assert.notEqual(node.name, "include", "Unresolved TLS include");
    if (node.name === "proxy_pass") {
      assert.ok(!node.children, "Invalid proxy_pass");
      assert.deepEqual(node.args, [proxyTarget], "proxy_pass");
    }
    if (nested) assert.notEqual(node.name, "add_header", "Nested add_header shadows server HSTS");
    if (nested && node.name === "add_header_inherit") {
      assert.deepEqual(node.args, ["on"], "add_header_inherit must be on");
    }
    if (node.children) validateTlsScope(node, true);
  }
}

function validateHeaders(scope) {
  for (const node of scope.children) {
    if (node.name === "add_header" || node.name === "proxy_hide_header") {
      assert.notEqual(node.args[0]?.toLowerCase(), "content-security-policy", node.name + " Content-Security-Policy");
    }
    if (node.children) validateHeaders(node);
  }
}

function validate(source) {
  const root = parse(source);
  validateHeaders(root);
  const wrappers = direct(root, "http");
  const http = wrappers.length ? unique(wrappers, "http block") : root;
  assert.ok(http.children, "Expected HTTP block");
  assert.equal(direct(root, "include").length, 0, "Top-level include");
  assert.equal(direct(http, "include").length, 0, "HTTP include");
  const upstreams = direct(http, "upstream").filter(({ args }) => args[0] === "ykztir_triage_api");
  const upstream = unique(upstreams, "upstream ykztir_triage_api");
  assert.ok(upstream.children, "Expected upstream block");
  assert.deepEqual(upstream.args, ["ykztir_triage_api"]);
  assert.equal(direct(upstream, "include").length, 0, "upstream include");
  directive(upstream, "server", "127.0.0.1:8080");

  const servers = direct(http, "server");
  const tlsServers = servers.filter((server) =>
    direct(server, "listen").some(({ args, children }) =>
      !children && /(?:^|:)443$/.test(args[0]) && args.includes("ssl"),
    ),
  );
  const tls = unique(tlsServers, "TLS server");
  validateTlsScope(tls);
  const ingest = location(tls, "=", "/api/v1/admin/ingest-results");
  const fallback = location(tls, "/");
  const exact = location(tls, "=", sessionsPath);
  const prefix = location(tls, "^~", sessionsPath + "/");
  assert.ok(exact.start < prefix.start, "Exact sessions location must precede streaming");
  directive(exact, "proxy_buffering", "off");

  const zones = direct(http, "limit_req_zone").filter(({ args }) =>
    args.some((arg) => arg.startsWith("zone=ykztir_login_ip:")),
  );
  const zone = unique(zones, "limit_req_zone ykztir_login_ip");
  assert.ok(!zone.children, "Invalid login zone");
  assert.equal(zone.args.length, 3);
  assert.equal(zone.args[0], "$binary_remote_addr");
  assert.match(zone.args[1], /^zone=ykztir_login_ip:[1-9]\d*[kKmM]?$/);
  assert.equal(zone.args[2], "rate=10r/m");
  const login = location(tls, "=", loginPath);
  const limit = directive(login, "limit_req", "zone=ykztir_login_ip", "burst=5", "nodelay");
  directive(login, "limit_req_status", "429");
  for (const scope of [http, tls, login]) {
    for (const dryRun of direct(scope, "limit_req_dry_run")) {
      assert.deepEqual(dryRun.args, ["off"], "limit_req_dry_run must be off");
    }
  }

  directive(tls, "server_tokens", "off");
  const headers = direct(tls, "add_header").filter(({ args }) => args[0]?.toLowerCase() === "strict-transport-security");
  const hsts = unique(headers, "HSTS");
  assert.ok(!hsts.children, "Invalid HSTS");
  assert.deepEqual(hsts.args.slice(1), ["max-age=31536000; includeSubDomains", "always"], "HSTS");
  return { upstream, servers, login, ingest, exact, prefix, fallback, hsts, limit, zone };
}

let blocks;
before(() => {
  blocks = validate(template);
});
const slice = (node) => template.slice(node.start, node.end);
const replace = (node, text) => template.slice(0, node.start) + text + template.slice(node.end);
const insert = (node, text) => replace(node, text + "\n" + slice(node));
const quotedDecoy = (text) => "set $fake '" + text.replaceAll("\\", "\\\\").replaceAll("'", "\\'") + "';";

test("keeps portal CSP in Axum", () => {
  const portal = readFileSync(join(import.meta.dirname, "../../crates/triage-engine/src/api/static_portal.rs"), "utf8");
  assert.match(portal, /^\s*pub const PORTAL_CSP: &str = "[^"]+";/m);
  assert.match(portal, /"content-security-policy",\s*HeaderValue::from_static\(PORTAL_CSP\)/);
});

test("rejects extra upstream peers, includes and duplicate upstreams", () => {
  const peer = direct(blocks.upstream, "server")[0];
  assert.throws(() => validate(insert(peer, "server 192.0.2.1:8080;")), /server/);
  assert.throws(() => validate(insert(peer, "include peers.conf;")), /upstream include/);
  assert.throws(() => validate(insert(blocks.upstream, slice(blocks.upstream))), /upstream ykztir_triage_api/);
});

test("rejects routes moved to the port-80 redirect server", () => {
  const redirect = blocks.servers.find((server) => direct(server, "listen").some(({ args }) => args[0] === "80"));
  const target = direct(redirect, "return")[0];
  for (const route of [blocks.exact, blocks.login]) {
    const moved = replace(route, "").replace(slice(target), slice(route) + "\n" + slice(target));
    assert.throws(() => validate(moved), /location =/);
  }
});

test("rejects quoted or commented directives and nested substitutes", () => {
  const { exact, limit } = blocks;
  assert.throws(() => validate(replace(exact, quotedDecoy(slice(exact)))), /location =/);
  assert.throws(() => validate(replace(limit, 'set $fake "' + slice(limit) + '";')), /limit_req/);
  assert.throws(() => validate(replace(limit, "# " + slice(limit))), /limit_req/);
  const proxy = direct(exact, "proxy_pass")[0];
  assert.throws(() => validate(replace(proxy, "if ($request_method = OPTIONS) { " + slice(proxy) + " }")), /proxy_pass/);
});

test("accepts nested if blocks and quoted or escaped punctuation before the direct proxy", () => {
  const proxy = direct(blocks.exact, "proxy_pass")[0];
  validate(insert(proxy, 'if ($request_method = OPTIONS) { return 204; } set $note "# };"; set $other \\#\\{\\}\\;;'));
  validate("http {\n" + template + "\n}");
});

test("preserves internal hashes and unknown escapes without hiding dry-run or changing paths", () => {
  const { limit, exact } = blocks;
  const label = "set $label x#y;";
  assert.deepEqual(parse(label).children[0].args, ["$label", "x#y"]);
  assert.throws(() => validate(insert(limit, label + "\nlimit_req_dry_run on;")), /limit_req_dry_run/);
  const escaped = slice(exact).replace(sessionsPath, "/api/v1/sess\\ions");
  assert.throws(() => validate(replace(exact, escaped)), /location =/);
});

test("keeps mid-word quotes literal in separate login directives", () => {
  const settings = "set $label O'Reilly;\nset $alias D'Angelo;";
  const { login } = validate(insert(blocks.limit, settings));
  const names = direct(login, "set").filter(({ start }) =>
    start >= blocks.limit.start && start < blocks.limit.start + settings.length,
  );
  assert.deepEqual(names.map(({ args }) => args), [["$label", "O'Reilly"], ["$alias", "D'Angelo"]]);
  assert.equal(parse('set $label a"b;').children[0].args[1], 'a"b');
});

test("rejects dry-run between unquoted login values containing apostrophes", () => {
  const settings = "set $label O'Reilly;\nlimit_req_dry_run on;\nset $alias D'Angelo;";
  assert.deepEqual(parse(settings).children.map(({ name }) => name), ["set", "limit_req_dry_run", "set"]);
  assert.throws(() => validate(insert(blocks.limit, settings)), /limit_req_dry_run must be off/);
});

test("accepts braced variables and escaped quotes, including in the quoted route decoy", () => {
  const proxy = direct(blocks.exact, "proxy_pass")[0];
  const settings = "set $label ${host};\nset $x 'a\\'b#}';";
  const config = insert(proxy, settings);
  const { exact } = validate(config);
  const settingsArgs = direct(exact, "set").filter(({ start }) => start >= proxy.start && start < proxy.start + settings.length);
  assert.deepEqual(settingsArgs.map(({ args }) => args), [
    ["$label", "${host}"],
    ["$x", "a'b#}"],
  ]);
  const route = config.slice(exact.start, exact.end);
  assert.throws(() => validate(config.replace(route, quotedDecoy(route))), /location =/);
});

test("decodes only nginx escapes", () => {
  const source = String.raw`set $x "\\\"\'\n\r\t\i";`;
  assert.equal(parse(source).children[0].args[1], "\\\"'\n\r\t\\i");
});

test("rejects unbalanced braces, unterminated quotes and missing semicolons", () => {
  for (const bad of ["server {", "}", 'set $a "open', "server_tokens off"]) {
    assert.throws(() => parse(bad));
  }
});

test("rejects dry-run at HTTP, TLS and login scope, missing limits and misplaced zones", () => {
  const { login, limit, zone } = blocks;
  for (const node of [zone, login, limit]) {
    assert.throws(() => validate(insert(node, "limit_req_dry_run on;")), /limit_req_dry_run/);
  }
  assert.throws(() => validate(replace(limit, "")), /limit_req/);
  assert.throws(() => validate(replace(zone, "").replace(slice(limit), slice(zone) + slice(limit))), /limit_req_zone/);
});

test("requires exact login limit arguments and rejects unresolved includes", () => {
  const { limit, zone, login, ingest, exact, prefix, fallback } = blocks;
  for (const option of ["zone=alternate burst=5", "burst=0", "burst=5 delay=1"]) {
    const changed = slice(limit).replace("burst=5", option);
    assert.throws(() => validate(replace(limit, changed)), /limit_req/);
  }
  assert.throws(() => validate("http { include extra.conf;\n" + template + "\n}"), /HTTP include/);
  const proxies = [ingest, exact, prefix, fallback].map((route) => direct(route, "proxy_pass")[0]);
  for (const node of [zone, login, limit, ...proxies]) {
    assert.throws(() => validate(insert(node, "include extra.conf;")), /include/);
  }
});

test("requires the named upstream for every TLS proxy, including nested directives", () => {
  const { login, ingest, exact, prefix, fallback } = blocks;
  const external = "proxy_pass http://100.64.0.1:8080;";
  for (const route of [login, ingest, exact, prefix, fallback]) {
    const proxy = direct(route, "proxy_pass")[0];
    assert.throws(() => validate(replace(proxy, external)), /proxy_pass/);
    assert.throws(() => validate(replace(proxy, "")), /proxy_pass/);
  }
  const nested = "if ($request_method = OPTIONS) { " + external + " }";
  assert.throws(() => validate(insert(blocks.limit, nested)), /proxy_pass/);
});

test("rejects headers that shadow server HSTS inside TLS locations", () => {
  const proxy = direct(blocks.fallback, "proxy_pass")[0];
  assert.throws(() => validate(insert(proxy, "add_header_inherit off;")), /add_header_inherit must be on/);
  validate(insert(proxy, "add_header_inherit on;"));
  for (const header of [
    "add_header X-Content-Type-Options nosniff always;",
    'add_header Strict-Transport-Security "max-age=0" always;',
    'add_header Strict-Transport-Security "max-age=31536000; includeSubDomains";',
  ]) {
    assert.throws(() => validate(insert(proxy, header)), /Nested add_header/);
  }
});

test("requires active HSTS and forbids CSP injection or suppression", () => {
  const { hsts, limit } = blocks;
  assert.throws(() => validate(replace(hsts, slice(hsts).replace("31536000", "0"))), /HSTS/);
  assert.throws(() => validate(replace(hsts, slice(hsts).replace(" always", ""))), /HSTS/);
  assert.throws(() => validate(insert(hsts, 'add_header Content-Security-Policy "default-src none" always;')), /add_header Content-Security-Policy/);
  assert.throws(() => validate(insert(limit, "proxy_hide_header content-security-policy;")), /proxy_hide_header Content-Security-Policy/);
});

test("rejects missing, duplicate and reordered sessions routes", () => {
  const { exact, prefix } = blocks;
  for (const route of [exact, prefix]) {
    assert.throws(() => validate(replace(route, "")), /location/);
    assert.throws(() => validate(insert(route, slice(route))), /location/);
  }
  const reordered = template.slice(0, exact.start) + slice(prefix) + "\n" + slice(exact) + template.slice(prefix.end);
  assert.throws(() => validate(reordered), /must precede streaming/);
});
