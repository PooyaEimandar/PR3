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

export class Reader {
  private readonly separator: string;
  private names: string[] | null = null;
  private left = "";

  constructor(options: { separator?: string } = {}) {
    this.separator = options.separator ?? ",";
  }

  push(piece: string): Row[] {
    const lines = (this.left + piece).split("\n");
    this.left = lines.pop() ?? "";
    return lines.flatMap((line) => this.row(line));
  }

  end(): Row[] {
    return this.left ? this.row(this.left) : [];
  }

  private row(line: string): Row[] {
    if (line === "") return [];
    const fields = line.split(this.separator).map((f) => f.replace(/^"(.*)"$/, "$1").replaceAll('""', '"'));
    if (!this.names) {
      this.names = fields;
      return [];
    }
    return [new Map(this.names.map((name, at) => [name, fields[at]]))];
  }
}
