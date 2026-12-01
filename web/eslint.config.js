import js from "@eslint/js";
import globals from "globals";
import jsxA11y from "eslint-plugin-jsx-a11y";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import tseslint from "typescript-eslint";

/**
 * Strictness that is load-bearing for the security model, not decoration:
 * - tokens never touch `localStorage`/`sessionStorage`/`indexedDB` (spec D1);
 * - no inline `style` attribute, because the portal CSP is `style-src 'self'` (spec §2.3);
 * - no raw HTML injection (spec D3).
 */
export default tseslint.config(
  { ignores: ["dist", "coverage", "node_modules", ".pnpm-store", "scripts"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  jsxA11y.flatConfigs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    languageOptions: {
      ecmaVersion: 2022,
      sourceType: "module",
      globals: { ...globals.browser },
    },
    plugins: {
      "react-hooks": reactHooks,
      "react-refresh": reactRefresh,
    },
    rules: {
      ...reactHooks.configs.recommended.rules,
      "react-refresh/only-export-components": ["warn", { allowConstantExport: true }],
      "no-unused-vars": "off",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
      "no-restricted-globals": [
        "error",
        { name: "localStorage", message: "Tokens stay in memory (spec D1)." },
        { name: "sessionStorage", message: "Tokens stay in memory (spec D1)." },
        { name: "indexedDB", message: "Tokens stay in memory (spec D1)." },
      ],
      "no-restricted-properties": [
        "error",
        { object: "window", property: "localStorage", message: "Tokens stay in memory (spec D1)." },
        { object: "window", property: "sessionStorage", message: "Tokens stay in memory (spec D1)." },
        { object: "window", property: "indexedDB", message: "Tokens stay in memory (spec D1)." },
        { object: "globalThis", property: "localStorage", message: "Tokens stay in memory (spec D1)." },
        { object: "globalThis", property: "sessionStorage", message: "Tokens stay in memory (spec D1)." },
        { object: "globalThis", property: "indexedDB", message: "Tokens stay in memory (spec D1)." },
        { object: "self", property: "localStorage", message: "Tokens stay in memory (spec D1)." },
        { object: "self", property: "sessionStorage", message: "Tokens stay in memory (spec D1)." },
        { object: "self", property: "indexedDB", message: "Tokens stay in memory (spec D1)." },
        { object: "document", property: "cookie", message: "Session cookies are out of scope; tokens stay in memory (spec D1)." },
      ],
      "no-restricted-syntax": [
        "error",
        {
          selector: "JSXAttribute[name.name='style']",
          message: "CSP style-src 'self' blocks inline styles; use a CSS class (spec §2.3).",
        },
        {
          selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']",
          message: "Raw HTML is forbidden; render Markdown safely (spec D3).",
        },
        {
          selector: "CallExpression[callee.property.name='setAttribute'][arguments.0.value='style']",
          message: "setAttribute('style') bypasses the CSP; use a CSS class.",
        },
        {
          selector: "AssignmentExpression[left.object.property.name='style']",
          message: "Inline style mutation bypasses the CSP; use a CSS class.",
        },
        {
          selector: "AssignmentExpression[left.property.name='style']",
          message: "Inline style assignment bypasses the CSP; use a CSS class.",
        },
        {
          selector: "AssignmentExpression[left.property.name=/^(inner|outer)HTML$/]",
          message: "innerHTML/outerHTML injection is forbidden; render through React.",
        },
      ],
    },
  },
  {
    files: ["**/*.test.{ts,tsx}", "playwright.config.ts", "e2e/**/*.ts"],
    languageOptions: { globals: { ...globals.browser, ...globals.node } },
  },
);
