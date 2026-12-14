import type { JsonValue, WorkflowNodeDto } from "../../lib/api/types";
import adminStyles from "./admin.module.css";
import { NODE_CONFIG_SCHEMAS } from "./workflow-templates";
import type { ConfigFieldSpec } from "./workflow-templates";
import styles from "./WorkflowsPage.module.css";

interface NodeConfigFormProps {
  node: WorkflowNodeDto;
  allNodes: ReadonlyArray<WorkflowNodeDto>;
  onChangeConfig: (nextConfig: Record<string, JsonValue>) => void;
}

function parseCompareValue(raw: string): JsonValue | undefined {
  const trimmed = raw.trim();
  if (trimmed === "") {
    return undefined;
  }
  if (trimmed === "true") {
    return true;
  }
  if (trimmed === "false") {
    return false;
  }
  if (/^-?\d+(\.\d+)?$/.test(trimmed)) {
    const num = Number(trimmed);
    if (Number.isFinite(num)) {
      return num;
    }
  }
  return raw;
}

function formatCompareValue(val: JsonValue | undefined): string {
  if (val === undefined || val === null) {
    return "";
  }
  if (typeof val === "string" || typeof val === "number" || typeof val === "boolean") {
    return String(val);
  }
  return JSON.stringify(val);
}

function stringValue(val: JsonValue | undefined): string {
  return typeof val === "string" ? val : "";
}

function numberInputValue(val: JsonValue | undefined): string {
  return typeof val === "number" && Number.isFinite(val) ? String(val) : "";
}

export function WorkflowNodeConfigForm({ node, allNodes, onChangeConfig }: NodeConfigFormProps) {
  const fields = NODE_CONFIG_SCHEMAS[node.kind];
  const upstreamOptions = allNodes.filter((n) => n.id !== node.id);

  if (fields.length === 0) {
    return (
      <p className={styles.muted}>
        Node ini tidak memerlukan konfigurasi tambahan. Gunakan mode JSON Mentah jika perlu melihat
        struktur mentahnya.
      </p>
    );
  }

  const setField = (key: string, value: JsonValue | undefined) => {
    const next: Record<string, JsonValue> = { ...node.config };
    if (value === undefined) {
      delete next[key];
    } else {
      next[key] = value;
    }
    onChangeConfig(next);
  };

  const renderField = (field: ConfigFieldSpec) => {
    const inputId = "wf-cfg-" + node.id + "-" + field.key;
    const rawVal = node.config[field.key];

    if (field.type === "compare_value") {
      if (node.config.operator === "non_empty") {
        return null;
      }
      return (
        <div key={field.key} className={adminStyles.field}>
          <label htmlFor={inputId}>{field.label}</label>
          <input
            id={inputId}
            type="text"
            className={adminStyles.input}
            value={formatCompareValue(rawVal)}
            onChange={(e) => setField(field.key, parseCompareValue(e.target.value))}
          />
          {field.hint !== undefined ? <span className={styles.fieldHint}>{field.hint}</span> : null}
        </div>
      );
    }

    if (field.type === "node_ref") {
      const current = stringValue(rawVal);
      const hasCurrent = current !== "" && upstreamOptions.some((n) => n.id === current);
      return (
        <div key={field.key} className={adminStyles.field}>
          <label htmlFor={inputId}>{field.label}</label>
          <select
            id={inputId}
            className={adminStyles.select}
            value={current}
            required={field.required}
            onChange={(e) => setField(field.key, e.target.value === "" ? undefined : e.target.value)}
          >
            <option value="">
              {field.required ? "-- Pilih node upstream --" : "(Otomatis dari edge masuk)"}
            </option>
            {current !== "" && !hasCurrent ? <option value={current}>{current}</option> : null}
            {upstreamOptions.map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.label} ({candidate.id})
              </option>
            ))}
          </select>
        </div>
      );
    }

    if (field.type === "select") {
      const current = stringValue(rawVal);
      const fallback = field.allowEmpty ? "" : (field.options[0]?.value ?? "");
      return (
        <div key={field.key} className={adminStyles.field}>
          <label htmlFor={inputId}>{field.label}</label>
          <select
            id={inputId}
            className={adminStyles.select}
            value={current === "" ? fallback : current}
            onChange={(e) => setField(field.key, e.target.value === "" ? undefined : e.target.value)}
          >
            {field.allowEmpty ? <option value="">{field.emptyLabel ?? "(Kosong)"}</option> : null}
            {field.options.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>
      );
    }

    if (field.type === "number") {
      return (
        <div key={field.key} className={adminStyles.field}>
          <label htmlFor={inputId}>{field.label}</label>
          <input
            id={inputId}
            type="number"
            className={adminStyles.input}
            min={field.min}
            max={field.max}
            placeholder={String(field.defaultValue)}
            value={numberInputValue(rawVal)}
            onChange={(e) => {
              const raw = e.target.value.trim();
              if (raw === "") {
                setField(field.key, undefined);
                return;
              }
              const parsed = Number(raw);
              if (Number.isFinite(parsed)) {
                setField(field.key, Math.trunc(parsed));
              }
            }}
          />
          {field.hint !== undefined ? <span className={styles.fieldHint}>{field.hint}</span> : null}
        </div>
      );
    }

    if (field.type === "textarea") {
      return (
        <div key={field.key} className={adminStyles.field}>
          <label htmlFor={inputId}>{field.label}</label>
          <textarea
            id={inputId}
            className={styles.textarea}
            placeholder={field.placeholder}
            required={field.required}
            maxLength={field.maxLength}
            value={stringValue(rawVal)}
            onChange={(e) => setField(field.key, e.target.value)}
          />
          {field.hint !== undefined ? <span className={styles.fieldHint}>{field.hint}</span> : null}
        </div>
      );
    }

    return (
      <div key={field.key} className={adminStyles.field}>
        <label htmlFor={inputId}>{field.label}</label>
        <input
          id={inputId}
          type={field.type}
          className={adminStyles.input}
          placeholder={field.placeholder}
          required={field.required}
          maxLength={field.maxLength}
          value={stringValue(rawVal)}
          onChange={(e) => setField(field.key, e.target.value)}
        />
        {field.hint !== undefined ? <span className={styles.fieldHint}>{field.hint}</span> : null}
      </div>
    );
  };

  return <div className={styles.formGrid}>{fields.map(renderField)}</div>;
}
