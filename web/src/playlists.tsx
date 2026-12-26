import { useEffect, useState } from "preact/hooks";
import { api, type Fit, type Media, type Playlist, type PlaylistItem } from "./api";
import { duration, fileLabel, hue } from "./format";
import { describe } from "./library";
import { Await, Button, Confirm, Dialog, Empty, Field, Icon, Problem, Thumb, toast, useLoad, useSubmit } from "./ui";

const count = (n: number) => `${n} ${n === 1 ? "item" : "items"}`;

export function Playlists() {
  const playlists = useLoad(async () => {
    const [list, media] = await Promise.all([api.playlists(), api.media()]);
    return list.map((p) => ({ ...p, pictures: p.preview.map((id) => media.find((m) => m.id === id)) }));
  });
  const [creating, setCreating] = useState(false);
  return (
    <>
      <div class="title">
        <h1 class="unseen">Playlists</h1>
        <p>{playlists.data && playlists.data.length > 0 && "Each playlist has its own colour in the guide and in schedules."}</p>
        <Button kind="primary" onClick={() => setCreating(true)}>
          New playlist
        </Button>
      </div>
      <Await of={playlists}>
        {(list) =>
          list.length === 0 ? (
            <Empty title="No playlists yet">
              <p>A playlist is a sequence of videos and images that a display repeats.</p>
            </Empty>
          ) : (
            <ul class="playlists">
              {list.map((p) => (
                <li key={p.id}>
                  <a href={`#/playlists/${p.id}`}>
                    <span class={`tab ${hue(p.id)}`} />
                    <span class="what">
                      <strong>{p.name}</strong>
                      <span>
                        {p.item_count === 0
                          ? "Empty"
                          : `${count(p.item_count)}${p.duration_ms === null ? "" : `, repeats every ${duration(p.duration_ms)}`}`}
                      </span>
                    </span>
                    <span class="film">
                      {p.pictures.map((m, i) => (
                        <Thumb key={i} media={m} />
                      ))}
                      {p.item_count > p.pictures.length && <span>{p.item_count - p.pictures.length} more</span>}
                    </span>
                    <span class="quiet">{p.used_by.length === 0 ? "Not in use" : p.used_by.join(", ")}</span>
                  </a>
                </li>
              ))}
            </ul>
          )
        }
      </Await>
      {creating && <CreateDialog onClose={() => setCreating(false)} />}
    </>
  );
}

function CreateDialog({ onClose }: { onClose: () => void }) {
  const [name, setName] = useState("");
  const form = useSubmit(async () => {
    const playlist = await api.createPlaylist(name);
    location.hash = `#/playlists/${playlist.id}`;
  });
  return (
    <Dialog title="New playlist" onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <Field label="Name" error={form.errorFor("name")}>
          {(p) => <input {...p} value={name} onInput={(e) => setName(e.currentTarget.value)} maxLength={100} required autofocus />}
        </Field>
        {form.formError()}
        <footer>
          <Button onClick={onClose}>Cancel</Button>
          <Button kind="primary" type="submit" busy={form.busy}>
            Create playlist
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

export function PlaylistPage({ id }: { id: number }) {
  const loaded = useLoad(async () => {
    const [playlist, media] = await Promise.all([api.playlist(id), api.media()]);
    return { playlist, media };
  }, [id]);
  return (
    <Await of={loaded}>
      {({ playlist, media }) => <Editor key={playlist.revision} playlist={playlist} media={media} onSaved={loaded.reload} />}
    </Await>
  );
}

type Row = PlaylistItem & { key: number };
let nextKey = 0;
const toRow = (item: PlaylistItem): Row => ({ ...item, key: nextKey++ });

function Editor({ playlist, media, onSaved }: { playlist: Playlist; media: Media[]; onSaved: () => Promise<void> }) {
  const [name, setName] = useState(playlist.name);
  const [rows, setRows] = useState(() => playlist.items.map(toRow));
  const [adding, setAdding] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [dragged, setDragged] = useState<number | null>(null);
  const byId = new Map(media.map((m) => [m.id, m]));
  const items = rows.map(({ media_id, duration_ms, fit }) => ({ media_id, duration_ms, fit }));
  const changed = name !== playlist.name || JSON.stringify(items) !== JSON.stringify(playlist.items);

  useEffect(() => {
    if (!changed) return;
    const warn = (e: Event) => e.preventDefault();
    addEventListener("beforeunload", warn);
    return () => removeEventListener("beforeunload", warn);
  }, [changed]);

  const form = useSubmit(async () => {
    await api.savePlaylist(playlist.id, { name, items, revision: playlist.revision });
    toast("Playlist saved. Displays that use it are updating.");
    await onSaved();
  });
  const patch = (index: number, values: Partial<Row>) =>
    setRows((r) => r.map((row, i) => (i === index ? { ...row, ...values } : row)));
  const move = (from: number, to: number) =>
    setRows((r) => {
      const copy = [...r];
      copy.splice(to, 0, ...copy.splice(from, 1));
      return copy;
    });
  const lengths = rows.map((r) => r.duration_ms ?? byId.get(r.media_id)?.duration_ms ?? null);
  const total = lengths.includes(null) ? null : lengths.reduce<number>((a, b) => a + b!, 0);

  return (
    <form onSubmit={form.onSubmit}>
      <a class="back" href="#/playlists">
        All playlists
      </a>
      <div class="title">
        <h1>
          <span class={`swatch ${hue(playlist.id)}`} />
          {playlist.name}
        </h1>
        <div class="actions">
          <Button onClick={() => setAdding(true)}>Add items</Button>
          <Button kind="primary" type="submit" busy={form.busy} disabled={!changed}>
            Save playlist
          </Button>
        </div>
      </div>
      {form.errorFor("items") && <Problem>{form.errorFor("items")}</Problem>}
      <Field label="Name" error={form.errorFor("name")}>
        {(p) => <input {...p} value={name} onInput={(e) => setName(e.currentTarget.value)} maxLength={100} required />}
      </Field>
      {form.formError()}
      <p class="quiet">
        {rows.length === 0 ? "" : `${count(rows.length)}${total === null ? "" : `, repeats every ${duration(total)}`}. `}
        {changed && "You have unsaved changes."}
      </p>
      {rows.length === 0 ? (
        <Empty title="This playlist is empty">
          <p>Add videos and images from the library. A display skips empty playlists.</p>
          <Button onClick={() => setAdding(true)}>Add items</Button>
        </Empty>
      ) : (
        <>
          <div class="reel" aria-hidden="true">
            {rows.map((row, i) => (
              <span key={row.key} class={hue(playlist.id)} style={{ flexGrow: lengths[i] ?? 10_000 }}>
                <Thumb media={byId.get(row.media_id)} />
                <b>{lengths[i] == null ? "" : duration(lengths[i])}</b>
              </span>
            ))}
          </div>
          <ol class="items">
            {rows.map((row, index) => {
              const m = byId.get(row.media_id);
              const label = m ? fileLabel(m.name) : "Deleted file";
              return (
                <li
                  key={row.key}
                  draggable
                  class={dragged === index ? "dragged" : undefined}
                  onDragStart={() => setDragged(index)}
                  onDragEnd={() => setDragged(null)}
                  onDragOver={(e) => {
                    e.preventDefault();
                    if (dragged !== null && dragged !== index) {
                      move(dragged, index);
                      setDragged(index);
                    }
                  }}
                  onDrop={(e) => e.preventDefault()}
                >
                  <Thumb media={m} />
                  <div class="grow">
                    <strong>{label}</strong>
                    <span class="quiet">{m && describe(m)}</span>
                  </div>
                  {m?.kind === "image" && (
                    <label class="inline">
                      Seconds
                      <input
                        type="number"
                        min="1"
                        max="86400"
                        required
                        value={(row.duration_ms ?? 10_000) / 1000}
                        onChange={(e) => patch(index, { duration_ms: Math.round(e.currentTarget.valueAsNumber * 1000) || null })}
                      />
                    </label>
                  )}
                  <label class="inline">
                    Fit
                    <select value={row.fit} onChange={(e) => patch(index, { fit: e.currentTarget.value as Fit })}>
                      <option value="contain">Show everything</option>
                      <option value="cover">Fill the screen</option>
                    </select>
                  </label>
                  <div class="row-buttons">
                    <Button label={`Move ${label} up`} disabled={index === 0} onClick={() => move(index, index - 1)}>
                      <Icon name="up" />
                    </Button>
                    <Button label={`Move ${label} down`} disabled={index === rows.length - 1} onClick={() => move(index, index + 1)}>
                      <Icon name="down" />
                    </Button>
                    <Button label={`Remove ${label}`} onClick={() => setRows((r) => r.filter((_, i) => i !== index))}>
                      <Icon name="close" />
                    </Button>
                  </div>
                </li>
              );
            })}
          </ol>
        </>
      )}
      <section class="danger-zone">
        <p>
          {playlist.used_by.length > 0
            ? `Used by ${playlist.used_by.join(", ")}. Choose another playlist there before you delete this one.`
            : "No display or schedule uses this playlist."}
        </p>
        <Button kind="danger" disabled={playlist.used_by.length > 0} onClick={() => setDeleting(true)}>
          Delete playlist
        </Button>
      </section>
      {adding && (
        <AddDialog
          media={media}
          onClose={() => setAdding(false)}
          onAdd={(m) =>
            setRows((r) => [...r, toRow({ media_id: m.id, duration_ms: m.kind === "image" ? 10_000 : null, fit: "contain" })])
          }
        />
      )}
      {deleting && (
        <Confirm
          onClose={() => setDeleting(false)}
          question={{
            title: `Delete “${playlist.name}”?`,
            text: "The files stay in the library. This cannot be undone.",
            action: "Delete playlist",
            run: async () => {
              await api.deletePlaylist(playlist.id);
              toast("Playlist deleted");
              location.hash = "#/playlists";
            },
          }}
        />
      )}
    </form>
  );
}

function AddDialog({ media, onAdd, onClose }: { media: Media[]; onAdd: (m: Media) => void; onClose: () => void }) {
  const [search, setSearch] = useState("");
  const [added, setAdded] = useState<number[]>([]);
  const found = media.filter((m) => m.name.toLowerCase().includes(search.trim().toLowerCase()));
  if (media.length === 0) {
    return (
      <Dialog title="Add items" onClose={onClose}>
        <p>
          The library is empty. <a href="#/library">Upload files</a> first.
        </p>
      </Dialog>
    );
  }
  return (
    <Dialog title="Add items" onClose={onClose}>
      <Field label="Search the library">
        {(p) => <input {...p} type="search" value={search} onInput={(e) => setSearch(e.currentTarget.value)} />}
      </Field>
      <ul class="picker">
        {found.map((m) => {
          const times = added.filter((id) => id === m.id).length;
          return (
            <li key={m.id}>
              <button
                type="button"
                onClick={() => {
                  onAdd(m);
                  setAdded([...added, m.id]);
                }}
              >
                <Thumb media={m} />
                <span class="grow">
                  <strong>{fileLabel(m.name)}</strong>
                  <span class="quiet">{describe(m)}</span>
                </span>
                {times > 0 ? <span class="good">Added{times > 1 ? ` ${times} times` : ""}</span> : <Icon name="plus" />}
              </button>
            </li>
          );
        })}
      </ul>
      {found.length === 0 && <p class="quiet">No file matches this search.</p>}
      <footer>
        <Button kind="primary" onClick={onClose}>
          Done
        </Button>
      </footer>
    </Dialog>
  );
}
