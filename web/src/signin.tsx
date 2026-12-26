import { useState } from "preact/hooks";
import { api } from "./api";
import { Await, Button, Field, useLoad, useSubmit } from "./ui";

export function SignIn({ onSignedIn }: { onSignedIn: (user: { username: string }) => void }) {
  const setup = useLoad(api.setupNeeded);
  return (
    <main class="signin">
      <div class="testcard" aria-hidden="true">
        {[0, 1, 2, 3, 4, 5, 6, 7].map((n) => (
          <span key={n} class={`hue-${n}`} />
        ))}
      </div>
      <div class="testcard steps-of-grey" aria-hidden="true">
        {[0, 1, 2, 3, 4, 5].map((n) => (
          <span key={n} class={`grey-${n}`} />
        ))}
      </div>
      <Await of={setup}>{({ needed }) => <Credentials first={needed} onSignedIn={onSignedIn} />}</Await>
    </main>
  );
}

function Credentials({ first, onSignedIn }: { first: boolean; onSignedIn: (user: { username: string }) => void }) {
  const [code, setCode] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const form = useSubmit(async () => {
    onSignedIn(await (first ? api.setup({ setup_code: code, username, password }) : api.login({ username, password })));
  });
  return (
    <form onSubmit={form.onSubmit}>
      <h1>{first ? "Set up Signox" : "Sign in to Signox"}</h1>
      {first && (
        <Field label="Setup code" hint="The server prints this code to its log when it starts." error={form.errorFor("setup_code")}>
          {(p) => <input {...p} value={code} onInput={(e) => setCode(e.currentTarget.value)} autocomplete="off" required />}
        </Field>
      )}
      <Field label="Username" error={form.errorFor("username")}>
        {(p) => (
          <input {...p} value={username} onInput={(e) => setUsername(e.currentTarget.value)} autocomplete="username" required />
        )}
      </Field>
      <Field label="Password" error={form.errorFor("password")}>
        {(p) => (
          <input
            {...p}
            type="password"
            value={password}
            onInput={(e) => setPassword(e.currentTarget.value)}
            autocomplete={first ? "new-password" : "current-password"}
            required
          />
        )}
      </Field>
      {form.formError()}
      <Button kind="primary" type="submit" busy={form.busy}>
        {first ? "Create administrator" : "Sign in"}
      </Button>
    </form>
  );
}
