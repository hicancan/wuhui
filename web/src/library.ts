import type { Seat } from './types';

/** Only private practice owns seats. Every other entry opens as a study. */
export type Practice = { bytes: Uint8Array; black: Seat; white: Seat };
export type Book = { id: string; title: string; updated: number };
const practice = 'practice';
let connection: Promise<IDBDatabase> | undefined;
function database() {
  return (connection ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open('wuhui', 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore('books', { keyPath: 'id' });
      request.result.createObjectStore('files');
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  }));
}

async function read<T>(store: string, get: (s: IDBObjectStore) => IDBRequest): Promise<T> {
  const db = await database();
  return new Promise<T>((resolve, reject) => {
    const req = get(db.transaction(store).objectStore(store));
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function write(f: (files: IDBObjectStore, books: IDBObjectStore) => void) {
  const db = await database();
  return new Promise<void>((resolve, reject) => {
    const tx = db.transaction(['files', 'books'], 'readwrite');
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(tx.error);
    try {
      f(tx.objectStore('files'), tx.objectStore('books'));
    } catch (error) {
      tx.abort();
      reject(error);
    }
  });
}

export const library = {
  practice: () => read<Practice | undefined>('files', (s) => s.get(practice)),
  play: (game: Practice) => write((files) => files.put(game, practice)),
  list: async () => (await read<Book[]>('books', (s) => s.getAll())).sort((a, b) => b.updated - a.updated),
  file: (id: string) => read<Uint8Array>('files', (s) => s.get(id)),
  save: (book: Book, bytes: Uint8Array) =>
    write((files, books) => {
      files.put(bytes, book.id);
      books.put(book);
    }),
  remove: (id: string) =>
    write((files, books) => {
      files.delete(id);
      books.delete(id);
    }),
};
/** Keep the address of the captured file while the reader edits its local notes. */
export async function snapshot(bytes: Uint8Array, title: string): Promise<Book> {
  const digest = await crypto.subtle.digest('SHA-256', bytes.slice());
  const id = Array.from(new Uint8Array(digest), (v) => v.toString(16).padStart(2, '0')).join('');
  return { id, title, updated: Date.now() };
}

export const newId = () =>
  Array.from(crypto.getRandomValues(new Uint32Array(4)), (v) => v.toString(16).padStart(8, '0')).join('');

export function download(bytes: Uint8Array) {
  const url = URL.createObjectURL(new Blob([bytes.slice()], { type: 'application/octet-stream' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = 'wuhui.games';
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
