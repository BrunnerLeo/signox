export interface Media {
  id: number;
  name: string;
  kind: "video" | "image";
  mime: string;
  size: number;
  width: number | null;
  height: number | null;
  duration_ms: number | null;
  codec: string | null;
  has_thumbnail: boolean;
  created_at: number;
  used_in: string[];
}

export interface PlaylistSummary {
  id: number;
  name: string;
  item_count: number;
  duration_ms: number | null;
  updated_at: number;
  used_by: string[];
  /** The first media of the playlist. */
  preview: number[];
}

export type Fit = "contain" | "cover";

export interface PlaylistItem {
  media_id: number;
  duration_ms: number | null;
  fit: Fit;
}

export interface Playlist extends PlaylistSummary {
  revision: string;
  items: PlaylistItem[];
}

export type Rule =
  | { kind: "once"; start: string; end: string }
  | {
      kind: "weekly";
      days: number[];
      start_time: string;
      end_time: string;
      valid_from: string | null;
      valid_until: string | null;
    };

export interface ScheduleInput {
  name: string;
  playlist_id: number;
  priority: number;
  enabled: boolean;
  all_devices: boolean;
  device_ids: number[];
  group_ids: number[];
  rule: Rule;
}

export interface Schedule extends ScheduleInput {
  revision: string;
  id: number;
}

export interface Group {
  revision: string;
  id: number;
  name: string;
  device_ids: number[];
}

/** The build of the app that the displays install by themselves. */
export interface PlayerApp {
  sha256: string;
  revision: string;
  pilot_device_id: number | null;
  targets: { id: number; name: string; version: string | null; installed: boolean }[];
  size: number;
  name: string;
  uploaded_at: number;
  displays: number;
  installed: number;
}

export interface DeviceStatus {
  app_version: string;
  os_version: string;
  playback: "playing" | "idle" | "error" | "unknown";
  playlist_id: number | null;
  schedule_id: number | null;
  media_id: number | null;
  cache_bytes: number;
  free_bytes: number;
  pending_bytes: number;
  sync_error: string | null;
}

export interface DeviceSettings {
  revision: string;
  name: string;
  timezone: string | null;
  default_playlist_id: number | null;
  rotation: number;
  volume: number;
}

export interface Device extends DeviceSettings {
  id: number;
  model: string;
  paired: boolean;
  online: boolean;
  last_seen_at: number | null;
  clock_skew_ms: number | null;
  status: DeviceStatus | null;
  preview: Pick<Media, "id" | "kind" | "has_thumbnail"> | null;
  in_sync: boolean;
  expected_playlist_id: number | null;
  expected_schedule_id: number | null;
}

export interface DeviceEvent {
  id: number;
  at: number;
  code: string;
  message: string;
}

export interface Segment {
  start_ms: number;
  end_ms: number;
  schedule_id: number | null;
  playlist_id: number | null;
}

export interface Timeline {
  timezone: string;
  segments: Segment[];
}

export interface Settings {
  revision: string;
  timezone: string;
  default_playlist_id: number | null;
  alert_webhook_url: string | null;
  alert_after_minutes: number;
  menu_pin: string | null;
}

export interface Overview {
  version: string;
  media_count: number;
  media_bytes: number;
  storage_free_bytes: number;
  storage_total_bytes: number;
  max_upload_bytes: number;
  converts_videos: boolean;
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly field?: string,
  ) {
    super(message);
  }
}

const HEADERS = { "x-signox-request": "1" };

let onSignedOut = () => {};

/** Called when the server no longer accepts the session. */
export function setSignedOutHandler(handler: () => void): void {
  onSignedOut = handler;
}

export function responseError(status: number, text: string): ApiError {
  const error = toError(status, text);
  if (error.code === "unauthenticated") onSignedOut();
  return error;
}

export function toError(status: number, text: string): ApiError {
  try {
    const { error } = JSON.parse(text);
    return new ApiError(status, error.code, error.message, error.field);
  } catch {
    return new ApiError(status, "unexpected", `The server answered with status ${status}.`);
  }
}

async function call<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const file = body instanceof Blob;
  // Bound dashboard reads through the last byte. A stalled poll must let
  // the next tick retry. Never cancel a mutation whose outcome is unknown.
  const read = method === "GET" ? new AbortController() : null;
  const abort = () => read?.abort();
  const timer = read ? setTimeout(abort, 30_000) : undefined;
  if (signal?.aborted) abort();
  else signal?.addEventListener("abort", abort, { once: true });
  try {
    const response = await fetch(`/api${path}`, {
      method,
      signal: read?.signal ?? signal,
      headers: body === undefined || file ? HEADERS : { ...HEADERS, "content-type": "application/json" },
      body: body === undefined || file ? body : JSON.stringify(body),
    });
    if (!response.ok) throw responseError(response.status, await response.text());
    return (response.status === 204 ? undefined : await response.json()) as T;
  } catch (error) {
    if (error instanceof ApiError) throw error;
    if (read?.signal.aborted && !signal?.aborted) {
      throw new ApiError(0, "timeout", "The server took too long to respond. Check the connection.");
    }
    if (error instanceof SyntaxError) {
      throw new ApiError(0, "unexpected", "The server sent an unreadable response. Refresh the page.");
    }
    throw new ApiError(0, "offline", "The server cannot be reached. Check the connection and try again.");
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", abort);
  }
}

type User = { username: string };

export interface Administrator extends User {
  id: number;
  created_at: number;
  current: boolean;
}

export interface Activity {
  id: number;
  at: number;
  actor: string;
  action: string;
  subject_id: number | null;
}

export const api = {
  setupNeeded: () => call<{ needed: boolean }>("GET", "/setup"),
  setup: (input: { setup_code: string; username: string; password: string }) => call<User>("POST", "/setup", input),
  session: () => call<User & { other_sessions: number }>("GET", "/session"),
  logoutOthers: () => call<void>("DELETE", "/account/other-sessions"),
  login: (input: { username: string; password: string }) => call<User>("POST", "/session", input),
  logout: () => call<void>("DELETE", "/session"),
  changePassword: (input: { current_password: string; password: string }) =>
    call<void>("PUT", "/account/password", input),
  admins: () => call<Administrator[]>("GET", "/admins"),
  addAdmin: (input: { username: string; password: string; current_password: string }) =>
    call<Administrator>("POST", "/admins", input),
  removeAdmin: ({ id, username, created_at }: Administrator, current_password: string) =>
    call<void>("DELETE", `/admins/${id}`, { username, created_at, current_password }),
  activity: (before?: number) => call<Activity[]>("GET", before ? `/activity?before=${before}` : "/activity"),

  overview: (signal?: AbortSignal) => call<Overview>("GET", "/overview", undefined, signal),
  settings: () => call<Settings>("GET", "/settings"),
  saveSettings: (input: Partial<Settings>) => call<Settings>("PUT", "/settings", input),
  testAlert: () => call<void>("POST", "/settings/alert-test"),

  media: () => call<Media[]>("GET", "/media"),
  renameMedia: (id: number, name: string) => call<Media>("PATCH", `/media/${id}`, { name }),
  deleteMedia: (id: number) => call<void>("DELETE", `/media/${id}`),

  playlists: () => call<PlaylistSummary[]>("GET", "/playlists"),
  playlist: (id: number) => call<Playlist>("GET", `/playlists/${id}`),
  createPlaylist: (name: string) => call<Playlist>("POST", "/playlists", { name }),
  savePlaylist: (id: number, input: Pick<Playlist, "revision" | "name" | "items">) =>
    call<Playlist>("PUT", `/playlists/${id}`, input),
  deletePlaylist: (id: number) => call<void>("DELETE", `/playlists/${id}`),

  schedules: () => call<Schedule[]>("GET", "/schedules"),
  setScheduleEnabled: (id: number, enabled: boolean) => call<Schedule>("PATCH", `/schedules/${id}`, { enabled }),
  saveSchedule: (id: number | null, input: ScheduleInput & { revision?: string }) =>
    id === null ? call<Schedule>("POST", "/schedules", input) : call<Schedule>("PUT", `/schedules/${id}`, input),
  deleteSchedule: (id: number) => call<void>("DELETE", `/schedules/${id}`),

  playerApp: () => call<PlayerApp | null>("GET", "/player-app"),
  uploadPlayerApp: (file: File, pilot: number | null, expected: string) => {
    const query = new URLSearchParams({ name: file.name, expected });
    if (pilot !== null) query.set("pilot_device_id", String(pilot));
    return call<PlayerApp>("PUT", `/player-app?${query}`, file);
  },
  promotePlayerApp: (revision: string) => call<PlayerApp>("POST", "/player-app/promote", { revision }),
  removePlayerApp: (revision: string) => call<void>("DELETE", `/player-app?expected=${encodeURIComponent(revision)}`),

  groups: () => call<Group[]>("GET", "/groups"),
  saveGroup: (id: number | null, input: { name: string; device_ids: number[]; revision?: string }) =>
    id === null ? call<Group>("POST", "/groups", input) : call<Group>("PUT", `/groups/${id}`, input),
  deleteGroup: (id: number) => call<void>("DELETE", `/groups/${id}`),

  devices: () => call<Device[]>("GET", "/devices"),
  device: (id: number) => call<Device>("GET", `/devices/${id}`),
  pair: (input: { code: string; name?: string; device_id?: number }) => call<Device>("POST", "/devices/pair", input),
  saveDevice: (id: number, input: DeviceSettings) => call<Device>("PUT", `/devices/${id}`, input),
  deleteDevice: (id: number) => call<void>("DELETE", `/devices/${id}`),
  revokeDevice: (id: number) => call<void>("DELETE", `/devices/${id}/credential`),
  deviceEvents: (id: number) => call<DeviceEvent[]>("GET", `/devices/${id}/events`),
  timeline: (id: number, hours: number) => call<Timeline>("GET", `/devices/${id}/timeline?hours=${hours}`),
  timelines: () => call<Record<number, Timeline>>("GET", "/devices/timelines?hours=24"),
};

export const contentUrl = (id: number) => `/api/media/${id}/content`;
export const thumbnailUrl = (id: number) => `/api/media/${id}/thumbnail`;
export const requestHeaders = HEADERS;
