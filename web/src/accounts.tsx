import { useState } from "preact/hooks";
import { api, type Administrator } from "./api";
import { Await, Button, Dialog, Field, toast, useLoad, useSubmit } from "./ui";

export function Accounts() {
  const admins = useLoad(api.admins, [], 30_000);
  const [dialog, setDialog] = useState<"add" | "history" | Administrator | null>(null);
  const close = () => setDialog(null);
  return (
    <section class="sheet">
      <h2>Administrators</h2>
      <p class="quiet">Give each operator a separate sign-in. Every administrator can manage all displays, content and other accounts.</p>
      <Await of={admins}>
        {(list) => (
          <ul class="accounts">
            {list.map((user) => (
              <li key={user.id}>
                <span>
                  <strong>{user.username}</strong>{user.current && " (you)"}
                  <small>Added {new Date(user.created_at).toLocaleDateString()}</small>
                </span>
                {!user.current && <Button kind="danger" label={`Remove ${user.username}`} onClick={() => setDialog(user)}>Remove</Button>}
              </li>
            ))}
          </ul>
        )}
      </Await>
      <div class="actions">
        <Button onClick={() => setDialog("add")}>Add administrator</Button>
        <Button onClick={() => setDialog("history")}>Recent activity</Button>
      </div>
      {dialog === "history" ? (
        <History onClose={close} />
      ) : dialog !== null && (
        <AccountDialog removing={dialog === "add" ? null : dialog} onClose={close} onChanged={admins.reload} />
      )}
    </section>
  );
}

function AccountDialog({ removing, onClose, onChanged }: {
  removing: Administrator | null; onClose: () => void; onChanged: () => Promise<void>;
}) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [current, setCurrent] = useState("");
  const form = useSubmit(async () => {
    if (removing) {
      await api.removeAdmin(removing, current);
      toast(`Removed ${removing.username} and ended their sessions.`);
    } else {
      const account = await api.addAdmin({ username, password, current_password: current });
      toast(`Added ${account.username} as an administrator.`);
    }
    await onChanged();
    onClose();
  });
  return (
    <Dialog title={removing ? "Remove administrator?" : "Add administrator"} onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        {removing ? (
          <p class="wrap">Remove <strong>{removing.username}</strong> and sign them out everywhere? Their playlists, schedules and paired displays will stay in place.</p>
        ) : (
          <>
            <p>This person will have full access to the CMS, including permission to remove other administrators.</p>
            <Field label="New username" error={form.errorFor("username")}>
              {(p) => <input {...p} required maxLength={64} autoComplete="off" value={username}
                onInput={(e) => setUsername(e.currentTarget.value)} />}
            </Field>
            <Field label="Password for the new account" hint="Use a unique password and share it securely." error={form.errorFor("password")}>
              {(p) => <input {...p} type="password" autoComplete="new-password" required value={password}
                onInput={(e) => setPassword(e.currentTarget.value)} />}
            </Field>
          </>
        )}
        <Field label="Confirm with your own password" error={form.errorFor("current_password")}>
          {(p) => <input {...p} type="password" autoComplete="current-password" required value={current}
            onInput={(e) => setCurrent(e.currentTarget.value)} />}
        </Field>
        {form.formError()}
        <footer>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" kind={removing ? "danger" : "primary"} busy={form.busy}>
            {removing ? "Remove administrator" : "Add administrator"}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

function History({ onClose }: { onClose: () => void }) {
  const [pages, setPages] = useState<number[]>([]);
  const before = pages.at(-1);
  const history = useLoad(async () => ({ before, items: await api.activity(before) }), [before]);
  // Only the matching page may supply a cursor. While loading, show the
  // loading state (or a retry button) instead of the previous navigation.
  const current = history.data?.before === before ? history.data : null;
  return (
    <Dialog title="Recent activity" onClose={onClose}>
      <p class="quiet">The CMS keeps the latest 500 sign-ins, sign-outs and dashboard changes. Times use this browser’s time zone.</p>
      <Await of={{ ...history, data: current }}>
        {({ items }) => (
          <>
            <div class="history-nav">
              {pages.length > 0
                ? <Button onClick={() => setPages(pages.slice(0, -1))}>Newer</Button>
                : <Button onClick={history.reload}>Refresh</Button>}
              {items.length === 50 && pages.length < 9 && (
                <Button onClick={() => setPages([...pages, items.at(-1)!.id])}>Older</Button>
              )}
            </div>
            {items.length === 0 && <p>No activity recorded for this page.</p>}
            <ol class="history">
              {items.map((entry) => (
                <li key={entry.id}>
                  <time dateTime={new Date(entry.at).toISOString()}>{new Date(entry.at).toLocaleString()}</time>
                  <strong>{entry.actor}</strong>
                  <span>{entry.action}{entry.subject_id !== null && ` #${entry.subject_id}`}</span>
                </li>
              ))}
            </ol>
          </>
        )}
      </Await>
    </Dialog>
  );
}
