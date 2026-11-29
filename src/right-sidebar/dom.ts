import { rs } from "./state";

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function setMessage(text: string, kind: "ok" | "error" | "busy" = "ok"): void {
  if (!rs.messageEl) return;
  clearTimeout(rs.messageTimer);
  rs.messageEl.textContent = text;
  rs.messageEl.className = `rs-message ${kind}`;
  rs.messageEl.hidden = !text;
  if (kind !== "busy") {
    rs.messageTimer = setTimeout(() => {
      if (rs.messageEl) {
        rs.messageEl.textContent = "";
        rs.messageEl.hidden = true;
      }
    }, 6000);
  }
}

/** Human-friendly git remote output (git writes progress to stderr). */
export function shortOutput(out: string): string {
  const lines = out
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length === 0) return "Done";
  return lines.slice(-3).join(" · ");
}

export function relativeTime(seconds: number): string {
  if (!seconds) return "unknown";
  const diff = Math.max(0, Date.now() / 1000 - seconds);
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}d ago`;
  if (diff < 86400 * 365) return `${Math.floor(diff / (86400 * 30))}mo ago`;
  return `${Math.floor(diff / (86400 * 365))}y ago`;
}
