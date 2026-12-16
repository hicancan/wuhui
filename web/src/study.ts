import type { Table } from './table';
import { library, newId, snapshot, type Book } from './library';
import { type StudyAction, type StudyView } from './types';
import { t } from './ui';

type Source = { book: Book } & ({ bytes?: Uint8Array; current?: boolean } | { position: string });
type State = {
  view: StudyView | null;
  book: Book | null;
  shelf: Book[];
  error: string;
  opening: boolean;
  audit: 'idle' | 'loading' | 'running' | 'failed';
};

/** A private notebook on this device. The actual line, draft and references are all in .games. */
export class Study {
  private listeners = new Set<() => void>();
  private state: State = { view: null, book: null, shelf: [], error: '', opening: false, audit: 'idle' };
  private active = false;
  private generation = 0;
  private writing = Promise.resolve();
  constructor(private play: Table) {}
  subscribe = (f: () => void) => {
    this.listeners.add(f);
    return () => {
      this.listeners.delete(f);
    };
  };
  read = () => this.state;
  private set(p: Partial<State>) {
    this.state = { ...this.state, ...p };
    for (const f of this.listeners) f();
  }
  private async list() {
    try {
      this.set({ shelf: await library.list() });
    } catch {
      this.set({ error: 'storage.failed' });
    }
  }
  get hasGame() {
    const view = this.play.read().view;
    return !!(view?.plies.length || view?.result);
  }
  async enter() {
    this.active = true;
    const id = this.generation;
    await this.play.ready;
    await this.list();
    if (!this.active || id !== this.generation || this.state.opening) return;
    if (this.state.view) this.audit();
    else if (this.state.shelf.length) await this.open(this.state.shelf[0]);
    else if (this.hasGame) await this.current();
  }
  leave() {
    this.active = false;
  }
  private async load(prepare: () => Source | Promise<Source>, focus?: StudyAction) {
    const id = ++this.generation;
    this.set({ error: '', opening: true });
    try {
      await this.play.ready;
      const source = await prepare();
      await this.writing;
      if (id !== this.generation) return false;
      const book = this.state.shelf.find((b) => b.id === source.book.id) ?? source.book;
      let view: StudyView;
      if ('position' in source) {
        view = await this.play.game.call('study_diagram', { position: source.position });
      } else {
        const saved = await library.file(book.id).catch(() => undefined);
        if (id !== this.generation) return false;
        const bytes = saved ?? source.bytes;
        if (!bytes) throw new Error('unreadable game');
        view = await this.play.game.call('study_open', { bytes });
      }
      if (id !== this.generation) return false;
      if (focus) view = await this.play.game.call('study_act', focus);
      if (id !== this.generation) return false;
      this.set({ book, view, opening: false });
      if (!('current' in source) || view.original.plies.length || view.original.result) this.save();
      this.audit();
      return true;
    } catch {
      if (id === this.generation) {
        this.set({ error: 'review.file_failed', opening: false });
        this.audit();
      }
      return false;
    }
  }
  current(at?: number) {
    return this.load(
      async () => ({ ...(await this.play.current()), current: true }),
      at == null ? undefined : { kind: 'seek', at },
    );
  }
  open(book: Book) {
    return this.load(() => ({ book }));
  }
  file(file: File) {
    return this.load(async () => {
      const bytes = new Uint8Array(await file.arrayBuffer());
      return { book: await snapshot(bytes, file.name.replace(/\.games$/i, '')), bytes };
    });
  }
  diagram(position: string) {
    return this.load(() => ({
      book: { id: newId(), title: t('review.diagram'), updated: Date.now() },
      position: position.trim(),
    }));
  }
  series(table: Table, index: number) {
    return this.load(
      async () => {
        const book = table.seriesBook();
        // A growing series cannot overwrite the reader's snapshot.
        const partial = table.read().series?.current != null;
        const bytes = await table.game.call('export_series');
        return { book: partial ? await snapshot(bytes, book.title) : book, bytes };
      },
      { kind: 'select', index },
    );
  }
  async act(action: StudyAction) {
    if (this.state.opening) return;
    const id = this.generation;
    try {
      const view = await this.play.game.call('study_act', action);
      if (id !== this.generation) return;
      this.set({ view, error: '' });
      this.save();
      this.audit();
    } catch {
      if (id === this.generation) this.set({ error: 'review.invalid' });
    }
  }
  export() {
    return this.play.game.call('study_export');
  }
  private save() {
    const book = this.state.book;
    if (!book) return;
    const captured = this.export();
    this.writing = this.writing
      .then(async () => {
        const updated = { ...book, updated: Date.now() };
        await library.save(updated, await captured);
        this.set({ shelf: [updated, ...this.state.shelf.filter((b) => b.id !== book.id)] });
      })
      .catch(() => this.set({ error: 'storage.failed' }));
  }
  async remove(book: Book) {
    if (book.id === this.state.book?.id) return;
    try {
      await library.remove(book.id);
      await this.list();
    } catch {
      this.set({ error: 'storage.failed' });
    }
  }
  private get needsAudit() {
    const { view, opening } = this.state;
    return this.active && !opening && view && view.rows.length < view.decisions;
  }
  async audit() {
    if (!this.needsAudit || this.state.audit === 'loading' || this.state.audit === 'running') return;
    this.set({ audit: 'loading' });
    try {
      // A reader can navigate, switch books or leave while the weights arrive.
      await this.play.game.prepare();
      this.set({ audit: 'running' });
      while (this.needsAudit) {
        const id = this.generation;
        const view = await this.play.game.call('audit_step');
        if (id === this.generation) this.set({ view });
      }
      this.set({ audit: 'idle' });
    } catch {
      this.set({ audit: this.needsAudit ? 'failed' : 'idle' });
    }
  }
}
