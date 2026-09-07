/** Minimal `--flag value` / `--flag=value` parser. Bare flags become "true". */
export type Args = Record<string, string | undefined>;

export function parseArgs(argv: string[]): Args {
  const args: Args = {};
  for (let i = 0; i < argv.length; i++) {
    const token = argv[i];
    if (token === undefined || !token.startsWith("--")) continue;
    const body = token.slice(2);
    const eq = body.indexOf("=");
    if (eq !== -1) {
      args[body.slice(0, eq)] = body.slice(eq + 1);
      continue;
    }
    const next = argv[i + 1];
    if (next !== undefined && !next.startsWith("--")) {
      args[body] = next;
      i++;
    } else {
      args[body] = "true";
    }
  }
  return args;
}

const LOG_LEVELS = [
  "trace",
  "debug",
  "info",
  "warning",
  "error",
  "fatal",
  "silent",
] as const;

export type LogLevelArg = (typeof LOG_LEVELS)[number];

/** Coerce a `--log` value to a level Peerkit's logger understands. */
export function parseLogLevel(value: string | undefined): LogLevelArg {
  return (LOG_LEVELS as readonly string[]).includes(value ?? "")
    ? (value as LogLevelArg)
    : "silent";
}
