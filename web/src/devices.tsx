import { useState } from "preact/hooks";
import { api, type Device, type DeviceSettings, type PlaylistSummary, type Schedule, type Settings, type Timeline } from "./api";
import { ago, bytes, clock, hue } from "./format";
import { GroupsDialog } from "./groups";
import { Band, changes, HourAxis, playlistName } from "./guide";
import { TIMEZONES } from "./settings";
import { Await, Button, Confirm, Dialog, Empty, Field, Problem, type Question, Thumb, toast, useLoad, useSubmit } from "./ui";

const REFRESH = 10_000;
const MAX_SKEW = 60_000;
const VIEW_KEY = "signox-displays";

type Tone = "good" | "warn" | "bad" | "quiet";

/** The one line that matters most about a display right now. */
export function condition(d: Device): [Tone, string] {
  if (!d.paired) return ["bad", "Not paired"];
  if (!d.last_seen_at) return ["warn", "Waiting for first contact"];
  if (!d.online) return ["bad", `Offline, last seen ${ago(d.last_seen_at)}`];
  if (!d.status) return ["warn", "Starting"];
  if (d.status.sync_error) return ["bad", d.status.sync_error];
  if (Math.abs(d.clock_skew_ms ?? 0) > MAX_SKEW) return ["warn", "The clock of this display is wrong"];
  if (!d.in_sync) {
    return ["warn", d.status.pending_bytes > 0 ? `Downloading, ${bytes(d.status.pending_bytes)} left` : "Updating"];
  }
  if (d.status.playback === "error") return ["bad", "Cannot play its content"];
  if (d.status.playback === "idle") return ["quiet", "Nothing to show"];
  if (d.status.playback !== "playing") return ["warn", "Unknown playback state"];
  return ["good", "Playing"];
}

/** What needs attention is seen without scrolling. */
export function problemsFirst(devices: Device[]): Device[] {
  const calm = (d: Device) => Number(condition(d)[0] !== "bad");
  return [...devices].sort((a, b) => calm(a) - calm(b));
}

function Screen({ device: d }: { device: Device }) {
  const playing = d.online && d.status?.playback === "playing";
  return (
    <div class={`screen${d.rotation % 180 ? " upright" : ""}`}>
      {playing && d.preview ? <Thumb media={d.preview} /> : <span class="dark">{!d.online ? "No signal" : playing ? "No preview" : "No content"}</span>}
    </div>
  );
}

function planKey(device: Device) {
  return [device.id, device.timezone, device.default_playlist_id, device.expected_schedule_id, device.expected_playlist_id];
}

type View = "wall" | "timeline";

/** The chosen view stays in this browser. Storage can be blocked. */
function useView(): [View, (view: View) => void] {
  const [view, setView] = useState<View>(() => {
    try {
      return localStorage.getItem(VIEW_KEY) === "timeline" ? "timeline" : "wall";
    } catch {
      return "wall";
    }
  });
  return [view, (next) => {
    setView(next);
    try {
      localStorage.setItem(VIEW_KEY, next);
    } catch {
      // The choice then lasts until the page is closed.
    }
  }];
}

function ViewSwitch({ view, onChange }: { view: View; onChange: (view: View) => void }) {
  return (
    <fieldset class="segments">
      <legend class="unseen">View</legend>
      {([["wall", "Wall"], ["timeline", "Timeline"]] as const).map(([key, label]) => (
        <label key={key}>
          <input type="radio" name="view" checked={view === key} onChange={() => onChange(key)} />
          <span>{label}</span>
        </label>
      ))}
    </fieldset>
  );
}

export function Devices() {
  const loaded = useLoad(
    async () => {
      const [devices, playlists, settings, groups] = await Promise.all([
        api.devices(),
        api.playlists(),
        api.settings(),
        api.groups(),
      ]);
      const mediaCount = devices.length ? 0 : (await api.overview()).media_count;
      return { devices, playlists, mediaCount, settings, groups, now: Date.now() };
    },
    [],
    REFRESH,
  );
  const plansKey = loaded.data?.devices.length ? JSON.stringify(loaded.data.devices.map(planKey)) : "";
  const plans = useLoad<Record<number, Timeline>>(async () => plansKey ? api.timelines() : {}, [plansKey], 60_000);
  const [view, setView] = useView();
  const [pairing, setPairing] = useState(false);
  const [grouping, setGrouping] = useState(false);
  return (
    <>
      <div class="title">
        <h1>Displays</h1>
        <p>{loaded.data && summary(loaded.data.devices)}</p>
        <div class="actions">
          {loaded.data && loaded.data.devices.length > 0 && <ViewSwitch view={view} onChange={setView} />}
          {loaded.data && loaded.data.devices.length > 0 && <Button onClick={() => setGrouping(true)}>Groups</Button>}
          <Button kind="primary" onClick={() => setPairing(true)}>
            Pair display
          </Button>
        </div>
      </div>
      <Await of={loaded}>
        {({ devices, playlists, mediaCount, settings, now }) =>
          devices.length === 0 ? (
            <FirstSteps media={mediaCount} playlists={playlists.length} />
          ) : view === "wall" ? (
            <>
              {plans.error && <Problem>{plans.error} The schedule preview may be out of date.</Problem>}
              <ul class="wall">
                {problemsFirst(devices).map((d) => (
                  <Monitor key={d.id} device={d} playlists={playlists} timeline={plans.data?.[d.id]} />
                ))}
              </ul>
            </>
          ) : (
            <div class="guide sheet">
              {plans.error && <Problem>{plans.error} The schedule preview may be out of date.</Problem>}
              <HourAxis start={plans.data?.[devices[0]!.id]?.segments[0]?.start_ms ?? now} hours={24} zone={settings.timezone} step={3} />
              <ul>
                {devices.map((d) => {
                  const [tone, text] = condition(d);
                  return (
                    <li key={d.id}>
                      <a href={`#/displays/${d.id}`}>
                        <Screen device={d} />
                        <span class="grow">
                          <strong>{d.name}</strong>
                          <span class={`state ${tone}`}>{text}</span>
                        </span>
                      </a>
                      <Plan device={d} playlists={playlists} timeline={plans.data?.[d.id]} />
                    </li>
                  );
                })}
              </ul>
            </div>
          )
        }
      </Await>
      {pairing && <PairDialog onClose={() => setPairing(false)} onPaired={loaded.reload} />}
      {grouping && loaded.data && (
        <GroupsDialog groups={loaded.data.groups} devices={loaded.data.devices} onClose={() => setGrouping(false)} onChanged={loaded.reload} />
      )}
    </>
  );
}

/** One screen of the wall. The strip below it carries its name and turns red with a problem. */
function Monitor({ device: d, playlists, timeline }: { device: Device; playlists: PlaylistSummary[]; timeline: Timeline | undefined }) {
  const [tone, text] = condition(d);
  return (
    <li class={`monitor ${tone}`}>
      <a href={`#/displays/${d.id}`}>
        <Screen device={d} />
        <span class="nameplate">
          <strong>{d.name}</strong>
          <span class={`state ${tone}`}>{text}</span>
        </span>
      </a>
      <Plan device={d} playlists={playlists} timeline={timeline} axis />
    </li>
  );
}

/** For example "4 playing, 1 updating, 1 offline". */
export function summary(devices: Device[]): string {
  const counts = new Map<string, number>();
  for (const d of devices) {
    const [tone] = condition(d);
    const word = !d.paired
      ? "not paired"
      : !d.online
        ? "offline"
        : tone === "good"
          ? "playing"
          : tone === "quiet"
            ? "with nothing to show"
            : tone === "bad" || (d.status && d.in_sync)
              ? "with a problem"
              : "updating";
    counts.set(word, (counts.get(word) ?? 0) + 1);
  }
  return [...counts].map(([word, n]) => `${n} ${word}`).join(", ");
}

function FirstSteps({ media, playlists }: { media: number; playlists: number }) {
  return (
    <Empty title="No displays yet">
      <ol class="steps">
        <li class={media > 0 ? "done" : undefined}>
          <a href="#/library">Upload videos or images</a>
        </li>
        <li class={playlists > 0 ? "done" : undefined}>
          <a href="#/playlists">Create a playlist</a>
        </li>
        <li>Install the Signox app on an Android TV or tablet and enter the address of this server</li>
        <li>Choose “Pair display” and enter the code from the screen</li>
      </ol>
    </Empty>
  );
}

/** The next hours of a display. */
function Plan({ device, playlists, schedules, timeline, hours = 24, axis }: {
  device: Device; playlists: PlaylistSummary[]; schedules?: Schedule[]; timeline: Timeline | undefined; hours?: number; axis?: boolean;
}) {
  if (!timeline) return null;
  const { segments, timezone } = timeline;
  const first = segments[0];
  if (!first) return null;
  const nameOf = playlistName(playlists);
  const next = segments.find((s) => s.playlist_id !== first.playlist_id);
  return (
    <div class="plan">
      <Band segments={segments} nameOf={nameOf} />
      {(schedules || axis) && <HourAxis start={first.start_ms} hours={hours} zone={timezone} step={6} />}
      {schedules ? (
        <ul class="plan-list">
          {segments.map((s) => (
            <li key={s.start_ms}>
              <span class={`swatch ${s.playlist_id === null ? "none" : hue(s.playlist_id)}`} />
              <span>{s === first ? "Now" : clock(s.start_ms, timezone, true)}</span>
              <strong>{nameOf(s.playlist_id)}</strong>
              <span class="quiet">
                {s.schedule_id === null ? "Default" : `Schedule “${schedules.find((x) => x.id === s.schedule_id)?.name ?? "Unavailable"}”`}
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p class={next || device.timezone ? "quiet" : "unseen"}>
          {next
            ? changes(segments, nameOf, (ms) => clock(ms, timezone))
            : `${nameOf(first.playlist_id)} for the next ${hours} hours`}
          {device.timezone && `. Local time in ${device.timezone}`}
        </p>
      )}
    </div>
  );
}

function PairDialog({ replace, onClose, onPaired }: { replace?: Device; onClose: () => void; onPaired: () => Promise<void> }) {
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const form = useSubmit(async () => {
    const device = await api.pair(replace ? { code, device_id: replace.id } : { code, name });
    toast(`${device.name} is paired`);
    await onPaired();
    onClose();
    location.hash = `#/displays/${device.id}`;
  });
  return (
    <Dialog title={replace ? `Pair a player with ${replace.name}` : "Pair display"} onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <Field label="Code on the screen" hint="The Signox app shows six letters and digits." error={form.errorFor("code")}>
          {(p) => (
            <input
              {...p}
              class="code"
              value={code}
              onInput={(e) => setCode(e.currentTarget.value.toUpperCase())}
              autocomplete="off"
              autocapitalize="characters"
              spellcheck={false}
              maxLength={8}
              required
              autofocus
            />
          )}
        </Field>
        {!replace && (
          <Field label="Name of the display" hint="For example the place where it hangs." error={form.errorFor("name")}>
            {(p) => <input {...p} value={name} onInput={(e) => setName(e.currentTarget.value)} maxLength={100} required />}
          </Field>
        )}
        {form.formError()}
        <footer>
          <Button onClick={onClose}>Cancel</Button>
          <Button kind="primary" type="submit" busy={form.busy}>
            Pair display
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

export function DevicePage({ id }: { id: number }) {
  const loaded = useLoad(
    async () => {
      const [device, playlists, schedules, settings, events] = await Promise.all([
        api.device(id),
        api.playlists(),
        api.schedules(),
        api.settings(),
        api.deviceEvents(id),
      ]);
      return { device, playlists, schedules, settings, events };
    },
    [id],
    REFRESH,
  );
  const key = loaded.data ? JSON.stringify(planKey(loaded.data.device)) : "";
  const plan = useLoad(async () => key ? api.timeline(id, 48) : undefined, [id, key], 60_000);
  const [question, setQuestion] = useState<Question | null>(null);
  const [pairing, setPairing] = useState(false);
  return (
    <>
      <a class="back" href="#/displays">
        All displays
      </a>
      <Await of={loaded}>
        {({ device: d, playlists, schedules, settings, events }) => {
          const [tone, text] = condition(d);
          const s = d.status;
          const skew = Math.round((d.clock_skew_ms ?? 0) / 1000);
          return (
            <>
              <div class="title">
                <h1>{d.name}</h1>
                <span class={`state ${tone}`}>{text}</span>
              </div>
              <div class="device">
                <div>
                  <Screen device={d} />
                  <section class="sheet">
                    <h2>Next 48 hours</h2>
                    {plan.error && <Problem>{plan.error} The schedule preview may be out of date.</Problem>}
                    <Plan device={d} playlists={playlists} schedules={schedules} timeline={plan.data ?? undefined} hours={48} />
                  </section>
                  <section class="sheet">
                    <h2>Messages from the display</h2>
                    {events.length === 0 ? (
                      <p class="quiet">The display has reported no problems.</p>
                    ) : (
                      <ul class="events">
                        {events.slice(0, 20).map((e) => (
                          <li key={e.id}>
                            <time dateTime={new Date(e.at).toISOString()}>{clock(e.at, d.timezone ?? settings.timezone, true)}</time>
                            {e.message}
                          </li>
                        ))}
                      </ul>
                    )}
                  </section>
                </div>
                <div>
                  <DeviceForm
                    key={d.id}
                    device={d}
                    playlists={playlists}
                    settings={settings}
                    onSaved={loaded.reload}
                  />
                  <section class="sheet">
                    <h2>Player</h2>
                    <dl>
                      <dt>Device</dt>
                      <dd>{d.model}</dd>
                      <dt>Last contact</dt>
                      <dd>{d.last_seen_at ? ago(d.last_seen_at) : "Never"}</dd>
                      {s && (
                        <>
                          <dt>Software</dt>
                          <dd>
                            Signox {s.app_version}, Android {s.os_version}
                          </dd>
                          <dt>Stored content</dt>
                          <dd>
                            {bytes(s.cache_bytes)}, {bytes(s.free_bytes)} free
                          </dd>
                          <dt>Clock</dt>
                          <dd>{Math.abs(skew) < 5 ? "Correct" : `${Math.abs(skew)} seconds ${skew > 0 ? "ahead" : "behind"}`}</dd>
                        </>
                      )}
                    </dl>
                  </section>
                  <section class="sheet">
                    <h2>Pairing</h2>
                    <div class="actions">
                      <Button onClick={() => setPairing(true)}>Replace player</Button>
                      {d.paired && (
                        <Button
                          kind="danger"
                          onClick={() =>
                            setQuestion({
                              title: `Unpair ${d.name}?`,
                              text: "The player loses access, deletes its content and shows a new pairing code. The settings of this display stay.",
                              action: "Unpair display",
                              run: async () => {
                                await api.revokeDevice(d.id);
                                toast("Display unpaired");
                                await loaded.reload();
                              },
                            })
                          }
                        >
                          Unpair display
                        </Button>
                      )}
                      <Button
                        kind="danger"
                        onClick={() =>
                          setQuestion({
                            title: `Delete ${d.name}?`,
                            text: "The player loses access, and the settings of this display are deleted. Schedules only for this display are switched off.",
                            action: "Delete display",
                            run: async () => {
                              await api.deleteDevice(d.id);
                              toast("Display deleted");
                              location.hash = "#/displays";
                            },
                          })
                        }
                      >
                        Delete display
                      </Button>
                    </div>
                  </section>
                </div>
              </div>
              {pairing && <PairDialog replace={d} onClose={() => setPairing(false)} onPaired={loaded.reload} />}
            </>
          );
        }}
      </Await>
      {question && <Confirm question={question} onClose={() => setQuestion(null)} />}
    </>
  );
}

const ROTATIONS = [
  [0, "Normal"],
  [90, "Turned 90° clockwise"],
  [180, "Upside down"],
  [270, "Turned 90° counter-clockwise"],
] as const;

type FormProps = { device: Device; playlists: PlaylistSummary[]; settings: Settings; onSaved: () => Promise<void> };

function DeviceForm({ device: d, playlists, settings, onSaved }: FormProps) {
  // Follow polling only until the first edit. Keep the corresponding
  // revision with the draft so a refresh cannot silently replace it.
  const [draft, setDraft] = useState<DeviceSettings | null>(null);
  const input = draft ?? {
    revision: d.revision,
    name: d.name,
    timezone: d.timezone,
    default_playlist_id: d.default_playlist_id,
    rotation: d.rotation,
    volume: d.volume,
  };
  const set = (values: Partial<DeviceSettings>) => setDraft((i) => ({ ...(i ?? input), ...values }));
  const form = useSubmit(async () => {
    await api.saveDevice(d.id, input);
    setDraft(null);
    toast("Display saved. It is updating.");
    await onSaved();
  });
  const common = playlists.find((p) => p.id === settings.default_playlist_id)?.name ?? "none";
  return (
    <section class="sheet">
      <h2>Content and settings</h2>
      <form onSubmit={form.onSubmit}>
        <Field label="Default playlist" hint="Repeats whenever no schedule is active." error={form.errorFor("default_playlist_id")}>
          {(p) => (
            <select
              {...p}
              value={input.default_playlist_id ?? ""}
              onChange={(e) => set({ default_playlist_id: Number(e.currentTarget.value) || null })}
            >
              <option value="">Same as in Settings ({common})</option>
              {playlists.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label="Name" error={form.errorFor("name")}>
          {(p) => <input {...p} value={input.name} onInput={(e) => set({ name: e.currentTarget.value })} maxLength={100} required />}
        </Field>
        <Field label="Timezone" error={form.errorFor("timezone")}>
          {(p) => (
            <select {...p} value={input.timezone ?? ""} onChange={(e) => set({ timezone: e.currentTarget.value || null })}>
              <option value="">Same as in Settings ({settings.timezone})</option>
              {TIMEZONES.map((z) => (
                <option key={z}>{z}</option>
              ))}
            </select>
          )}
        </Field>
        <Field label="Picture rotation" hint="For screens that are mounted upright." error={form.errorFor("rotation")}>
          {(p) => (
            <select {...p} value={input.rotation} onChange={(e) => set({ rotation: Number(e.currentTarget.value) })}>
              {ROTATIONS.map(([value, label]) => (
                <option key={value} value={value}>
                  {label}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={`Volume: ${input.volume === 0 ? "muted" : `${input.volume}%`}`} error={form.errorFor("volume")}>
          {(p) => (
            <input {...p} type="range" min="0" max="100" step="5" value={input.volume} onInput={(e) => set({ volume: e.currentTarget.valueAsNumber })} />
          )}
        </Field>
        {form.formError()}
        <Button kind="primary" type="submit" busy={form.busy}>
          Save display
        </Button>
      </form>
    </section>
  );
}
