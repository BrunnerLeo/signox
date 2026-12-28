import { useRef, useState } from "preact/hooks";
import { Accounts } from "./accounts";
import { api, type PlayerApp, type PlaylistSummary, type Settings } from "./api";
import { ago, bytes } from "./format";
import { Await, Button, Confirm, Dialog, Field, type Question, toast, toastError, useLoad, useSubmit } from "./ui";

export const TIMEZONES = ["UTC", ...Intl.supportedValuesOf("timeZone").filter((z) => z !== "UTC")];

export function SettingsPage({ username }: { username: string }) {
  const loaded = useLoad(async () => {
    const [settings, playlists, overview] = await Promise.all([api.settings(), api.playlists(), api.overview()]);
    return { settings, playlists, overview };
  });

  return (
    <>
      <div class="title">
        <h1>Settings</h1>
      </div>
      <Await of={loaded}>
        {({ settings, playlists, overview: o }) => (
          <div class="settings">
            <SettingsForms initial={settings} playlists={playlists} />
            <Updates />
            <Password />
            <Accounts />
            <section class="sheet">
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
                <dt>Video conversion</dt>
                <dd>{o.converts_videos ? "Enabled" : "Off"}</dd>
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

// A successful PUT already includes the new revision and both sets of
// values. Keep the other draft mounted and avoid a second round trip.
function SettingsForms({ initial, playlists }: { initial: Settings; playlists: PlaylistSummary[] }) {
  const [settings, setSettings] = useState(initial);
  return (
    <>
      <Defaults
        key={JSON.stringify([settings.timezone, settings.default_playlist_id, settings.menu_pin])}
        settings={settings}
        playlists={playlists}
        onSaved={setSettings}
      />
      <Alerts
        key={JSON.stringify([settings.alert_webhook_url, settings.alert_after_minutes])}
        settings={settings}
        onSaved={setSettings}
      />
    </>
  );
}

type SettingsForm = { settings: Settings; onSaved: (saved: Settings) => void };

function Defaults({ settings, playlists, onSaved }: SettingsForm & { playlists: PlaylistSummary[] }) {
  const [input, setInput] = useState(settings);
  const form = useSubmit(async () => {
    // Only what this form shows, so that it does not undo what was saved
    // elsewhere in the meantime.
    const { timezone, default_playlist_id, menu_pin } = input;
    onSaved(await api.saveSettings({ timezone, default_playlist_id, menu_pin, revision: settings.revision }));
    toast("Settings saved. Displays are updating.");
  });
  return (
    <section class="sheet">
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

function Alerts({ settings, onSaved }: SettingsForm) {
  const [url, setUrl] = useState(settings.alert_webhook_url ?? "");
  const [minutes, setMinutes] = useState(settings.alert_after_minutes);
  const [testing, setTesting] = useState(false);
  const changed = url.trim() !== (settings.alert_webhook_url ?? "") || minutes !== settings.alert_after_minutes;
  const form = useSubmit(async () => {
    onSaved(await api.saveSettings({ alert_webhook_url: url.trim() || null, alert_after_minutes: minutes, revision: settings.revision }));
    toast(url.trim() ? "Alerts saved. Send a test message to check the address." : "Alerts switched off");
  });
  const test = async () => {
    setTesting(true);
    await api.testAlert().then(() => toast("Test message sent. Check where your webhook delivers."), toastError);
    setTesting(false);
  };
  return (
    <section class="sheet">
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

function Updates() {
  const offer = useLoad(async () => ({ app: await api.playerApp() }), [], 10_000);
  const picker = useRef<HTMLInputElement>(null);
  const [upload, setUpload] = useState<{ file: File; previous: PlayerApp | null } | null>(null);
  const [question, ask] = useState<Question | null>(null);
  return (
    <section class="sheet">
      <h2>App on the displays</h2>
      <p class="quiet">
        Choose a player APK signed with the same key as the installed app. Test it on one display first.
        Android may ask for permission on the screen.
      </p>
      <Await of={offer}>
        {({ app }) => (
          <>
            {app && <UpdateProgress app={app} />}
            <input
              ref={picker}
              class="unseen"
              type="file"
              accept=".apk,application/vnd.android.package-archive"
              aria-label="Player APK"
              tabIndex={-1}
              aria-hidden="true"
              onChange={(e) => {
                const file = e.currentTarget.files?.[0];
                if (file) setUpload({ file, previous: app });
                e.currentTarget.value = "";
              }}
            />
            <div class="actions">
              <Button kind={app ? "plain" : "primary"} onClick={() => picker.current?.click()}>
                {app ? "Choose another APK" : "Choose APK"}
              </Button>
              {app?.pilot_device_id && app.installed === 1 && (
                <Button kind="primary" onClick={() => ask({
                  title: "Offer this update to all displays?",
                  text: `${app.targets[0]?.name} runs ${app.name}. Every paired display will be able to install this build. Playback may pause while the app restarts.`,
                  action: "Offer to all",
                  run: async () => {
                    await api.promotePlayerApp(app.revision);
                    toast("All paired displays can now install the update.");
                    await offer.reload();
                  },
                })}>Offer to all</Button>
              )}
              {app && (
                <Button onClick={() => ask({
                  title: "Stop offering this app?",
                  text: `Displays keep the version they have installed. This stops new downloads of ${app.name}.`,
                  action: "Stop offering",
                  run: async () => {
                    await api.removePlayerApp(app.revision);
                    toast("The app is no longer offered.");
                    await offer.reload();
                  },
                })}>Stop offering</Button>
              )}
            </div>
          </>
        )}
      </Await>
      {question && <Confirm question={question} onClose={() => ask(null)} />}
      {upload && <UploadApp {...upload} onChanged={offer.reload} onClose={() => setUpload(null)} />}
    </section>
  );
}

function UpdateProgress({ app }: { app: PlayerApp }) {
  const pilot = app.pilot_device_id !== null;
  return (
    <>
      <dl>
        <dt>File</dt>
        <dd>{app.name}, {bytes(app.size)}</dd>
        <dt>Uploaded</dt>
        <dd>{ago(app.uploaded_at)}</dd>
        <dt>Offered to</dt>
        <dd>{pilot ? app.targets[0]?.name ?? "Test display no longer paired" : "All paired displays"}</dd>
        <dt>Installed</dt>
        <dd aria-live="polite">
          {app.displays === 0 ? "No paired displays" : `On ${app.installed} of ${app.displays} ${app.displays === 1 ? "display" : "displays"}`}
          {app.displays > 0 && app.displays <= 40 && (
            <span class="screens" aria-hidden="true">
              {app.targets.map((t) => <i key={t.id} title={t.name} class={t.installed ? "has" : undefined} />)}
            </span>
          )}
        </dd>
      </dl>
      {app.displays > 0 && (
        <details class="update-targets">
          <summary>Display versions</summary>
          <ul>
            {app.targets.map((t) => (
              <li key={t.id}>
                <a href={`#/displays/${t.id}`}>{t.name}</a>
                <span>{t.version ?? "No report"}</span>
                <strong>{t.installed ? "Installed" : "Pending"}</strong>
              </li>
            ))}
          </ul>
        </details>
      )}
      {pilot && app.installed === 0 && (
        <p class="note">{app.displays ? "When the test display reports this build, you can offer it to all displays." :
          "Choose the APK again to select another test display."}</p>
      )}
    </>
  );
}

function UploadApp({ file, previous, onClose, onChanged }: {
  file: File; previous: PlayerApp | null; onClose: () => void; onChanged: () => Promise<void>;
}) {
  const devices = useLoad(async () => (await api.devices()).filter((d) => d.paired));
  const [target, setTarget] = useState("");
  const form = useSubmit(async () => {
    if (!target) return;
    await api.uploadPlayerApp(file, target === "all" ? null : Number(target), previous?.revision ?? "none");
    toast(target === "all" ? "Update offered to all paired displays." : "Only the test display can install this update.");
    await onChanged();
    onClose();
  });
  return (
    <Dialog title="Offer a player update" onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <p class="wrap">{file.name} · {bytes(file.size)}</p>
        {previous && <p class="wrap">This replaces the current offer of {previous.name}.</p>}
        <Await of={devices}>
          {(list) => (
            <Field label="Offer to" error={form.errorFor("pilot_device_id")}>
              {(p) => (
                <select {...p} required disabled={form.busy} value={target} onChange={(e) => setTarget(e.currentTarget.value)}>
                  <option disabled value="">Choose who can install this update</option>
                  {list.length > 0 && (
                    <optgroup label="Test on one display">
                      {list.map((d) => <option key={d.id} value={d.id}>{d.name} · #{d.id}</option>)}
                    </optgroup>
                  )}
                  <option value="all">All paired displays</option>
                </select>
              )}
            </Field>
          )}
        </Await>
        {target === "all" && <p>Every paired display can install this build, including displays paired later. Installation restarts the player.</p>}
        {form.formError()}
        <footer>
          <Button onClick={onClose} disabled={form.busy}>Cancel</Button>
          <Button type="submit" kind="primary" disabled={!target} busy={form.busy}>
            {target === "all" ? "Offer to all" : "Offer to test display"}
          </Button>
        </footer>
      </form>
    </Dialog>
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
    <section class="sheet">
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
    <section class="sheet">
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
