/* Theme module (brief §2.3). The pre-mount apply lives in index.html; this is
 * the reactive store + the header toggle. */

const KEY = "bj:theme";
type Theme = "dark" | "light";

function initial(): Theme {
  try {
    const stored = localStorage.getItem(KEY);
    if (stored === "dark" || stored === "light") return stored;
  } catch {
    /* private mode — fall through */
  }
  try {
    return matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  } catch {
    return "dark";
  }
}

class ThemeStore {
  current = $state<Theme>(initial());

  toggle() {
    this.set(this.current === "dark" ? "light" : "dark");
  }

  set(t: Theme) {
    this.current = t;
    document.documentElement.dataset.theme = t;
    try {
      localStorage.setItem(KEY, t);
    } catch {
      /* ignore */
    }
  }
}

export const theme = new ThemeStore();
