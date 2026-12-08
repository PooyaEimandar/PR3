// A saved route belongs to this exact map. Validate the entire walk before drawing it.
export function mazeFrames(map: string, route: string) {
  const rows = map.trimEnd().split("\n");
  const width = rows[0]?.length ?? 0;
  if (!width || rows.some(row => row.length !== width) || !/^[UDLR]{1,512}$/.test(route)) return null;
  const tiles = rows.join("");
  let pos = tiles.indexOf("@"), keys = 0;
  if (pos < 0) return null;
  const positions = [pos], inventory = [keys];
  const bit = (tile: string) => 1 << (tile.toLowerCase().charCodeAt(0) - 97);
  let required = 0;
  for (const tile of tiles) if (/[a-f]/.test(tile)) required |= bit(tile);
  for (const step of route) {
    if ((step === "L" && pos % width === 0) || (step === "R" && pos % width === width - 1)) return null;
    pos += step === "L" ? -1 : step === "R" ? 1 : step === "U" ? -width : width;
    const tile = tiles[pos];
    if (!tile || tile === "#" || (/[A-F]/.test(tile) && !(keys & bit(tile)))) return null;
    if (/[a-f]/.test(tile)) keys |= bit(tile);
    positions.push(pos);
    inventory.push(keys);
  }
  if (tiles[pos] !== "!" || keys !== required) return null;
  return { tiles, width, height: rows.length, positions, inventory };
}

let bundledMap: Promise<string> | undefined;
export async function loadMaze(route: string) {
  bundledMap ??= fetch(new URL("./key-maze.txt", import.meta.url)).then(r => {
    if (!r.ok) throw Error("Maze map unavailable");
    return r.text();
  }).catch((error: unknown) => { bundledMap = undefined; throw error; });
  const frames = mazeFrames(await bundledMap, route);
  if (!frames) throw Error("This route does not match the maze.");
  return frames;
}

export function drawMaze(canvas: HTMLCanvasElement, maze: NonNullable<ReturnType<typeof mazeFrames>>, step: number): void {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw Error("Canvas 2D unavailable");
  const { width, height, tiles, positions, inventory } = maze;
  const cell = Math.min(canvas.width / (width + 1), canvas.height / (height + 1));
  const x0 = (canvas.width - width * cell) / 2, y0 = (canvas.height - height * cell) / 2;
  ctx.fillStyle = "#102627";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.save();
  ctx.translate(x0, y0);
  ctx.scale(cell, cell);
  // Canvas fonts are set in board coordinates; scale labels separately to avoid tiny-font rounding.
  const label = (text: string, x: number, y: number) => {
    ctx.save(); ctx.translate(x, y); ctx.scale(1 / 24, 1 / 24);
    ctx.font = "bold 16px system-ui"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
    ctx.fillText(text, 0, 0); ctx.restore();
  };
  for (let i = 0; i < tiles.length; i++) {
    if (tiles[i] !== "#") continue;
    ctx.fillStyle = "#355557"; ctx.fillRect(i % width + .035, Math.floor(i / width) + .035, .93, .93);
  }
  const trail = (end: number, color: string, weight: number) => {
    ctx.beginPath(); ctx.lineJoin = "round"; ctx.lineCap = "round"; ctx.lineWidth = weight; ctx.strokeStyle = color;
    for (let i = 0; i <= end; i++) {
      const p = positions[i]!, x = p % width + .5, y = Math.floor(p / width) + .5;
      if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
    }
    ctx.stroke();
  };
  trail(positions.length - 1, "#44686a", .1);
  trail(step, "#73e8bc", .18);
  for (let i = 0; i < tiles.length; i++) {
    const tile = tiles[i]!, x = i % width + .5, y = Math.floor(i / width) + .5;
    if (/[a-fA-F]/.test(tile)) {
      const held = !!(inventory[step]! & (1 << (tile.toLowerCase().charCodeAt(0) - 97)));
      if (held) continue;
      const door = tile === tile.toUpperCase();
      ctx.fillStyle = door ? "#bc8953" : "#fbce7d";
      if (door) ctx.fillRect(x - .38, y - .38, .76, .76);
      else { ctx.beginPath(); ctx.arc(x, y, .37, 0, Math.PI * 2); ctx.fill(); }
      ctx.fillStyle = "#2d281d"; label(tile, x, y);
    } else if (tile === "!") {
      ctx.strokeStyle = "#e0f9c1"; ctx.lineWidth = .13; ctx.strokeRect(x - .32, y - .32, .64, .64);
    }
  }
  const p = positions[step]!;
  ctx.beginPath(); ctx.arc(p % width + .5, Math.floor(p / width) + .5, .34, 0, Math.PI * 2);
  ctx.fillStyle = "#f0ffee"; ctx.fill();
  ctx.strokeStyle = "#167b63"; ctx.lineWidth = .1; ctx.stroke();
  ctx.restore();
}
