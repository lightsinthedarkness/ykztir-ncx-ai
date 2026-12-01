export interface RangeInput {
  fromSeq: number | null;
  toSeq: number | null;
  error: string | null;
}

/** Strict client-side validation: positive integers only, from <= to when both exist. */
export function parseRange(fromText: string, toText: string): RangeInput {
  const parse = (value: string): number | null => {
    const trimmed = value.trim();
    if (trimmed.length === 0) {
      return null;
    }
    if (!/^[0-9]+$/.test(trimmed)) {
      return null;
    }
    const parsed = Number(trimmed);
    return Number.isSafeInteger(parsed) && parsed >= 1 ? parsed : null;
  };
  const fromSeq = parse(fromText);
  const toSeq = parse(toText);
  if (fromText.trim() !== "" && fromSeq === null) {
    return { fromSeq: null, toSeq: null, error: "from_seq harus bilangan bulat >= 1." };
  }
  if (toText.trim() !== "" && toSeq === null) {
    return { fromSeq: null, toSeq: null, error: "to_seq harus bilangan bulat >= 1." };
  }
  if (fromSeq !== null && toSeq !== null && fromSeq > toSeq) {
    return { fromSeq: null, toSeq: null, error: "from_seq tidak boleh lebih besar dari to_seq." };
  }
  return { fromSeq, toSeq, error: null };
}
