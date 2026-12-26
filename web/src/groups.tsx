import { useState } from "preact/hooks";
import { api, type Device, type Group } from "./api";
import { Button, Confirm, Dialog, Field, toast, useSubmit } from "./ui";

const members = (n: number) => (n === 0 ? "No displays" : `${n} ${n === 1 ? "display" : "displays"}`);

type Props = { groups: Group[]; devices: Device[]; onClose: () => void; onChanged: () => Promise<void> };

/** Lists the groups; one of them or a new one can be opened for editing. */
export function GroupsDialog({ groups, devices, onClose, onChanged }: Props) {
  const [editing, setEditing] = useState<Group | "new" | null>(groups.length === 0 ? "new" : null);
  if (editing) {
    return (
      <GroupForm
        group={editing === "new" ? null : editing}
        devices={devices}
        onClose={() => (groups.length === 0 ? onClose() : setEditing(null))}
        onSaved={async () => {
          await onChanged();
          setEditing(null);
        }}
      />
    );
  }
  return (
    <Dialog title="Groups of displays" onClose={onClose}>
      <p class="quiet">A schedule can name a group instead of single displays. A display can be in several groups.</p>
      <ul class="picker">
        {groups.map((g) => (
          <li key={g.id}>
            <button type="button" onClick={() => setEditing(g)}>
              <span class="grow">
                <strong>{g.name}</strong>
                <span class="quiet">
                  {devices.filter((d) => g.device_ids.includes(d.id)).map((d) => d.name).join(", ") || "No displays"}
                </span>
              </span>
              <span class="quiet">{members(g.device_ids.length)}</span>
            </button>
          </li>
        ))}
      </ul>
      <footer>
        <Button onClick={onClose}>Done</Button>
        <Button kind="primary" onClick={() => setEditing("new")}>
          New group
        </Button>
      </footer>
    </Dialog>
  );
}

type FormProps = { group: Group | null; devices: Device[]; onClose: () => void; onSaved: () => Promise<void> };

function GroupForm({ group, devices, onClose, onSaved }: FormProps) {
  const [name, setName] = useState(group?.name ?? "");
  const [chosen, setChosen] = useState(group?.device_ids ?? []);
  const [deleting, setDeleting] = useState(false);
  const form = useSubmit(async () => {
    await api.saveGroup(group?.id ?? null, { name, device_ids: chosen, revision: group?.revision });
    toast("Group saved. Its displays are updating.");
    await onSaved();
  });
  if (group && deleting) {
    return (
      <Confirm
        onClose={() => setDeleting(false)}
        question={{
          title: `Delete the group “${group.name}”?`,
          text: "The displays stay. Schedules that apply only to this group are switched off.",
          action: "Delete group",
          run: async () => {
            await api.deleteGroup(group.id);
            toast("Group deleted");
            await onSaved();
          },
        }}
      />
    );
  }
  return (
    <Dialog title={group ? "Edit group" : "New group"} onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <Field label="Name" hint={group ? undefined : "For example “Shop windows” or “First floor”."} error={form.errorFor("name")}>
          {(p) => <input {...p} value={name} onInput={(e) => setName(e.currentTarget.value)} maxLength={100} required autofocus={!group} />}
        </Field>
        <fieldset>
          <legend>Displays in this group</legend>
          <div class="nested flat">
            {devices.length === 0 && <p class="quiet">No display is paired yet. You can add displays later.</p>}
            {devices.map((d) => (
              <label class="check" key={d.id}>
                <input
                  type="checkbox"
                  checked={chosen.includes(d.id)}
                  onChange={(e) => setChosen(e.currentTarget.checked ? [...chosen, d.id] : chosen.filter((id) => id !== d.id))}
                />
                {d.name}
              </label>
            ))}
          </div>
          {form.errorFor("device_ids") && <p class="note bad" role="alert">{form.errorFor("device_ids")}</p>}
        </fieldset>
        {form.formError()}
        <footer>
          {group && (
            <Button kind="danger" onClick={() => setDeleting(true)}>
              Delete group
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button kind="primary" type="submit" busy={form.busy}>
            Save group
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}
