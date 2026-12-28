import type { PlaylistSummary, Rule, Segment } from "./api";
import { hue, WEEKDAYS, zonedTime } from "./format";

/** A share of the time axis, both ends between 0 and 1. */
export interface Span {
  from: number;
  to: number;
}

const HOUR = 3_600_000;
const WEEK = 7 * 24 * 60;

/** Full hours of `zone` between two moments that are multiples of `step`. */
export function hourTicks(start: number, end: number, zone: string, step: number): { at: number; label: string }[] {
  const ticks = [];
  // Quarter hours, because some zones are offset by 30 or 45 minutes.
  for (let t = Math.ceil(start / (HOUR / 4)) * (HOUR / 4); t < end; t += HOUR / 4) {
    const label = zonedTime(t, zone);
    if (label.endsWith(":00") && Number(label.slice(0, 2)) % step === 0) {
      ticks.push({ at: (t - start) / (end - start), label });
    }
  }
  return ticks;
}

/** The marks of an axis that starts with the current time. */
export function axisTicks(start: number, hours: number, zone: string, step: number) {
  // The first mark would touch the time. The axis with few marks is narrow.
  const from = step < 6 ? 0.13 : 0.18;
  return hourTicks(start, start + hours * HOUR, zone, step).filter((t) => t.at > from && t.at < 0.95);
}

const minutes = (time: string) => Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5));

/** Where a weekly rule is active between Monday 00:00 and Sunday 24:00. */
export function weekSpans(rule: Rule): Span[] {
  if (rule.kind === "once") return [];
  const spans: Span[] = [];
  for (const day of rule.days) {
    const from = (day - 1) * 24 * 60 + minutes(rule.start_time);
    let length = minutes(rule.end_time) - minutes(rule.start_time);
    if (length <= 0) length += 24 * 60;
    const to = from + length;
    spans.push({ from: from / WEEK, to: Math.min(to, WEEK) / WEEK });
    // Sunday night continues on Monday morning.
    if (to > WEEK) spans.push({ from: 0, to: (to - WEEK) / WEEK });
  }
  return spans;
}

const percent = (n: number) => `${n * 100}%`;
const place = ({ from, to }: Span) => ({ left: percent(from), width: percent(to - from) });

/** What a display shows over time, with the name of each programme. */
export function Band({ segments, nameOf }: { segments: Segment[]; nameOf: (id: number | null) => string }) {
  const start = segments[0]!.start_ms;
  const length = segments.at(-1)!.end_ms - start;
  return (
    <div class="band" aria-hidden="true">
      {segments.map((s) => (
        <span
          key={s.start_ms}
          class={s.playlist_id === null ? "none" : hue(s.playlist_id)}
          style={place({ from: (s.start_ms - start) / length, to: (s.end_ms - start) / length })}
          title={nameOf(s.playlist_id)}
        >
          <b>{nameOf(s.playlist_id)}</b>
        </span>
      ))}
    </div>
  );
}

export function HourAxis({ start, hours, zone, step }: { start: number; hours: number; zone: string; step: number }) {
  return (
    <div class="axis" aria-hidden="true">
      <span class="now">{zonedTime(start, zone)}</span>
      {axisTicks(start, hours, zone, step).map((t) => (
        <span key={t.at} class="tick" style={{ left: percent(t.at) }}>
          {t.label.slice(0, 2)}
        </span>
      ))}
    </div>
  );
}

export function WeekAxis() {
  return (
    <div class="axis week" aria-hidden="true">
      {WEEKDAYS.map((d) => (
        <span key={d}>{d}</span>
      ))}
    </div>
  );
}

export function WeekBand({ rule, playlist }: { rule: Rule; playlist: number }) {
  const spans = weekSpans(rule);
  if (spans.length === 0) return null;
  return (
    <div class="band week" aria-hidden="true">
      {spans.map((s) => (
        <span key={s.from} class={hue(playlist)} style={place(s)} />
      ))}
    </div>
  );
}

/** The coming changes as a sentence, because short blocks cannot show names. */
export function changes(segments: Segment[], nameOf: (id: number | null) => string, time: (ms: number) => string): string {
  const next = segments.slice(1).filter((s, i) => s.playlist_id !== segments[i]!.playlist_id);
  if (next.length === 0) return "";
  const shown = next.slice(0, 3).map((s) => `${nameOf(s.playlist_id)} at ${time(s.start_ms)}`);
  const more = next.length - shown.length;
  return `Next: ${shown.join(", ")}${more > 0 ? `, and ${more} more ${more === 1 ? "change" : "changes"}` : ""}`;
}

export const playlistName = (playlists: PlaylistSummary[]) => (id: number | null) =>
  playlists.find((p) => p.id === id)?.name ?? "Nothing";
