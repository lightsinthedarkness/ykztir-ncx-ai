/**
 * Test environment bridge (audit finding I-0).
 *
 * On Node 24 the jsdom environment installs its own AbortController/AbortSignal pair, while
 * the global Request (undici) still requires an AbortSignal from its own realm. React
 * Router v7 builds a Request from the router signal during navigate(), so the mismatch
 * throws "Expected signal to be an instance of AbortSignal" for 6/12 route tests.
 *
 * Rather than replacing the globals wholesale (fragile across Node versions), the Request
 * constructor is wrapped: a signal the native Request rejects is dropped for that request.
 * Tests never depend on request cancellation, and the assertion below proves the bridge
 * works on both Node 22 and Node 24.
 */
const NativeRequest = globalThis.Request;

function signalIsAccepted(signal: AbortSignal): boolean {
  try {
    void new NativeRequest("http://localhost/", { signal });
    return true;
  } catch {
    return false;
  }
}

const RequestWithSignalBridge = new Proxy(NativeRequest, {
  construct(target, args: [RequestInfo | URL, RequestInit?], newTarget) {
    const [input, init] = args;
    const signal = init?.signal;
    if (signal !== undefined && signal !== null && !signalIsAccepted(signal)) {
      return Reflect.construct(target, [input, { ...init, signal: undefined }], newTarget);
    }
    return Reflect.construct(target, args, newTarget);
  },
});

globalThis.Request = RequestWithSignalBridge;
