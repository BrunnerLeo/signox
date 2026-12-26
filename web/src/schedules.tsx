import { useState } from "preact/hooks";
import { api, type Device, type Group, type PlaylistSummary, type Rule, type Schedule, type ScheduleInput } from "./api";
import { rule as ruleText, WEEKDAYS } from "./format";
import { WeekAxis, WeekBand } from "./guide";
import { Await, Button, Confirm, Dialog, Empty, Field, toast, toastError, useLoad, useSubmit } from "./ui";

export function Schedules() {
  const loaded = useLoad(async () => {
    const [schedules, playlists, devices, groups] = await Promise.all([api.schedules(), api.playlists(), api.devices(), api.groups()]);
    return { schedules, playlists, devices, groups };
  });
  const [editing, setEditing] = useState<Schedule | "new" | null>(null);
  return (
    <>
      <div class="title">
        <h1 class="unseen">Schedules</h1>
        <p>{loaded.data && loaded.data.schedules.length > 1 && "Where schedules overlap, the upper one is shown. Raise its priority to move a schedule up."}</p>
        <Button kind="primary" disabled={!loaded.data?.playlists.length} onClick={() => setEditing("new")}>
          New schedule
        </Button>
      </div>
      <Await of={loaded}>
        {({ schedules, playlists, devices, groups }) => (
          <>
            {playlists.length === 0 ? (
              <Empty title="Create a playlist first">
                <p>
                  A schedule shows a playlist at certain times. <a href="#/playlists">Go to playlists</a>
                </p>
              </Empty>
            ) : schedules.length === 0 ? (
              <Empty title="No schedules yet">
                <p>Displays repeat their default playlist until a schedule replaces it for a certain time.</p>
              </Empty>
            ) : (
              <div class="week-guide">
                <WeekAxis />
                <ul>
                  {schedules.map((s) => (
                    <ScheduleRow
                      key={s.id}
                      schedule={s}
                      playlists={playlists}
                      devices={devices}
                      groups={groups}
                      onEdit={() => setEditing(s)}
                      onChanged={loaded.reload}
                    />
                  ))}
                </ul>
                <p class="quiet">Times are local to each display. With equal priority, the schedule that started last is shown.</p>
              </div>
            )}
            {editing && (
              <ScheduleDialog
                schedule={editing === "new" ? null : editing}
                playlists={playlists}
                devices={devices}
                groups={groups}
                onClose={() => setEditing(null)}
                onSaved={loaded.reload}
              />
            )}
          </>
        )}
      </Await>
    </>
  );
}

type RowProps = {
  schedule: Schedule;
  playlists: PlaylistSummary[];
  devices: Device[];
  groups: Group[];
  onEdit: () => void;
  onChanged: () => Promise<void>;
};

function ScheduleRow({ schedule: s, playlists, devices, groups, onEdit, onChanged }: RowProps) {
  const where =
    [
      ...groups.filter((g) => s.group_ids.includes(g.id)).map((g) => `the group ${g.name}`),
      ...devices.filter((d) => s.device_ids.includes(d.id)).map((d) => d.name),
    ].join(", ") || "no display";
  const toggle = async () => {
    try {
      await api.setScheduleEnabled(s.id, !s.enabled);
    } catch (e) {
      toastError(e);
    }
    await onChanged();
  };
  return (
    <li class={s.enabled ? undefined : "off"}>
      <button type="button" class="open" onClick={onEdit}>
        <span class="what">
          <strong>{s.name}</strong>
          <span>
            {playlists.find((p) => p.id === s.playlist_id)?.name} on {s.all_devices ? "all displays" : where}
          </span>
        </span>
        <span class="when">
          <WeekBand rule={s.rule} playlist={s.playlist_id} />
          <span>{ruleText(s.rule)}</span>
        </span>
        <span class="priority">
          <span>Priority</span> {s.priority}
        </span>
      </button>
      <label class="switch">
        <input type="checkbox" role="switch" class="toggle" checked={s.enabled} onChange={toggle} aria-label={`${s.name} is active`} />
        <span aria-hidden="true">{s.enabled ? "On" : "Off"}</span>
      </label>
    </li>
  );
}

/** Today's date in the browser, as an input value. */
function today(offset = 0): string {
  const d = new Date(Date.now() + offset * 86_400_000);
  return [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
}

type DialogProps = {
  schedule: Schedule | null;
  playlists: PlaylistSummary[];
  devices: Device[];
  groups: Group[];
  onClose: () => void;
  onSaved: () => Promise<void>;
};

function ScheduleDialog({ schedule, playlists, devices, groups, onClose, onSaved }: DialogProps) {
  const [input, setInput] = useState<ScheduleInput>(
    schedule ?? {
      name: "",
      playlist_id: playlists[0]!.id,
      priority: 50,
      enabled: true,
      all_devices: true,
      device_ids: [],
      group_ids: [],
      rule: { kind: "weekly", days: [1, 2, 3, 4, 5], start_time: "09:00", end_time: "17:00", valid_from: null, valid_until: null },
    },
  );
  const [deleting, setDeleting] = useState(false);
  const set = (values: Partial<ScheduleInput>) => setInput((i) => ({ ...i, ...values }));
  const form = useSubmit(async () => {
    await api.saveSchedule(schedule?.id ?? null, { ...input, revision: schedule?.revision });
    toast("Schedule saved. Displays are updating.");
    await onSaved();
    onClose();
  });
  if (schedule && deleting) {
    return (
      <Confirm
        onClose={() => setDeleting(false)}
        question={{
          title: `Delete “${schedule.name}”?`,
          text: "Displays return to their other schedules or their default playlist.",
          action: "Delete schedule",
          run: async () => {
            await api.deleteSchedule(schedule.id);
            toast("Schedule deleted");
            await onSaved();
            onClose();
          },
        }}
      />
    );
  }
  return (
    <Dialog title={schedule ? "Edit schedule" : "New schedule"} onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <Field label="Name" error={form.errorFor("name")}>
          {(p) => <input {...p} value={input.name} onInput={(e) => set({ name: e.currentTarget.value })} maxLength={100} required autofocus={!schedule} />}
        </Field>
        <Field label="Playlist" error={form.errorFor("playlist_id")}>
          {(p) => (
            <select {...p} value={input.playlist_id} onChange={(e) => set({ playlist_id: Number(e.currentTarget.value) })}>
              {playlists.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                  {l.item_count === 0 ? " (empty)" : ""}
                </option>
              ))}
            </select>
          )}
        </Field>
        {ruleFields({ rule: input.rule, onChange: (rule) => set({ rule }), errorFor: form.errorFor })}
        <fieldset>
          <legend>Displays</legend>
          <label class="check">
            <input type="radio" name="where" checked={input.all_devices} onChange={() => set({ all_devices: true })} />
            All displays, including new ones
          </label>
          <label class="check">
            <input type="radio" name="where" checked={!input.all_devices} onChange={() => set({ all_devices: false })} />
            {groups.length > 0 ? "Only these groups and displays" : "Only these displays"}
          </label>
          {!input.all_devices && (
            <div class="nested">
              {devices.length === 0 && <p class="quiet">No display is paired yet.</p>}
              {groups.map((g) => (
                <label class="check" key={`group ${g.id}`}>
                  <input
                    type="checkbox"
                    checked={input.group_ids.includes(g.id)}
                    onChange={(e) =>
                      set({
                        group_ids: e.currentTarget.checked ? [...input.group_ids, g.id] : input.group_ids.filter((id) => id !== g.id),
                      })
                    }
                  />
                  <span>
                    <strong>{g.name}</strong>
                    <span class="quiet members">
                      {devices.filter((d) => g.device_ids.includes(d.id)).map((d) => d.name).join(", ") || "No displays yet"}
                    </span>
                  </span>
                </label>
              ))}
              {devices.map((d) => (
                <label class="check" key={d.id}>
                  <input
                    type="checkbox"
                    checked={input.device_ids.includes(d.id)}
                    onChange={(e) =>
                      set({
                        device_ids: e.currentTarget.checked
                          ? [...input.device_ids, d.id]
                          : input.device_ids.filter((id) => id !== d.id),
                      })
                    }
                  />
                  {d.name}
                </label>
              ))}
            </div>
          )}
          {form.errorFor("device_ids") && <p class="note bad" role="alert">{form.errorFor("device_ids")}</p>}
        </fieldset>
        <Field label="Priority" hint="0 to 100. The higher number wins when schedules overlap." error={form.errorFor("priority")}>
          {(p) => (
            <input
              {...p}
              class="short"
              type="number"
              min="0"
              max="100"
              required
              value={input.priority}
              onInput={(e) => set({ priority: e.currentTarget.valueAsNumber || 0 })}
            />
          )}
        </Field>
        {form.formError()}
        <footer>
          {schedule && (
            <Button kind="danger" onClick={() => setDeleting(true)}>
              Delete schedule
            </Button>
          )}
          <Button kind="primary" type="submit" busy={form.busy}>
            Save schedule
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

type RuleProps = { rule: Rule; onChange: (rule: Rule) => void; errorFor: (...names: string[]) => string | null };

// Register visible rule errors before formError() decides whether to add
// a form-level alert. A nested component would run too late and announce twice.
function ruleFields({ rule, onChange, errorFor }: RuleProps) {
  const repeat = (
    <Field label="Repeats">
      {(p) => (
        <select
          {...p}
          value={rule.kind}
          onChange={(e) =>
            onChange(
              e.currentTarget.value === "once"
                ? { kind: "once", start: `${today()}T18:00`, end: `${today()}T22:00` }
                : { kind: "weekly", days: [1, 2, 3, 4, 5, 6, 7], start_time: "09:00", end_time: "17:00", valid_from: null, valid_until: null },
            )
          }
        >
          <option value="weekly">On weekdays you choose</option>
          <option value="once">Once</option>
        </select>
      )}
    </Field>
  );
  if (rule.kind === "once") {
    return (
      <>
        {repeat}
        <div class="pair">
          <Field label="Starts" error={errorFor("start")}>
            {(p) => (
              <input {...p} type="datetime-local" required value={rule.start} onInput={(e) => onChange({ ...rule, start: e.currentTarget.value })} />
            )}
          </Field>
          <Field label="Ends" error={errorFor("end")}>
            {(p) => (
              <input {...p} type="datetime-local" required value={rule.end} onInput={(e) => onChange({ ...rule, end: e.currentTarget.value })} />
            )}
          </Field>
        </div>
      </>
    );
  }
  const overnight = rule.end_time <= rule.start_time;
  return (
    <>
      {repeat}
      <fieldset>
        <legend>Weekdays</legend>
        <div class="weekdays">
          {WEEKDAYS.map((name, i) => (
            <label key={name}>
              <input
                type="checkbox"
                checked={rule.days.includes(i + 1)}
                onChange={(e) =>
                  onChange({
                    ...rule,
                    days: e.currentTarget.checked ? [...rule.days, i + 1].sort() : rule.days.filter((d) => d !== i + 1),
                  })
                }
              />
              <span>{name}</span>
            </label>
          ))}
        </div>
        {errorFor("days") && <p class="note bad" role="alert">{errorFor("days")}</p>}
      </fieldset>
      <div class="pair">
        <Field label="From" error={errorFor("start_time")}>
          {(p) => (
            <input {...p} type="time" required value={rule.start_time} onInput={(e) => onChange({ ...rule, start_time: e.currentTarget.value })} />
          )}
        </Field>
        <Field label="To" hint={overnight ? "Ends on the next day." : undefined} error={errorFor("end_time")}>
          {(p) => (
            <input {...p} type="time" required value={rule.end_time} onInput={(e) => onChange({ ...rule, end_time: e.currentTarget.value })} />
          )}
        </Field>
      </div>
      <div class="pair">
        <Field label="First day (optional)" error={errorFor("valid_from")}>
          {(p) => (
            <input {...p} type="date" value={rule.valid_from ?? ""} onInput={(e) => onChange({ ...rule, valid_from: e.currentTarget.value || null })} />
          )}
        </Field>
        <Field label="Last day (optional)" error={errorFor("valid_until")}>
          {(p) => (
            <input {...p} type="date" value={rule.valid_until ?? ""} onInput={(e) => onChange({ ...rule, valid_until: e.currentTarget.value || null })} />
          )}
        </Field>
      </div>
    </>
  );
}
