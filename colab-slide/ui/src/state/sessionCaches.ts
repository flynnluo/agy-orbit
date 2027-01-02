import type { Signal } from "@preact/signals";
import {
  activeSessionSig,
  consoleItemsSig,
  filesBySessionSig,
  notebooksSig,
  secondarySessionSig,
} from "./signals";

function deleteKey<T>(sig: Signal<Record<string, T>>, key: string): void {
  const cur = sig.peek();
  if (!(key in cur)) return;
  const next = { ...cur };
  delete next[key];
  sig.value = next;
}

function pruneKeys<T>(sig: Signal<Record<string, T>>, validNames: Set<string>): void {
  const cur = sig.peek();
  if (!Object.keys(cur).some((k) => !validNames.has(k))) return;
  const next: Record<string, T> = {};
  for (const [k, v] of Object.entries(cur)) {
    if (validNames.has(k)) next[k] = v;
  }
  sig.value = next;
}

function renameKey<T>(
  sig: Signal<Record<string, T>>,
  oldName: string,
  newName: string,
  mapValue?: (val: T) => T,
): void {
  const cur = sig.peek();
  if (!(oldName in cur)) return;
  const next = { ...cur };
  next[newName] = mapValue ? mapValue(next[oldName]) : next[oldName];
  delete next[oldName];
  sig.value = next;
}

export function clearRemovedSessionState(name: string): void {
  deleteKey(consoleItemsSig, name);
  deleteKey(notebooksSig, name);
  deleteKey(filesBySessionSig, name);
}

export function pruneStaleSessionCaches(validNames: Set<string>): void {
  pruneKeys(consoleItemsSig, validNames);
  pruneKeys(notebooksSig, validNames);
  pruneKeys(filesBySessionSig, validNames);
}

export function migrateRenamedSessionCaches(oldName: string, newName: string): void {
  if (oldName === newName) return;
  if (activeSessionSig.peek() === oldName) activeSessionSig.value = newName;
  if (secondarySessionSig.peek() === oldName) secondarySessionSig.value = newName;
  renameKey(notebooksSig, oldName, newName);
  renameKey(filesBySessionSig, oldName, newName);
  renameKey(consoleItemsSig, oldName, newName, (items) =>
    items.map((it) => ({ ...it, sessionName: newName, id: `${newName}-${it.runId}` })),
  );
}
