import { useMemo, useState } from "preact/hooks";
import { api, contentUrl, type Media } from "./api";
import { bytes, duration, fileLabel } from "./format";
import { Await, Button, Confirm, Dialog, Empty, Field, Icon, Thumb, toast, useLoad, useSubmit } from "./ui";
import { addUploads, dismissUpload, retryUpload, type Upload, useUploads } from "./uploads";

// Other videos are converted by the server if it has ffmpeg, and refused with a reason if not.
const ACCEPT = "video/*,image/jpeg,image/png,image/webp";
const CODECS: Record<string, string> = {
  avc1: "H.264", avc3: "H.264", hvc1: "HEVC", hev1: "HEVC", dvh1: "Dolby Vision", dvhe: "Dolby Vision",
  vp08: "VP8", vp09: "VP9", av01: "AV1", mp4v: "MPEG-4",
  V_VP8: "WebM (VP8)", V_VP9: "WebM (VP9)", V_AV1: "WebM (AV1)",
};

export function describe(m: Media): string {
  return [
    m.duration_ms !== null && duration(m.duration_ms),
    m.width && `${m.width}×${m.height}`,
    m.codec ? CODECS[m.codec] : m.kind === "image" ? "Image" : "WebM",
    bytes(m.size),
  ]
    .filter(Boolean)
    .join(", ");
}

export function UploadButton() {
  return (
    <label class="button primary file">
      Upload files
      <input
        type="file"
        multiple
        accept={ACCEPT}
        onChange={(e) => {
          addUploads(e.currentTarget.files ?? []);
          e.currentTarget.value = "";
        }}
      />
    </label>
  );
}

const STATES = { waiting: "Waiting", sending: "Uploading", checking: "Checking, converting if needed", done: "Uploaded", failed: "Failed" };

function UploadRow({ upload }: { upload: Upload }) {
  return (
    <li class={upload.state}>
      <span class="grow">{upload.name}</span>
      {upload.state === "failed" ? (
        <>
          <span class="bad" role="alert"><span class="unseen">{upload.name} </span>{upload.error}</span>
          <Button label={`Retry upload of ${upload.name}`} onClick={() => retryUpload(upload.id)}>Retry</Button>
        </>
      ) : (
        <>
          <progress value={upload.progress} aria-label={`Upload of ${upload.name}`} />
          <span>{upload.converted ? "Converted to H.264" : STATES[upload.state]}</span>
        </>
      )}
      <Button label={`${upload.state === "sending" || upload.state === "waiting" ? "Cancel upload of" : "Dismiss"} ${upload.name}`} onClick={() => dismissUpload(upload.id)}>
        <Icon name="close" />
      </Button>
    </li>
  );
}

export type LibraryFilter = {
  query: string;
  kind: "" | Media["kind"];
  unused: boolean;
  sort: "recent" | "name" | "size";
};

const INITIAL: LibraryFilter = { query: "", kind: "", unused: false, sort: "recent" };
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

export function filterMedia(items: Media[], { query, kind, unused, sort }: LibraryFilter): Media[] {
  const term = query.trim().toLowerCase();
  const contains = (text: string) => text.toLowerCase().includes(term);
  const found = items.filter((m) =>
    (!kind || m.kind === kind) && (!unused || m.used_in.length === 0) &&
    (!term || contains(m.name) || m.used_in.some(contains)),
  );
  if (sort === "name") return found.sort((a, b) => names.compare(a.name, b.name));
  if (sort === "size") return found.sort((a, b) => b.size - a.size);
  return found;
}

function MediaBrowser({ list, open }: { list: Media[]; open: (item: Media) => void }) {
  const [filter, set] = useState(INITIAL);
  const found = useMemo(() => filterMedia(list, filter), [list, filter]);
  const filtered = filter.query || filter.kind || filter.unused;
  return (
    <>
      <div class="media-filters" role="search" aria-label="Media library">
        <input type="search" value={filter.query} placeholder="Search files or playlists" aria-label="Search files or playlists"
          onInput={(e) => set({ ...filter, query: e.currentTarget.value })} />
        <select value={filter.kind} aria-label="Media type"
          onChange={(e) => set({ ...filter, kind: e.currentTarget.value as LibraryFilter["kind"] })}>
          <option value="">All types</option>
          <option value="video">Videos</option>
          <option value="image">Images</option>
        </select>
        <select value={filter.sort} aria-label="Sort files"
          onChange={(e) => set({ ...filter, sort: e.currentTarget.value as LibraryFilter["sort"] })}>
          <option value="recent">Newest</option>
          <option value="name">Name</option>
          <option value="size">Largest</option>
        </select>
        <label><input type="checkbox" checked={filter.unused}
          onChange={(e) => set({ ...filter, unused: e.currentTarget.checked })} /> Unused only</label>
      </div>
      <div class="media-count">
        <span class="quiet" role="status">
          {filtered ? `${found.length} of ${list.length}` : list.length} {list.length === 1 ? "file" : "files"} · {bytes(found.reduce((sum, m) => sum + m.size, 0))}
        </span>
        {filtered && <Button onClick={() => set({ ...INITIAL, sort: filter.sort })}>Clear filters</Button>}
      </div>
      {found.length === 0 ? <p>No files match these filters.</p> : (
        <ul class="media-grid">
          {found.map((m) => (
            <li key={m.id}>
              <button type="button" onClick={() => open(m)}>
                <Thumb media={m} />
                <strong>{fileLabel(m.name)}</strong>
                <span class="quiet">{describe(m)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

export function Library() {
  const media = useLoad(api.media);
  const uploads = useUploads(media.reload);
  const [open, setOpen] = useState<Media | null>(null);
  const [over, setOver] = useState(false);
  return (
    <div
      class={over ? "drop over" : "drop"}
      onDragOver={(e) => (e.preventDefault(), setOver(true))}
      onDragLeave={(e) => e.currentTarget === e.target && setOver(false)}
      onDrop={(e) => {
        e.preventDefault();
        setOver(false);
        addUploads(e.dataTransfer?.files ?? []);
      }}
    >
      <div class="title">
        <h1 class="unseen">Library</h1>
        <p>{media.data && media.data.length > 0 && "Drop files anywhere on this page to upload them."}</p>
        <UploadButton />
      </div>
      {uploads.length > 0 && (
        <ul class="uploads">
          {uploads.map((u) => (
            <UploadRow key={u.id} upload={u} />
          ))}
        </ul>
      )}
      <Await of={media}>
        {(list) =>
          list.length === 0 ? (
            <Empty title="Upload your first video or image">
              <p>Drop files here or use “Upload files”. MP4 with H.264 plays on every display.</p>
            </Empty>
          ) : (
            <MediaBrowser list={list} open={setOpen} />
          )
        }
      </Await>
      {open && <MediaDialog media={open} onClose={() => setOpen(null)} onChanged={media.reload} />}
    </div>
  );
}

function MediaDialog({ media, onClose, onChanged }: { media: Media; onClose: () => void; onChanged: () => void }) {
  const [name, setName] = useState(media.name);
  const [deleting, setDeleting] = useState(false);
  const form = useSubmit(async () => {
    await api.renameMedia(media.id, name);
    toast("Name saved");
    onChanged();
    onClose();
  });
  if (deleting) {
    return (
      <Confirm
        onClose={() => setDeleting(false)}
        question={{
          title: `Delete “${media.name}”?`,
          text: "The file is removed from the server. This cannot be undone.",
          action: "Delete file",
          run: async () => {
            await api.deleteMedia(media.id);
            toast("File deleted");
            onChanged();
            onClose();
          },
        }}
      />
    );
  }
  return (
    <Dialog title={fileLabel(media.name)} onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <div class="preview">
          {media.kind === "video" ? (
            <video src={contentUrl(media.id)} controls muted preload="metadata" />
          ) : (
            <img src={contentUrl(media.id)} alt={`Preview of ${media.name}`} />
          )}
        </div>
        <p class="quiet">{describe(media)}</p>
        <Field label="Name" error={form.errorFor("name")}>
          {(p) => <input {...p} value={name} onInput={(e) => setName(e.currentTarget.value)} maxLength={200} required />}
        </Field>
        <p>{media.used_in.length > 0 ? `Used in: ${media.used_in.join(", ")}` : "Not used in any playlist."}</p>
        {form.formError()}
        <footer>
          <Button kind="danger" disabled={media.used_in.length > 0} onClick={() => setDeleting(true)}>
            Delete file
          </Button>
          <Button kind="primary" type="submit" busy={form.busy} disabled={name === media.name}>
            Save name
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}
