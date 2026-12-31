import type { AppClient } from "@holochain/client";
import type { GameId, TableSpec } from "./types";

type Call = (fn_name: string, payload: unknown) => Promise<any>;
export const GAMES: Record<GameId, { name: string; role: string; code: string }>;
export const CODE_LENGTH: number;
export function gameOfCode(code: string): GameId | null;
export function gameOfView(view: { game?: GameId }): GameId;
export const MAX_PLAYERS: number;
export function cellIdOf(client: AppClient, cell: string): Promise<[Uint8Array, Uint8Array]>;
export function caller(client: AppClient, cell: string): Call;
export function closeCell(client: AppClient, cell: string): Promise<void>;
export function owesSeed(view: { phase: string; my_seat: number | null; seats: { bet: number | null; outcome: string | null }[] }): boolean;
export function leaveSeat(client: AppClient, cell: string, round: number): Promise<void>;
export function closeOldLobbies(client: AppClient): Promise<void>;
export function leaveOldSeats(client: AppClient, keep?: string | null): Promise<void>;
export function dealerOnline(client: AppClient, cell: string): Promise<boolean>;
export function openLobby(client: AppClient, code: string | null, game?: GameId): Promise<string>;
export function openTable(client: AppClient, spec: TableSpec): Promise<string>;
export function currentRound(call: Call): Promise<number>;
export function findTable(o: {
  call: Call;
  me: string;
  code?: string | null;
  game?: GameId;
  cancelled?: () => boolean;
}): Promise<TableSpec | null>;
export function runHouse(o: {
  client: AppClient;
  game?: GameId;
  code?: string | null;
  size?: number;
  startNow?: () => boolean;
  onWaiting?: (n: number) => void;
  log?: (line: string) => void;
  cancelled?: () => boolean;
  idleMs?: number;
  authorize?: (cellId: [Uint8Array, Uint8Array]) => Promise<void>;
}): Promise<void>;
