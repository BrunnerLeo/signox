import type { Rule } from "./api";

export function bytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let unit = 0;
  while (n >= 1000 && unit < units.length - 1) {
    n /= 1000;
    unit += 1;
  }
  return `${n >= 100 || unit === 0 ? Math.round(n) : n.toFixed(1)} ${units[unit]}`;
}

export function duration(ms: number): string {
  const total = Math.round(ms / 1000);
  const [h, m, s] = [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60];
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

export function ago(at: number, now = Date.now()): string {
  const seconds = Math.max(0, Math.round((now - at) / 1000));
  if (seconds < 90) return "just now";
  const units: [number, Intl.RelativeTimeFormatUnit][] = [
    [86400, "day"],
    [3600, "hour"],
    [60, "minute"],
  ];
  const [size, unit] = units.find(([size]) => seconds >= size) ?? [60, "minute" as const];
  return new Intl.RelativeTimeFormat("en", { numeric: "always" }).format(-Math.floor(seconds / size), unit);
}

/** Two-letter-safe weekday names, Monday first. */
export const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

export function days(list: number[]): string {
  const sorted = [...new Set(list)].sort();
  const key = sorted.join("");
  if (key === "1234567") return "Every day";
  if (key === "12345") return "Monday to Friday";
  if (key === "67") return "Weekends";
  const first = sorted[0];
  const last = sorted.at(-1);
  if (first && last && sorted.length > 2 && last - first === sorted.length - 1) {
    return `${WEEKDAYS[first - 1]} to ${WEEKDAYS[last - 1]}`;
  }
  return sorted.map((d) => WEEKDAYS[d - 1]).join(", ");
}

/** Formats a calendar date without shifting it into the browser's timezone. */
function date(iso: string): string {
  return new Date(`${iso.slice(0, 10)}T00:00:00Z`).toLocaleDateString("en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
    timeZone: "UTC",
  });
}

export function rule(r: Rule): string {
  if (r.kind === "once") {
    const [from, to] = [r.start, r.end].map((t) => [date(t), t.slice(11)] as const) as [
      readonly [string, string],
      readonly [string, string],
    ];
    return from[0] === to[0] ? `${from[0]}, ${from[1]} to ${to[1]}` : `${from.join(", ")} to ${to.join(", ")}`;
  }
  let text = days(r.days);
  if (r.start_time === r.end_time) {
    text += r.start_time === "00:00" ? ", all day" : `, 24 hours from ${r.start_time}`;
  } else {
    text += `, ${r.start_time} to ${r.end_time}`;
    if (r.end_time < r.start_time && r.end_time !== "00:00") text += " the next day";
  }
  if (r.valid_from && r.valid_until) text += `, ${date(r.valid_from)} until ${date(r.valid_until)}`;
  else if (r.valid_from) text += `, from ${date(r.valid_from)}`;
  else if (r.valid_until) text += `, until ${date(r.valid_until)}`;
  return text;
}

/** One of the eight test-card hues; the same playlist always gets the same. */
export const hue = (playlistId: number) => `hue-${playlistId % 8}`;

export function clock(ms: number, timeZone: string, withDay = false): string {
  return new Date(ms).toLocaleString("en-GB", {
    timeZone,
    hour: "2-digit",
    minute: "2-digit",
    ...(withDay && { weekday: "short", day: "numeric", month: "short" }),
  });
}

const zoneFormats = new Map<string, Intl.DateTimeFormat>();

/** The local time in a zone as HH:MM. */
export function zonedTime(ms: number, timeZone: string): string {
  let format = zoneFormats.get(timeZone);
  if (!format) {
    format = new Intl.DateTimeFormat("en-GB", { timeZone, hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
    zoneFormats.set(timeZone, format);
  }
  return format.format(ms);
}

export function fileLabel(name: string): string {
  return name.replace(/\.[a-z0-9]{2,5}$/i, "");
}
