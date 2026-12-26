import { useState } from "preact/hooks";
import { api, type PlaylistSummary, type Settings } from "./api";
import { bytes } from "./format";
import { Await, Button, Field, toast, toastError, useLoad, useSubmit } from "./ui";

export const TIMEZONES = ["UTC", ...Intl.supportedValuesOf("timeZone").filter((z) => z !== "UTC")];

export function SettingsPage({ username }: { username: string }) {
  const loaded = useLoad(async () => {
    const [settings, playlists, overview] = await Promise.all([api.settings(), api.playlists(), api.overview()]);
    return { settings, playlists, overview };
  });
  const signOut = () => api.logout().then(() => location.reload(), toastError);
  return (
    <>
      <div class="title">
        <h1>Settings</h1>
      </div>
      <Await of={loaded}>
        {({ settings, playlists, overview: o }) => (
          <div class="columns">
            <Defaults key={JSON.stringify(settings)} settings={settings} playlists={playlists} onSaved={loaded.reload} />
            <Password />
            <section>
              <h2>Server</h2>
              <dl>
                <dt>Library</dt>
                <dd>
                  {o.media_count} {o.media_count === 1 ? "file" : "files"}, {bytes(o.media_bytes)}
                </dd>
                <dt>Free storage</dt>
                <dd>
                  {bytes(o.storage_free_bytes)} of {bytes(o.storage_total_bytes)}
                </dd>
                <dt>Largest upload</dt>
                <dd>{bytes(o.max_upload_bytes)}</dd>
                <dt>Version</dt>
                <dd>{o.version}</dd>
              </dl>
              <p>
                <a href="/licenses.txt" target="_blank" rel="noreferrer">
                  Open-source licenses
                </a>
              </p>
            </section>
            <section>
              <h2>Session</h2>
              <p>You are signed in as {username}.</p>
              <Button onClick={signOut}>Sign out</Button>
            </section>
          </div>
        )}
      </Await>
    </>
  );
}

function Defaults({ settings, playlists, onSaved }: { settings: Settings; playlists: PlaylistSummary[]; onSaved: () => Promise<void> }) {
  const [input, setInput] = useState(settings);
  const form = useSubmit(async () => {
    await api.saveSettings(input);
    toast("Settings saved. Displays are updating.");
    await onSaved();
  });
  return (
    <section>
      <h2>Defaults for displays</h2>
      <form onSubmit={form.onSubmit}>
        <Field label="Playlist" hint="Shown when a display has no own default and no schedule is active." error={form.errorFor("default_playlist_id")}>
          {(p) => (
            <select
              {...p}
              value={input.default_playlist_id ?? ""}
              onChange={(e) => setInput({ ...input, default_playlist_id: Number(e.currentTarget.value) || null })}
            >
              <option value="">None</option>
              {playlists.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label="Timezone" hint="Schedules use this timezone unless a display has its own." error={form.errorFor("timezone")}>
          {(p) => (
            <select {...p} value={input.timezone} onChange={(e) => setInput({ ...input, timezone: e.currentTarget.value })}>
              {(TIMEZONES.includes(settings.timezone) ? TIMEZONES : [settings.timezone, ...TIMEZONES]).map((z) => (
                <option key={z}>{z}</option>
              ))}
            </select>
          )}
        </Field>
        {form.formError()}
        <Button kind="primary" type="submit" busy={form.busy}>
          Save settings
        </Button>
      </form>
    </section>
  );
}

function Password() {
  const [current, setCurrent] = useState("");
  const [password, setPassword] = useState("");
  const form = useSubmit(async () => {
    await api.changePassword({ current_password: current, password });
    setCurrent("");
    setPassword("");
    toast("Password changed. Other sessions were signed out.");
  });
  return (
    <section>
      <h2>Password</h2>
      <form onSubmit={form.onSubmit}>
        <Field label="Current password" error={form.errorFor("current_password")}>
          {(p) => (
            <input {...p} type="password" autocomplete="current-password" required value={current} onInput={(e) => setCurrent(e.currentTarget.value)} />
          )}
        </Field>
        <Field label="New password" error={form.errorFor("password")}>
          {(p) => (
            <input {...p} type="password" autocomplete="new-password" required value={password} onInput={(e) => setPassword(e.currentTarget.value)} />
          )}
        </Field>
        {form.formError()}
        <Button type="submit" busy={form.busy}>
          Change password
        </Button>
      </form>
    </section>
  );
}
