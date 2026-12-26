import type { ComponentChildren, JSX } from "preact";
import { useCallback, useEffect, useId, useRef, useState } from "preact/hooks";
import { ApiError, type Media, thumbnailUrl } from "./api";

// ---- Data ----------------------------------------------------------------

export interface Loaded<T> {
  data: T | null;
  error: string | null;
  reload: () => Promise<void>;
}

/** Loads data once and, with `every`, again at that interval while visible. */
export function useLoad<T>(load: () => Promise<T>, deps: unknown[] = [], every?: number): Loaded<T> {
  const [state, setState] = useState<{ data: T | null; error: string | null }>({ data: null, error: null });
  const latest = useRef(0);
  const pending = useRef(false);
  const reload = useCallback(async () => {
    const request = ++latest.current;
    pending.current = true;
    try {
      const data = await load();
      if (request === latest.current) setState({ data, error: null });
    } catch (e) {
      if (request === latest.current) setState((s) => ({ ...s, error: (e as Error).message }));
    } finally {
      if (request === latest.current) pending.current = false;
    }
  }, deps);
  useEffect(() => {
    void reload();
    const stop = () => void latest.current++;
    if (!every) return stop;
    // A manual refresh may supersede a slow request. A timer must let it finish.
    const timer = setInterval(() => {
      if (!pending.current && document.visibilityState === "visible") void reload();
    }, every);
    return () => {
      clearInterval(timer);
      stop();
    };
  }, [reload, every]);
  return { ...state, reload };
}

// ---- Messages --------------------------------------------------------------

let showToast: (text: string, bad?: boolean) => void = () => {};
export const toast = (text: string) => showToast(text);
export const toastError = (e: unknown) => showToast((e as Error).message, true);

export function Toasts() {
  const [list, setList] = useState<{ id: number; text: string; bad: boolean }[]>([]);
  const dismiss = (id: number) => setList((l) => l.filter((t) => t.id !== id));
  useEffect(() => {
    let next = 0;
    const timers = new Set<ReturnType<typeof setTimeout>>();
    showToast = (text, bad = false) => {
      const id = ++next;
      setList((l) => [...l.filter((t) => t.text !== text || t.bad !== bad), { id, text, bad }]);
      if (bad) return;
      const timer = setTimeout(() => {
        timers.delete(timer);
        dismiss(id);
      }, 4000);
      timers.add(timer);
    };
    return () => {
      showToast = () => {};
      timers.forEach(clearTimeout);
    };
  }, []);
  return (
    <div class="toasts">
      {list.map((t) => (
        <div key={t.id} class={t.bad ? "toast bad" : "toast"}>
          <span role={t.bad ? "alert" : "status"}>{t.text}</span>
          {t.bad && <button type="button" aria-label="Dismiss error" onClick={() => dismiss(t.id)}><Icon name="close" /></button>}
        </div>
      ))}
    </div>
  );
}

export function Problem({ children }: { children: ComponentChildren }) {
  return (
    <p class="problem" role="alert">
      {children}
    </p>
  );
}

/** Shows a loading or error state until the data is there. */
export function Await<T>({ of, children }: { of: Loaded<T>; children: (data: T) => ComponentChildren }) {
  if (of.data === null) {
    if (!of.error) return <p class="quiet">Loading…</p>;
    return (
      <Problem>
        {of.error} <Button onClick={of.reload}>Try again</Button>
      </Problem>
    );
  }
  return (
    <>
      {of.error && <Problem>{of.error} The page shows older information.</Problem>}
      {children(of.data)}
    </>
  );
}

export function Empty({ title, children }: { title: string; children: ComponentChildren }) {
  return (
    <div class="empty">
      <h2>{title}</h2>
      {children}
    </div>
  );
}

// ---- Controls --------------------------------------------------------------

type ButtonProps = {
  kind?: "primary" | "danger" | "plain";
  type?: "button" | "submit";
  busy?: boolean;
  disabled?: boolean;
  label?: string;
  onClick?: () => unknown;
  children: ComponentChildren;
};

export function Button({ kind = "plain", type = "button", busy, disabled, label, onClick, children }: ButtonProps) {
  return (
    <button
      type={type}
      class={`button ${kind}`}
      disabled={disabled || busy}
      aria-busy={busy}
      aria-label={label}
      title={label}
      onClick={onClick && (() => void onClick())}
    >
      {children}
    </button>
  );
}

type FieldProps = {
  label: string;
  hint?: string;
  error?: string | null;
  children: (props: { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean }) => JSX.Element;
};

export function Field({ label, hint, error, children }: FieldProps) {
  const id = useId();
  const note = error ?? hint;
  return (
    <div class="field">
      <label for={id}>{label}</label>
      {children({ id, "aria-describedby": note ? `${id}-note` : undefined, "aria-invalid": error ? true : undefined })}
      {note && (
        <p id={`${id}-note`} class={error ? "note bad" : "note"} role={error ? "alert" : undefined}>
          {note}
        </p>
      )}
    </div>
  );
}

/** Runs a form's request and sorts errors to their field or to the form. */
export function useSubmit(action: () => Promise<unknown>) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | Error | null>(null);
  const field = error instanceof ApiError ? error.field : undefined;
  const shown = useRef(new Set<string>());
  shown.current.clear();
  return {
    busy,
    onSubmit: async (e: Event) => {
      e.preventDefault();
      setBusy(true);
      setError(null);
      try {
        await action();
      } catch (e) {
        setError(e as Error);
      } finally {
        setBusy(false);
      }
    },
    errorFor: (...names: string[]) => {
      names.forEach((n) => shown.current.add(n));
      return field && names.includes(field) ? error!.message : null;
    },
    /** The message that belongs to no visible field. Call after errorFor. */
    formError: () => (error && !(field && shown.current.has(field)) ? <Problem>{error.message}</Problem> : null),
  };
}

export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ComponentChildren }) {
  const ref = useRef<HTMLDialogElement>(null);
  const edited = useRef(false);
  const id = useId();
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby={id}
      onClose={(e) => e.target === ref.current && onClose()}
      onInputCapture={() => { edited.current = true; }}
      onChangeCapture={() => { edited.current = true; }}
      onMouseDown={(e) => !edited.current && e.target === ref.current && ref.current?.close()}
    >
      <div class="dialog-body">
        <header>
          <h2 id={id}>{title}</h2>
          <Button label="Close" onClick={() => ref.current?.close()}>
            <Icon name="close" />
          </Button>
        </header>
        {children}
      </div>
    </dialog>
  );
}

export interface Question {
  title: string;
  text: string;
  action: string;
  run: () => Promise<unknown>;
}

export function Confirm({ question, onClose }: { question: Question; onClose: () => void }) {
  const form = useSubmit(async () => {
    await question.run();
    onClose();
  });
  return (
    <Dialog title={question.title} onClose={onClose}>
      <form onSubmit={form.onSubmit}>
        <p>{question.text}</p>
        {form.formError()}
        <footer>
          <Button onClick={onClose}>Cancel</Button>
          <Button kind="danger" type="submit" busy={form.busy}>
            {question.action}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

// ---- Pictures --------------------------------------------------------------

const ICONS = {
  close: "M6 6l12 12M18 6L6 18",
  up: "M6 15l6-6 6 6",
  down: "M6 9l6 6 6-6",
  plus: "M12 5v14M5 12h14",
  film: "M4 5h16v14H4zM10 9l5 3-5 3z",
  image: "M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4M15 9h.01",
};

export function Icon({ name }: { name: keyof typeof ICONS }) {
  return (
    <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

export function Thumb({ media }: { media: Pick<Media, "id" | "kind" | "has_thumbnail"> | undefined }) {
  if (media?.has_thumbnail) return <img class="thumb" src={thumbnailUrl(media.id)} alt="" loading="lazy" />;
  return (
    <span class="thumb none">
      <Icon name={media?.kind === "image" ? "image" : "film"} />
    </span>
  );
}
