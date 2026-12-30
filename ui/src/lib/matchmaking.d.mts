import type { AppClient } from "@holochain/client";
import type { TableSpec } from "./types";

type Call = (fn_name: string, payload: unknown) => Promise<any>;
export const ROLE: string;
export const MAX_PLAYERS: number;
export function caller(client: AppClient, cell: string): Call;
export function openLobby(client: AppClient, code: string | null): Promise<string>;
export function openTable(client: AppClient, spec: TableSpec): Promise<string>;
export function currentRound(call: Call): Promise<number>;
export function findTable(o: {
  call: Call;
  me: string;
  code?: string | null;
  cancelled?: () => boolean;
}): Promise<TableSpec | null>;
export function runHouse(o: {
  client: AppClient;
  code?: string | null;
  size?: number;
  startNow?: () => boolean;
  onWaiting?: (n: number) => void;
  log?: (line: string) => void;
  cancelled?: () => boolean;
  authorize?: (cellId: [Uint8Array, Uint8Array]) => Promise<void>;
}): Promise<void>;
