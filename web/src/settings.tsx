import { useRef, useState } from "preact/hooks";
import { api, type PlayerApp, type PlaylistSummary, type Settings } from "./api";
import { ago, bytes } from "./format";
import { Await, Button, Confirm, Field, toast, toastError, useLoad, useSubmit } from "./ui";

export const TIMEZONES = ["UTC", ...Intl.supportedValuesOf("timeZone").filter((z) => z !== "UTC")];

export function SettingsPage({ username }: { username: string }) {
  const loaded = useLoad(async () => {
    const [settings, playlists, overview, app] = await Promise.all([api.settings(), api.playlists(), api.overview(), api.playerApp()]);
    return { settings, playlists, overview, app };
  });

  return (
    <>
      <h1 class="unseen">Settings</h1>
      <Await of={loaded}>
        {({ settings, playlists, overview: o, app }) => (
          <div class="settings">
            <Defaults key={JSON.stringify(settings)} settings={settings} playlists={playlists} onSaved={loaded.reload} />
            <Alerts key={`alerts ${JSON.stringify(settings)}`} settings={settings} onSaved={loaded.reload} />
            <Updates app={app} onChanged={loaded.reload} />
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
            <Sessions username={username} />
          </div>
        )}
      </Await>
    </>
  );
}

function Defaults({ settings, playlists, onSaved }: { settings: Settings; playlists: PlaylistSummary[]; onSaved: () => Promise<void> }) {
  const [input, setInput] = useState(settings);
  const form = useSubmit(async () => {
    // Only what this form shows, so that it does not undo what was saved
    // elsewhere in the meantime.
    const { timezone, default_playlist_id, menu_pin } = input;
    await api.saveSettings({ timezone, default_playlist_id, menu_pin });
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
        <Field
          label="PIN for the menu of the players (optional)"
          hint="4 to 8 digits. A display then asks for it before its menu opens, also without a connection. If this server is lost, such a display can only be reset by deleting the data of the app in Android’s settings."
          error={form.errorFor("menu_pin")}
        >
          {(p) => (
            <input
              {...p}
              class="short"
              inputMode="numeric"
              autocomplete="off"
              pattern="[0-9]{4,8}"
              maxLength={8}
              value={input.menu_pin ?? ""}
              onInput={(e) => setInput({ ...input, menu_pin: e.currentTarget.value || null })}
            />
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

function Alerts({ settings, onSaved }: { settings: Settings; onSaved: () => Promise<void> }) {
  const [url, setUrl] = useState(settings.alert_webhook_url ?? "");
  const [minutes, setMinutes] = useState(settings.alert_after_minutes);
  const [testing, setTesting] = useState(false);
  const changed = url.trim() !== (settings.alert_webhook_url ?? "") || minutes !== settings.alert_after_minutes;
  const form = useSubmit(async () => {
    await api.saveSettings({ alert_webhook_url: url.trim() || null, alert_after_minutes: minutes });
    toast(url.trim() ? "Alerts saved. Send a test message to check the address." : "Alerts switched off");
    await onSaved();
  });
  const test = async () => {
    setTesting(true);
    await api.testAlert().then(() => toast("Test message sent. Check where your webhook delivers."), toastError);
    setTesting(false);
  };
  return (
    <section>
      <h2>Alerts</h2>
      <form onSubmit={form.onSubmit}>
        <Field
          label="Send alerts to"
          hint="The webhook address of your chat or monitoring service. Signox posts a message there when a display goes offline and when it returns. Leave empty for no alerts."
          error={form.errorFor("alert_webhook_url")}
        >
          {(p) => (
            <input {...p} type="url" inputMode="url" autocomplete="off" spellcheck={false} maxLength={2000} value={url} onInput={(e) => setUrl(e.currentTarget.value)} />
          )}
        </Field>
        <Field label="Minutes without contact before the alert" error={form.errorFor("alert_after_minutes")}>
          {(p) => (
            <input {...p} class="short" type="number" min="2" max="1440" required value={minutes} onInput={(e) => setMinutes(e.currentTarget.valueAsNumber || 0)} />
          )}
        </Field>
        {form.formError()}
        <div class="actions">
          <Button kind="primary" type="submit" busy={form.busy} disabled={!changed}>
            Save alerts
          </Button>
          <Button busy={testing} disabled={changed || !settings.alert_webhook_url} onClick={test}>
            Send test message
          </Button>
        </div>
      </form>
    </section>
  );
}

function Updates({ app, onChanged }: { app: PlayerApp | null; onChanged: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const upload = async (file: File | undefined) => {
    if (!file) return;
    setBusy(true);
    await api
      .uploadPlayerApp(file)
      .then(() => toast("App uploaded. The displays install it by themselves."), toastError);
    if (picker.current) picker.current.value = "";
    setBusy(false);
    await onChanged();
  };
  return (
    <section>
      <h2>App on the displays</h2>
      <p class="quiet">
        Upload a newer APK of the Signox player and every display installs it by itself. It must be signed with the same key
        as the installed app. The first time, someone has to allow the installation on each screen.
      </p>
      {app && (
        <dl>
          <dt>File</dt>
          <dd>
            {app.name}, {bytes(app.size)}
          </dd>
          <dt>Uploaded</dt>
          <dd>{ago(app.uploaded_at)}</dd>
          <dt>Installed</dt>
          <dd>
            {app.displays === 0 ? "No display is paired" : `On ${app.installed} of ${app.displays} ${app.displays === 1 ? "display" : "displays"}`}
            {app.displays > 0 && app.displays <= 40 && (
              <span class="screens" aria-hidden="true">
                {Array.from({ length: app.displays }, (_, i) => (
                  <i key={i} class={i < app.installed ? "has" : undefined} />
                ))}
              </span>
            )}
          </dd>
        </dl>
      )}
      <input
        ref={picker}
        class="unseen"
        type="file"
        accept=".apk,application/vnd.android.package-archive"
        tabIndex={-1}
        aria-hidden="true"
        onChange={(e) => upload(e.currentTarget.files?.[0])}
      />
      <div class="actions">
        <Button kind={app ? "plain" : "primary"} busy={busy} onClick={() => picker.current?.click()}>
          {app ? "Upload another APK" : "Upload APK"}
        </Button>
        {app && <Button onClick={() => setRemoving(true)}>Stop offering</Button>}
      </div>
      {removing && (
        <Confirm
          onClose={() => setRemoving(false)}
          question={{
            title: "Stop offering this app?",
            text: "Displays keep the version that they have installed. Displays that have not installed it yet stay on their old version.",
            action: "Stop offering",
            run: async () => {
              await api.removePlayerApp();
              toast("The app is no longer offered");
              await onChanged();
            },
          }}
        />
      )}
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

function Sessions({ username }: { username: string }) {
  const sessions = useLoad(api.session, [], 30_000);
  const [confirm, setConfirm] = useState(false);
  return (
    <section>
      <h2>Sessions</h2>
      <p>You are signed in as {username}.</p>
      <Await of={sessions}>
        {({ other_sessions: count }) => (
          <>
            <p class="quiet">{count === 0 ? "Only this session is active." : `You have ${count} other active ${count === 1 ? "session" : "sessions"}.`}</p>
            {count > 0 && <Button onClick={() => setConfirm(true)}>Sign out other sessions</Button>}
          </>
        )}
      </Await>
      <Button onClick={() => api.logout().then(() => location.reload(), toastError)}>Sign out here</Button>
      {confirm && (
        <Confirm
          onClose={() => setConfirm(false)}
          question={{
            title: "Sign out other sessions?",
            text: "You’ll stay signed in here. Paired displays will keep playing.",
            action: "Sign out other sessions",
            run: async () => {
              await api.logoutOthers();
              toast("Other sessions signed out");
              await sessions.reload();
            },
          }}
        />
      )}
    </section>
  );
}
