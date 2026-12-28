import "@fontsource-variable/overpass/wght.css";
import "./style.css";
import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { api, setSignedOutHandler } from "./api";
import { Devices, DevicePage } from "./devices";
import { Library } from "./library";
import { PlaylistPage, Playlists } from "./playlists";
import { Schedules } from "./schedules";
import { SettingsPage } from "./settings";
import { SignIn } from "./signin";
import { Button, Problem, Toasts } from "./ui";
import { clearUploads, uploadsActive } from "./uploads";

const SECTIONS = [
  ["displays", "Displays"],
  ["schedules", "Schedules"],
  ["playlists", "Playlists"],
  ["library", "Library"],
  ["settings", "Settings"],
] as const;

type User = "loading" | "signed-out" | "unreachable" | { username: string };

function useRoute(): string[] {
  const read = () => location.hash.replace(/^#\/?/, "").split("/");
  const [route, setRoute] = useState(read);
  useEffect(() => {
    const listener = () => {
      setRoute(read());
      scrollTo(0, 0);
    };
    addEventListener("hashchange", listener);
    return () => removeEventListener("hashchange", listener);
  }, []);
  return route;
}

function Page({ route, user }: { route: string[]; user: { username: string } }) {
  const id = Number(route[1]);
  switch (route[0]) {
    case "library":
      return <Library />;
    case "playlists":
      return id ? <PlaylistPage key={id} id={id} /> : <Playlists />;
    case "schedules":
      return <Schedules />;
    case "settings":
      return <SettingsPage username={user.username} />;
    default:
      return id ? <DevicePage key={id} id={id} /> : <Devices />;
  }
}

function App() {
  const route = useRoute();
  const [user, setUser] = useState<User>("loading");
  const check = () => {
    setUser("loading");
    api.session().then(setUser, (e) => setUser(e.status === 401 ? "signed-out" : "unreachable"));
  };
  useEffect(() => {
    setSignedOutHandler(() => {
      clearUploads();
      setUser("signed-out");
    });
    check();
    addEventListener("beforeunload", (e) => uploadsActive() && e.preventDefault());
  }, []);

  const section = SECTIONS.find(([key]) => key === route[0])?.[0] ?? "displays";
  useEffect(() => {
    document.title = `${SECTIONS.find(([key]) => key === section)![1]} – Signox`;
  }, [section]);

  if (user === "loading") return null;
  if (user === "signed-out") return <SignIn onSignedIn={setUser} />;
  if (user === "unreachable") {
    return (
      <main class="page">
        <Problem>
          The server cannot be reached. <Button onClick={check}>Try again</Button>
        </Problem>
      </main>
    );
  }
  return (
    <>
      <a class="skip" href="#content" onClick={(e) => (e.preventDefault(), document.getElementById("content")?.focus())}>
        Skip to content
      </a>
      <header class="bar">
        <a class="brand" href="#/displays" aria-label="Signox">
          <img src="/icon.svg" alt="" width="36" height="36" />
        </a>
        <nav aria-label="Main">
          {SECTIONS.map(([key, label]) => (
            <a key={key} href={`#/${key}`} aria-current={key === section ? "page" : undefined}>
              {label}
            </a>
          ))}
        </nav>
      </header>
      <main class="page" id="content" tabIndex={-1}>
        <Page route={route} user={user} />
      </main>
      <Toasts />
    </>
  );
}

render(<App />, document.getElementById("app")!);
