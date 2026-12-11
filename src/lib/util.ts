import { useEffect, useRef } from "react";
import { onWorkspaceChanged } from "./api";

/** Local date as YYYY-MM-DD. */
export function isoDate(d = new Date()): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

export function parseIsoDate(s: string): Date {
  const [y, m, d] = s.split("-").map(Number);
  return new Date(y, m - 1, d);
}

export function longDate(s: string): string {
  return parseIsoDate(s).toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
}

export function shortDay(s: string): string {
  const d = parseIsoDate(s);
  const diff = Math.round((parseIsoDate(isoDate()).getTime() - d.getTime()) / 86_400_000);
  if (diff === 0) return "today";
  if (diff === 1) return "yesterday";
  if (diff < 7) return d.toLocaleDateString(undefined, { weekday: "short" });
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

export function relativeTime(iso: string): string {
  const secs = (Date.now() - new Date(iso).getTime()) / 1000;
  if (secs < 60) return "just now";
  if (secs < 3600) return `${Math.floor(secs / 60)} min ago`;
  if (secs < 86400) return `${Math.floor(secs / 3600)} h ago`;
  if (secs < 86400 * 7) return `${Math.floor(secs / 86400)} d ago`;
  return new Date(iso).toLocaleDateString();
}

/**
 * Calls `cb` when files under `prefix` (relative to the workspace) change,
 * whether the app, the agent or another editor changed them.
 */
export function useWorkspaceChanged(prefix: string | null, cb: (paths: string[]) => void) {
  const ref = useRef(cb);
  ref.current = cb;
  useEffect(() => {
    if (prefix === null) return;
    let off: (() => void) | undefined;
    let alive = true;
    onWorkspaceChanged((paths) => {
      const hit = paths.filter((p) => p.startsWith(prefix));
      if (hit.length) ref.current(hit);
    }).then((u) => (alive ? (off = u) : u()));
    return () => {
      alive = false;
      off?.();
    };
  }, [prefix]);
}

/** Debounces a callback; the returned function has `flush()` to run it now. */
export function useDebounced<A extends unknown[]>(fn: (...args: A) => void, ms: number) {
  const fnRef = useRef(fn);
  fnRef.current = fn;
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const last = useRef<A | null>(null);
  const ref = useRef<((...args: A) => void) & { flush: () => void }>(null as never);
  if (!ref.current) {
    const run = (...args: A) => {
      last.current = args;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        timer.current = null;
        fnRef.current(...args);
      }, ms);
    };
    ref.current = Object.assign(run, {
      flush: () => {
        if (timer.current && last.current) {
          clearTimeout(timer.current);
          timer.current = null;
          fnRef.current(...last.current);
        }
      },
    });
  }
  useEffect(() => () => ref.current.flush(), []);
  return ref.current;
}

export const isMac = navigator.userAgent.includes("Mac");
export const modKey = isMac ? "⌘" : "Ctrl";
