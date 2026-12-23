// What this browser keeps. Everything works without a storage, too.
const KEY = "wgslift:";

export function load(key) {
  try {
    return JSON.parse(localStorage.getItem(KEY + key));
  } catch {
    return null;
  }
}

export function save(key, value) {
  try {
    if (value === null) localStorage.removeItem(KEY + key);
    else localStorage.setItem(KEY + key, JSON.stringify(value));
    return true;
  } catch {
    return false;
  }
}

export const look = load("look") ?? {};
export const saveLook = (changes) => save("look", Object.assign(look, changes));

// ---- The texts that ran here with the will of the user ----

async function digest(files) {
  const text = JSON.stringify(Object.entries(files).sort(([a], [b]) => (a < b ? -1 : 1)));
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return btoa(String.fromCharCode(...new Uint8Array(hash).slice(0, 18)));
}

export async function trust(files) {
  const mine = load("mine") ?? [];
  const hash = await digest(files);
  if (!mine.includes(hash)) save("mine", [hash, ...mine].slice(0, 200));
}

export const isTrusted = async (files) =>
  (load("mine") ?? []).includes(await digest(files).catch(() => null));
