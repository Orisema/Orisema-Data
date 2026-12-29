import { useEffect, useState, type FormEvent } from "react";
import App from "./App";
import { api, sessionToken } from "./api";

type Session = { admin: boolean; csrf: string };

export default function Access() {
  const [session, setSession] = useState<Session | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    async function refresh() {
      try {
        const response = await fetch("/api/v1/auth/session", { cache: "no-store" });
        if (!response.ok) throw new Error();
        const current: Session = await response.json();
        if (!active) return;
        if (session && session.csrf !== current.csrf) return location.reload();
        if (!session) {
          sessionToken(current.csrf);
          setSession(current);
        }
      } catch {
        if (active && session) location.reload();
      } finally {
        if (active) setBusy(false);
      }
    }
    if (!session) void refresh();
    const timer = session ? setInterval(refresh, 30000) : undefined;
    return () => { active = false; clearInterval(timer); };
  }, [session]);

  async function login(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const fields = new FormData(event.currentTarget);
    event.currentTarget.reset();
    setBusy(true);
    setError("");
    try {
      const challenge = await api<{ csrf: string }>("/auth/csrf");
      const response = await fetch("/api/v1/auth/login", {
        method: "POST",
        headers: { "Content-Type": "application/json", "X-CSRF-Token": challenge.csrf },
        body: JSON.stringify(Object.fromEntries(fields)),
      });
      if (response.status === 429) return setError("Aguarde antes de tentar novamente.");
      if (!response.ok) throw new Error();
      location.reload();
    } catch {
      setError("Não foi possível entrar. Confira as credenciais e a configuração local.");
    } finally {
      setBusy(false);
    }
  }

  async function logout() {
    try {
      await api("/auth/logout", "POST");
      sessionToken("");
      location.reload();
    } catch {
      setError("Não foi possível confirmar a saída. Tente novamente.");
    }
  }

  return <>
    {error && <p role="alert">{error}</p>}
    {session ? session.admin
      ? <section className="access"><h1>Orisema Data</h1>
          <p>Conta administrativa. Entre como operador para acessar as conexões.</p>
          <button onClick={logout}>Sair</button></section>
      : <App logout={logout} />
      : <form className="access" onSubmit={login}>
          <h1>Orisema Data</h1>
          <label>Usuário<input name="username" autoComplete="username" required /></label>
          <label>Senha<input name="password" type="password" autoComplete="current-password" required /></label>
          <button disabled={busy}>Entrar</button>
        </form>}
  </>;
}
