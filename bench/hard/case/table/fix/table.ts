/** Reads a table from CSV text in pieces. The README holds the rules. */

export type Row = Map<string, string | null>;

export class TableError extends Error {
  readonly line: number;
  readonly rows: Row[];

  constructor(message: string, line: number, rows: Row[]) {
    super(message);
    this.line = line;
    this.rows = rows;
  }
}

/** Where the next character stands: at the start of a field, in a plain or a quoted one, or right
 * behind a quote that may close it. */
type Place = "start" | "plain" | "quoted" | "closed";

export class Reader {
  private readonly separator: string;
  private names: string[] | null = null;
  private place: Place = "start";
  private field = "";
  private fields: string[] = [];
  /** A `\r` that belongs to the line break if a `\n` follows. */
  private pending = false;
  private fresh = true;
  private ended = false;
  private error: TableError | null = null;
  private line = 1;
  private rowLine = 1;
  private fieldLine = 1;
  private rows: Row[] = [];

  constructor(options: { separator?: string } = {}) {
    this.separator = options.separator ?? ",";
  }

  push(piece: string): Row[] {
    return this.call(() => {
      for (const c of this.unmarked(piece)) this.take(c);
    });
  }

  end(): Row[] {
    return this.call(() => {
      this.ended = true;
      if (this.pending) this.carriage();
      if (this.place === "quoted") this.fail("the text ends in a quoted field", this.fieldLine);
      this.finish();
    });
  }

  private unmarked(piece: string): string {
    const marked = this.fresh && piece.startsWith("\uFEFF");
    if (piece) this.fresh = false;
    return marked ? piece.slice(1) : piece;
  }

  private call(work: () => void): Row[] {
    if (this.error) throw new TableError(this.error.message, this.error.line, []);
    if (this.ended) throw new Error("the table has ended");
    this.rows = [];
    work();
    return this.rows;
  }

  private fail(message: string, line: number): never {
    this.error = new TableError(message, line, this.rows);
    throw this.error;
  }

  private take(c: string): void {
    if (this.pending) {
      if (c !== "\n") this.carriage();
      this.pending = false;
    }
    if (this.place === "quoted") {
      if (c === '"') this.place = "closed";
      else this.field += c;
      if (c === "\n") this.line += 1;
    } else if (c === "\n") {
      this.finish();
      this.line += 1;
      this.rowLine = this.line;
      this.fieldLine = this.line;
    } else if (c === this.separator) {
      this.fields.push(this.field);
      this.field = "";
      this.place = "start";
      this.fieldLine = this.line;
    } else if (c === "\r") {
      this.pending = true;
    } else {
      this.plain(c);
    }
  }

  /** The `\r` was no part of a line break. */
  private carriage(): void {
    this.pending = false;
    this.plain("\r");
  }

  private plain(c: string): void {
    if (c === '"' && this.place === "start") {
      this.place = "quoted";
    } else if (c === '"' && this.place === "closed") {
      this.field += c;
      this.place = "quoted";
    } else if (this.place === "closed") {
      this.fail("something follows a closing quote", this.line);
    } else {
      this.field += c;
      this.place = "plain";
    }
  }

  private finish(): void {
    const empty = this.fields.length === 0 && this.place === "start";
    const fields = [...this.fields, this.field];
    this.fields = [];
    this.field = "";
    this.place = "start";
    if (empty) return;
    if (!this.names) {
      if (new Set(fields).size < fields.length) this.fail("two columns have one name", this.rowLine);
      this.names = fields;
      return;
    }
    if (fields.length > this.names.length) this.fail("the row has too many fields", this.rowLine);
    this.rows.push(new Map(this.names.map((name, at) => [name, fields[at] ?? null])));
  }
}
